//! The one JNI handshake this crate needs: Kotlin unwraps the Android
//! Keystore-held data key and hands this process the 32 plaintext bytes once.
//!
//! Everything else — the Keystore key, the wrapped blob, the ciphertext files —
//! stays in Kotlin or in [`crate::credentials`]. A pure-file handshake was
//! considered and rejected: writing the unwrapped key to a file, even mode
//! 0600 and even briefly, would undo the at-rest protection the Keystore
//! wrapper exists for. The JNI array copy is the smallest way to keep the key
//! out of the filesystem.
//!
//! Naming follows the JVM's JNI convention for
//! `dev.rune.MuninnKeystore.nativeInstallDataKey(byte[]): Boolean`:
//! `Java_dev_rune_MuninnKeystore_nativeInstallDataKey`. Keep the Kotlin
//! declaration and this symbol in step; `scripts/android-build.sh` compiles
//! every `*.kt` in `android/java/dev/rune/`.

use std::sync::OnceLock;

use ::jni::JNIEnv;
use ::jni::objects::{JByteArray, JClass};
use ::jni::sys::{JNI_FALSE, JNI_TRUE, jboolean};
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
    let Ok(length) = env.get_array_length(&key) else {
        return JNI_FALSE;
    };
    if length != 32 {
        return JNI_FALSE;
    }

    let mut buffer = [0i8; 32];
    if env.get_byte_array_region(&key, 0, &mut buffer).is_err() {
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
