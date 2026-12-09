//! AppImage launch-path selection for the login item, kept out of the main
//! test module so its fixtures do not inflate that module's size.

use std::ffi::OsStr;
use std::fs;

use super::{AutostartPort, NativeAutostart, appimage_launch_path};

#[test]
fn only_the_running_appimage_names_the_launch_path() {
    let tmp =
        std::env::temp_dir().join(format!("muninn-autostart-appimage-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let appdir = tmp.join("mount");
    let exe = appdir.join("usr/bin/muninn");
    fs::create_dir_all(exe.parent().expect("bin dir")).expect("create appdir");
    fs::write(&exe, b"binary").expect("write exe");
    let outer = tmp.join("Muninn-0.16.1-x86_64.AppImage");
    fs::write(&outer, b"appimage").expect("write appimage");

    // An inherited APPIMAGE with no matching APPDIR is ignored.
    assert_eq!(
        appimage_launch_path(Some(outer.as_os_str()), None, None, &exe),
        None
    );
    // A matching APPDIR means this process came from that AppImage.
    assert_eq!(
        appimage_launch_path(
            Some(outer.as_os_str()),
            None,
            Some(appdir.as_os_str()),
            &exe
        ),
        Some(outer.clone())
    );
    // An explicit MUNINN_APPIMAGE from our AppRun is used directly.
    assert_eq!(
        appimage_launch_path(None, Some(outer.as_os_str()), None, &exe),
        Some(outer)
    );
    // A relative path is never written into the login entry.
    assert_eq!(
        appimage_launch_path(
            Some(OsStr::new("Muninn.AppImage")),
            None,
            Some(appdir.as_os_str()),
            &exe
        ),
        None
    );
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn a_packaged_build_reports_autostart_unavailable() {
    #[cfg(unix)]
    assert!(!NativeAutostart::packaged().available());
    assert!(NativeAutostart::new().available());
}
