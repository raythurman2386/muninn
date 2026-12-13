//! The audited JNI boundary between [`muninn_saf::SafStore`] and Kotlin.
//!
//! Every function here is either an `extern "system"` entry the JVM calls or a
//! small helper around `jni`'s safe wrappers. The raw pointers never leave the
//! `jni` crate: a `JObject`, `JString` or `JByteArray` is a checked reference
//! whose lifetime is the current JNI frame, and no local reference is retained
//! past the call. `GlobalRef` — the only reference that crosses a thread or a
//! call — is created by `JNIEnv::new_global_ref` and is `Send + Sync`.
//!
//! Kotlin (`crates/muninn-android/android/java/dev/muninn/SafVault.kt`) and
//! these method names are one pair; change both together.
//!
//! # Panics
//!
//! Unwinding across the JNI boundary is undefined behaviour in the JVM, so the
//! `extern "system"` entry point catches panics and reports a failed install
//! instead. The methods called by Rust never call back into Rust.
//!
//! # Threads
//!
//! A SAF operation can arrive on the UI thread or on a Rust worker. Each call
//! attaches the current thread to the VM (a no-op when it is already attached),
//! performs its one provider call and lets the guard detach an attachment it
//! created. No descriptor, cursor or JNI local reference outlives the call.
#![allow(unsafe_code)]

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

use ::jni::errors::Error as JniError;
use ::jni::objects::{GlobalRef, JByteArray, JObject, JObjectArray, JString, JValue};
use ::jni::sys::{JNI_FALSE, JNI_TRUE, jboolean};
use ::jni::{JNIEnv, JavaVM};
use muninn_saf::{GRANT_READ, GRANT_WRITE, SafBackend, SafEntry, SafStat, SafStore};

/// The Kotlin `dev.muninn.SafVault` singleton, installed by `SafVault.install`.
static BRIDGE: OnceLock<GlobalRef> = OnceLock::new();
/// The VM that owns [`BRIDGE`]; every call attaches through it.
static VM: OnceLock<JavaVM> = OnceLock::new();

/// `dev.muninn.SafVault.nativeInstall(Any): Boolean`.
///
/// # Safety
///
/// Called by the JVM with the `SafVault` singleton as `this` and itself as
/// `bridge`. Both are local references valid for the call; `jni` copies the
/// bridge into a global reference and this function keeps no local reference.
/// A repeat install keeps the first pair and reports success; only a JNI
/// failure reports `false`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_muninn_SafVault_nativeInstall(
    mut env: JNIEnv<'_>,
    this: JObject<'_>,
    _bridge: JObject<'_>,
) -> jboolean {
    match catch_unwind(AssertUnwindSafe(|| install(&mut env, &this))) {
        Ok(true) => JNI_TRUE,
        Ok(false) => JNI_FALSE,
        Err(_) => {
            eprintln!("muninn: the SAF bridge install panicked; reporting failure");
            JNI_FALSE
        }
    }
}

fn install(env: &mut JNIEnv<'_>, this: &JObject<'_>) -> bool {
    if BRIDGE.get().is_some() {
        return true;
    }
    let Ok(vm) = env.get_java_vm() else {
        return false;
    };
    let Ok(bridge) = env.new_global_ref(this) else {
        return false;
    };
    if VM.set(vm).is_err() {
        return false;
    }
    BRIDGE.set(bridge).is_ok()
}

/// Open one persisted tree and wrap it in a store.
///
/// `persist` asks Kotlin to take the persistable URI grant. It is `true` when
/// the user picked the tree and `false` when reconnecting a grant that already
/// exists. A lost grant is [`io::ErrorKind::PermissionDenied`], which the
/// settings surface reads as "Reconnect needed".
pub fn open_tree(tree_uri: &str, persist: bool) -> io::Result<Arc<SafStore>> {
    let vm = vm()?;
    let mut guard = attach(vm)?;
    let env = &mut *guard;
    let bridge = bridge()?;
    let uri = env
        .new_string(tree_uri)
        .map_err(|error| failed(env, error))?;
    let value = env
        .call_method(
            bridge.as_obj(),
            "openTree",
            "(Ljava/lang/String;Z)Ldev/muninn/SafVault$Tree;",
            &[
                JValue::Object(uri.as_ref()),
                JValue::Bool(u8::from(persist)),
            ],
        )
        .map_err(|error| failed(env, error))?;
    let tree = value.l().map_err(|error| failed(env, error))?;
    if tree.as_raw().is_null() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Android returned no folder for the chosen tree",
        ));
    }
    let root = env
        .call_method(&tree, "rootDocumentId", "()Ljava/lang/String;", &[])
        .map_err(|error| failed(env, error))?;
    let root = root.l().map_err(|error| failed(env, error))?;
    let root = String::from(
        env.get_string(&JString::from(root))
            .map_err(|error| failed(env, error))?,
    );
    let bridge_tree = env
        .new_global_ref(tree)
        .map_err(|error| failed(env, error))?;
    drop(guard);
    let backend = JniTree {
        vm,
        tree: bridge_tree,
        root_id: root,
    };
    Ok(Arc::new(SafStore::new(Arc::new(backend), tree_uri)))
}

/// Whether Kotlin has installed the bridge in this process.
///
/// The Android host also uses this as its linker anchor for the crate's JNI
/// entry points (see `muninn-android`'s `init`), so a build that drops
/// `Java_dev_muninn_SafVault_nativeInstall` fails the APK symbol gate instead of
/// crashing the first time Settings asks for a tree.
#[must_use]
pub fn bridge_installed() -> bool {
    BRIDGE.get().is_some()
}

/// The persisted grant bits ([`GRANT_READ`] / [`GRANT_WRITE`]) for a tree.
pub fn tree_grant(tree_uri: &str) -> io::Result<u32> {
    let vm = vm()?;
    let mut guard = attach(vm)?;
    let env = &mut *guard;
    let bridge = bridge()?;
    let uri = env
        .new_string(tree_uri)
        .map_err(|error| failed(env, error))?;
    let value = env
        .call_method(
            bridge.as_obj(),
            "grantStatus",
            "(Ljava/lang/String;)I",
            &[JValue::Object(uri.as_ref())],
        )
        .map_err(|error| failed(env, error))?;
    let bits = value.i().map_err(|error| failed(env, error))?;
    let bits = u32::try_from(bits).unwrap_or(0);
    Ok(bits & (GRANT_READ | GRANT_WRITE))
}

/// Release the persisted grant for a tree. Never deletes a document.
pub fn release_tree(tree_uri: &str) -> io::Result<bool> {
    let vm = vm()?;
    let mut guard = attach(vm)?;
    let env = &mut *guard;
    let bridge = bridge()?;
    let uri = env
        .new_string(tree_uri)
        .map_err(|error| failed(env, error))?;
    let value = env
        .call_method(
            bridge.as_obj(),
            "release",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(uri.as_ref())],
        )
        .map_err(|error| failed(env, error))?;
    value.z().map_err(|error| failed(env, error))
}

/// Attach the calling worker to the VM.
fn attach(vm: &JavaVM) -> io::Result<::jni::AttachGuard<'_>> {
    vm.attach_current_thread().map_err(|error| {
        io::Error::other(format!("could not attach to the Android runtime: {error}"))
    })
}

fn vm() -> io::Result<&'static JavaVM> {
    VM.get().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "the Android SAF bridge is not installed; reopen Muninn",
        )
    })
}

fn bridge() -> io::Result<GlobalRef> {
    BRIDGE.get().cloned().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "the Android SAF bridge is not installed; reopen Muninn",
        )
    })
}

/// One tree, called through its Kotlin `SafVault.Tree` object.
struct JniTree {
    vm: &'static JavaVM,
    tree: GlobalRef,
    root_id: String,
}

impl SafBackend for JniTree {
    fn root_id(&self) -> &str {
        &self.root_id
    }

    fn list(&self, parent_id: &str) -> io::Result<Vec<SafEntry>> {
        let mut guard = attach(self.vm)?;
        let env = &mut *guard;
        let parent = env
            .new_string(parent_id)
            .map_err(|error| failed(env, error))?;
        let value = env
            .call_method(
                self.tree.as_obj(),
                "list",
                "(Ljava/lang/String;)[Ljava/lang/String;",
                &[JValue::Object(parent.as_ref())],
            )
            .map_err(|error| failed(env, error))?;
        let array = value.l().map_err(|error| failed(env, error))?;
        if array.as_raw().is_null() {
            return Ok(Vec::new());
        }
        let array = JObjectArray::from(array);
        let length = env
            .get_array_length(&array)
            .map_err(|error| failed(env, error))?;
        let mut entries = Vec::with_capacity(length.max(0) as usize);
        for index in 0..length {
            let element = env
                .get_object_array_element(&array, index)
                .map_err(|error| failed(env, error))?;
            let row = String::from(
                env.get_string(&JString::from(element))
                    .map_err(|error| failed(env, error))?,
            );
            entries.push(SafEntry::from_row(&row)?);
        }
        Ok(entries)
    }

    fn read(&self, id: &str) -> io::Result<Vec<u8>> {
        let mut guard = attach(self.vm)?;
        let env = &mut *guard;
        let doc = env.new_string(id).map_err(|error| failed(env, error))?;
        let value = env
            .call_method(
                self.tree.as_obj(),
                "read",
                "(Ljava/lang/String;)[B",
                &[JValue::Object(doc.as_ref())],
            )
            .map_err(|error| failed(env, error))?;
        let array = value.l().map_err(|error| failed(env, error))?;
        let array = JByteArray::from(array);
        let length = env
            .get_array_length(&array)
            .map_err(|error| failed(env, error))?;
        let mut buffer = vec![0i8; length.max(0) as usize];
        env.get_byte_array_region(&array, 0, &mut buffer)
            .map_err(|error| failed(env, error))?;
        Ok(buffer.into_iter().map(|byte| byte as u8).collect())
    }

    fn write(&self, id: &str, bytes: &[u8]) -> io::Result<()> {
        let mut guard = attach(self.vm)?;
        let env = &mut *guard;
        let doc = env.new_string(id).map_err(|error| failed(env, error))?;
        let data = env
            .byte_array_from_slice(bytes)
            .map_err(|error| failed(env, error))?;
        let value = env
            .call_method(
                self.tree.as_obj(),
                "write",
                "(Ljava/lang/String;[B)Z",
                &[JValue::Object(doc.as_ref()), JValue::Object(data.as_ref())],
            )
            .map_err(|error| failed(env, error))?;
        if value.z().map_err(|error| failed(env, error))? {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Android refused to write document {id}"),
            ))
        }
    }

    fn create(&self, parent_id: &str, name: &str, is_dir: bool) -> io::Result<SafEntry> {
        let mut guard = attach(self.vm)?;
        let env = &mut *guard;
        let parent = env
            .new_string(parent_id)
            .map_err(|error| failed(env, error))?;
        let name = env.new_string(name).map_err(|error| failed(env, error))?;
        let value = env
            .call_method(
                self.tree.as_obj(),
                "create",
                "(Ljava/lang/String;Ljava/lang/String;Z)Ljava/lang/String;",
                &[
                    JValue::Object(parent.as_ref()),
                    JValue::Object(name.as_ref()),
                    JValue::Bool(u8::from(is_dir)),
                ],
            )
            .map_err(|error| failed(env, error))?;
        let row = value.l().map_err(|error| failed(env, error))?;
        let row = String::from(
            env.get_string(&JString::from(row))
                .map_err(|error| failed(env, error))?,
        );
        SafEntry::from_row(&row)
    }

    fn rename(&self, id: &str, name: &str) -> io::Result<String> {
        let mut guard = attach(self.vm)?;
        let env = &mut *guard;
        let doc = env.new_string(id).map_err(|error| failed(env, error))?;
        let name = env.new_string(name).map_err(|error| failed(env, error))?;
        let value = env
            .call_method(
                self.tree.as_obj(),
                "rename",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(doc.as_ref()), JValue::Object(name.as_ref())],
            )
            .map_err(|error| failed(env, error))?;
        let id = value.l().map_err(|error| failed(env, error))?;
        let id = String::from(
            env.get_string(&JString::from(id))
                .map_err(|error| failed(env, error))?,
        );
        Ok(id)
    }

    fn delete(&self, id: &str) -> io::Result<()> {
        let mut guard = attach(self.vm)?;
        let env = &mut *guard;
        let doc = env.new_string(id).map_err(|error| failed(env, error))?;
        let value = env
            .call_method(
                self.tree.as_obj(),
                "delete",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(doc.as_ref())],
            )
            .map_err(|error| failed(env, error))?;
        if value.z().map_err(|error| failed(env, error))? {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Android refused to delete document {id}"),
            ))
        }
    }

    fn stat(&self, id: &str) -> io::Result<SafStat> {
        let mut guard = attach(self.vm)?;
        let env = &mut *guard;
        let doc = env.new_string(id).map_err(|error| failed(env, error))?;
        let value = env
            .call_method(
                self.tree.as_obj(),
                "stat",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(doc.as_ref())],
            )
            .map_err(|error| failed(env, error))?;
        let row = value.l().map_err(|error| failed(env, error))?;
        let row = String::from(
            env.get_string(&JString::from(row))
                .map_err(|error| failed(env, error))?,
        );
        SafStat::from_row(&row)
    }
}

/// Turn a JNI call failure into the store's error vocabulary.
///
/// A pending Java exception is the useful case: the provider tells us why. Its
/// class maps to a matching [`io::ErrorKind`] so the store and the settings
/// surface can distinguish a lost grant from a missing document.
fn failed(env: &mut JNIEnv<'_>, error: JniError) -> io::Error {
    if let Some(error) = take_exception(env) {
        return error;
    }
    io::Error::other(format!("Android SAF call failed: {error}"))
}

fn take_exception(env: &mut JNIEnv<'_>) -> Option<io::Error> {
    if !env.exception_check().unwrap_or(false) {
        return None;
    }
    let throwable = env.exception_occurred().ok()?;
    let _ = env.exception_clear();
    let class = exception_class(env, &throwable);
    let object: &JObject<'_> = &throwable;
    let fallback = || String::from("Android SAF call failed");
    let message = match env.call_method(object, "toString", "()Ljava/lang/String;", &[]) {
        Ok(value) => match value.l() {
            Ok(text) => match env.get_string(&JString::from(text)) {
                Ok(text) => String::from(text),
                Err(_) => fallback(),
            },
            Err(_) => fallback(),
        },
        Err(_) => fallback(),
    };
    let kind = match class.as_str() {
        "java.io.FileNotFoundException" => io::ErrorKind::NotFound,
        "java.lang.SecurityException" => io::ErrorKind::PermissionDenied,
        "java.lang.IllegalArgumentException" => io::ErrorKind::InvalidInput,
        "java.lang.IllegalStateException" => io::ErrorKind::WouldBlock,
        _ => io::ErrorKind::Other,
    };
    Some(io::Error::new(kind, message))
}

fn exception_class(env: &mut JNIEnv<'_>, throwable: &::jni::objects::JThrowable<'_>) -> String {
    let object: &JObject<'_> = throwable;
    let Ok(class) = env.call_method(object, "getClass", "()Ljava/lang/Class;", &[]) else {
        return String::from("java.lang.RuntimeException");
    };
    let Ok(class) = class.l() else {
        return String::from("java.lang.RuntimeException");
    };
    let Ok(name) = env.call_method(&class, "getName", "()Ljava/lang/String;", &[]) else {
        return String::from("java.lang.RuntimeException");
    };
    let Ok(name) = name.l() else {
        return String::from("java.lang.RuntimeException");
    };
    match env.get_string(&JString::from(name)) {
        Ok(name) => String::from(name),
        Err(_) => String::from("java.lang.RuntimeException"),
    }
}
