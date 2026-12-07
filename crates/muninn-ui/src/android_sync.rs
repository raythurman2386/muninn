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
//! Android host installs `AndroidSyncHooks` at boot; when nothing is
//! installed the Sync tab keeps drawing the surface it drew before (the
//! desktop's `sync_ui` or the browser's `web_sync`). Nothing here is selected
//! by a compile-time target check.
//!
//! # What can cross the crate boundary
//!
//! `muninn-android` depends on this crate, so the UI cannot call the host's
//! Google authorization directly — that would be a dependency cycle.
//! Authorization is therefore a closure in the hooks. The host asks Play
//! services' `AuthorizationClient` through its JNI bridge and returns the
//! access token; tests return a scripted token. Either way this module writes
//! the token into the same [`CredentialStore`](muninn_sync::CredentialStore)
//! the run reads.
//!
//! # Access-token-only renewal
//!
//! Android has no refresh token. Before every run the stored token is checked;
//! a missing token, or one expiring within five minutes, triggers a fresh
//! `authorize()` (silent when Play services can, a consent screen when it
//! must). If the engine still reaches its refresh path without a refresh
//! token, it fails closed with readable copy instead of panicking.
//!
//! # One run at a time, manual only
//!
//! Sync Now is manual. A second Sync Now while one runs is refused; Cancel
//! asks the engine's [`CancelToken`](muninn_sync::CancelToken) to stop.
//! Disconnect removes the binding and its credential only: local notes and the
//! Drive copy are never deleted.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use muninn_i18n::{Key as TextKey, connected_as, sync_credentials_unavailable, t};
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

/// Unix milliseconds for expiry comparisons. The host runs this on Android;
/// the web build compiles it without ever calling it.
pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The Google authorization implementation the host installs.
///
/// The host triggers Play services' `AuthorizationClient` through its JNI
/// bridge and returns the access token. The token is a secret; the UI stores
/// it and never prints it.
pub type AuthorizeHook =
    Arc<dyn Fn(AndroidAuthorizeJob) -> Result<TokenSet, SyncError> + Send + Sync>;

/// What one Connect or renewal attempt hands the host's authorization.
pub struct AndroidAuthorizeJob {
    pub binding: BindingId,
    pub cancel: CancelToken,
}

impl std::fmt::Debug for AndroidAuthorizeJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AndroidAuthorizeJob { .. }")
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
    pub drive_api: String,
    pub drive_upload: String,
    pub drive_oauth: String,
    /// Tests inject a scripted transport; production leaves this `None` and
    /// the worker builds a `ReqwestTransport`.
    pub transport: Option<Arc<dyn HttpTransport>>,
    pub authorize: AuthorizeHook,
}

/// What the Sync card shows for Google authorization, without token material.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AndroidAuthorizationState {
    /// No stored token for the Drive binding.
    #[default]
    Missing,
    /// A token is stored and still inside its lifetime.
    Ready {
        /// Unix milliseconds; renewal happens five minutes before this.
        expires_at_millis: u64,
    },
    /// The stored token's lifetime has elapsed; the next run reauthorizes.
    Expired {
        /// Unix milliseconds at which it expired.
        expires_at_millis: u64,
    },
    /// The last attempt failed and there is no token to fall back on.
    Failed { detail: String },
}

impl AndroidAuthorizationState {
    /// The card's status copy for this state.
    #[must_use]
    pub fn status_text(&self) -> String {
        match self {
            Self::Missing => t(TextKey::SyncWebDriveNotConnected).to_owned(),
            Self::Ready { .. } => t(TextKey::SyncWebDriveConnected).to_owned(),
            Self::Expired { .. } => t(TextKey::AndroidSyncErrorGrantExpired).to_owned(),
            Self::Failed { detail } => detail.clone(),
        }
    }
}

/// Reauthorize this far before the stored token's expiry.
pub const ANDROID_RENEW_MARGIN_MS: u64 = 5 * 60 * 1000;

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
    /// Play services is resolving the authorization, possibly with consent.
    Connecting,
    /// A sync worker owns the run.
    Running,
}

/// The form, status and worker channel for the Android Sync tab.
pub struct AndroidSync {
    pub status: String,
    pub drive_store: TextEdit,
    pub phase: AndroidSyncPhase,
    /// The authorization state the Drive card renders.
    pub(crate) authorization: AndroidAuthorizationState,
    /// The binding a Connect is signing in for. It replaces the saved binding
    /// only after the token is stored.
    pub pending: Option<VaultSyncBinding>,
    /// Why the last authorization failed, kept for the next Sync Now.
    pub sign_in_error: Option<String>,
    cancel: CancelToken,
    inbox: Option<Receiver<AndroidSyncMessage>>,
}

impl AndroidSync {
    #[must_use]
    pub fn new() -> Self {
        Self {
            // The authorization state row is the resting status; this line is
            // for an operation's result and stays empty until one runs.
            status: String::new(),
            drive_store: TextEdit::new(crate::web_sync::DEFAULT_DRIVE_STORE),
            phase: AndroidSyncPhase::Idle,
            authorization: AndroidAuthorizationState::Missing,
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
    Authorized(Authorized),
    AuthorizeFailed(String),
    RunFinished(Result<SyncReport, String>),
}

struct Authorized {
    binding_id: String,
    account: String,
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
        let job = AndroidAuthorizeJob {
            binding: BindingId::parse(&binding.binding_id).unwrap_or_else(|_| BindingId::fresh()),
            cancel,
        };
        let authorize = Arc::clone(&hooks.authorize);
        let key = CredentialKey {
            provider: ProviderKind::GoogleDrive,
            binding: job.binding.clone(),
        };
        thread::spawn(move || {
            // The token is stored here, on the worker, so the UI never holds a
            // secret longer than it takes to hand it to the credential store.
            let message = match authorize(job).and_then(|token| {
                credentials.put(&key, &token)?;
                Ok(token)
            }) {
                Ok(token) => AndroidSyncMessage::Authorized(Authorized {
                    binding_id,
                    account: token.account,
                }),
                Err(error) => AndroidSyncMessage::AuthorizeFailed(sign_in_failure_text(&error)),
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
        self.android_sync.authorization = AndroidAuthorizationState::Missing;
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
        let key = CredentialKey {
            provider: request.provider,
            binding: request.binding.clone(),
        };
        let authorize = Arc::clone(&hooks.authorize);
        let store = Arc::clone(&credentials);
        let engine = EngineParts {
            transport,
            // Android has no refresh token; `run_sync` only reaches its
            // refresh path if this token expires mid-run, and then fails
            // closed with readable copy.
            google_public_client_id: String::new(),
            credentials,
            cancel: cancel.clone(),
            sleeper: muninn_sync::production_sleeper(),
            github_api: "https://api.github.com".to_owned(),
            github_oauth: "https://github.com".to_owned(),
            drive_api: hooks.drive_api.clone(),
            drive_upload: hooks.drive_upload.clone(),
            drive_oauth: hooks.drive_oauth.clone(),
            github_client_id: String::new(),
            google_client: None,
            tailnet_api: None,
        };
        let binding_id = request.binding.clone();
        thread::spawn(move || {
            let result = renew_android_access_token(&authorize, &store, &key, &cancel, binding_id)
                .and_then(|()| muninn_sync::run_sync(&engine, &request))
                .map_err(|error| sign_in_failure_text(&error));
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
            // Cancelling the authorization wait leaves no attempt to finish
            // later; Play services may still deliver its own result.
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
                AndroidSyncMessage::Authorized(authorized) => self.android_authorized(authorized),
                AndroidSyncMessage::AuthorizeFailed(error) => {
                    self.android_sync.phase = AndroidSyncPhase::Idle;
                    self.android_sync.pending = None;
                    self.android_sync.sign_in_error = Some(error.clone());
                    self.android_sync.status = error;
                    self.refresh_android_authorization();
                }
                AndroidSyncMessage::RunFinished(result) => {
                    self.android_sync.phase = AndroidSyncPhase::Idle;
                    self.finish_android_sync(result);
                    self.refresh_android_authorization();
                }
            }
        }
        true
    }

    fn android_authorized(&mut self, authorized: Authorized) {
        self.android_sync.phase = AndroidSyncPhase::Idle;
        let Some(mut binding) = self
            .android_sync
            .pending
            .take()
            .filter(|pending| pending.binding_id == authorized.binding_id)
        else {
            // Disconnect while consent was open: do not keep a token for a
            // binding that no longer exists.
            self.forget_android_credential(&authorized.binding_id);
            self.android_sync.status = t(TextKey::SyncStatusSignedInAfterDisconnect).to_owned();
            self.refresh_android_authorization();
            return;
        };
        binding.account.clone_from(&authorized.account);
        self.settings
            .sync
            .vaults
            .retain(|known| known.identity != binding.identity);
        self.settings.sync.vaults.push(binding);
        self.save_settings();
        self.android_sync.sign_in_error = None;
        // The state row already says Connected (and names the account when
        // one is known), so do not repeat it in the operation status line.
        self.android_sync.status = if authorized.account.is_empty() {
            String::new()
        } else {
            connected_as(&authorized.account)
        };
        self.refresh_android_authorization();
    }

    /// Re-read the stored token so the Drive card can render Missing, Ready,
    /// Expired or Failed. Called after events, not on every frame: opening the
    /// Keystore-backed store is real work.
    pub fn refresh_android_authorization(&mut self) {
        self.android_sync.authorization = self.load_android_authorization();
    }

    fn load_android_authorization(&self) -> AndroidAuthorizationState {
        let Some(hooks) = hooks() else {
            return AndroidAuthorizationState::Missing;
        };
        let Some(binding) = crate::sync_session::current_binding(
            &self.vault.root,
            &self.settings,
            Some("google_drive"),
        )
        .cloned() else {
            return match &self.android_sync.sign_in_error {
                Some(detail) => AndroidAuthorizationState::Failed {
                    detail: detail.clone(),
                },
                None => AndroidAuthorizationState::Missing,
            };
        };
        let Some(credentials) = hooks.credentials.as_ref() else {
            return AndroidAuthorizationState::Failed {
                detail: sync_credentials_unavailable(
                    "the Android Keystore key is unavailable; sign in again",
                ),
            };
        };
        let key = CredentialKey {
            provider: ProviderKind::GoogleDrive,
            binding: BindingId::parse(&binding.binding_id).unwrap_or_else(|_| BindingId::fresh()),
        };
        match credentials.get(&key) {
            Ok(Some(token)) => match token.expires_unix_ms {
                Some(expires_at_millis) => AndroidAuthorizationState::Ready { expires_at_millis },
                // Android always installs an expiry; an old file without one
                // is still a usable token until the next renewal.
                None => AndroidAuthorizationState::Ready {
                    expires_at_millis: 0,
                },
            },
            Ok(None) => match &self.android_sync.sign_in_error {
                Some(detail) => AndroidAuthorizationState::Failed {
                    detail: detail.clone(),
                },
                None => AndroidAuthorizationState::Missing,
            },
            Err(error) => AndroidAuthorizationState::Failed {
                detail: sync_error_text(&error),
            },
        }
    }

    /// The state to draw now, turning a stored token that has since reached
    /// its expiry into `Expired` without another store read.
    #[must_use]
    pub fn android_authorization_state(&self) -> AndroidAuthorizationState {
        let state = self.android_sync.authorization.clone();
        match state {
            AndroidAuthorizationState::Ready { expires_at_millis }
                if expires_at_millis != 0 && now_unix_ms() >= expires_at_millis =>
            {
                AndroidAuthorizationState::Expired { expires_at_millis }
            }
            other => other,
        }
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

/// Reauthorize before a run when the stored token is missing or close to
/// expiry. Android has no refresh token, so this is the only renewal path.
fn renew_android_access_token(
    authorize: &AuthorizeHook,
    credentials: &Arc<dyn CredentialStore>,
    key: &CredentialKey,
    cancel: &CancelToken,
    binding: BindingId,
) -> Result<(), SyncError> {
    let stored = credentials.get(key)?;
    let needs_renewal = stored
        .as_ref()
        .is_none_or(|token| token.expires_within(now_unix_ms(), ANDROID_RENEW_MARGIN_MS));
    if !needs_renewal {
        return Ok(());
    }
    let token = authorize(AndroidAuthorizeJob {
        binding,
        cancel: cancel.clone(),
    })?;
    credentials.put(key, &token)
}

/// Turn an authorization or run failure into the copy the plan calls for.
///
/// The Android-specific cases are:
///
/// - a client/signing mismatch (`DEVELOPER_ERROR`, Play code 10);
/// - an unverified consent screen whose Testing list does not include this
///   account (Google's `access_denied` page, or "unverified app");
/// - a test-user grant that expired after seven days, or a run that reached
///   the engine's refresh path with no refresh token;
/// - an interrupted flow, a cancel or a timeout.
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
    } else if detail.contains("no refresh token")
        || detail.contains("re-consent")
        || detail.contains("7 days")
        || detail.contains("seven days")
    {
        t(TextKey::AndroidSyncErrorGrantExpired).to_owned()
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
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use muninn_sync::{HttpRequest, HttpResponse, MemoryCredentialStore, Secret, SyncError};

    use super::*;
    use crate::settings::Settings;

    fn state() -> (State, PathBuf) {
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

    fn scripted_authorize(calls: Arc<AtomicUsize>, lifetime_ms: u64) -> AuthorizeHook {
        Arc::new(move |job: AndroidAuthorizeJob| {
            calls.fetch_add(1, Ordering::SeqCst);
            job.cancel.check()?;
            Ok(TokenSet {
                access: Secret::new("ya29.android"),
                refresh: None,
                expires_unix_ms: Some(now_unix_ms() + lifetime_ms),
                account: "person@example.com".to_owned(),
            })
        })
    }

    fn failing_authorize(detail: &'static str) -> AuthorizeHook {
        Arc::new(move |_job: AndroidAuthorizeJob| {
            Err(SyncError::Auth {
                detail: detail.to_owned(),
            })
        })
    }

    fn install_hooks(
        credentials: Arc<dyn CredentialStore>,
        transport: Option<Arc<dyn HttpTransport>>,
        authorize: AuthorizeHook,
    ) {
        install(AndroidSyncHooks {
            credentials: Some(credentials),
            drive_api: "https://www.googleapis.com".to_owned(),
            drive_upload: "https://www.googleapis.com/upload".to_owned(),
            drive_oauth: "https://oauth2.googleapis.com".to_owned(),
            transport,
            authorize,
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

    fn offline_transport() -> Option<Arc<dyn HttpTransport>> {
        struct Offline;
        impl HttpTransport for Offline {
            fn execute(&self, _request: &HttpRequest) -> Result<HttpResponse, SyncError> {
                Err(SyncError::Offline {
                    detail: "no network in this test".to_owned(),
                })
            }
        }
        Some(Arc::new(Offline))
    }

    fn key(binding_id: &str) -> CredentialKey {
        CredentialKey {
            provider: ProviderKind::GoogleDrive,
            binding: BindingId::parse(binding_id).unwrap(),
        }
    }

    #[test]
    fn connect_stores_an_access_token_with_no_refresh_and_disconnect_leaves_notes_alone() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        let calls = Arc::new(AtomicUsize::new(0));
        install_hooks(
            Arc::clone(&credentials),
            None,
            scripted_authorize(Arc::clone(&calls), 60 * 60 * 1000),
        );
        fs::write(state.vault.root.join("Keep.md"), "local note").unwrap();

        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let binding = crate::sync_session::current_binding(
            &state.vault.root,
            &state.settings,
            Some("google_drive"),
        )
        .cloned()
        .expect("connect saved a Drive binding");
        assert_eq!(binding.provider, "google_drive");
        assert_eq!(binding.drive_store, "Muninn");
        assert_eq!(binding.account, "person@example.com");
        let stored = credentials
            .get(&key(&binding.binding_id))
            .unwrap()
            .expect("the token is in the test credential store");
        assert_eq!(stored.access.expose(), "ya29.android");
        assert!(
            stored.refresh.is_none(),
            "Android authorization never yields a refresh token"
        );
        assert!(stored.expires_unix_ms.is_some_and(|at| at > now_unix_ms()));
        assert!(matches!(
            state.android_authorization_state(),
            AndroidAuthorizationState::Ready { .. }
        ));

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
                .get(&key(&binding.binding_id))
                .unwrap()
                .is_none(),
            "Disconnect removes the token"
        );
        assert_eq!(
            state.android_authorization_state(),
            AndroidAuthorizationState::Missing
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
    fn an_expiring_token_reauthorizes_before_a_run() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        let calls = Arc::new(AtomicUsize::new(0));
        install_hooks(
            Arc::clone(&credentials),
            offline_transport(),
            scripted_authorize(Arc::clone(&calls), 60 * 60 * 1000),
        );
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Age the stored token into the five-minute renewal margin. The next
        // run must authorize again before it touches the network.
        let binding = crate::sync_session::current_binding(
            &state.vault.root,
            &state.settings,
            Some("google_drive"),
        )
        .cloned()
        .unwrap();
        credentials
            .put(
                &key(&binding.binding_id),
                &TokenSet {
                    access: Secret::new("ya29.nearly-expired"),
                    refresh: None,
                    expires_unix_ms: Some(now_unix_ms() + 60_000),
                    account: "person@example.com".to_owned(),
                },
            )
            .unwrap();
        state.refresh_android_authorization();

        state.android_sync_now();
        wait_idle(&mut state);

        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "an expiring token triggers a fresh authorize before the run"
        );
        assert!(
            state.android_sync_status().contains("Offline"),
            "the run still reached the engine and failed offline: {}",
            state.android_sync_status()
        );
        assert!(matches!(
            state.android_authorization_state(),
            AndroidAuthorizationState::Ready { .. }
        ));
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_missing_token_reauthorizes_before_a_run() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        let calls = Arc::new(AtomicUsize::new(0));
        install_hooks(
            Arc::clone(&credentials),
            offline_transport(),
            scripted_authorize(Arc::clone(&calls), 60 * 60 * 1000),
        );
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);
        let binding = crate::sync_session::current_binding(
            &state.vault.root,
            &state.settings,
            Some("google_drive"),
        )
        .cloned()
        .unwrap();
        credentials.delete(&key(&binding.binding_id)).unwrap();
        state.refresh_android_authorization();
        assert_eq!(
            state.android_authorization_state(),
            AndroidAuthorizationState::Missing
        );

        state.android_sync_now();
        wait_idle(&mut state);

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(
            credentials
                .get(&key(&binding.binding_id))
                .unwrap()
                .is_some(),
            "reauthorization stores a fresh token"
        );
        assert!(
            state.android_sync_status().contains("Offline"),
            "{}",
            state.android_sync_status()
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_token_still_inside_the_margin_fails_closed_with_reconsent_copy() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        let calls = Arc::new(AtomicUsize::new(0));
        install_hooks(
            Arc::clone(&credentials),
            offline_transport(),
            scripted_authorize(Arc::clone(&calls), 60_000),
        );
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);

        // The renewal itself returns a token already inside the engine's
        // refresh margin. With no refresh token the engine must fail closed
        // with the weekly re-consent copy, not panic.
        state.android_sync_now();
        wait_idle(&mut state);

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            state.android_sync_status(),
            t(TextKey::AndroidSyncErrorGrantExpired)
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_failed_authorization_renders_the_failure_copy_and_keeps_notes() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(
            credentials,
            None,
            failing_authorize("DEVELOPER_ERROR: client not active"),
        );
        fs::write(state.vault.root.join("Keep.md"), "local note").unwrap();
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);

        assert_eq!(
            state.android_sync_status(),
            t(TextKey::AndroidSyncErrorClientMismatch)
        );
        assert_eq!(
            state.android_authorization_state(),
            AndroidAuthorizationState::Failed {
                detail: t(TextKey::AndroidSyncErrorClientMismatch).to_owned()
            }
        );
        assert_eq!(
            fs::read_to_string(state.vault.root.join("Keep.md")).unwrap(),
            "local note"
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_cancelled_run_asks_the_engine_to_stop() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(
            credentials,
            None,
            scripted_authorize(Arc::new(AtomicUsize::new(0)), 60 * 60 * 1000),
        );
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
        install_hooks(
            credentials,
            None,
            scripted_authorize(Arc::new(AtomicUsize::new(0)), 60 * 60 * 1000),
        );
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
    fn authorization_failures_use_the_plan_copy() {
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
                SyncError::Auth {
                    detail: "the access token expired and there is no refresh token; connect again"
                        .to_owned(),
                },
                TextKey::AndroidSyncErrorGrantExpired,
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
    fn authorization_states_render_their_copy() {
        assert_eq!(
            AndroidAuthorizationState::Missing.status_text(),
            t(TextKey::SyncWebDriveNotConnected)
        );
        assert_eq!(
            AndroidAuthorizationState::Ready {
                expires_at_millis: 1
            }
            .status_text(),
            t(TextKey::SyncWebDriveConnected)
        );
        assert_eq!(
            AndroidAuthorizationState::Expired {
                expires_at_millis: 1
            }
            .status_text(),
            t(TextKey::AndroidSyncErrorGrantExpired)
        );
        assert_eq!(
            AndroidAuthorizationState::Failed {
                detail: "Google sign-in was cancelled.".to_owned()
            }
            .status_text(),
            "Google sign-in was cancelled."
        );
    }

    #[test]
    fn an_unavailable_credential_store_disables_connect_without_panicking() {
        let _guard = test_guard();
        let (mut state, base) = state();
        install(AndroidSyncHooks {
            credentials: None,
            drive_api: "https://www.googleapis.com".to_owned(),
            drive_upload: "https://www.googleapis.com/upload".to_owned(),
            drive_oauth: "https://oauth2.googleapis.com".to_owned(),
            transport: None,
            authorize: failing_authorize("unused"),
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
