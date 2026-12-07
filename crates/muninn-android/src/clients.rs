//! Public Google OAuth client ids for the Android host.
//!
//! An Android OAuth client has no secret. Google identifies the app by its
//! package name (`com.muninn.android`) and the signing certificate's SHA-1, so
//! the same client id works only for an APK signed with a registered key.
//! Play App Signing re-signs the app with a different certificate: that build
//! needs its own Android client, registered against Play's app-signing SHA-1.
//! Neither client id is secret; both are safe to ship in the binary.
//!
//! Unlike the Desktop client, the redirect is a custom URI scheme derived from
//! the client id's prefix: `com.googleusercontent.apps.<client-number>`. A
//! build that replaces the id with `MUNINN_GOOGLE_ANDROID_CLIENT_ID` must also
//! register the matching scheme in the manifest (the intent filter arrives
//! with the OAuth activity in a later slice).

use std::fmt;

/// The Android OAuth client registered for package `com.muninn.android` and
/// the debug key `A3:2B:68:6C:3D:C8:7C:9C:84:E6:9F:3E:96:71:6C:26:BF:3F:D4:F3`.
pub const ANDROID_GOOGLE_CLIENT_ID: &str =
    "39034215624-5eh3qto7g11571gj713u26de8su27nuq.apps.googleusercontent.com";

/// The custom redirect scheme for [`ANDROID_GOOGLE_CLIENT_ID`], without the
/// trailing path: `com.googleusercontent.apps.<client-number>`.
pub const ANDROID_REDIRECT_SCHEME: &str =
    "com.googleusercontent.apps.39034215624-5eh3qto7g11571gj713u26de8su27nuq";

/// The client id compiled into this build: the registered Android client, or
/// `MUNINN_GOOGLE_ANDROID_CLIENT_ID` when a build sets one (for a fork's own
/// Android client, or a Play-signed build).
const BUNDLED_ANDROID_CLIENT_ID: Option<&str> = match option_env!("MUNINN_GOOGLE_ANDROID_CLIENT_ID")
{
    Some(id) => Some(id),
    None => Some(ANDROID_GOOGLE_CLIENT_ID),
};

/// The Android client id to sign in and refresh with: the person's own id
/// when they entered one, else this build's bundled id.
///
/// # Errors
///
/// `ClientIdError` when no id is configured, so sign-in fails closed before a
/// browser or token request is sent.
pub fn android_client_id(user_override: &str) -> Result<String, ClientIdError> {
    pick_android_client_id(user_override, BUNDLED_ANDROID_CLIENT_ID)
}

fn pick_android_client_id(
    user_override: &str,
    bundled: Option<&str>,
) -> Result<String, ClientIdError> {
    [user_override, bundled.unwrap_or_default()]
        .into_iter()
        .map(str::trim)
        .find(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| ClientIdError {
            detail: "no Android Google client id is bundled in this build".to_owned(),
        })
}

/// No Android Google client id is configured.
///
/// The Android host does not link `muninn-sync` yet; the credential and sync
/// slice maps this to `SyncError::Config` once it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientIdError {
    pub detail: String,
}

impl fmt::Display for ClientIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sync is not configured: {}", self.detail)
    }
}

impl std::error::Error for ClientIdError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_android_client_and_its_redirect_scheme_are_paired() {
        assert_eq!(
            ANDROID_GOOGLE_CLIENT_ID,
            "39034215624-5eh3qto7g11571gj713u26de8su27nuq.apps.googleusercontent.com"
        );
        assert_eq!(
            ANDROID_REDIRECT_SCHEME,
            format!(
                "com.googleusercontent.apps.{}",
                ANDROID_GOOGLE_CLIENT_ID.trim_end_matches(".apps.googleusercontent.com")
            )
        );
    }

    #[test]
    fn android_client_id_prefers_an_override_then_the_bundled_id() {
        assert_eq!(
            android_client_id("mine.apps.googleusercontent.com").unwrap(),
            "mine.apps.googleusercontent.com"
        );
        assert_eq!(
            android_client_id("  mine.apps.googleusercontent.com  ").unwrap(),
            "mine.apps.googleusercontent.com",
            "the override is trimmed"
        );
        for blank in ["", "   "] {
            assert_eq!(
                android_client_id(blank).unwrap(),
                ANDROID_GOOGLE_CLIENT_ID,
                "a blank override falls back to the bundled id"
            );
        }
    }

    #[test]
    fn a_blank_bundled_id_fails_closed_with_a_readable_error() {
        for bundled in [None, Some(""), Some("  ")] {
            let error = pick_android_client_id("", bundled).unwrap_err();
            assert!(error.detail.contains("Android Google client id"), "{error}");
            assert_eq!(
                error.to_string(),
                "Sync is not configured: no Android Google client id is bundled in this build"
            );
        }
        assert_eq!(
            pick_android_client_id("", Some(" bundled.apps.googleusercontent.com")).unwrap(),
            "bundled.apps.googleusercontent.com"
        );
    }
}
