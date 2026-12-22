//! The five JNI handshakes this crate needs.
//!
//! 1. Kotlin unwraps the Android Keystore-held data key and hands this process
//!    the 32 plaintext bytes once. Everything else — the Keystore key, the
//!    wrapped blob, the ciphertext files — stays in Kotlin or in
//!    [`crate::credentials`]. A pure-file handshake was considered and
//!    rejected: writing the unwrapped key to a file, even mode 0600 and even
//!    briefly, would undo the at-rest protection the Keystore wrapper exists
//!    for. The JNI array copy is the smallest way to keep the key out of the
//!    filesystem.
//! 2. Kotlin registers its `MuninnAuthorization` object so Rust can ask for a
//!    token from a sync worker; only a global reference crosses, and the
//!    object keeps its activity weakly.
//! 3. Kotlin's Play services `AuthorizationClient` hands the access token and
//!    its conservative expiry to [`crate::authorization`]. The token is
//!    copied into a zeroizing holder; this module only logs whether the
//!    handshake succeeded, never the token. A token-free failure string comes
//!    back through the same bridge.
//! 4. Kotlin's `MuninnTextScale` forwards Android's `Configuration.fontScale`
//!    to `muninn-ui`'s host override, because the pinned Rune Android host
//!    does not sample it (#512). The shared view sanitizes and clamps it.
//! 5. `MuninnLifecycle` sets an atomic flag on `onPause`/`onStop`; the phone's
//!    `poll` drains it and runs the shared close flush (#513). Only a bool
//!    crosses; the `State` stays in Rune's host runtime.
//!
//! Naming follows the JVM's JNI convention, e.g.
//! `dev.rune.MuninnKeystore.nativeInstallDataKey(byte[]): Boolean` is
//! `Java_dev_rune_MuninnKeystore_nativeInstallDataKey`. Keep the Kotlin
//! declarations and these symbols in step; `scripts/android-build.sh` compiles
//! every `*.kt` in `android/java/dev/rune/`.
//!
//! Every `extern "system"` entry point is wrapped in [`std::panic::catch_unwind`].
//! Unwinding across the JNI boundary is undefined behaviour in the JVM, so a
//! panic in this module's own bookkeeping must be reported as a failed call
//! (`JNI_FALSE`, or a silent return for the `()` symbols), never propagated.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use ::jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString};
use ::jni::sys::{JNI_FALSE, JNI_TRUE, jboolean, jfloat, jint, jlong};
use ::jni::{JNIEnv, JavaVM};
use zeroize::Zeroizing;

/// The process-wide key. `None` until Kotlin installs one; a second install is
/// accepted without replacing the first key, because a process must never
/// change keys between reading and writing a credential.
static DATA_KEY: OnceLock<Zeroizing<[u8; 32]>> = OnceLock::new();

/// The key Kotlin installed, if any. The caller owns the copy and should let
/// it drop (the store wraps it in `Zeroizing`).
pub fn installed_data_key() -> Option<[u8; 32]> {
    DATA_KEY.get().map(|key| **key)
}

/// Run one JNI body, turning a panic into the "call failed" answer instead of
/// unwinding across the JVM boundary.
fn guarded(label: &str, body: impl FnOnce() -> jboolean) -> jboolean {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("muninn: {label} panicked; reporting failure");
            JNI_FALSE
        }
    }
}

/// `dev.rune.MuninnKeystore.nativeInstallDataKey`.
///
/// # Safety
///
/// This is an `extern "system"` function called by the JVM with a `jbyteArray`
/// local reference valid for the call. The `jni` crate validates the reference
/// and copies the bytes; this function never dereferences a raw pointer itself
/// and never retains a JNI local reference. It returns `false` (never
/// unwinds) for a wrong length or a JNI failure; a repeat install keeps the
/// first key and reports success, so Kotlin can treat only `false` as sign-out.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_MuninnKeystore_nativeInstallDataKey(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    key: JByteArray<'_>,
) -> jboolean {
    guarded("data-key install", || install_data_key(&env, &key))
}
fn install_data_key(env: &JNIEnv<'_>, key: &JByteArray<'_>) -> jboolean {
    let Ok(length) = env.get_array_length(key) else {
        return JNI_FALSE;
    };
    if length != 32 {
        return JNI_FALSE;
    }

    let mut buffer = [0i8; 32];
    if env.get_byte_array_region(key, 0, &mut buffer).is_err() {
        buffer.fill(0);
        return JNI_FALSE;
    }
    let bytes: [u8; 32] = std::array::from_fn(|index| buffer[index] as u8);
    buffer.fill(0);

    if DATA_KEY.get().is_some() {
        // Keep the first key: Kotlin may retry the handshake after a
        // transient failure, but the process must stay on one key.
        return JNI_TRUE;
    }
    let _ = DATA_KEY.set(Zeroizing::new(bytes));
    JNI_TRUE
}

/// The Kotlin `MuninnAuthorization` object, installed once by the activity.
/// Rust calls its `requestFromNative()` instead of launching an intent.
static AUTH_BRIDGE: OnceLock<GlobalRef> = OnceLock::new();
/// The VM that owns [`AUTH_BRIDGE`]; a worker thread attaches through it.
static AUTH_VM: OnceLock<JavaVM> = OnceLock::new();

/// `dev.rune.MuninnAuthorization.nativeInstallBridge(MuninnAuthorization)`.
///
/// # Safety
///
/// Called by the JVM with a valid object reference. The `jni` crate copies it
/// into a global reference; this function never dereferences a raw pointer and
/// never retains a JNI local reference.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_MuninnAuthorization_nativeInstallBridge(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    bridge: JObject<'_>,
) -> jboolean {
    guarded("authorization bridge install", || {
        install_bridge(&env, &bridge)
    })
}

fn install_bridge(env: &JNIEnv<'_>, bridge: &JObject<'_>) -> jboolean {
    if AUTH_BRIDGE.get().is_some() {
        return JNI_TRUE;
    }
    let Ok(vm) = env.get_java_vm() else {
        return JNI_FALSE;
    };
    let Ok(bridge) = env.new_global_ref(bridge) else {
        return JNI_FALSE;
    };
    if AUTH_VM.set(vm).is_err() {
        return JNI_FALSE;
    }
    if AUTH_BRIDGE.set(bridge).is_err() {
        return JNI_FALSE;
    }
    JNI_TRUE
}

/// Ask the Kotlin bridge to start `AuthorizationClient.authorize`.
///
/// Safe to call from the sync worker: the bridge posts to the activity's UI
/// thread, and Play services returns silently when the grant is still valid or
/// opens its consent screen when it is not. The token never passes through
/// this call.
pub fn request_authorization() -> Result<(), String> {
    let bridge = AUTH_BRIDGE.get().ok_or_else(|| {
        "Google authorization is unavailable; reopen Muninn and try again.".to_owned()
    })?;
    let vm = AUTH_VM.get().ok_or_else(|| {
        "Google authorization is unavailable; reopen Muninn and try again.".to_owned()
    })?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|_| "Could not reach Android to start Google sign-in; try again.".to_owned())?;
    if env
        .call_method(bridge.as_obj(), "requestFromNative", "()V", &[])
        .is_err()
    {
        let _ = env.exception_clear();
        return Err("Could not start Google sign-in; try again.".to_owned());
    }
    Ok(())
}

/// `dev.rune.MuninnAuthorization.nativeInstallAccessToken(String, long)`.
///
/// # Safety
///
/// This is an `extern "system"` function called by the JVM with a `jstring`
/// local reference valid for the call. The `jni` crate validates the reference
/// and copies the characters into an owned, zeroizing `String`; the transient
/// JVM/JNI copy that `GetStringUTFChars` returns (released, not wiped, by
/// `JavaStr::drop`) is outside this process's control and is not zeroized.
/// This function never dereferences a raw pointer and never retains a JNI
/// local reference. It returns `false` (never unwinds) for a JNI failure, an
/// empty/oversized token, whitespace or control characters, or an expiry that
/// is not in the future. The token is never logged.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_MuninnAuthorization_nativeInstallAccessToken(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    access_token: JString<'_>,
    expires_at_millis: jlong,
) -> jboolean {
    guarded("access-token install", || {
        install_access_token(&mut env, &access_token, expires_at_millis)
    })
}

fn install_access_token(
    env: &mut JNIEnv<'_>,
    access_token: &JString<'_>,
    expires_at_millis: jlong,
) -> jboolean {
    let Ok(token) = env.get_string(access_token) else {
        return JNI_FALSE;
    };
    // The owned copy is zeroized when it drops. The transient UTF copy the JVM
    // hands `GetStringUTFChars` is released by `JavaStr::drop` without being
    // wiped; it lives only for this call and is not ours to erase.
    let token = Zeroizing::new(String::from(token));
    let installed = crate::authorization::install(&token, expires_at_millis);
    // The status is safe to log; the token and its length are not.
    eprintln!(
        "muninn: Google authorization token {}",
        if installed { "installed" } else { "rejected" }
    );
    if installed { JNI_TRUE } else { JNI_FALSE }
}

/// `dev.rune.MuninnAuthorization.nativeAuthorizationFailed(String)`.
///
/// # Safety
///
/// Same JNI contract as the install symbol: the `jstring` is copied by the
/// `jni` crate and never dereferenced here. The detail is token-free text from
/// Kotlin; it is sanitized before it is stored or logged.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_MuninnAuthorization_nativeAuthorizationFailed(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    detail: JString<'_>,
) {
    // A panic has no `jboolean` to report through; returning is the failure.
    let _ = catch_unwind(AssertUnwindSafe(|| report_failure(&mut env, &detail)));
}

fn report_failure(env: &mut JNIEnv<'_>, detail: &JString<'_>) {
    let Ok(detail) = env.get_string(detail) else {
        return;
    };
    let detail = String::from(detail);
    // `fail` sanitizes before storing; log that same text so the log line
    // cannot carry raw Kotlin detail (control characters, runaway length).
    let detail = crate::authorization::fail(&detail);
    eprintln!("muninn: Google authorization failed: {detail}");
}

/// `dev.rune.MuninnTextScale.nativeSetHostTextScale(float)`.
///
/// # Safety
///
/// This is an `extern "system"` function called by the JVM with a primitive
/// `jfloat` argument; it holds no JNI reference and never dereferences a raw
/// pointer. Invalid scales are sanitized to 1.0 by the shared UI, and a panic
/// is reported as `false` instead of unwinding across the JVM boundary.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_MuninnTextScale_nativeSetHostTextScale(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    scale: jfloat,
) -> jboolean {
    guarded("text-scale update", || {
        if muninn_ui::system_text_scale::set_host_scale(scale) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    })
}

/// Set by Kotlin's `MuninnLifecycle` from `onPause`/`onStop`; drained by the
/// phone's `poll` on the next synchronous frame (#513).
static FLUSH_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Ask the phone host to run [`State::flush_before_quit`](muninn_ui::State::flush_before_quit)
/// on its next poll.
pub(crate) fn request_flush() {
    FLUSH_REQUESTED.store(true, Ordering::Release);
}

/// Take and clear a pending Android lifecycle flush request.
pub(crate) fn take_flush_request() -> bool {
    FLUSH_REQUESTED.swap(false, Ordering::AcqRel)
}

/// Charging flag, battery percent and seen bit packed into one atomic so a
/// reader can never combine fields from two different battery samples.
static POWER_REPORT: AtomicU32 = AtomicU32::new(0);
const POWER_SEEN: u32 = 1 << 31;
const POWER_CHARGING: u32 = 1 << 8;

fn store_power_report(charging: bool, percent: jint) {
    let percent = percent.clamp(0, 100) as u32;
    let packed = POWER_SEEN | if charging { POWER_CHARGING } else { 0 } | percent;
    POWER_REPORT.store(packed, Ordering::Release);
}

/// Latest battery report, if Kotlin has sent one.
pub(crate) fn power_report() -> Option<(bool, u8)> {
    let packed = POWER_REPORT.load(Ordering::Acquire);
    (packed & POWER_SEEN != 0).then_some((packed & POWER_CHARGING != 0, (packed & 0xff) as u8))
}

/// `dev.rune.MuninnPower.nativeReport(boolean, int)`.
///
/// # Safety
///
/// Called by the JVM with a charging flag and a battery percent. The function
/// stores those two values in atomics and runs inside [`catch_unwind`].
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_MuninnPower_nativeReport(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    charging: jni::sys::jboolean,
    percent: jint,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        store_power_report(charging != 0, percent);
    }));
}

/// `dev.rune.MuninnLifecycle.nativeRequestFlush()`.
///
/// # Safety
///
/// Called by the JVM with no arguments. The function touches only an atomic
/// flag and runs inside [`catch_unwind`], so a panic cannot unwind across the
/// JNI boundary. Nothing is dereferenced or retained.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_MuninnLifecycle_nativeRequestFlush(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    let _ = catch_unwind(AssertUnwindSafe(request_flush));
}

#[cfg(test)]
mod power_tests {
    use super::*;

    #[test]
    fn battery_reports_are_one_atomic_snapshot() {
        store_power_report(true, 42);
        assert_eq!(power_report(), Some((true, 42)));
        store_power_report(false, 7);
        assert_eq!(power_report(), Some((false, 7)));
        store_power_report(true, 250);
        assert_eq!(power_report(), Some((true, 100)));
        store_power_report(false, -4);
        assert_eq!(power_report(), Some((false, 0)));
    }
}
