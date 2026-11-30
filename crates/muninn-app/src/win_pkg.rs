//! Detect whether this process is running with MSIX package identity.
//!
//! The same exe is shipped two ways: unpackaged in the Windows zip, and inside
//! an MSIX. A packaged process cannot write the registry Run key used by
//! `muninn-ui`'s `NativeAutostart` (the write is virtualized and the exe lives
//! under `WindowsApps`), so callers use this to select the packaged behavior.
//!
//! `GetCurrentPackageFullName` is in kernel32 and needs no WinRT dependency.
//! With a null output buffer it returns `APPMODEL_ERROR_NO_PACKAGE` for an
//! unpackaged process and `ERROR_INSUFFICIENT_BUFFER` (with the needed length)
//! for one with identity.
//!
//! Like `win_console.rs`, this is the crate's narrow `unsafe` exception.

#![allow(unsafe_code)]

const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const APPMODEL_ERROR_NO_PACKAGE: i32 = 15700;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentPackageFullName(
        package_full_name_length: *mut u32,
        package_full_name: *mut u16,
    ) -> i32;
}

/// Whether the current process has package identity.
#[must_use]
pub fn is_packaged() -> bool {
    let mut length = 0u32;
    // SAFETY: a null buffer with length 0 is the documented way to query the
    // required size; no memory is written.
    match unsafe { GetCurrentPackageFullName(&mut length, std::ptr::null_mut()) } {
        APPMODEL_ERROR_NO_PACKAGE => false,
        ERROR_INSUFFICIENT_BUFFER => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_plain_test_process_has_no_package_identity() {
        assert!(!super::is_packaged());
    }
}
