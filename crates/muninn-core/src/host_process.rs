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

/// Apply a decided [`ChildLibraryPath`] to `cmd`.
pub fn apply_child_library_path(cmd: &mut Command, path: ChildLibraryPath) {
    match path {
        ChildLibraryPath::Inherit => {}
        ChildLibraryPath::Unset => {
            cmd.env_remove("LD_LIBRARY_PATH");
        }
        ChildLibraryPath::Value(val) => {
            cmd.env("LD_LIBRARY_PATH", val);
        }
    }
}

/// Apply [`child_library_path`] to `cmd` so a spawned host tool does not
/// inherit bundled libraries.
pub fn apply_host_library_path(cmd: &mut Command) {
    apply_child_library_path(cmd, child_library_path());
}

/// The program and arguments that open a checked `http`, `https`, or `mailto`
/// link on this OS. `file:`, `javascript:`, and other schemes are refused, as
/// are empty or malformed values. No shell is used.
pub fn host_url_command(url: &str) -> Result<(&'static str, Vec<String>), String> {
    let url = checked_host_url(url)?;
    if cfg!(target_os = "macos") {
        Ok(("open", vec![url]))
    } else if cfg!(windows) {
        Ok((
            "rundll32",
            vec!["url.dll,FileProtocolHandler".to_owned(), url],
        ))
    } else {
        Ok(("xdg-open", vec![url]))
    }
}

/// Build the command [`open_host_url`] would spawn: platform opener plus the
/// restored host library path.
pub fn host_url_process(url: &str) -> Result<Command, String> {
    let (program, args) = host_url_command(url)?;
    let mut command = Command::new(program);
    command
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    apply_host_library_path(&mut command);
    Ok(command)
}

/// Open `url` with the platform handler, restoring the host `LD_LIBRARY_PATH`
/// so AppImage-bundled libraries are not inherited by the browser.
pub fn open_host_url(url: &str) -> Result<(), String> {
    let mut command = host_url_process(url)?;
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not open {url} ({error})"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Same rules as Rune's `open_url::check`: `http`, `https`, and `mailto`
/// only; length cap 8192; no whitespace, controls, quotes, angle brackets,
/// or the other characters Rune rejects; no malformed or `%00` percent
/// escapes; http(s) authorities must be valid; `mailto://` is refused.
const MAX_HOST_URL_LEN: usize = 8192;

fn checked_host_url(url: &str) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("empty link".to_owned());
    }
    if url.len() > MAX_HOST_URL_LEN
        || url.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '\\' | '"' | '<' | '>' | '`' | '^' | '{' | '|' | '}')
        })
        || bad_percent(url.as_bytes())
    {
        return Err("not a valid link".to_owned());
    }
    let (scheme, rest) = url
        .split_once(':')
        .ok_or_else(|| "not a valid link".to_owned())?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme.is_empty()
        || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return Err("not a valid link".to_owned());
    }
    match scheme.as_str() {
        "http" | "https" => {
            let after = rest
                .strip_prefix("//")
                .ok_or_else(|| "not a valid link".to_owned())?;
            let tail_start = after.find(['/', '?', '#']).unwrap_or(after.len());
            let (authority, tail) = after.split_at(tail_start);
            if tail.contains(['[', ']']) || !valid_authority(authority) {
                return Err("not a valid link".to_owned());
            }
        }
        "mailto" => {
            if rest.is_empty() || rest.starts_with("//") || rest.contains(['[', ']']) {
                return Err("not a valid link".to_owned());
            }
        }
        other => {
            return Err(format!("links with the {other}: scheme can't be opened"));
        }
    }
    Ok(format!("{scheme}:{rest}"))
}

fn bad_percent(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let (Some(&a), Some(&b)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                return true;
            };
            if !a.is_ascii_hexdigit() || !b.is_ascii_hexdigit() || (a == b'0' && b == b'0') {
                return true;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    false
}

fn valid_authority(authority: &str) -> bool {
    let (userinfo, host_port) = match authority.rsplit_once('@') {
        Some((u, hp)) => (Some(u), hp),
        None => (None, authority),
    };
    if userinfo.is_some_and(|u| u.is_empty() || u.contains(['[', ']', '@'])) {
        return false;
    }
    let port = if let Some(rest) = host_port.strip_prefix('[') {
        let Some((ipv6, port)) = rest.split_once(']') else {
            return false;
        };
        if ipv6.len() < 2
            || !ipv6.contains(':')
            || ipv6.starts_with('.')
            || ipv6.contains("..")
            || !ipv6
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        {
            return false;
        }
        if !port.is_empty() && !port.starts_with(':') {
            return false;
        }
        port.strip_prefix(':')
    } else if host_port.contains(['[', ']']) {
        return false;
    } else {
        let (host, port) = match host_port.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (host_port, None),
        };
        if host.is_empty()
            || host.starts_with('.')
            || host.contains("..")
            || host.contains(['%', ':'])
        {
            return false;
        }
        port
    };
    port.is_none_or(|p| !p.is_empty() && p.parse::<u16>().is_ok())
}

/// One-line report of the library path a child would see (for tests and the
/// debug-only `MUNINN_DUMP_CHILD_ENV` hook).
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
    use std::process::Command;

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

    #[test]
    fn apply_child_library_path_sets_or_clears_the_command_env() {
        use super::apply_child_library_path;
        use std::ffi::OsStr;

        let mut cmd = Command::new("xdg-open");
        apply_child_library_path(&mut cmd, ChildLibraryPath::Value("host-lib-dir".to_owned()));
        let value = cmd
            .get_envs()
            .find(|(key, _)| *key == "LD_LIBRARY_PATH")
            .and_then(|(_, val)| val.map(OsStr::to_os_string));
        assert_eq!(value.as_deref(), Some(OsStr::new("host-lib-dir")));

        let mut cmd = Command::new("xdg-open");
        cmd.env("LD_LIBRARY_PATH", "bundled");
        apply_child_library_path(&mut cmd, ChildLibraryPath::Unset);
        let entry = cmd.get_envs().find(|(key, _)| *key == "LD_LIBRARY_PATH");
        assert!(
            matches!(entry, Some((_, None))),
            "unset must remove LD_LIBRARY_PATH, got {entry:?}"
        );

        let mut cmd = Command::new("xdg-open");
        apply_child_library_path(&mut cmd, ChildLibraryPath::Inherit);
        assert!(
            cmd.get_envs().all(|(key, _)| key != "LD_LIBRARY_PATH"),
            "inherit must leave the command's environment alone"
        );
    }

    #[test]
    fn host_url_command_opens_web_and_mail_links_only() {
        use super::host_url_command;

        let url = "https://example.com/a?b=1#c";
        let (program, args) = host_url_command(url).unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(program, "open");
            assert_eq!(args, [url]);
        } else if cfg!(windows) {
            assert_eq!(program, "rundll32");
            assert_eq!(args, ["url.dll,FileProtocolHandler", url]);
        } else {
            assert_eq!(program, "xdg-open");
            assert_eq!(args, [url]);
        }
        assert!(host_url_command("http://127.0.0.1:8080/x").is_ok());
        let (program, args) =
            host_url_command("  mailto:someone@example.com?subject=Hi  ").unwrap();
        assert_eq!(
            args.last().map(String::as_str),
            Some("mailto:someone@example.com?subject=Hi")
        );
        let _ = program;
        let (_, args) = host_url_command("HTTP://example.com").unwrap();
        assert_eq!(args.last().map(String::as_str), Some("http://example.com"));
        assert!(host_url_command("https://[::1]:8080/path").is_ok());
        for bad in [
            "",
            "example.com",
            "https:",
            "https://",
            "https:///x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "myapp://do/thing",
            "https://a b.com",
            "https://a\n.com",
            "mailto:",
            "mailto://example.com",
            "1http://x",
            "://x",
            "https://\\evil.com",
            "https://example.com/\"--flag",
            "https://example.com/a\\b",
            "https://example.com/%ZZ",
            "https://example.com/%00",
            "https://example.com/%2",
            "https://@/",
            "https://user@/",
            "https://:80/",
            "https://example.com:abc/",
            "https://evil%2f.com/",
            "https://.example.com",
            "https://a..b.com",
            "https://example.com/a[0]",
            "https://[not-ipv6]/",
            "https://[::1]abc/",
            "https://example.com/<foo>",
            "https://example.com/`",
        ] {
            assert!(host_url_command(bad).is_err(), "{bad} must be refused");
        }
        let too_long = format!("https://example.com/{}", "a".repeat(8200));
        assert!(
            host_url_command(&too_long).is_err(),
            "over-length link must be refused"
        );
    }
}
