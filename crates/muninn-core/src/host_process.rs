//! Restore the host library path on processes spawned from an AppImage.
//!
//! AppRun may prepend bundled `libxkbcommon*` copies to `LD_LIBRARY_PATH`
//! when the host does not already have `libxkbcommon-x11`. Children such as
//! `xdg-open` and the sign-in browser must not inherit that prefix: they
//! should see the original value, or an unset variable if it was unset.

use std::process::Command;

const FLAG: &str = "MUNINN_ORIG_LD_LIBRARY_PATH_SET";
const ORIG: &str = "MUNINN_ORIG_LD_LIBRARY_PATH";

/// The `LD_LIBRARY_PATH` a spawned host program should receive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChildLibraryPath {
    /// Not launched from our AppRun; leave the child's environment alone.
    Inherit,
    /// AppRun recorded that `LD_LIBRARY_PATH` was unset.
    Unset,
    /// AppRun recorded this original value (possibly empty).
    Value(String),
}

/// Decide the child library path from the variables AppRun exports.
pub fn child_library_path_from(flag: Option<&str>, orig: Option<&str>) -> ChildLibraryPath {
    match flag {
        Some("0") => ChildLibraryPath::Unset,
        Some("1") => match orig {
            Some(val) => ChildLibraryPath::Value(val.to_owned()),
            None => ChildLibraryPath::Unset,
        },
        _ => ChildLibraryPath::Inherit,
    }
}

/// Read the path AppRun saved in this process's environment.
pub fn child_library_path() -> ChildLibraryPath {
    let flag = std::env::var(FLAG).ok();
    let orig = std::env::var(ORIG).ok();
    child_library_path_from(flag.as_deref(), orig.as_deref())
}

/// Apply [`child_library_path`] to `cmd` so a spawned host tool does not
/// inherit bundled libraries.
pub fn apply_host_library_path(cmd: &mut Command) {
    match child_library_path() {
        ChildLibraryPath::Inherit => {}
        ChildLibraryPath::Unset => {
            cmd.env_remove("LD_LIBRARY_PATH");
        }
        ChildLibraryPath::Value(val) => {
            cmd.env("LD_LIBRARY_PATH", val);
        }
    }
}

/// One-line report of the library path a child would see (for tests and the
/// `MUNINN_DUMP_CHILD_ENV` hook).
pub fn child_library_path_report() -> String {
    match child_library_path() {
        ChildLibraryPath::Inherit => "LD_LIBRARY_PATH=<inherit>\n".to_owned(),
        ChildLibraryPath::Unset => "LD_LIBRARY_PATH=<unset>\n".to_owned(),
        ChildLibraryPath::Value(val) => format!("LD_LIBRARY_PATH={val}\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::{ChildLibraryPath, child_library_path_from};

    #[test]
    fn unset_flag_leaves_the_child_alone() {
        assert_eq!(
            child_library_path_from(None, Some("foo")),
            ChildLibraryPath::Inherit
        );
        assert_eq!(
            child_library_path_from(Some(""), Some("foo")),
            ChildLibraryPath::Inherit
        );
        assert_eq!(
            child_library_path_from(Some("yes"), Some("foo")),
            ChildLibraryPath::Inherit
        );
    }

    #[test]
    fn set_zero_unsets_the_child_path() {
        assert_eq!(
            child_library_path_from(Some("0"), None),
            ChildLibraryPath::Unset
        );
        assert_eq!(
            child_library_path_from(Some("0"), Some("should-be-ignored")),
            ChildLibraryPath::Unset
        );
    }

    #[test]
    fn set_one_restores_the_recorded_value() {
        assert_eq!(
            child_library_path_from(Some("1"), Some("host-lib-dir")),
            ChildLibraryPath::Value("host-lib-dir".to_owned())
        );
        assert_eq!(
            child_library_path_from(Some("1"), Some("")),
            ChildLibraryPath::Value(String::new())
        );
        assert_eq!(
            child_library_path_from(Some("1"), None),
            ChildLibraryPath::Unset
        );
    }
}
