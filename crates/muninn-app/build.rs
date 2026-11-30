//! Embed the app icon and version metadata in the Windows executable (#332).
//!
//! Explorer and the window title bar both take their icon from the exe's
//! `.rsrc`, and nothing else sets a window icon on Windows. The icon is
//! committed under `assets/` so CI needs no image tooling. This build script
//! is a no-op on every host that is not Windows.

fn main() {
    // A build script is compiled for the host, so `cfg(windows)` is the host
    // OS rather than `CARGO_CFG_TARGET_OS`. Releases build natively on
    // windows-latest; the guard also keeps Linux/macOS builds from naming the
    // Windows-only build dependency at all. `winresource` selects `rc.exe` or
    // `windres` itself from `CARGO_CFG_TARGET_ENV` (msvc or gnu).
    #[cfg(windows)]
    {
        // Cargo sets CARGO_PKG_* when the build script runs, not when it is
        // compiled, so read them at run time rather than with `env!`.
        let version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets the version");
        let description =
            std::env::var("CARGO_PKG_DESCRIPTION").expect("cargo sets the description");
        let license = std::env::var("CARGO_PKG_LICENSE").expect("cargo sets the license");

        // `winresource` writes the icon group as resource id 1; the app must
        // pass that id to `rune::set_app_icon_resource` before `run`, or the
        // title bar keeps the generic icon (see `main.rs`).
        let mut res = winresource::WindowsResource::new();
        // Paths in a build script are relative to the crate root. The version
        // info's numeric FILEVERSION/PRODUCTVERSION come from CARGO_PKG_VERSION
        // via `new()`; override the strings the shell actually shows.
        res.set_icon("../../assets/muninn.ico")
            .set("ProductName", "Muninn")
            .set("FileDescription", &description)
            .set("FileVersion", &version)
            .set("ProductVersion", &version)
            .set("License", &license);
        res.compile()
            .expect("compile the Windows icon and version resources");
    }
}
