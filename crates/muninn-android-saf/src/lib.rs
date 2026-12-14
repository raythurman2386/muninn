//! The Android-only JNI bridge for [`muninn_saf`].
//!
//! `muninn-saf` owns the store and is host-tested; this crate is the thin,
//! audited boundary to the Kotlin `dev.muninn.SafVault` wrapper over
//! `ContentResolver`/`DocumentsContract`. It is a separate crate for two
//! reasons:
//!
//! - `muninn-android` keeps `#![deny(unsafe_code)]`. The only `unsafe` here is
//!   the `extern "system"` entry point the JVM calls and the JNI calls it
//!   makes; both are documented in `src/jni.rs`.
//! - The crate compiles empty on a development host, so the workspace's
//!   ordinary `cargo test` does not need the Android target or a device.
//!
//! The Kotlin side installs the bridge once per process (the activity passes
//! `applicationContext`), then every SAF operation runs on whatever Rust
//! worker thread calls it: each call attaches to the VM, opens the document it
//! needs, closes it again, and detaches. Nothing keeps a file descriptor open
//! across a call, so a process death mid-edit leaves no descriptor to reopen;
//! the tree URI and the provider's document ids are the durable handles.
//!
//! See `crates/muninn-android/android/java/dev/muninn/SafVault.kt` for the
//! Kotlin half. The method names and signatures on both sides are a pair.

#![cfg(target_os = "android")]
#![deny(unsafe_code)]

mod jni;

pub use jni::{
    PickOutcome, bridge_installed, open_tree, pick_tree, release_tree, take_pick, tree_grant,
    view_document,
};

// Re-export the store the host holds onto between operations. The phone host
// must not depend on `muninn-saf` directly: the layering table routes it
// through this audited crate, and a re-export costs no extra edge.
pub use muninn_saf::{SafStore, synthetic_root};
