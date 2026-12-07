//! The Android host's Drive-only sync surface (stages 6-7).
//!
//! The phone build has no desktop `sync_ui` (it links `muninn-ui` without the
//! `native` feature) and no browser worker. This module is the third door: one
//! Google Drive binding, the public Android OAuth client, and the same
//! `muninn_sync::run_sync` engine the desktop uses.
//!
//! # Why hooks, not `cfg`
//!
//! CI builds the whole workspace with unified features, so this module can be
//! compiled into a desktop or web binary that must not change at all. The
//! Android host installs [`AndroidSyncHooks`] at boot; when nothing is
//! installed the Sync tab keeps drawing the surface it drew before (the
//! desktop's `sync_ui` or the browser's `web_sync`). Nothing here is selected
//! by a compile-time target check.
//!
//! # What can cross the crate boundary
//!
//! `muninn-android` depends on this crate, so the UI cannot call the host's
//! `android_sign_in` — that would be a dependency cycle.
//! Sign-in is therefore a closure in the hooks. The host supplies the real
//! Android Custom Tab flow; tests supply a scripted transport and a staged
//! redirect file. Either way the token lands in the same
//! [`CredentialStore`](muninn_sync::CredentialStore) the run reads.
//!
//! # One run at a time, manual only
//!
//! Sync Now is manual. A second Sync Now while one runs is refused; Cancel
//! asks the engine's [`CancelToken`](muninn_sync::CancelToken) to stop.
//! Disconnect removes the binding and its credential only: local notes and the
//! Drive copy are never deleted.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use muninn_i18n::{
    Key as TextKey, connected_as, sync_credentials_unavailable, sync_not_configured, t,
};
use muninn_sync::{
    BindingId, CancelToken, CredentialKey, CredentialStore, DriveScope, EngineParts, HttpRequest,
    HttpResponse, HttpTransport, ProviderKind, SyncError, SyncReport, TokenSet, VaultIdentity,
};
use rune::TextEdit;

use crate::State;
use crate::settings::VaultSyncBinding;
use crate::sync_session::{run_request, sync_error_text};

/// How often the host's poll wakes while a run or sign-in is in flight.
pub const SYNC_WAKE: Duration = Duration::from_millis(250);

/// The browser sign-in implementation the host installs.
///
/// The job carries everything the flow needs, including the credential store
/// and the redirect directory. It returns the stored token as well so the UI
/// can show the account label; the credential itself must already be durable
/// when the closure returns `Ok`.
pub type SignInHook = Arc<
    dyn Fn(AndroidSignInJob, &mut dyn muninn_sync::SignInEvents) -> Result<TokenSet, SyncError>
        + Send
        + Sync,
>;

/// What one Connect attempt hands the host's sign-in.
pub struct AndroidSignInJob {
    pub binding: BindingId,
    pub client_id: String,
    pub credentials: Arc<dyn CredentialStore>,
    pub redirect_dir: PathBuf,
    pub drive_api: String,
    pub drive_upload: String,
    pub drive_oauth: String,
    pub drive_auth: String,
    pub cancel: CancelToken,
}

impl std::fmt::Debug for AndroidSignInJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The client id is public, but the directory and binding are not part
        // of a person's diagnosis here; keep the printout useless to a log.
        f.write_str("AndroidSignInJob { .. }")
    }
}

/// Everything the Android host installs once at boot.
///
/// `credentials` is `None` when the Android Keystore key is unavailable. The
/// section still draws and says why Connect cannot proceed, instead of the
/// app crashing or claiming sync works.
#[derive(Clone)]
pub struct AndroidSyncHooks {
    pub credentials: Option<Arc<dyn CredentialStore>>,
    /// The Android public client id (or a build's override), resolved before
    /// a request is sent.
    pub client_id: fn() -> Result<String, String>,
    /// `files/muninn-oauth` on the phone; a temporary directory in tests.
    pub redirect_dir: PathBuf,
    pub drive_api: String,
    pub drive_upload: String,
    pub drive_oauth: String,
    /// The consent page base (`https://accounts.google.com`).
    pub drive_auth: String,
    /// Tests inject a scripted transport; production leaves this `None` and
    /// the worker builds a `ReqwestTransport`.
    pub transport: Option<Arc<dyn HttpTransport>>,
    pub sign_in: SignInHook,
}

static HOOKS: OnceLock<Mutex<Option<Arc<AndroidSyncHooks>>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Arc<AndroidSyncHooks>>> {
    HOOKS.get_or_init(|| Mutex::new(None))
}

fn lock() -> std::sync::MutexGuard<'static, Option<Arc<AndroidSyncHooks>>> {
    slot().lock().unwrap_or_else(PoisonError::into_inner)
}

/// Register this session's Android host. A later install replaces the previous
/// one, which keeps test setup honest without a process restart.
pub fn install(hooks: AndroidSyncHooks) {
    *lock() = Some(Arc::new(hooks));
}

/// Drop the registered hooks. Tests only; a phone installs once.
pub fn uninstall_for_tests() {
    *lock() = None;
}

/// Whether this session has an Android sync host.
#[must_use]
pub fn installed() -> bool {
    lock().is_some()
}

fn hooks() -> Option<Arc<AndroidSyncHooks>> {
    lock().as_ref().map(Arc::clone)
}

/// The Android surface's own session state. It lives in [`State`] so the Sync
/// tab, poll and worker share it; it is inert while no hooks are installed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AndroidSyncPhase {
    /// No sign-in and no run in flight.
    #[default]
    Idle,
    /// The Custom Tab is open and the redirect has not arrived.
    Connecting,
    /// A sync worker owns the run.
    Running,
}

/// The form, status and worker channel for the Android Sync tab.
pub struct AndroidSync {
    pub status: String,
    pub drive_store: TextEdit,
    pub phase: AndroidSyncPhase,
    /// The binding a Connect is signing in for. It replaces the saved binding
    /// only after the token is stored.
    pub pending: Option<VaultSyncBinding>,
    /// Why the last Connect failed, kept for the next Sync Now.
    pub sign_in_error: Option<String>,
    cancel: CancelToken,
    inbox: Option<Receiver<AndroidSyncMessage>>,
}

impl AndroidSync {
    #[must_use]
    pub fn new() -> Self {
        Self {
            status: t(TextKey::SyncWebDriveNotConnected).to_owned(),
            drive_store: TextEdit::new(crate::web_sync::DEFAULT_DRIVE_STORE),
            phase: AndroidSyncPhase::Idle,
            pending: None,
            sign_in_error: None,
            cancel: CancelToken::new(),
            inbox: None,
        }
    }
}

impl Default for AndroidSync {
    fn default() -> Self {
        Self::new()
    }
}

enum AndroidSyncMessage {
    SignedIn(SignedIn),
    SignInFailed(String),
    RunFinished(Result<SyncReport, String>),
}

struct SignedIn {
    binding_id: String,
    account: String,
}

/// Pass sign-in progress to the UI thread without ever naming the URL.
struct ChannelEvents(Sender<AndroidSyncMessage>);

impl muninn_sync::SignInEvents for ChannelEvents {
    fn device_code(&mut self, _user_code: &str, _verification_uri: &str) {
        // Android uses the redirect flow, never GitHub's device flow.
    }

    fn waiting_for_browser(&mut self, _url: &str) {
        // The URL carries the OAuth state and the PKCE challenge; never log or
        // copy it. The status line already says the browser is open.
    }

    fn browser_failed(&mut self, _url: &str, error: &SyncError) {
        let _ = self
            .0
            .send(AndroidSyncMessage::SignInFailed(sign_in_failure_text(
                error,
            )));
    }
}

/// A transport that is either the production reqwest client or a test script.
enum AndroidTransport {
    Production(muninn_sync::ReqwestTransport),
    Scripted(Arc<dyn HttpTransport>),
}

impl HttpTransport for AndroidTransport {
    fn execute(&self, request: &HttpRequest) -> Result<HttpResponse, SyncError> {
        match self {
            AndroidTransport::Production(transport) => transport.execute(request),
            AndroidTransport::Scripted(transport) => transport.execute(request),
        }
    }
}

impl State {
    /// The status line the Android Sync tab draws.
    #[must_use]
    pub fn android_sync_status(&self) -> &str {
        &self.android_sync.status
    }

    /// Whether a sign-in or a run is in flight.
    #[must_use]
    pub fn android_sync_busy(&self) -> bool {
        self.android_sync.phase != AndroidSyncPhase::Idle
    }

    /// Start Google sign-in for this vault's Drive binding.
    pub fn connect_android_sync(&mut self) {
        let Some(hooks) = hooks() else {
            self.android_sync.status = t(TextKey::SyncWebErrorUnavailable).to_owned();
            return;
        };
        if self.android_sync.phase != AndroidSyncPhase::Idle {
            self.android_sync.status = t(TextKey::SyncStatusWaitForRun).to_owned();
            return;
        }
        let Some(credentials) = hooks.credentials.clone() else {
            self.android_sync.status = sync_credentials_unavailable(
                "the Android Keystore key is unavailable; sign in again",
            );
            return;
        };
        let client_id = match (hooks.client_id)() {
            Ok(id) => id,
            Err(detail) => {
                self.android_sync.status = sync_not_configured(&detail);
                return;
            }
        };
        let Ok(identity) = VaultIdentity::of_canonical(&self.vault.root) else {
            self.android_sync.status = t(TextKey::SyncErrorVaultNotCanonical).to_owned();
            return;
        };
        let store = self.android_sync.drive_store.text.trim().to_owned();
        if let Err(error) = (DriveScope {
            store: store.clone(),
        })
        .validate()
        {
            self.android_sync.status = sync_error_text(&error);
            return;
        }
        let binding = VaultSyncBinding {
            identity: identity.as_str().to_owned(),
            provider: "google_drive".to_owned(),
            binding_id: BindingId::fresh().as_str().to_owned(),
            account: String::new(),
            github_owner: String::new(),
            github_repo: String::new(),
            github_branch: String::new(),
            github_prefix: String::new(),
            drive_store: store,
            tailnet_role: String::new(),
            tailnet_host: String::new(),
            tailnet_port: 0,
            tailnet_allowed: String::new(),
            last_success_unix_ms: None,
            last_head: String::new(),
        };
        let binding_id = binding.binding_id.clone();
        self.android_sync.pending = Some(binding.clone());
        self.android_sync.phase = AndroidSyncPhase::Connecting;
        self.android_sync.cancel = CancelToken::new();
        self.android_sync.sign_in_error = None;
        self.android_sync.status = t(TextKey::SyncStatusOpeningGoogle).to_owned();
        let (tx, rx) = mpsc::channel();
        self.android_sync.inbox = Some(rx);
        let cancel = self.android_sync.cancel.clone();
        let job = AndroidSignInJob {
            binding: BindingId::parse(&binding.binding_id).unwrap_or_else(|_| BindingId::fresh()),
            client_id,
            credentials: Arc::clone(&credentials),
            redirect_dir: hooks.redirect_dir.clone(),
            drive_api: hooks.drive_api.clone(),
            drive_upload: hooks.drive_upload.clone(),
            drive_oauth: hooks.drive_oauth.clone(),
            drive_auth: hooks.drive_auth.clone(),
            cancel,
        };
        let sign_in = Arc::clone(&hooks.sign_in);
        thread::spawn(move || {
            let mut events = ChannelEvents(tx.clone());
            // The host writes the token to the store inside its flow, before
            // Google's tab reports success; do not write it a second time
            // here. The token is dropped as soon as the account label is read.
            let message = match sign_in(job, &mut events) {
                Ok(token) => AndroidSyncMessage::SignedIn(SignedIn {
                    binding_id,
                    account: token.account,
                }),
                Err(error) => AndroidSyncMessage::SignInFailed(sign_in_failure_text(&error)),
            };
            let _ = tx.send(message);
        });
    }

    /// Remove this vault's Drive credential and binding. Local notes and the
    /// copy in Drive are untouched.
    pub fn disconnect_android_sync(&mut self) {
        self.android_sync.cancel.cancel();
        self.android_sync.pending = None;
        self.android_sync.sign_in_error = None;
        self.android_sync.phase = AndroidSyncPhase::Idle;
        let Some(binding) = crate::sync_session::current_binding(
            &self.vault.root,
            &self.settings,
            Some("google_drive"),
        )
        .cloned() else {
            self.android_sync.status = t(TextKey::SyncStatusNothingConnected).to_owned();
            return;
        };
        if let Err(error) = self.delete_android_credential(&binding.binding_id) {
            self.android_sync.status = error;
            return;
        }
        let identity = binding.identity;
        self.settings
            .sync
            .vaults
            .retain(|known| known.identity != identity);
        self.save_settings();
        self.android_sync.status = t(TextKey::SyncStatusDisconnected).to_owned();
    }

    /// Start one manual Drive sync on a worker thread.
    pub fn android_sync_now(&mut self) {
        if self.dirty() || self.conflict.is_some() {
            self.android_sync.status = t(TextKey::SyncStatusSaveBeforeSync).to_owned();
            return;
        }
        if self.android_sync.phase == AndroidSyncPhase::Running {
            self.android_sync.status = t(TextKey::SyncStatusAlreadyRunning).to_owned();
            return;
        }
        if self.android_sync.phase == AndroidSyncPhase::Connecting {
            self.android_sync.status = t(TextKey::SyncStatusFinishSignIn).to_owned();
            return;
        }
        let Some(hooks) = hooks() else {
            self.android_sync.status = t(TextKey::SyncWebErrorUnavailable).to_owned();
            return;
        };
        let Some(credentials) = hooks.credentials.clone() else {
            self.android_sync.status = sync_credentials_unavailable(
                "the Android Keystore key is unavailable; sign in again",
            );
            return;
        };
        let Some(binding) = crate::sync_session::current_binding(
            &self.vault.root,
            &self.settings,
            Some("google_drive"),
        )
        .cloned() else {
            self.android_sync.status = match &self.android_sync.sign_in_error {
                Some(error) => muninn_i18n::sync_now_after_error(error),
                None => t(TextKey::SyncStatusConnectProvider).to_owned(),
            };
            return;
        };
        if let Some(reason) = &self.settings.sync.disabled_reason {
            self.android_sync.status = reason.clone();
            return;
        }
        let request = match run_request(
            &binding,
            self.vault.root.clone(),
            self.state_home.join("sync"),
        ) {
            Ok(request) => request,
            Err(error) => {
                self.android_sync.status = error;
                return;
            }
        };
        let client_id = match (hooks.client_id)() {
            Ok(id) => id,
            Err(detail) => {
                self.android_sync.status = sync_not_configured(&detail);
                return;
            }
        };
        let transport = match hooks.transport.clone() {
            Some(transport) => AndroidTransport::Scripted(transport),
            None => match muninn_sync::ReqwestTransport::production() {
                Ok(transport) => AndroidTransport::Production(transport),
                Err(error) => {
                    self.android_sync.status = sync_error_text(&error);
                    return;
                }
            },
        };
        let (tx, rx) = mpsc::channel();
        self.android_sync.inbox = Some(rx);
        self.android_sync.phase = AndroidSyncPhase::Running;
        self.android_sync.cancel = CancelToken::new();
        let cancel = self.android_sync.cancel.clone();
        let engine = EngineParts {
            transport,
            credentials,
            cancel,
            sleeper: muninn_sync::production_sleeper(),
            github_api: "https://api.github.com".to_owned(),
            github_oauth: "https://github.com".to_owned(),
            drive_api: hooks.drive_api.clone(),
            drive_upload: hooks.drive_upload.clone(),
            drive_oauth: hooks.drive_oauth.clone(),
            github_client_id: String::new(),
            google_client: None,
            google_public_client_id: client_id,
            tailnet_api: None,
        };
        thread::spawn(move || {
            let result =
                muninn_sync::run_sync(&engine, &request).map_err(|error| sync_error_text(&error));
            let _ = tx.send(AndroidSyncMessage::RunFinished(result));
        });
        self.android_sync.status = t(TextKey::SyncStatusSyncStarted).to_owned();
    }

    /// Ask the run in flight to stop. The engine keeps any change the provider
    /// already accepted and reconciles it on the next run.
    pub fn cancel_android_sync(&mut self) {
        let signing_in = self.android_sync.phase == AndroidSyncPhase::Connecting;
        self.android_sync.cancel.cancel();
        if signing_in {
            // Cancelling the browser wait leaves no attempt to finish later.
            self.android_sync.pending = None;
            self.android_sync.phase = AndroidSyncPhase::Idle;
        }
        self.android_sync.sign_in_error = None;
        self.android_sync.status = t(TextKey::SyncStatusCancelling).to_owned();
    }

    /// Drain worker messages on the UI thread. Returns whether anything the
    /// person can see changed.
    pub fn poll_android_sync(&mut self) -> bool {
        let mut pending = Vec::new();
        if let Some(inbox) = self.android_sync.inbox.as_ref() {
            while let Ok(message) = inbox.try_recv() {
                pending.push(message);
            }
        } else {
            return false;
        }
        if pending.is_empty() {
            return false;
        }
        for message in pending {
            match message {
                AndroidSyncMessage::SignedIn(signed) => self.android_signed_in(signed),
                AndroidSyncMessage::SignInFailed(error) => {
                    self.android_sync.phase = AndroidSyncPhase::Idle;
                    self.android_sync.pending = None;
                    self.android_sync.sign_in_error = Some(error.clone());
                    self.android_sync.status = error;
                }
                AndroidSyncMessage::RunFinished(result) => {
                    self.android_sync.phase = AndroidSyncPhase::Idle;
                    self.finish_android_sync(result);
                }
            }
        }
        true
    }

    fn android_signed_in(&mut self, signed: SignedIn) {
        self.android_sync.phase = AndroidSyncPhase::Idle;
        let Some(mut binding) = self
            .android_sync
            .pending
            .take()
            .filter(|pending| pending.binding_id == signed.binding_id)
        else {
            // Disconnect while the browser was open: do not keep a token for
            // a binding that no longer exists.
            self.forget_android_credential(&signed.binding_id);
            self.android_sync.status = t(TextKey::SyncStatusSignedInAfterDisconnect).to_owned();
            return;
        };
        binding.account.clone_from(&signed.account);
        self.settings
            .sync
            .vaults
            .retain(|known| known.identity != binding.identity);
        self.settings.sync.vaults.push(binding);
        self.save_settings();
        self.android_sync.sign_in_error = None;
        self.android_sync.status = if signed.account.is_empty() {
            t(TextKey::SyncStatusConnectedToken).to_owned()
        } else {
            connected_as(&signed.account)
        };
    }

    fn delete_android_credential(&self, binding_id: &str) -> Result<(), String> {
        let (Some(hooks), Ok(id)) = (hooks(), BindingId::parse(binding_id)) else {
            return Ok(());
        };
        let Some(credentials) = hooks.credentials.as_ref() else {
            return Ok(());
        };
        credentials
            .delete(&CredentialKey {
                provider: ProviderKind::GoogleDrive,
                binding: id,
            })
            .map_err(|error| sync_error_text(&error))
    }

    fn forget_android_credential(&self, binding_id: &str) {
        let _ = self.delete_android_credential(binding_id);
    }

    fn finish_android_sync(&mut self, result: Result<SyncReport, String>) {
        match result {
            Ok(SyncReport::Succeeded {
                head,
                exclusions,
                conflict_copies,
            }) => {
                if let Some(binding) = crate::sync_session::current_binding_mut(
                    &self.vault.root,
                    &mut self.settings,
                    Some("google_drive"),
                ) {
                    binding.last_head.clone_from(&head);
                    binding.last_success_unix_ms = Some(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|duration| duration.as_millis() as u64)
                            .unwrap_or(0),
                    );
                }
                self.save_settings();
                self.android_sync.status =
                    crate::sync_session::succeeded_status(&head, &exclusions, &conflict_copies);
                if self.dirty() {
                    self.android_sync.status.push(' ');
                    self.android_sync
                        .status
                        .push_str(t(TextKey::SyncStatusNoteChangedWhileSyncing));
                } else {
                    let select = self.selected_path.clone();
                    self.reload(select);
                }
                self.refresh_watch();
            }
            Ok(SyncReport::Conflicts { conflicts }) => {
                self.android_sync.status = crate::sync_session::conflicts_status(&conflicts);
            }
            Err(error) => self.android_sync.status = error,
        }
    }
}

/// Turn a sign-in failure into the copy the plan calls for.
///
/// The three Android-specific cases are the ones the browser's OAuth page
/// reports as an error code or that end without an answer at all:
///
/// - a client/signing mismatch (`DEVELOPER_ERROR`, Play code 10);
/// - an unverified consent screen whose Testing list does not include this
///   account (Google's `access_denied` page, or "unverified app");
/// - an interrupted flow or an expired/reused code (`invalid_grant`).
pub(crate) fn sign_in_failure_text(error: &SyncError) -> String {
    let detail = match error {
        SyncError::Auth { detail }
        | SyncError::Config { detail }
        | SyncError::Permission { detail }
        | SyncError::Protocol { detail } => detail.to_ascii_lowercase(),
        SyncError::Timeout { .. } => "timed out".to_owned(),
        _ => return sync_error_text(error),
    };
    if detail.contains("developer_error")
        || detail.contains("developer error")
        || detail.contains("code 10")
        || detail.contains("signing")
        || detail.contains("client mismatch")
        || detail.contains("not active")
    {
        t(TextKey::AndroidSyncErrorClientMismatch).to_owned()
    } else if detail.contains("unverified")
        || detail.contains("access_denied")
        || detail.contains("access denied")
        || detail.contains("test user")
        || detail.contains("testing")
    {
        t(TextKey::AndroidSyncErrorConsentUnverified).to_owned()
    } else if detail.contains("invalid_grant")
        || detail.contains("expired")
        || detail.contains("interrupted")
        || detail.contains("timed out")
        || matches!(error, SyncError::Auth { .. } | SyncError::Timeout { .. })
    {
        t(TextKey::AndroidSyncErrorSignInInterrupted).to_owned()
    } else {
        sync_error_text(error)
    }
}

/// Serialize tests that install the process-wide hooks.
#[cfg(test)]
pub(crate) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use muninn_sync::{BrowserOpener, DriveClient, HttpRequest, HttpResponse};
    use muninn_sync::{
        MemoryCredentialStore, OAuthRedirect, PendingRedirect, RealSleeper, RedirectFlow, SyncError,
    };

    use super::*;
    use crate::settings::Settings;

    static SLEEPER: RealSleeper = RealSleeper;

    fn state() -> (State, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "muninn-android-sync-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = base.join("vault");
        let state_home = base.join("state");
        let config_home = base.join("config");
        for dir in [&root, &state_home, &config_home.join("muninn")] {
            fs::create_dir_all(dir).unwrap();
        }
        (
            State::with_settings(root, state_home, config_home, Settings::default()),
            base,
        )
    }

    fn token_reply() -> HttpResponse {
        HttpResponse {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: br#"{"access_token":"ya29.android","refresh_token":"1//android","expires_in":3599,"scope":"https://www.googleapis.com/auth/drive.appdata"}"#.to_vec(),
        }
    }

    /// The production sign-in is the host's; the test supplies the same
    /// shared public flow over a fake transport and a test redirect that
    /// stages `redirect.txt` exactly as Kotlin does.
    struct TokenTransport;

    impl HttpTransport for TokenTransport {
        fn execute(&self, _request: &HttpRequest) -> Result<HttpResponse, SyncError> {
            Ok(token_reply())
        }
    }

    struct TestRedirect {
        dir: PathBuf,
        uri: String,
    }

    struct TestPending(OAuthRedirect);

    impl PendingRedirect for TestPending {
        fn redirect(&self) -> &OAuthRedirect {
            &self.0
        }
        fn finish(self, _signed_in: bool) {}
    }

    impl RedirectFlow for TestRedirect {
        type Pending = TestPending;

        fn redirect_uri(&self) -> String {
            self.uri.clone()
        }

        fn wait(
            &self,
            expected_state: &str,
            cancel: &CancelToken,
            _timeout: Duration,
        ) -> Result<Self::Pending, SyncError> {
            cancel.check()?;
            fs::create_dir_all(&self.dir).map_err(SyncError::io)?;
            let staged = format!(
                "{}?state={expected_state}&code=test-code",
                self.redirect_uri()
            );
            fs::write(self.dir.join("redirect.txt"), &staged).map_err(SyncError::io)?;
            let read = fs::read_to_string(self.dir.join("redirect.txt")).map_err(SyncError::io)?;
            let _ = fs::remove_file(self.dir.join("redirect.txt"));
            let query = read.split_once('?').map_or("", |(_, query)| query);
            Ok(TestPending(muninn_sync::parse_oauth_redirect(
                query,
                expected_state,
            )?))
        }
    }

    struct TestBrowser;

    impl BrowserOpener for TestBrowser {
        fn open(&self, url: &str) -> Result<(), SyncError> {
            assert!(url.starts_with("https://accounts.google.com/"), "{url}");
            Ok(())
        }
    }

    fn scripted_sign_in(dir: PathBuf) -> SignInHook {
        Arc::new(
            move |job: AndroidSignInJob, events: &mut dyn muninn_sync::SignInEvents| {
                let redirect = TestRedirect {
                    dir: dir.clone(),
                    uri: "com.googleusercontent.apps.test:/oauth2redirect".to_owned(),
                };
                let browser = TestBrowser;
                let transport = TokenTransport;
                let client = DriveClient {
                    api_base: job.drive_api.clone(),
                    upload_base: job.drive_upload.clone(),
                    oauth_base: job.drive_oauth.clone(),
                    auth_base: job.drive_auth.clone(),
                    transport,
                    cancel: job.cancel.clone(),
                    sleeper: &SLEEPER,
                    request_timeout: Duration::from_secs(2),
                };
                let key = CredentialKey {
                    provider: ProviderKind::GoogleDrive,
                    binding: job.binding.clone(),
                };
                muninn_sync::google_sign_in_public_with(
                    &client,
                    &job.client_id,
                    &redirect,
                    &browser,
                    events,
                    Duration::from_secs(2),
                    &mut |token| job.credentials.put(&key, token),
                )
            },
        )
    }

    fn install_hooks(
        credentials: Arc<dyn CredentialStore>,
        redirect_dir: PathBuf,
        transport: Option<Arc<dyn HttpTransport>>,
    ) {
        install(AndroidSyncHooks {
            credentials: Some(credentials),
            client_id: || Ok("test.apps.googleusercontent.com".to_owned()),
            redirect_dir,
            drive_api: "https://www.googleapis.com".to_owned(),
            drive_upload: "https://www.googleapis.com/upload".to_owned(),
            drive_oauth: "https://oauth2.googleapis.com".to_owned(),
            drive_auth: "https://accounts.google.com".to_owned(),
            transport,
            sign_in: scripted_sign_in(
                std::env::temp_dir().join(format!("muninn-android-oauth-{}", std::process::id())),
            ),
        });
    }

    fn wait_idle(state: &mut State) {
        for _ in 0..400 {
            state.poll_android_sync();
            if !state.android_sync_busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!(
            "worker did not finish; status {:?}",
            state.android_sync_status()
        );
    }

    #[test]
    fn connect_stores_a_token_and_disconnect_leaves_notes_and_drive_alone() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(Arc::clone(&credentials), base.join("oauth"), None);
        fs::write(state.vault.root.join("Keep.md"), "local note").unwrap();

        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);

        let binding = crate::sync_session::current_binding(
            &state.vault.root,
            &state.settings,
            Some("google_drive"),
        )
        .cloned()
        .expect("connect saved a Drive binding");
        assert_eq!(binding.provider, "google_drive");
        assert_eq!(binding.drive_store, "Muninn");
        let stored = credentials
            .get(&CredentialKey {
                provider: ProviderKind::GoogleDrive,
                binding: BindingId::parse(&binding.binding_id).unwrap(),
            })
            .unwrap()
            .expect("the token is in the test credential store");
        assert_eq!(stored.access.expose(), "ya29.android");

        state.disconnect_android_sync();
        assert!(
            crate::sync_session::current_binding(
                &state.vault.root,
                &state.settings,
                Some("google_drive")
            )
            .is_none(),
            "Disconnect removes the binding"
        );
        assert!(
            credentials
                .get(&CredentialKey {
                    provider: ProviderKind::GoogleDrive,
                    binding: BindingId::parse(&binding.binding_id).unwrap(),
                })
                .unwrap()
                .is_none(),
            "Disconnect removes the token"
        );
        assert_eq!(
            fs::read_to_string(state.vault.root.join("Keep.md")).unwrap(),
            "local note",
            "Disconnect never deletes notes"
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_run_failure_fails_closed_and_keeps_the_last_head() {
        struct Offline;
        impl HttpTransport for Offline {
            fn execute(&self, _request: &HttpRequest) -> Result<HttpResponse, SyncError> {
                Err(SyncError::Offline {
                    detail: "no network in this test".to_owned(),
                })
            }
        }

        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(
            Arc::clone(&credentials),
            base.join("oauth"),
            Some(Arc::new(Offline)),
        );
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);
        let before = crate::sync_session::current_binding(
            &state.vault.root,
            &state.settings,
            Some("google_drive"),
        )
        .unwrap()
        .last_head
        .clone();

        state.android_sync_now();
        wait_idle(&mut state);

        assert!(
            state.android_sync_status().contains("Offline"),
            "failure copy names the offline run: {}",
            state.android_sync_status()
        );
        assert_eq!(
            crate::sync_session::current_binding(
                &state.vault.root,
                &state.settings,
                Some("google_drive"),
            )
            .unwrap()
            .last_head,
            before,
            "a failed run does not advance the saved head"
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_cancelled_run_asks_the_engine_to_stop() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(credentials, base.join("oauth"), None);
        state.android_sync.cancel = CancelToken::new();
        state.cancel_android_sync();
        assert!(state.android_sync.cancel.is_cancelled());
        assert_eq!(
            state.android_sync_status(),
            t(TextKey::SyncStatusCancelling)
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_successful_run_advances_the_head_and_names_the_sync() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(credentials, base.join("oauth"), None);
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);

        state.finish_android_sync(Ok(SyncReport::Succeeded {
            head: "abc123".to_owned(),
            exclusions: Vec::new(),
            conflict_copies: Vec::new(),
        }));
        assert_eq!(
            state.android_sync_status(),
            muninn_i18n::last_sync("abc123")
        );
        assert_eq!(
            crate::sync_session::current_binding(
                &state.vault.root,
                &state.settings,
                Some("google_drive"),
            )
            .unwrap()
            .last_head,
            "abc123"
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sign_in_failures_use_the_plan_copy() {
        let cases = [
            (
                SyncError::Auth {
                    detail: "google authorization returned access_denied".to_owned(),
                },
                TextKey::AndroidSyncErrorConsentUnverified,
            ),
            (
                SyncError::Auth {
                    detail: "invalid_grant: code already used".to_owned(),
                },
                TextKey::AndroidSyncErrorSignInInterrupted,
            ),
            (
                SyncError::Auth {
                    detail: "DEVELOPER_ERROR: client not active".to_owned(),
                },
                TextKey::AndroidSyncErrorClientMismatch,
            ),
            (
                SyncError::Timeout { mutation: false },
                TextKey::AndroidSyncErrorSignInInterrupted,
            ),
        ];
        for (error, key) in cases {
            assert_eq!(sign_in_failure_text(&error), t(key), "{error}");
        }
        assert_eq!(
            sign_in_failure_text(&SyncError::Offline {
                detail: "no network".to_owned(),
            }),
            sync_error_text(&SyncError::Offline {
                detail: "no network".to_owned(),
            })
        );
    }

    #[test]
    fn an_unavailable_credential_store_disables_connect_without_panicking() {
        let _guard = test_guard();
        let (mut state, base) = state();
        install(AndroidSyncHooks {
            credentials: None,
            client_id: || Ok("test.apps.googleusercontent.com".to_owned()),
            redirect_dir: base.join("oauth"),
            drive_api: "https://www.googleapis.com".to_owned(),
            drive_upload: "https://www.googleapis.com/upload".to_owned(),
            drive_oauth: "https://oauth2.googleapis.com".to_owned(),
            drive_auth: "https://accounts.google.com".to_owned(),
            transport: None,
            sign_in: Arc::new(|_, _| Err(SyncError::Cancelled)),
        });
        state.connect_android_sync();
        assert!(
            state
                .android_sync_status()
                .contains("Credentials unavailable"),
            "{}",
            state.android_sync_status()
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }
}
