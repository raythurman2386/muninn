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

use std::collections::VecDeque;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use ::jni::errors::Error as JniError;
use ::jni::objects::{GlobalRef, JByteArray, JObject, JObjectArray, JString, JValue};
use ::jni::sys::{JNI_FALSE, JNI_TRUE, jboolean, jint};
use ::jni::{JNIEnv, JavaVM};
use muninn_saf::{GRANT_READ, GRANT_WRITE, SafBackend, SafEntry, SafStat, SafStore};

/// The Kotlin `dev.muninn.SafVault` singleton, installed by `SafVault.install`.
static BRIDGE: OnceLock<GlobalRef> = OnceLock::new();
/// The VM that owns [`BRIDGE`]; every call attaches through it.
static VM: OnceLock<JavaVM> = OnceLock::new();
/// Folder-picker answers waiting for the host's poll.
///
/// The system dialog is another activity, so the picker answer cannot be the
/// return value of the Rust call that launched it. Kotlin pushes one outcome
/// here from the activity result and the Android host drains it on its next
/// frame, exactly as `muninn-android`'s export/import queue does.
static PICKED: Mutex<VecDeque<PickOutcome>> = Mutex::new(VecDeque::new());

/// One `ACTION_OPEN_DOCUMENT_TREE` answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickOutcome {
    /// The person chose a tree and Android kept at least a read grant.
    Picked {
        /// The `content://…/tree/…` URI.
        uri: String,
        /// The folder's display name from the provider, possibly empty.
        label: String,
        /// The document provider authority.
        provider: String,
        /// Grant bits Android reported after taking the persistable grant.
        grant: u32,
    },
    /// The person closed the picker.
    Cancelled,
    /// DocumentsUI is still materialising the folder.
    Loading,
    /// The picker could not launch or the provider refused.
    Failed {
        /// Detail for the log; never shown as copy.
        detail: String,
    },
}

/// Most rows one folder listing may return. Mirrors `SafVault.MAX_LIST_ROWS`;
/// both sides refuse the same bound so a hostile provider cannot make either
/// half build an unbounded array.
const MAX_LIST_ROWS: usize = 65_536;
/// Longest one encoded listing row, in UTF-8 bytes. Mirrors
/// `SafVault.MAX_ROW_BYTES`.
const MAX_ROW_BYTES: usize = 64 * 1024;
/// Most bytes one read may copy out of the JVM. Mirrors
/// `SafVault.MAX_DOCUMENT_BYTES`; Kotlin refuses first, this is the second gate
/// before a host-side allocation.
const MAX_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;
/// Rows decoded per JNI local frame. A frame costs about two local references
/// per row (the array element and its string); keeping the batch at 128 means
/// at most ~260 references, well inside ART's default 512-local-reference
/// table. Without the frame a folder of ~170 notes exhausts it and the process
/// aborts.
const LIST_FRAME_ROWS: usize = 128;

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

/// Ask Kotlin to launch `ACTION_OPEN_DOCUMENT_TREE`.
///
/// The answer arrives later: Kotlin calls
/// `Java_dev_muninn_SafVault_nativeTreePickResult`, which queues one
/// [`PickOutcome`], and the host's poll drains it with [`take_pick`]. A
/// cancellation, `EXTRA_LOADING` and a refused persistable grant are separate
/// outcomes, so the Settings surface can say what to do instead of opening a
/// folder that will not survive a relaunch.
///
/// # Errors
///
/// `NotFound` when the bridge is not installed (a host called too early), and
/// `Other` when Kotlin has no activity to launch the dialog from.
pub fn pick_tree() -> io::Result<()> {
    let vm = vm()?;
    let mut guard = attach(vm)?;
    let env = &mut *guard;
    let bridge = bridge()?;
    let value = env
        .call_method(bridge.as_obj(), "pickTree", "()Z", &[])
        .map_err(|error| failed(env, error))?;
    if value.z().map_err(|error| failed(env, error))? {
        Ok(())
    } else {
        Err(io::Error::other(
            "no Android folder picker is attached; reopen Muninn",
        ))
    }
}

/// Take the next folder-picker answer, if one arrived.
///
/// One call removes one outcome; the queue is drained by the host's poll, so a
/// resting window does not ask Kotlin again.
#[must_use]
pub fn take_pick() -> Option<PickOutcome> {
    pending().pop_front()
}

/// Hand one document to another app through `ACTION_VIEW`.
///
/// `tree_uri` is the tree the document belongs to and `document_id` is the
/// provider's id for it (`SafStore::document_id`). Android gives the viewer a
/// temporary read grant; Muninn's own folder permission is unchanged.
///
/// # Errors
///
/// When the bridge is missing or Kotlin reports that no app accepted the
/// document.
pub fn view_document(tree_uri: &str, document_id: &str) -> io::Result<()> {
    let vm = vm()?;
    let mut guard = attach(vm)?;
    let env = &mut *guard;
    let bridge = bridge()?;
    let tree = env
        .new_string(tree_uri)
        .map_err(|error| failed(env, error))?;
    let document = env
        .new_string(document_id)
        .map_err(|error| failed(env, error))?;
    let value = env
        .call_method(
            bridge.as_obj(),
            "viewDocument",
            "(Ljava/lang/String;Ljava/lang/String;)Z",
            &[
                JValue::Object(tree.as_ref()),
                JValue::Object(document.as_ref()),
            ],
        )
        .map_err(|error| failed(env, error))?;
    if value.z().map_err(|error| failed(env, error))? {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no app on this device opens that document",
        ))
    }
}

/// `dev.muninn.SafVault.nativeTreePickResult(state, uri, label, provider, grant, error)`.
///
/// Kotlin reports one outcome from the activity result. The state is a small
/// integer so one entry point covers picked, cancelled, loading and failed
/// without four method names on the wire. Every string is capped like a
/// listing row: a provider display name is not a licence to allocate.
///
/// # Safety
///
/// Called by the JVM with the `SafVault` singleton as `this`; all other
/// arguments are Java `String` references valid for the call. A panic is
/// caught and reported as a failed outcome rather than unwinding into the VM.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_muninn_SafVault_nativeTreePickResult(
    mut env: JNIEnv<'_>,
    _this: JObject<'_>,
    state: jint,
    uri: JString<'_>,
    label: JString<'_>,
    provider: JString<'_>,
    grant: jint,
    error: JString<'_>,
) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        decode_pick(&mut env, state, &uri, &label, &provider, grant, &error)
    }))
    .unwrap_or_else(|_| {
        eprintln!("muninn: the folder-picker result entry point panicked; dropping the answer");
        PickOutcome::Failed {
            detail: "the folder picker result could not be read".to_owned(),
        }
    });
    // One answer per dialog. A duplicate result (a delivery bug, or an activity
    // recreated mid-dialog) replaces the older one rather than queueing two
    // opens for one pick.
    let mut queue = pending();
    queue.clear();
    queue.push_back(outcome);
}

/// Kotlin's `state` codes, mirrored from `SafVault.PICK_*`.
const PICK_PICKED: jint = 0;
const PICK_CANCELLED: jint = 1;
const PICK_LOADING: jint = 2;

fn decode_pick(
    env: &mut JNIEnv<'_>,
    state: jint,
    uri: &JString<'_>,
    label: &JString<'_>,
    provider: &JString<'_>,
    grant: jint,
    error: &JString<'_>,
) -> PickOutcome {
    match state {
        PICK_PICKED => {
            let Some(uri) = string_arg(env, uri) else {
                return PickOutcome::Failed {
                    detail: "Android reported a picked folder with no URI".to_owned(),
                };
            };
            PickOutcome::Picked {
                uri,
                label: string_arg(env, label).unwrap_or_default(),
                provider: string_arg(env, provider).unwrap_or_default(),
                grant: u32::try_from(grant).unwrap_or(0) & (GRANT_READ | GRANT_WRITE),
            }
        }
        PICK_CANCELLED => PickOutcome::Cancelled,
        PICK_LOADING => PickOutcome::Loading,
        _ => PickOutcome::Failed {
            detail: string_arg(env, error).unwrap_or_else(|| "the folder picker failed".to_owned()),
        },
    }
}

/// One optional Java string, capped at [`MAX_ROW_BYTES`].
///
/// A null argument (Kotlin passes null for fields the outcome does not carry)
/// is `None`, not an error.
fn string_arg(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Option<String> {
    if value.as_raw().is_null() {
        return None;
    }
    let text = String::from(env.get_string(value).ok()?);
    if text.len() > MAX_ROW_BYTES {
        return None;
    }
    Some(text)
}

fn pending() -> MutexGuard<'static, VecDeque<PickOutcome>> {
    PICKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        let length = usize::try_from(length).unwrap_or(0);
        if length > MAX_LIST_ROWS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Android returned {length} folder rows; the bridge accepts at most {MAX_LIST_ROWS}"
                ),
            ));
        }
        let mut entries = Vec::with_capacity(length);
        let mut start = 0;
        while start < length {
            let end = (start + LIST_FRAME_ROWS).min(length);
            let rows = decode_row_batch(env, &array, start, end)?;
            entries.extend(rows_to_entries(rows)?);
            start = end;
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
        let length = usize::try_from(length).unwrap_or(0);
        if length > MAX_DOCUMENT_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!(
                    "Android returned a {length}-byte document; the bridge accepts at most {MAX_DOCUMENT_BYTES}"
                ),
            ));
        }
        let mut buffer = vec![0i8; length];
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
        let row = checked_string(env, row)?;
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
        checked_string(env, id)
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
        let row = checked_string(env, row)?;
        SafStat::from_row(&row)
    }
}

/// Copy one batch of listing rows out of the JVM inside a local frame.
///
/// Each row allocates two local references (element, string). A folder with a
/// few hundred notes otherwise overflows ART's 512-reference table and aborts;
/// the frame frees the batch as soon as its rows are copied into Rust.
fn decode_row_batch(
    env: &mut JNIEnv<'_>,
    array: &JObjectArray<'_>,
    start: usize,
    end: usize,
) -> io::Result<Vec<String>> {
    env.with_local_frame(
        (LIST_FRAME_ROWS * 2 + 4) as i32,
        |env| -> ::jni::errors::Result<Vec<String>> {
            let mut rows = Vec::with_capacity(end - start);
            for index in start..end {
                let element = env.get_object_array_element(array, index as i32)?;
                let row = String::from(env.get_string(&JString::from(element))?);
                rows.push(row);
            }
            Ok(rows)
        },
    )
    .map_err(|error| failed(env, error))
}

/// Decode listing rows, refusing an oversized row before it becomes a
/// `SafEntry`.
fn rows_to_entries(rows: Vec<String>) -> io::Result<Vec<SafEntry>> {
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        if row.len() > MAX_ROW_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Android returned a folder row longer than {MAX_ROW_BYTES} bytes"),
            ));
        }
        entries.push(SafEntry::from_row(&row)?);
    }
    Ok(entries)
}

/// Copy one string out of the JVM, refusing anything longer than
/// [`MAX_ROW_BYTES`]. A provider-controlled id, name or row is not a licence to
/// allocate an arbitrary string on the Rust heap.
fn checked_string(env: &mut JNIEnv<'_>, value: JObject<'_>) -> io::Result<String> {
    let text = String::from(
        env.get_string(&JString::from(value))
            .map_err(|error| failed(env, error))?,
    );
    if text.len() > MAX_ROW_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Android returned a string longer than {MAX_ROW_BYTES} bytes"),
        ));
    }
    Ok(text)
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
    let throwable = match env.exception_occurred() {
        Ok(throwable) => throwable,
        Err(_) => {
            // `exception_check` saw one but fetching it failed. Clear whatever
            // is pending so the next JNI call starts from a clean state.
            let _ = env.exception_clear();
            return Some(io::Error::other(
                "Android SAF call failed with an unreadable exception",
            ));
        }
    };
    // JNI calls are not defined while an exception is pending, so toString and
    // getClass below would fail and often leave a second exception pending.
    // Clear the original now and each fallback path below, and once more before
    // returning: nothing pending may escape into the next store operation.
    let _ = env.exception_clear();
    let class = exception_class(env, &throwable);
    let object: &JObject<'_> = &throwable;
    let fallback = || String::from("Android SAF call failed");
    let message = match env.call_method(object, "toString", "()Ljava/lang/String;", &[]) {
        Ok(value) => match value.l() {
            Ok(text) => match env.get_string(&JString::from(text)) {
                Ok(text) => String::from(text),
                Err(_) => {
                    let _ = env.exception_clear();
                    fallback()
                }
            },
            Err(_) => {
                let _ = env.exception_clear();
                fallback()
            }
        },
        Err(_) => {
            let _ = env.exception_clear();
            fallback()
        }
    };
    let kind = match class.as_str() {
        "java.io.FileNotFoundException" => io::ErrorKind::NotFound,
        "java.lang.SecurityException" => io::ErrorKind::PermissionDenied,
        "java.lang.IllegalArgumentException" => io::ErrorKind::InvalidInput,
        "java.lang.IllegalStateException" => io::ErrorKind::WouldBlock,
        _ => io::ErrorKind::Other,
    };
    let _ = env.exception_clear();
    Some(io::Error::new(kind, message))
}

fn exception_class(env: &mut JNIEnv<'_>, throwable: &::jni::objects::JThrowable<'_>) -> String {
    let object: &JObject<'_> = throwable;
    let Ok(class) = env.call_method(object, "getClass", "()Ljava/lang/Class;", &[]) else {
        let _ = env.exception_clear();
        return String::from("java.lang.RuntimeException");
    };
    let Ok(class) = class.l() else {
        let _ = env.exception_clear();
        return String::from("java.lang.RuntimeException");
    };
    let Ok(name) = env.call_method(&class, "getName", "()Ljava/lang/String;", &[]) else {
        let _ = env.exception_clear();
        return String::from("java.lang.RuntimeException");
    };
    let Ok(name) = name.l() else {
        let _ = env.exception_clear();
        return String::from("java.lang.RuntimeException");
    };
    match env.get_string(&JString::from(name)) {
        Ok(name) => String::from(name),
        Err(_) => {
            let _ = env.exception_clear();
            String::from("java.lang.RuntimeException")
        }
    }
}
