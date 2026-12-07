//! The in-memory Google authorization token handed over by Kotlin.
//!
//! `MuninnAuthorization.kt` asks Google Play services'
//! `AuthorizationClient` for a Drive `drive.appdata` token and passes it to
//! the crate's private `jni` module, which calls [`install`]. The Android sync host reads
//! [`access_token`] / [`expires_at`] after [`begin_attempt`] and stores the
//! resulting `TokenSet` in the Keystore-backed credential store; this holder is
//! only the hand-off between Kotlin and Rust.
//!
//! The access token is opaque and short-lived, so it lives in a process-wide
//! `Zeroizing<String>` and is never written to disk, put in settings or logged
//! (the [`Debug`] implementation is redacted). Failures are token-free text.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use zeroize::Zeroizing;

/// A real access token is a few hundred bytes; anything larger is a bug or an
/// attempt to make the process hold attacker-controlled memory.
const MAX_TOKEN_LEN: usize = 4096;

/// Longest failure text stored for the UI. Kotlin's messages are short; this
/// only guards the holder against a runaway string.
const MAX_DETAIL_LEN: usize = 400;

/// Tokens are secrets: never let a derived `Debug` print one.
pub(crate) struct AuthorizedToken {
    access: Zeroizing<String>,
    expires_at: SystemTime,
}

impl AuthorizedToken {
    /// The bearer token. The caller owns a copy and must keep it in
    /// [`Zeroizing`] for the lifetime of the request.
    #[must_use]
    pub fn access(&self) -> Zeroizing<String> {
        self.access.clone()
    }

    /// When this token should be refreshed, as the host computed it.
    #[must_use]
    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }

    /// True once the conservative lifetime Kotlin assigned has elapsed.
    #[must_use]
    pub fn is_expired(&self, now: SystemTime) -> bool {
        now >= self.expires_at
    }
}

impl std::fmt::Debug for AuthorizedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "AuthorizedToken {{ access: <redacted>, expires_at: {:?} }}",
            self.expires_at
        )
    }
}

/// What the sync UI may show, without exposing token material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthorizationState {
    /// No attempt has succeeded in this process.
    Missing,
    /// A token is held and still inside its lifetime.
    Ready {
        /// Unix milliseconds; the next stage refreshes before this instant.
        expires_at_millis: u64,
    },
    /// A token was held but its conservative lifetime has elapsed.
    Expired {
        /// Unix milliseconds at which it expired.
        expires_at_millis: u64,
    },
    /// The last attempt failed and no valid token is held.
    Failed { detail: String },
}

#[derive(Default)]
struct Holder {
    token: Option<AuthorizedToken>,
    error: Option<String>,
    /// One per successful install, so a caller can tell a token that arrived
    /// after its own request from an older one it already held.
    generation: u64,
}

fn holder() -> &'static Mutex<Holder> {
    static HOLDER: OnceLock<Mutex<Holder>> = OnceLock::new();
    HOLDER.get_or_init(|| Mutex::new(Holder::default()))
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Keep the stored failure readable and token-free.
fn sanitize_detail(detail: &str) -> String {
    let mut cleaned: String = detail
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return "Google sign-in failed; try again.".to_owned();
    }
    if cleaned.chars().count() > MAX_DETAIL_LEN {
        cleaned = cleaned.chars().take(MAX_DETAIL_LEN).collect();
    }
    cleaned
}

/// Store a token Kotlin received from Play services.
///
/// Returns `false` (and leaves any earlier token in place) for an empty token,
/// one with whitespace/control characters, one longer than the host-side limit,
/// or an expiry that is not in the future. Those are host bugs, never a reason
/// to panic the app process.
pub fn install(access_token: &str, expires_at_millis: i64) -> bool {
    let Ok(expires_at_millis) = u64::try_from(expires_at_millis) else {
        return false;
    };
    let Some(expires_at) = UNIX_EPOCH.checked_add(Duration::from_millis(expires_at_millis)) else {
        return false;
    };
    if access_token.is_empty()
        || access_token.len() > MAX_TOKEN_LEN
        || !access_token
            .chars()
            .all(|character| character.is_ascii_graphic())
        || expires_at <= SystemTime::now()
    {
        return false;
    }

    let mut holder = holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    holder.token = Some(AuthorizedToken {
        access: Zeroizing::new(access_token.to_owned()),
        expires_at,
    });
    holder.error = None;
    holder.generation = holder.generation.wrapping_add(1);
    true
}

/// Start an authorization attempt the host will wait on.
///
/// Clears the previous attempt's failure but keeps any still-valid token, so a
/// cancelled re-consent does not sign a working session out. The returned
/// generation is the value [`generation`] must move past before a caller may
/// treat a token as this attempt's answer.
pub fn begin_attempt() -> u64 {
    let mut holder = holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    holder.error = None;
    holder.generation
}

/// How many tokens this process has installed. Only equality is meaningful.
#[must_use]
pub fn generation() -> u64 {
    holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .generation
}

/// The last attempt's token-free failure, independent of whether an earlier
/// valid token still hides it from [`state`].
#[must_use]
pub fn last_error() -> Option<String> {
    holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .error
        .clone()
}

/// Record a token-free failure for the UI. A still-valid earlier token is kept
/// so a failed re-consent does not break a working session. Returns the stored
/// (sanitized) text so callers can log exactly what entered the holder.
pub fn fail(detail: &str) -> String {
    let detail = sanitize_detail(detail);
    holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .error = Some(detail.clone());
    detail
}

/// A copy of the current token, if it is still inside its lifetime.
#[must_use]
pub fn access_token(now: SystemTime) -> Option<Zeroizing<String>> {
    let holder = holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let token = holder.token.as_ref()?;
    (!token.is_expired(now)).then(|| token.access())
}

/// The token's absolute expiry, if a token is held and still valid.
#[must_use]
pub fn expires_at(now: SystemTime) -> Option<SystemTime> {
    let holder = holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let token = holder.token.as_ref()?;
    (!token.is_expired(now)).then_some(token.expires_at())
}

/// The UI-facing state. A valid token wins over a stale failure message; an
/// expired token does not hide a recorded failure, because that detail is what
/// tells the user why the refresh did not produce a new one.
#[must_use]
pub fn state(now: SystemTime) -> AuthorizationState {
    let holder = holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(token) = holder.token.as_ref() {
        let expires_at_millis = millis(token.expires_at());
        if !token.is_expired(now) {
            return AuthorizationState::Ready { expires_at_millis };
        }
        if holder.error.is_none() {
            return AuthorizationState::Expired { expires_at_millis };
        }
    }
    match holder.error.as_deref() {
        Some(detail) => AuthorizationState::Failed {
            detail: detail.to_owned(),
        },
        None => AuthorizationState::Missing,
    }
}

/// Forget the token and the last error (tests and, later, Disconnect).
pub fn clear() {
    let mut holder = holder()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    holder.token = None;
    holder.error = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The holder is process-wide; serialize tests that mutate it.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn an_installed_token_is_readable_until_its_expiry() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear();
        let now = SystemTime::now();
        let expires = millis(now) as i64 + 60_000;
        assert!(install("ya29.test-token", expires));
        assert_eq!(
            access_token(now).as_deref().map(String::as_str),
            Some("ya29.test-token")
        );
        assert_eq!(
            expires_at(now),
            Some(UNIX_EPOCH + Duration::from_millis(millis(now) + 60_000))
        );
        assert_eq!(
            state(now),
            AuthorizationState::Ready {
                expires_at_millis: millis(now) + 60_000
            }
        );
        let after = UNIX_EPOCH + Duration::from_millis(millis(now) + 60_001);
        assert_eq!(access_token(after), None);
        assert_eq!(
            state(after),
            AuthorizationState::Expired {
                expires_at_millis: millis(now) + 60_000
            }
        );
        clear();
    }

    #[test]
    fn malformed_tokens_and_past_expiries_are_rejected() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear();
        let future = millis(SystemTime::now()) as i64 + 60_000;
        for token in [
            "",
            "two words",
            "line\nbreak",
            &"a".repeat(MAX_TOKEN_LEN + 1),
        ] {
            assert!(!install(token, future), "accepted {token:?}");
        }
        assert!(!install("ya29.test", 0));
        assert!(!install("ya29.test", -1));
        assert_eq!(state(SystemTime::now()), AuthorizationState::Missing);
        clear();
    }

    #[test]
    fn failures_are_readable_and_do_not_replace_a_valid_token() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear();
        let now = SystemTime::now();
        assert!(install("ya29.keep", millis(now) as i64 + 60_000));
        fail("  Google   sign-in\nfailed  ");
        assert_eq!(
            state(now),
            AuthorizationState::Ready {
                expires_at_millis: millis(now) + 60_000
            },
            "a valid token hides a failed re-consent"
        );
        assert_eq!(
            access_token(now).as_deref().map(String::as_str),
            Some("ya29.keep"),
            "a failed re-consent keeps a working token"
        );
        clear();
        fail("");
        assert_eq!(
            state(SystemTime::now()),
            AuthorizationState::Failed {
                detail: "Google sign-in failed; try again.".to_owned()
            }
        );
        clear();
        assert_eq!(state(SystemTime::now()), AuthorizationState::Missing);
    }

    #[test]
    fn an_expired_token_with_a_recorded_error_reports_the_failure() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear();
        let now = SystemTime::now();
        assert!(install("ya29.expired", millis(now) as i64 + 60_000));
        fail("Google sign-in failed while refreshing.");
        let after = UNIX_EPOCH + Duration::from_millis(millis(now) + 60_001);
        assert_eq!(
            state(after),
            AuthorizationState::Failed {
                detail: "Google sign-in failed while refreshing.".to_owned()
            },
            "an expired token must not hide why the refresh failed"
        );
        clear();
        assert_eq!(
            state(after),
            AuthorizationState::Missing,
            "clearing drops the stored failure too"
        );
    }

    #[test]
    fn the_token_never_appears_in_debug_output() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear();
        let now = SystemTime::now();
        assert!(install("ya29.super-secret", millis(now) as i64 + 60_000));
        let token = {
            let holder = holder()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            holder.token.as_ref().map(|token| format!("{token:?}"))
        }
        .expect("token installed");
        assert!(!token.contains("super-secret"), "{token}");
        assert!(token.contains("<redacted>"), "{token}");
        clear();
    }

    #[test]
    fn an_attempt_clears_its_error_and_a_new_install_moves_the_generation() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear();
        fail("old failure");
        let before = begin_attempt();
        assert_eq!(last_error(), None, "a new attempt forgets the old failure");
        assert_eq!(generation(), before, "no token has arrived yet");
        let future = millis(SystemTime::now()) as i64 + 60_000;
        assert!(install("ya29.after-attempt", future));
        assert_eq!(generation(), before.wrapping_add(1));
        assert_eq!(last_error(), None);
        clear();
    }

    #[test]
    fn long_failure_text_is_truncated_and_control_characters_removed() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        clear();
        let detail = format!("\u{0}{}", "x".repeat(MAX_DETAIL_LEN + 50));
        fail(&detail);
        let AuthorizationState::Failed { detail: stored } = state(SystemTime::now()) else {
            panic!("failure not stored");
        };
        assert_eq!(stored.chars().count(), MAX_DETAIL_LEN);
        assert!(stored.chars().all(|character| !character.is_control()));
        clear();
    }
}
