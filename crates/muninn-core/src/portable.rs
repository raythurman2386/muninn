//! Portable file-name rules, shared by the vault, boards and sync.
//!
//! A vault created on one platform is read on another, so every name Muninn
//! writes or accepts is the intersection of Windows, macOS and Linux:
//! no path separators or Windows-forbidden characters, no control characters,
//! no trailing dot or space, no reserved device name, and Unicode NFC.
//!
//! [`component_error`] is the single rule table. The vault's note/folder
//! sanitizers rewrite a name into that table rather than refusing it, the board
//! name validator refuses with a reason, and `muninn-sync`'s relative-path
//! parser maps the same reasons onto its own errors so the three cannot drift.

use unicode_normalization::UnicodeNormalization;

/// Why one path component is not portable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    /// Empty, `.` or `..`.
    Segment,
    /// Ends in a space or a dot.
    TrailingDotOrSpace,
    /// One of `: * ? " < > |`.
    ForbiddenCharacter,
    /// A C0/C1 control character or DEL.
    ControlCharacter,
    /// A Windows device name such as `CON`, `NUL` or `COM1`.
    ReservedDeviceName,
}

/// Classify one path component. `None` means portable.
#[must_use]
pub fn component_error(part: &str) -> Option<NameError> {
    if part.is_empty() || part == "." || part == ".." {
        return Some(NameError::Segment);
    }
    if part.ends_with(' ') || part.ends_with('.') {
        return Some(NameError::TrailingDotOrSpace);
    }
    if part
        .chars()
        .any(|ch| matches!(ch, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Some(NameError::ForbiddenCharacter);
    }
    if part.chars().any(|ch| ch.is_control() || ch == '\u{7f}') {
        return Some(NameError::ControlCharacter);
    }
    if reserved_device_name(part) {
        return Some(NameError::ReservedDeviceName);
    }
    None
}

/// True when the part's stem is a Windows reserved device name.
///
/// Windows reserves the stem, so `CON`, `CON.txt` and `con.any` are all
/// unusable; `CON-` is not.
#[must_use]
pub fn reserved_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT0"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Rewrite one name into a portable one.
///
/// Forbidden and control characters become `-`, trailing dots and spaces are
/// dropped, and a reserved stem gets a `-` suffix. Unicode is normalized to
/// NFC, so a name typed in NFD (a combining accent) is written in the composed
/// form every other device can compare. An empty result means the input had no
/// usable name; the caller chooses its own fallback.
#[must_use]
pub fn sanitise_component(input: &str) -> String {
    let mut name: String = input
        .nfc()
        .collect::<String>()
        .trim()
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                || ch.is_control()
                || ch == '\u{7f}'
            {
                '-'
            } else {
                ch
            }
        })
        .collect();
    while name.ends_with('.') || name.ends_with(' ') {
        name.pop();
    }
    if name.is_empty() || name == "." || name == ".." {
        return String::new();
    }
    if reserved_device_name(&name) {
        // `CON.txt` reserves the stem, so the suffix goes on the stem.
        match name.split_once('.') {
            Some((stem, rest)) => name = format!("{stem}-.{rest}"),
            None => name.push('-'),
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_table_matches_the_sync_and_board_rules() {
        for bad in [
            "", ".", "..", "a ", "a.", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b",
        ] {
            assert!(component_error(bad).is_some(), "{bad:?}");
        }
        assert_eq!(component_error("a\tb"), Some(NameError::ControlCharacter));
        assert_eq!(component_error("CON"), Some(NameError::ReservedDeviceName));
        assert_eq!(
            component_error("con.txt"),
            Some(NameError::ReservedDeviceName)
        );
        assert_eq!(component_error("Notes"), None);
        assert_eq!(component_error("café"), None);
    }

    #[test]
    fn sanitising_rewrites_the_cases_that_used_to_break_sync() {
        for (input, expected) in [
            ("CON", "CON-"),
            ("con.txt", "con-.txt"),
            ("cafe\u{0301}", "café"),
            ("tab\there", "tab-here"),
            ("  spaced  ", "spaced"),
            ("trailing.", "trailing"),
            ("a/b", "a-b"),
            ("...", ""),
        ] {
            assert_eq!(sanitise_component(input), expected, "{input:?}");
        }
    }
}
