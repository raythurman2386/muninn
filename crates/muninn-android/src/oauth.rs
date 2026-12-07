//! Legacy Android sign-in: a custom-scheme redirect and a public OAuth client.
//!
//! **Unreachable since stage 9a.** The manifest no longer registers the
//! custom-scheme intent filter and `RuneActivity` no longer delivers a
//! redirect; Google sign-in now goes through Play services'
//! `AuthorizationClient` in `MuninnAuthorization.kt` and lands in
//! [`crate::authorization`]. This module stays compiled — and unit-tested —
//! only until the sync slice rewires `Connect`, then it is removed.
//!
//! The historical flow: the browser was a Custom Tab, not a loopback listener;
//! it sent Google's answer through the manifest's custom-scheme intent filter,
//! Kotlin wrote the redirect URI (mode 0600) under
//! `files/muninn-oauth/redirect.txt`, and [`AndroidRedirect::wait`] polled for
//! it.
//!
//! The Android OAuth client is public (no secret): Google matches the package
//! name and signing certificate, so the token request carries only the client
//! id, the PKCE verifier and the redirect URI. [`AndroidBrowser`] queues the
//! consent URL for the host to open; the URL carries `state` and the PKCE
//! challenge, so nothing here ever logs it.
//!
//! The historical handshake files:
//!
//! ```text
//! files/muninn-oauth/redirect.txt   the redirect URI, written atomically by Kotlin
//! files/muninn-oauth/result.txt     "signed-in" or "failed", written here once known
//! ```

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use muninn_sync::{
    BrowserOpener, CancelToken, CredentialKey, CredentialStore, DriveClient, HttpTransport,
    OAuthRedirect, PendingRedirect, RedirectFlow, SignInEvents, SyncError, TokenSet,
    parse_oauth_redirect,
};

use crate::clients::{ANDROID_REDIRECT_SCHEME, android_client_id};
use crate::credentials::write_private;

/// Directory below the app's `filesDir` shared with `RuneActivity.kt`.
pub const OAUTH_DIR: &str = "muninn-oauth";
/// The redirect URI Kotlin stages for the waiting sign-in.
pub const REDIRECT_FILE: &str = "redirect.txt";
/// The outcome flag this side writes once the exchange and store are done.
pub const RESULT_FILE: &str = "result.txt";
/// The path Google appends to the custom scheme.
pub const REDIRECT_PATH: &str = "/oauth2redirect";

/// A person who never finishes consent should not pin a thread forever.
pub const ANDROID_SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// How often [`AndroidRedirect::wait`] looks for Kotlin's redirect file.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// The outcome written to [`RESULT_FILE`] after a completed sign-in.
const SIGNED_IN_FLAG: &str = "signed-in";
/// The outcome written to [`RESULT_FILE`] after a failed exchange or store.
const FAILED_FLAG: &str = "failed";

/// Receives the custom-scheme redirect from Android and hands it to the
/// shared sign-in flow.
///
/// One instance is one attempt: construction removes any redirect and outcome
/// files an earlier attempt left behind, so a stale answer can never be
/// mistaken for this attempt's.
pub struct AndroidRedirect {
    directory: PathBuf,
}

impl AndroidRedirect {
    /// Prepare an attempt that will read `<directory>/redirect.txt`.
    ///
    /// Production passes `files/muninn-oauth`; tests pass a temporary
    /// directory. Stale files from an earlier attempt are removed; a removal
    /// that fails for a reason other than "missing" is ignored because the
    /// state check still refuses a foreign answer.
    #[must_use]
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        // A failed removal other than "missing" is not fatal: the state check
        // below still refuses a foreign answer.
        let _ = fs::remove_file(directory.join(REDIRECT_FILE));
        let _ = fs::remove_file(directory.join(RESULT_FILE));
        Self { directory }
    }

    /// The exact URI to send in the authorization request.
    #[must_use]
    pub fn redirect_uri(&self) -> String {
        format!("{ANDROID_REDIRECT_SCHEME}:{REDIRECT_PATH}")
    }

    /// The directory the host writes the redirect and reads the outcome from.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Read and consume the staged redirect, if there is one now.
    fn take_redirect(&self) -> io::Result<Option<String>> {
        let path = self.directory.join(REDIRECT_FILE);
        match fs::read_to_string(&path) {
            Ok(uri) => {
                let _ = fs::remove_file(&path);
                Ok(Some(uri))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl RedirectFlow for AndroidRedirect {
    type Pending = AndroidPending;

    fn redirect_uri(&self) -> String {
        AndroidRedirect::redirect_uri(self)
    }

    fn wait(
        &self,
        expected_state: &str,
        cancel: &CancelToken,
        timeout: Duration,
    ) -> Result<Self::Pending, SyncError> {
        let deadline = Instant::now() + timeout;
        loop {
            cancel.check()?;
            if let Some(uri) = self.take_redirect().map_err(SyncError::io)? {
                let query = uri.split_once('?').map_or("", |(_, query)| query);
                // A file whose state is not this attempt's is stale (the
                // browser can deliver an earlier consent after a retry):
                // remove it and keep waiting. Once the state matches, the
                // shared parser owns the `error=` and scope decisions.
                if query_field(query, "state").as_deref() == Some(expected_state) {
                    return match parse_oauth_redirect(query, expected_state) {
                        Ok(redirect) => Ok(AndroidPending {
                            redirect,
                            directory: self.directory.clone(),
                        }),
                        Err(error) => Err(error),
                    };
                }
            }
            if Instant::now() >= deadline {
                return Err(SyncError::Auth {
                    detail: "timed out waiting for the browser to finish signing in".to_owned(),
                });
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }
}

/// The redirect a waiting sign-in received, plus where to leave its outcome.
pub struct AndroidPending {
    redirect: OAuthRedirect,
    directory: PathBuf,
}

impl std::fmt::Debug for AndroidPending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The code is a short-lived credential: never print it.
        f.write_str("AndroidPending { .. }")
    }
}

impl PendingRedirect for AndroidPending {
    fn redirect(&self) -> &OAuthRedirect {
        &self.redirect
    }

    fn finish(self, signed_in: bool) {
        let flag = if signed_in {
            SIGNED_IN_FLAG
        } else {
            FAILED_FLAG
        };
        // Best effort: the sign-in result is already known, and a host that
        // misses the flag simply shows its signed-out copy.
        let _ = write_private(&self.directory.join(RESULT_FILE), flag.as_bytes());
    }
}

/// The host's browser seam: queue the consent URL for the system browser.
///
/// `open` runs on the sign-in thread; the app's poll wrapper calls
/// [`take_pending_url`] and hands the URL to `Tx::open_url`. The queue is
/// process-wide because the sign-in worker and the UI poll have no other
/// shared handle.
pub struct AndroidBrowser;

static PENDING_URLS: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl BrowserOpener for AndroidBrowser {
    fn open(&self, url: &str) -> Result<(), SyncError> {
        // Never log `url`: it carries the state and the PKCE challenge.
        let mut pending = PENDING_URLS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pending.push(url.to_owned());
        Ok(())
    }
}

/// Take the oldest consent URL queued by [`AndroidBrowser`].
///
/// The caller opens it in the system browser. Nothing logs it.
#[must_use]
pub fn take_pending_url() -> Option<String> {
    let mut pending = PENDING_URLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if pending.is_empty() {
        None
    } else {
        Some(pending.remove(0))
    }
}

/// Sign in to Google Drive with this build's public Android client.
///
/// `user_client_id` is the person's own Android client id (or blank to use the
/// bundled one); [`android_client_id`] resolves it and a missing id fails
/// closed before the browser queue sees anything. `store` and `key` receive
/// the token only after Google accepted the code exchange.
///
/// The caller supplies the [`DriveClient`] so the same transport and endpoints
/// serve sign-in and the later sync run. Stage 7 supplies the production
/// client and a Custom Tab opener; tests supply a scripted transport and stage
/// the redirect file themselves.
///
/// # Errors
///
/// The same [`SyncError`] the shared sign-in returns, plus `Config` when no
/// client id is configured.
pub fn android_sign_in<T: HttpTransport>(
    client: &DriveClient<'_, T>,
    store: &dyn CredentialStore,
    key: &CredentialKey,
    user_client_id: &str,
    redirect: &AndroidRedirect,
    browser: &AndroidBrowser,
    events: &mut dyn SignInEvents,
) -> Result<TokenSet, SyncError> {
    let client_id = android_client_id(user_client_id).map_err(|error| SyncError::Config {
        detail: error.detail,
    })?;
    sign_in_with_client_id(client, &client_id, store, key, redirect, browser, events)
}

fn sign_in_with_client_id<T: HttpTransport>(
    client: &DriveClient<'_, T>,
    client_id: &str,
    store: &dyn CredentialStore,
    key: &CredentialKey,
    redirect: &AndroidRedirect,
    browser: &AndroidBrowser,
    events: &mut dyn SignInEvents,
) -> Result<TokenSet, SyncError> {
    muninn_sync::google_sign_in_public_with(
        client,
        client_id,
        redirect,
        browser,
        events,
        ANDROID_SIGN_IN_TIMEOUT,
        &mut |token: &TokenSet| store.put(key, token),
    )
}

/// First value of `name` in an `application/x-www-form-urlencoded` query.
///
/// Only used to tell a stale redirect (another attempt's `state`) from this
/// attempt's answer; `parse_oauth_redirect` makes every real decision.
fn query_field(query: &str, name: &str) -> Option<String> {
    let url = url::Url::parse(&format!("muninn://oauth/?{query}")).ok()?;
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use muninn_sync::{HttpRequest, HttpResponse, MemoryCredentialStore, RealSleeper, Secret};

    use super::*;
    use crate::test_support::{credential_key, temp_dir};

    /// Queue operations are process-wide; serialize the tests that touch them.
    static QUEUE_LOCK: Mutex<()> = Mutex::new(());

    fn stage(dir: &Path, uri: &str) {
        write_private(&dir.join(REDIRECT_FILE), uri.as_bytes()).expect("stage redirect");
    }

    fn state_of(url: &str) -> String {
        let query = url.split_once('?').map_or("", |(_, query)| query);
        query_field(query, "state").expect("consent URL carries a state")
    }

    struct FakeTransport {
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl FakeTransport {
        fn new() -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
            }
        }

        fn count(&self) -> usize {
            self.requests.lock().unwrap().len()
        }
    }

    impl HttpTransport for FakeTransport {
        fn execute(&self, request: &HttpRequest) -> Result<HttpResponse, SyncError> {
            self.requests.lock().unwrap().push(request.clone());
            Ok(HttpResponse {
                status: 200,
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: br#"{"access_token":"ya29.android","refresh_token":"1//android","expires_in":3599,"scope":"https://www.googleapis.com/auth/drive.appdata"}"#.to_vec(),
            })
        }
    }

    fn drive_client(transport: FakeTransport) -> DriveClient<'static, FakeTransport> {
        static SLEEPER: RealSleeper = RealSleeper;
        DriveClient {
            api_base: String::new(),
            upload_base: String::new(),
            oauth_base: String::new(),
            auth_base: String::new(),
            transport,
            cancel: CancelToken::new(),
            sleeper: &SLEEPER,
            request_timeout: Duration::from_secs(30),
        }
    }

    struct Events(AtomicUsize);

    impl SignInEvents for Events {
        fn device_code(&mut self, _user_code: &str, _verification_uri: &str) {}
        fn waiting_for_browser(&mut self, _url: &str) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        fn browser_failed(&mut self, _url: &str, _error: &SyncError) {}
    }

    #[test]
    fn redirect_uri_is_the_registered_scheme_and_path() {
        let dir = temp_dir("uri");
        let redirect = AndroidRedirect::new(&dir);
        assert_eq!(
            redirect.redirect_uri(),
            format!("{ANDROID_REDIRECT_SCHEME}:/oauth2redirect")
        );
        assert_eq!(redirect.directory(), dir);
    }

    #[test]
    fn a_staged_redirect_is_accepted_and_the_outcome_flag_written() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt as _;

        let dir = temp_dir("happy");
        let redirect = AndroidRedirect::new(&dir);
        stage(
            &dir,
            &format!("{}?state=live&code=the-code", redirect.redirect_uri()),
        );
        let pending = redirect
            .wait("live", &CancelToken::new(), Duration::from_secs(2))
            .expect("the staged answer");
        assert_eq!(pending.redirect().code, "the-code");
        assert!(
            !dir.join(REDIRECT_FILE).exists(),
            "the answer is consumed once"
        );

        pending.finish(true);
        let result = fs::read_to_string(dir.join(RESULT_FILE)).expect("outcome flag");
        assert_eq!(result, "signed-in");
        #[cfg(unix)]
        {
            let mode = fs::metadata(dir.join(RESULT_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "outcome flag mode is {mode:o}");
            let leftovers: Vec<_> = fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
                .collect();
            assert!(leftovers.is_empty(), "an atomic write leaves no temp file");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_state_is_stale_and_a_later_real_answer_still_signs_in() {
        let dir = temp_dir("wrong-state");
        let redirect = AndroidRedirect::new(&dir);
        stage(
            &dir,
            &format!(
                "{}?state=another-attempt&code=stale",
                redirect.redirect_uri()
            ),
        );
        let writer = dir.clone();
        let uri = redirect.redirect_uri();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            stage(&writer, &format!("{uri}?state=current&code=fresh"));
        });
        let pending = redirect
            .wait("current", &CancelToken::new(), Duration::from_secs(2))
            .expect("the stale answer must not abort the attempt");
        worker.join().unwrap();
        assert_eq!(pending.redirect().code, "fresh");
        assert!(!dir.join(REDIRECT_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_error_response_ends_the_wait_without_a_code() {
        let dir = temp_dir("error");
        let redirect = AndroidRedirect::new(&dir);
        stage(
            &dir,
            &format!("{}?state=live&error=access_denied", redirect.redirect_uri()),
        );
        let error = redirect
            .wait("live", &CancelToken::new(), Duration::from_secs(2))
            .unwrap_err();
        assert!(matches!(error, SyncError::Auth { .. }), "{error}");
        assert!(error.to_string().contains("access_denied"), "{error}");
        assert!(!dir.join(REDIRECT_FILE).exists(), "the answer is consumed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_attempt_removes_an_earlier_attempts_files() {
        let dir = temp_dir("stale");
        fs::create_dir_all(&dir).unwrap();
        stage(&dir, "com.example:/oauth2redirect?state=old&code=old");
        write_private(&dir.join(RESULT_FILE), b"signed-in").unwrap();
        let _redirect = AndroidRedirect::new(&dir);
        assert!(!dir.join(REDIRECT_FILE).exists());
        assert!(!dir.join(RESULT_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn timeout_and_cancel_are_honoured() {
        let dir = temp_dir("timeout");
        let redirect = AndroidRedirect::new(&dir);
        let error = redirect
            .wait("live", &CancelToken::new(), Duration::from_millis(120))
            .unwrap_err();
        assert!(matches!(error, SyncError::Auth { .. }), "{error}");
        assert!(error.to_string().contains("timed out"), "{error}");

        let cancel = CancelToken::new();
        cancel.cancel();
        let error = redirect
            .wait("live", &cancel, Duration::from_secs(2))
            .unwrap_err();
        assert!(matches!(error, SyncError::Cancelled), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_browser_queue_preserves_order() {
        let _guard = QUEUE_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        while take_pending_url().is_some() {}
        let browser = AndroidBrowser;
        browser.open("https://accounts.google.com/first").unwrap();
        browser.open("https://accounts.google.com/second").unwrap();
        assert_eq!(
            take_pending_url().as_deref(),
            Some("https://accounts.google.com/first")
        );
        assert_eq!(
            take_pending_url().as_deref(),
            Some("https://accounts.google.com/second")
        );
        assert_eq!(take_pending_url(), None);
    }

    #[test]
    fn android_sign_in_fails_closed_without_a_client_id() {
        let _guard = QUEUE_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        while take_pending_url().is_some() {}
        let dir = temp_dir("no-client");
        let redirect = AndroidRedirect::new(&dir);
        let client = drive_client(FakeTransport::new());
        let store = MemoryCredentialStore::default();
        let key = credential_key("abcdef0123456789");
        let mut events = Events(AtomicUsize::new(0));
        let error = sign_in_with_client_id(
            &client,
            "",
            &store,
            &key,
            &redirect,
            &AndroidBrowser,
            &mut events,
        )
        .unwrap_err();
        assert!(matches!(error, SyncError::Config { .. }), "{error}");
        assert_eq!(client.transport.count(), 0, "no token request");
        assert_eq!(take_pending_url(), None, "no consent URL is queued");
        assert_eq!(events.0.load(Ordering::SeqCst), 0);
        assert!(store.get(&key).unwrap().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn android_sign_in_completes_without_a_secret_and_stores_the_token() {
        let _guard = QUEUE_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        while take_pending_url().is_some() {}
        let dir = temp_dir("sign-in");
        let redirect = AndroidRedirect::new(&dir);
        let writer = dir.clone();
        let worker = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Some(url) = take_pending_url() {
                    stage(
                        &writer,
                        &format!(
                            "com.googleusercontent.apps.test:/oauth2redirect?state={}&code=android-code",
                            state_of(&url)
                        ),
                    );
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the consent URL never reached the queue");
        });

        let client = drive_client(FakeTransport::new());
        let store = MemoryCredentialStore::default();
        let key = credential_key("abcdef0123456789");
        let mut events = Events(AtomicUsize::new(0));
        let token = android_sign_in(
            &client,
            &store,
            &key,
            "",
            &redirect,
            &AndroidBrowser,
            &mut events,
        )
        .expect("the public client's sign-in");
        worker.join().unwrap();

        assert_eq!(token.access.expose(), "ya29.android");
        assert_eq!(
            store
                .get(&key)
                .unwrap()
                .unwrap()
                .refresh
                .as_ref()
                .map(Secret::expose),
            Some("1//android")
        );
        assert_eq!(events.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            fs::read_to_string(dir.join(RESULT_FILE)).unwrap(),
            "signed-in"
        );
        let requests = client.transport.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let body = String::from_utf8(requests[0].body.clone()).unwrap();
        assert!(!body.contains("client_secret"), "{body}");
        assert!(body.contains("code_verifier="), "{body}");
        assert!(body.contains("code=android-code"), "{body}");
        drop(requests);
        let _ = fs::remove_dir_all(&dir);
    }
}
