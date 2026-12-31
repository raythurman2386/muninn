//! The Android host's Drive-only sync surface (stages 6-7).
//!
//! The phone build has no desktop `sync_ui` (it links `muninn-ui` without the
//! `native` feature) and no browser worker. This module is the third door: one
//! Google Drive binding, Play services authorization installed by the host,
//! and the same `muninn_sync::run_sync` engine the desktop uses.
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
use std::time::Duration;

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

/// Unix milliseconds for expiry comparisons.
///
/// Reuse the sync crate's clock: it is cfg-guarded for wasm (where `SystemTime`
/// panics), so this module never needs a second copy. Kept re-exported for the
/// Android view tests, which read the same value.
pub(crate) use muninn_sync::now_unix_ms;

/// `TokenSet::expires_unix_ms == None` has no known expiry and never counts as
/// expiring; the UI uses this same sentinel so both sides agree.
pub(crate) const UNKNOWN_EXPIRY_MILLIS: u64 = 0;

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
    /// Drops the host's in-memory authorization holder on Disconnect, so a
    /// token from the disconnected grant cannot be handed to a later connect.
    pub clear_authorization: Arc<dyn Fn() + Send + Sync>,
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
            Self::Expired { .. } => t(TextKey::AndroidSyncErrorAccessTokenExpired).to_owned(),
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
    /// The token-free raw detail behind a failed authorization or run, shown
    /// under the friendly copy so testers can report the real cause.
    pub(crate) sign_in_detail: Option<String>,
    /// A run was refused as unauthorized (401/revoked grant). The card must
    /// show the failure even if dropping the stored credential failed.
    auth_failed: bool,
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
            sign_in_detail: None,
            auth_failed: false,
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
    AuthorizeFailed {
        message: String,
        detail: Option<String>,
    },
    /// The renewal leg finished; the run itself now owns the worker.
    RunStarted,
    RunFinished {
        result: Result<SyncReport, String>,
        /// The run stopped on a 401/revoked grant and its stored token was
        /// removed, so the card must not keep rendering it as connected.
        auth_failed: bool,
        /// Token-free raw detail for the failure line.
        detail: Option<String>,
    },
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

/// Everything a Sync Now needs before it spawns the worker.
struct PreparedAndroidSync {
    hooks: Arc<AndroidSyncHooks>,
    credentials: Arc<dyn CredentialStore>,
    request: muninn_sync::RunRequest,
    key: CredentialKey,
    transport: AndroidTransport,
    renewal_needed: bool,
}

impl State {
    /// The status line the Android Sync tab draws.
    #[must_use]
    pub fn android_sync_status(&self) -> &str {
        &self.android_sync.status
    }

    /// Rebuild the cached status line after a language switch, so the old
    /// language does not stay on the Sync card.
    #[cfg(feature = "android-sync")]
    pub(crate) fn relocalize_android_sync_status(&mut self) {
        if self.android_sync.phase != AndroidSyncPhase::Idle {
            return;
        }
        self.android_sync.status = t(TextKey::SyncStatusNotConnected).to_owned();
    }

    /// Whether a sign-in or a run is in flight.
    #[must_use]
    pub fn android_sync_busy(&self) -> bool {
        self.android_sync.phase != AndroidSyncPhase::Idle
    }

    /// Start Google sign-in for this vault's Drive binding.
    pub fn connect_android_sync(&mut self) {
        // Every guard below returns before a new attempt starts; none may leave
        // a raw detail from an earlier failure under the new status line.
        self.android_sync.sign_in_detail = None;
        if let Some(refusal) = self.saf_sync_refusal() {
            self.android_sync.status = refusal;
            return;
        }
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
        self.android_sync.sign_in_detail = None;
        self.android_sync.auth_failed = false;
        self.android_sync.status = t(TextKey::AndroidSyncStatusOpeningGoogle).to_owned();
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
                Err(error) => AndroidSyncMessage::AuthorizeFailed {
                    message: sign_in_failure_text(&error, FailureLeg::SignIn),
                    detail: sign_in_failure_detail(&error),
                },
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
        self.android_sync.sign_in_detail = None;
        self.android_sync.auth_failed = false;
        self.android_sync.phase = AndroidSyncPhase::Idle;
        // The in-memory holder is the host's, not the credential store's: drop
        // it so a token from the disconnected grant cannot answer a later run.
        if let Some(hooks) = hooks() {
            (hooks.clear_authorization)();
        }
        let Some(binding) = crate::sync_session::current_binding(
            &self.vault.root,
            &self.settings,
            Some("google_drive"),
        )
        .cloned() else {
            self.android_sync.status = t(TextKey::SyncStatusNothingConnected).to_owned();
            self.android_sync.authorization = AndroidAuthorizationState::Missing;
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
        if self.dirty()
            || self.conflict.is_some()
            || self.board_dirty()
            || self.kanban_dirty()
            || self.has_parked_drafts()
        {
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
        let PreparedAndroidSync {
            hooks,
            credentials,
            request,
            key,
            transport,
            renewal_needed,
        } = match self.prepare_android_sync() {
            Ok(prepared) => prepared,
            Err(status) => {
                self.android_sync.status = status;
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        self.android_sync.inbox = Some(rx);
        self.android_sync.phase = if renewal_needed {
            AndroidSyncPhase::Connecting
        } else {
            AndroidSyncPhase::Running
        };
        self.android_sync.cancel = CancelToken::new();
        let cancel = self.android_sync.cancel.clone();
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
                .and_then(|()| {
                    // The renewal (and any consent it needed) is over; tell
                    // the card before the run's own network work begins.
                    let _ = tx.send(AndroidSyncMessage::RunStarted);
                    muninn_sync::run_sync(&engine, &request)
                });
            let message = match result {
                Ok(report) => AndroidSyncMessage::RunFinished {
                    result: Ok(report),
                    auth_failed: false,
                    detail: None,
                },
                Err(error) => {
                    let auth_failed = matches!(error, SyncError::Auth { .. });
                    if auth_failed {
                        // A 401/revoked grant invalidates the stored token;
                        // dropping it makes the next Sync Now reauthorize and
                        // stops the card claiming a dead token is connected.
                        let _ = store.delete(&key);
                    }
                    AndroidSyncMessage::RunFinished {
                        result: Err(sign_in_failure_text(&error, FailureLeg::Run)),
                        auth_failed,
                        detail: sign_in_failure_detail(&error),
                    }
                }
            };
            let _ = tx.send(message);
        });
        self.android_sync.status = if renewal_needed {
            t(TextKey::AndroidSyncStatusOpeningGoogle).to_owned()
        } else {
            t(TextKey::SyncStatusSyncStarted).to_owned()
        };
    }

    /// Resolve the hooks, binding, token and transport a run needs. Every
    /// failure becomes the status line, so [`Self::android_sync_now`] only
    /// starts the worker.
    /// The catalogued refusal when the open vault is an Android folder vault.
    ///
    /// The sync engine assumes POSIX rename and a local path, so a SAF tree is
    /// refused before any sign-in or worker starts. The Sync tab draws the same
    /// explanation instead of a Connect button.
    fn saf_sync_refusal(&self) -> Option<String> {
        self.is_saf_vault()
            .then(|| t(TextKey::AndroidSyncSafBody).to_owned())
    }

    fn prepare_android_sync(&self) -> Result<PreparedAndroidSync, String> {
        if let Some(refusal) = self.saf_sync_refusal() {
            return Err(refusal);
        }
        let hooks = hooks().ok_or_else(|| t(TextKey::SyncWebErrorUnavailable).to_owned())?;
        let credentials = hooks.credentials.clone().ok_or_else(|| {
            sync_credentials_unavailable("the Android Keystore key is unavailable; sign in again")
        })?;
        let binding = crate::sync_session::current_binding(
            &self.vault.root,
            &self.settings,
            Some("google_drive"),
        )
        .cloned()
        .ok_or_else(|| match &self.android_sync.sign_in_error {
            Some(error) => muninn_i18n::sync_now_after_error(error),
            None => t(TextKey::SyncStatusConnectProvider).to_owned(),
        })?;
        if let Some(reason) = &self.settings.sync.disabled_reason {
            return Err(reason.clone());
        }
        let mut request = run_request(
            &binding,
            self.vault.root.clone(),
            self.state_home.join("sync"),
        )?;
        request.protected = crate::sync_session::protected_paths(self);
        let key = CredentialKey {
            provider: request.provider,
            binding: request.binding.clone(),
        };
        // Decide the renewal leg before spawning: it may open a consent
        // screen, and the UI must not claim "Sync started" while it waits.
        let renewal_needed = credentials
            .get(&key)
            .map_err(|error| sync_error_text(&error))?
            .as_ref()
            .is_none_or(|token| token.expires_within(now_unix_ms(), ANDROID_RENEW_MARGIN_MS));
        let transport = match hooks.transport.clone() {
            Some(transport) => AndroidTransport::Scripted(transport),
            None => AndroidTransport::Production(
                muninn_sync::ReqwestTransport::production()
                    .map_err(|error| sync_error_text(&error))?,
            ),
        };
        Ok(PreparedAndroidSync {
            hooks,
            credentials,
            request,
            key,
            transport,
            renewal_needed,
        })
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
        self.android_sync.sign_in_detail = None;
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
                AndroidSyncMessage::AuthorizeFailed { message, detail } => {
                    self.android_sync.phase = AndroidSyncPhase::Idle;
                    self.android_sync.pending = None;
                    self.android_sync.sign_in_error = Some(message.clone());
                    self.android_sync.sign_in_detail = detail;
                    self.android_sync.status = message;
                    self.refresh_android_authorization();
                }
                AndroidSyncMessage::RunStarted => {
                    self.android_sync.phase = AndroidSyncPhase::Running;
                    self.android_sync.status = t(TextKey::SyncStatusSyncStarted).to_owned();
                }
                AndroidSyncMessage::RunFinished {
                    result,
                    auth_failed,
                    detail,
                } => {
                    self.android_sync.phase = AndroidSyncPhase::Idle;
                    self.android_sync.auth_failed = auth_failed;
                    if auth_failed {
                        // Keep the cause for the card even if deleting the
                        // dead credential itself failed.
                        self.android_sync.sign_in_error = result.as_ref().err().cloned();
                        self.android_sync.sign_in_detail = detail;
                    } else {
                        self.android_sync.sign_in_detail = None;
                    }
                    self.finish_android_sync(result);
                    self.refresh_android_authorization();
                }
            }
        }
        true
    }

    fn android_authorized(&mut self, authorized: Authorized) {
        self.android_sync.phase = AndroidSyncPhase::Idle;
        self.android_sync.auth_failed = false;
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
        // Re-Connect mints a new BindingId. Remove the credential keyed by the
        // old one before the binding that names it is replaced, or the dead
        // encrypted token is orphaned in the Keystore store forever.
        if let Some(previous) = crate::sync_session::current_binding(
            &self.vault.root,
            &self.settings,
            Some("google_drive"),
        )
        .cloned()
            && previous.binding_id != binding.binding_id
        {
            self.forget_android_credential(&previous.binding_id);
        }
        self.settings
            .sync
            .vaults
            .retain(|known| known.identity != binding.identity);
        self.settings.sync.vaults.push(binding);
        self.save_settings();
        self.android_sync.sign_in_error = None;
        self.android_sync.sign_in_detail = None;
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
        let authorization = self.load_android_authorization();
        self.android_sync.authorization = authorization;
    }

    fn load_android_authorization(&mut self) -> AndroidAuthorizationState {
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
        if self.android_sync.auth_failed {
            return AndroidAuthorizationState::Failed {
                detail: self
                    .android_sync
                    .sign_in_error
                    .clone()
                    .unwrap_or_else(|| t(TextKey::AndroidSyncErrorSignInInterrupted).to_owned()),
            };
        }
        let Some(credentials) = hooks.credentials.as_ref() else {
            // A store failure is not the sign-in failure the raw detail
            // belonged to; do not leave it under this state.
            self.android_sync.sign_in_detail = None;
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
                // `TokenSet` treats no expiry as never expiring; the same
                // sentinel keeps the draw-side transition from calling it
                // expired. Android always installs an expiry, so this only
                // covers a credential written by an older build.
                None => AndroidAuthorizationState::Ready {
                    expires_at_millis: UNKNOWN_EXPIRY_MILLIS,
                },
            },
            Ok(None) => match &self.android_sync.sign_in_error {
                Some(detail) => AndroidAuthorizationState::Failed {
                    detail: detail.clone(),
                },
                None => AndroidAuthorizationState::Missing,
            },
            Err(error) => {
                let detail = sync_error_text(&error);
                self.android_sync.sign_in_detail = None;
                AndroidAuthorizationState::Failed { detail }
            }
        }
    }

    /// The state to draw now, turning a stored token that has since reached
    /// its expiry into `Expired` without another store read.
    #[must_use]
    pub fn android_authorization_state(&self) -> AndroidAuthorizationState {
        let state = self.android_sync.authorization.clone();
        match state {
            AndroidAuthorizationState::Ready { expires_at_millis }
                if expires_at_millis != UNKNOWN_EXPIRY_MILLIS
                    && now_unix_ms() >= expires_at_millis =>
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

/// Which Android leg failed: the sign-in itself, or the run that followed it.
///
/// A run can stop with `SyncError::Cancelled` when the person taps Cancel, but
/// that must not read as a cancelled Google sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailureLeg {
    /// `connect_android_sync`'s authorization attempt.
    SignIn,
    /// `android_sync_now`'s renewal or the run itself.
    Run,
}

/// Turn an authorization or run failure into the copy the plan calls for.
///
/// The Android-specific cases are:
///
/// - a cancel the person made, or Play services' own cancellation;
/// - a client/signing mismatch (`DEVELOPER_ERROR`, Play code 10, or code 8
///   carrying `UNREGISTERED_ON_API_CONSOLE` / "not registered");
/// - a consent screen or account that Google did not authorize;
/// - an expired grant, or a run that reached the engine's refresh path with no
///   refresh token;
/// - Play services missing/disabled/outdated, or no network;
/// - an interrupted flow or a timeout.
pub(crate) fn sign_in_failure_text(error: &SyncError, leg: FailureLeg) -> String {
    sign_in_failure_key(error, leg).map_or_else(|| sync_error_text(error), |key| t(key).to_owned())
}

/// The Android-specific key for a failure, or `None` to use the generic copy.
fn sign_in_failure_key(error: &SyncError, leg: FailureLeg) -> Option<TextKey> {
    let detail = match error {
        // Only the sign-in leg owns the "Google sign-in was cancelled" copy.
        // A cancelled run keeps the engine's `Sync cancelled` line instead.
        SyncError::Cancelled => {
            return (leg == FailureLeg::SignIn).then_some(TextKey::AndroidSyncErrorCancelled);
        }
        SyncError::Auth { detail }
        | SyncError::Config { detail }
        | SyncError::Permission { detail }
        | SyncError::Protocol { detail } => detail.to_ascii_lowercase(),
        SyncError::Timeout { .. } => return Some(TextKey::AndroidSyncErrorSignInInterrupted),
        SyncError::Offline { .. } => return Some(TextKey::AndroidSyncErrorNoNetwork),
        _ => return None,
    };
    if detail.contains("cancelled") || detail.contains("canceled") {
        return Some(TextKey::AndroidSyncErrorCancelled);
    }
    if detail.contains("developer_error")
        || detail.contains("developer error")
        || detail.contains("code 10")
        || detail.contains("signing key")
        || detail.contains("client mismatch")
        || detail.contains("not registered")
        || detail.contains("unregistered")
        || detail.contains("client is not active")
    {
        return Some(TextKey::AndroidSyncErrorClientMismatch);
    }
    if detail.contains("play services") || detail.contains("play_services") {
        return Some(TextKey::AndroidSyncErrorPlayServicesUnavailable);
    }
    if detail.contains("network")
        || detail.contains("offline")
        || detail.contains("no connection")
        || detail.contains("connection refused")
    {
        return Some(TextKey::AndroidSyncErrorNoNetwork);
    }
    if detail.contains("unverified")
        || detail.contains("access_denied")
        || detail.contains("access denied")
        || detail.contains("test user")
    {
        Some(TextKey::AndroidSyncErrorConsentUnverified)
    } else if detail.contains("no refresh token")
        || detail.contains("re-consent")
        || detail.contains("7 days")
        || detail.contains("seven days")
    {
        Some(TextKey::AndroidSyncErrorGrantExpired)
    } else if detail.contains("invalid_grant")
        || detail.contains("expired")
        || detail.contains("interrupted")
        || detail.contains("timed out")
    {
        Some(TextKey::AndroidSyncErrorSignInInterrupted)
    } else {
        None
    }
}

/// Token and secret value prefixes that must never reach the UI.
///
/// `muninn_sync::error` keeps the authoritative list, but its helper is
/// private; this mirror follows `SECRET_VALUE_PREFIXES` there.
const SECRET_VALUE_PREFIXES: [&str; 9] = [
    "ya29.",
    "1//",
    "gocspx-",
    "ghu_",
    "ghr_",
    "gho_",
    "ghp_",
    "ghs_",
    "github_pat_",
];

/// `word` without surrounding quotes or punctuation looks like a token value.
fn looks_like_secret_value(word: &str) -> bool {
    let bare = word
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/' && c != '_' && c != '.')
        .to_ascii_lowercase();
    SECRET_VALUE_PREFIXES
        .iter()
        .any(|prefix| bare.starts_with(prefix) && bare.len() > prefix.len())
}

/// The token-free raw detail behind a failure, collapsed to one line.
///
/// Kotlin's `describe()` puts Google's status code and message here, so the
/// Sync tab can show what actually happened (for example
/// `UNREGISTERED_ON_API_CONSOLE`) under the friendly copy. A cancelled sign-in
/// or a timeout has no useful extra line, and any word shaped like a token is
/// redacted before it leaves this function, so no token material is ever
/// displayed.
pub(crate) fn sign_in_failure_detail(error: &SyncError) -> Option<String> {
    let raw = match error {
        SyncError::Cancelled | SyncError::Timeout { .. } => return None,
        SyncError::Auth { detail }
        | SyncError::Config { detail }
        | SyncError::Permission { detail }
        | SyncError::Protocol { detail }
        | SyncError::Offline { detail } => detail,
        _ => return None,
    };
    let collapsed = raw
        .split_whitespace()
        .map(|word| {
            if looks_like_secret_value(word) {
                "[redacted]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

/// One short line under the friendly failure copy: `Details: <raw detail>`.
#[cfg(all(feature = "android-sync", any(test, not(feature = "native"))))]
pub(crate) fn sign_in_detail_line(detail: &str) -> String {
    format!("{}: {detail}", t(TextKey::AndroidSyncErrorDetails))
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

    /// The sign-in leg's copy, the common case in these tests.
    fn sign_in_text(error: &SyncError) -> String {
        sign_in_failure_text(error, FailureLeg::SignIn)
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
            clear_authorization: Arc::new(|| {}),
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

    /// Every request reports a user cancellation, as Cancel does mid-run.
    fn cancelled_transport() -> Option<Arc<dyn HttpTransport>> {
        struct Cancelled;
        impl HttpTransport for Cancelled {
            fn execute(&self, _request: &HttpRequest) -> Result<HttpResponse, SyncError> {
                Err(SyncError::Cancelled)
            }
        }
        Some(Arc::new(Cancelled))
    }

    /// Every request answers 401, the way a revoked grant does.
    fn unauthorized_transport() -> Option<Arc<dyn HttpTransport>> {
        struct Unauthorized;
        impl HttpTransport for Unauthorized {
            fn execute(&self, _request: &HttpRequest) -> Result<HttpResponse, SyncError> {
                Ok(HttpResponse {
                    status: 401,
                    headers: Vec::new(),
                    body: br#"{"error":{"message":"Invalid Credentials"}}"#.to_vec(),
                })
            }
        }
        Some(Arc::new(Unauthorized))
    }

    /// A store whose delete is refused, to prove the card does not fall back
    /// to Ready when the dead credential cannot be removed.
    struct DeleteFails(Arc<MemoryCredentialStore>);

    impl CredentialStore for DeleteFails {
        fn get(&self, key: &CredentialKey) -> Result<Option<TokenSet>, SyncError> {
            self.0.get(key)
        }

        fn put(&self, key: &CredentialKey, token: &TokenSet) -> Result<(), SyncError> {
            self.0.put(key, token)
        }

        fn delete(&self, _key: &CredentialKey) -> Result<(), SyncError> {
            Err(SyncError::Credentials {
                detail: "the test store refuses deletes".to_owned(),
            })
        }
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
        assert_eq!(
            state.android_sync_status(),
            t(TextKey::AndroidSyncErrorNoNetwork),
            "the run still reached the engine and failed offline"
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
        assert_eq!(
            state.android_sync_status(),
            t(TextKey::AndroidSyncErrorNoNetwork),
            "an offline run uses the network copy"
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_401_drops_the_stored_token_and_the_next_run_reauthorizes() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        let calls = Arc::new(AtomicUsize::new(0));
        install_hooks(
            Arc::clone(&credentials),
            unauthorized_transport(),
            scripted_authorize(Arc::clone(&calls), 60 * 60 * 1000),
        );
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
        .unwrap();

        // A live-looking token with 50 minutes left: renewal would skip it.
        credentials
            .put(
                &key(&binding.binding_id),
                &TokenSet {
                    access: Secret::new("ya29.revoked"),
                    refresh: None,
                    expires_unix_ms: Some(now_unix_ms() + 50 * 60 * 1000),
                    account: "person@example.com".to_owned(),
                },
            )
            .unwrap();
        state.refresh_android_authorization();
        assert!(matches!(
            state.android_authorization_state(),
            AndroidAuthorizationState::Ready { .. }
        ));

        state.android_sync_now();
        wait_idle(&mut state);

        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a live-looking token is used without renewal"
        );
        assert!(
            credentials
                .get(&key(&binding.binding_id))
                .unwrap()
                .is_none(),
            "a 401 invalidates the stored token instead of reusing it"
        );
        assert!(
            !matches!(
                state.android_authorization_state(),
                AndroidAuthorizationState::Ready { .. }
            ),
            "the card must not say Connected for a rejected token: {:?}",
            state.android_authorization_state()
        );

        state.android_sync_now();
        wait_idle(&mut state);

        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "the next Sync Now asks Play services for a fresh token"
        );
        assert!(
            !matches!(
                state.android_authorization_state(),
                AndroidAuthorizationState::Ready { .. }
            ),
            "the replacement token was rejected too"
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_rejected_token_is_not_connected_even_if_the_delete_fails() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let memory = Arc::new(MemoryCredentialStore::default());
        let credentials: Arc<dyn CredentialStore> = Arc::new(DeleteFails(Arc::clone(&memory)));
        install_hooks(
            credentials,
            unauthorized_transport(),
            scripted_authorize(Arc::new(AtomicUsize::new(0)), 60 * 60 * 1000),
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

        state.android_sync_now();
        wait_idle(&mut state);

        assert!(
            memory.get(&key(&binding.binding_id)).unwrap().is_some(),
            "the test store keeps the rejected token"
        );
        assert!(
            !matches!(
                state.android_authorization_state(),
                AndroidAuthorizationState::Ready { .. }
            ),
            "the card shows the failure, not Connected: {:?}",
            state.android_authorization_state()
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_failed_run_keeps_the_last_saved_head() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(
            credentials,
            offline_transport(),
            scripted_authorize(Arc::new(AtomicUsize::new(0)), 60 * 60 * 1000),
        );
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);
        if let Some(binding) = crate::sync_session::current_binding_mut(
            &state.vault.root,
            &mut state.settings,
            Some("google_drive"),
        ) {
            binding.last_head = "abc123".to_owned();
        }
        state.save_settings();

        state.android_sync_now();
        wait_idle(&mut state);

        assert_eq!(
            state.android_sync_status(),
            t(TextKey::AndroidSyncErrorNoNetwork),
            "an offline run uses the network copy"
        );
        assert_eq!(
            crate::sync_session::current_binding(
                &state.vault.root,
                &state.settings,
                Some("google_drive"),
            )
            .unwrap()
            .last_head,
            "abc123",
            "a failed run does not advance the saved head"
        );
        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_draw_state_expires_a_ready_token_but_not_the_unknown_sentinel() {
        let (mut state, base) = state();
        state.android_sync.authorization = AndroidAuthorizationState::Ready {
            expires_at_millis: now_unix_ms().saturating_sub(1),
        };
        assert!(
            matches!(
                state.android_authorization_state(),
                AndroidAuthorizationState::Expired { .. }
            ),
            "a token past its expiry draws as Expired"
        );

        state.android_sync.authorization = AndroidAuthorizationState::Ready {
            expires_at_millis: UNKNOWN_EXPIRY_MILLIS,
        };
        assert!(
            matches!(
                state.android_authorization_state(),
                AndroidAuthorizationState::Ready { .. }
            ),
            "no known expiry means never expiring, matching TokenSet"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_reconnect_removes_the_previous_bindings_credential() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        let calls = Arc::new(AtomicUsize::new(0));
        install_hooks(
            Arc::clone(&credentials),
            None,
            scripted_authorize(Arc::clone(&calls), 60 * 60 * 1000),
        );
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);
        let first = crate::sync_session::current_binding(
            &state.vault.root,
            &state.settings,
            Some("google_drive"),
        )
        .cloned()
        .unwrap();
        assert!(credentials.get(&key(&first.binding_id)).unwrap().is_some());

        state.connect_android_sync();
        wait_idle(&mut state);

        let second = crate::sync_session::current_binding(
            &state.vault.root,
            &state.settings,
            Some("google_drive"),
        )
        .cloned()
        .unwrap();
        assert_ne!(first.binding_id, second.binding_id);
        assert!(
            credentials.get(&key(&first.binding_id)).unwrap().is_none(),
            "the old binding's encrypted credential is not orphaned"
        );
        assert!(
            credentials.get(&key(&second.binding_id)).unwrap().is_some(),
            "the new binding keeps its token"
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
    fn a_cancelled_run_keeps_the_generic_sync_cancelled_copy() {
        let _guard = test_guard();
        let (mut state, base) = state();
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        install_hooks(
            credentials,
            cancelled_transport(),
            scripted_authorize(Arc::new(AtomicUsize::new(0)), 60 * 60 * 1000),
        );
        state.android_sync.drive_store.replace_text("Muninn");
        state.connect_android_sync();
        wait_idle(&mut state);
        state.android_sync_now();
        wait_idle(&mut state);

        assert_eq!(
            state.android_sync_status(),
            t(TextKey::SyncErrorCancelled),
            "a cancelled run is not a cancelled Google sign-in"
        );
        assert_ne!(
            state.android_sync_status(),
            t(TextKey::AndroidSyncErrorCancelled)
        );
        assert!(
            state.android_sync.sign_in_detail.is_none(),
            "a cancelled run has no raw detail to show"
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
            (
                SyncError::Auth {
                    detail: "Google Play services is missing, disabled or invalid on this device."
                        .to_owned(),
                },
                TextKey::AndroidSyncErrorPlayServicesUnavailable,
            ),
            (
                SyncError::Auth {
                    detail: "Google sign-in needs a network connection; try again.".to_owned(),
                },
                TextKey::AndroidSyncErrorNoNetwork,
            ),
        ];
        for (error, key) in cases {
            assert_eq!(
                sign_in_failure_text(&error, FailureLeg::SignIn),
                t(key),
                "{error}"
            );
        }
        assert_eq!(
            sign_in_text(&SyncError::Offline {
                detail: "no network".to_owned(),
            }),
            t(TextKey::AndroidSyncErrorNoNetwork),
            "an offline run gets network copy, not the interrupted-flow line"
        );
    }

    #[test]
    fn a_cancelled_sign_in_has_its_own_copy() {
        assert_eq!(
            sign_in_text(&SyncError::Cancelled),
            t(TextKey::AndroidSyncErrorCancelled)
        );
        assert_eq!(
            sign_in_text(&SyncError::Auth {
                detail: "Google sign-in was cancelled.".to_owned(),
            }),
            t(TextKey::AndroidSyncErrorCancelled),
            "Play services' own cancellation is not an interrupted flow"
        );
    }

    #[test]
    fn the_on_device_unregistered_string_is_a_client_mismatch() {
        // The exact substring Play services returned on the device that
        // exposed the reported bug.
        let error = SyncError::Auth {
            detail: "8: [8] Unknown error [status=UNREGISTERED_ON_API_CONSOLE].".to_owned(),
        };
        assert_eq!(
            sign_in_text(&error),
            t(TextKey::AndroidSyncErrorClientMismatch)
        );
    }

    #[test]
    fn unregistered_on_api_console_is_a_client_mismatch_with_raw_detail() {
        let error = SyncError::Auth {
            detail: "Google sign-in failed (code 8, INTERNAL_ERROR): 8: \
                     UNREGISTERED_ON_API_CONSOLE: This android application is not \
                     registered to use OAuth2.0"
                .to_owned(),
        };
        assert_eq!(
            sign_in_failure_text(&error, FailureLeg::SignIn),
            t(TextKey::AndroidSyncErrorClientMismatch)
        );
        let raw = sign_in_failure_detail(&error).expect("raw detail for the card");
        assert!(raw.contains("UNREGISTERED_ON_API_CONSOLE"), "{raw}");
        assert!(raw.contains("code 8"), "{raw}");
        let line = sign_in_detail_line(&raw);
        assert!(line.contains(t(TextKey::AndroidSyncErrorDetails)), "{line}");
        assert!(line.contains("not registered"), "{line}");
    }

    #[test]
    fn developer_error_is_a_client_mismatch() {
        assert_eq!(
            sign_in_text(&SyncError::Auth {
                detail: "Google Play services rejected the app (DEVELOPER_ERROR); check the \
                         package and signing certificate."
                    .to_owned(),
            }),
            t(TextKey::AndroidSyncErrorClientMismatch)
        );
    }

    #[test]
    fn a_token_in_a_provider_message_never_reaches_the_detail_line() {
        let error = SyncError::Auth {
            detail: "provider echoed ya29.leak in its message".to_owned(),
        };
        let detail = sign_in_failure_detail(&error).expect("detail line");
        assert!(!detail.contains("ya29.leak"), "{detail}");
        assert!(detail.contains("[redacted]"), "{detail}");
    }

    #[test]
    fn cancelled_and_timed_out_failures_have_no_detail_line() {
        assert!(sign_in_failure_detail(&SyncError::Cancelled).is_none());
        assert!(
            sign_in_failure_detail(&SyncError::Timeout { mutation: false }).is_none(),
            "a bare 'timed out' would repeat the friendly copy"
        );
    }

    #[test]
    fn invalid_grant_and_timeouts_stay_on_the_interrupted_copy() {
        assert_eq!(
            sign_in_text(&SyncError::Auth {
                detail: "invalid_grant: code already used".to_owned(),
            }),
            t(TextKey::AndroidSyncErrorSignInInterrupted)
        );
        assert_eq!(
            sign_in_text(&SyncError::Timeout { mutation: false }),
            t(TextKey::AndroidSyncErrorSignInInterrupted)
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
            t(TextKey::AndroidSyncErrorAccessTokenExpired),
            "an elapsed access token is not the weekly grant copy"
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
    fn android_sync_refuses_parked_drafts_and_protects_them() {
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

        fs::write(state.vault.root.join("Note.md"), "# Note\n").unwrap();
        fs::write(
            state.vault.root.join("Board.md"),
            include_str!("../../muninn-core/tests/fixtures/kanban/edit-board.md"),
        )
        .unwrap();
        state.reload(None);
        let board = state.vault.resolve("Board").expect("Board");
        let note = state.vault.resolve("Note").expect("Note");
        state.open_kanban(board);
        state.load_note(note, false);
        state.editor.replace_text("# Note draft\n");
        state.conflict = Some(crate::ConflictState {
            note_id: note,
            expected: state.expected_disk,
            observed: None,
            reason: crate::ConflictReason::Modified,
        });
        state.load_note(board, false);
        assert!(state.has_parked_drafts());
        assert!(!state.dirty(), "the parked draft is not active");
        state.android_sync_now();
        assert_eq!(
            state.android_sync_status(),
            t(TextKey::SyncStatusSaveBeforeSync)
        );
        assert_eq!(state.android_sync.phase, AndroidSyncPhase::Idle);
        let prepared = state.prepare_android_sync().expect("prepared");
        assert!(
            prepared
                .request
                .protected
                .contains(&muninn_sync::RelativePath::parse("Note.md").unwrap()),
            "the parked draft is protected"
        );

        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn android_sync_refuses_dirty_board_and_kanban_and_protects_open_buffers() {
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

        // A dirty Kanban blocks Sync Now and is carried in `protected`.
        fs::write(
            state.vault.root.join("Board.md"),
            include_str!("../../muninn-core/tests/fixtures/kanban/edit-board.md"),
        )
        .unwrap();
        state.reload(None);
        let board_id = state.vault.resolve("Board").expect("Board");
        state.open_kanban(board_id);
        state.toggle_card_done(1, 0);
        assert!(state.kanban_dirty());
        state.android_sync_now();
        assert_eq!(
            state.android_sync_status(),
            t(TextKey::SyncStatusSaveBeforeSync)
        );
        assert_eq!(state.android_sync.phase, AndroidSyncPhase::Idle);
        let prepared = state.prepare_android_sync().expect("prepared");
        assert!(
            prepared
                .request
                .protected
                .contains(&muninn_sync::RelativePath::parse("Board.md").unwrap()),
            "the dirty kanban is protected"
        );
        state.undo_kanban();
        assert!(!state.kanban_dirty());

        // A dirty Board blocks Sync Now and is carried in `protected` too.
        fs::write(
            state.vault.root.join("Draw.excalidraw"),
            include_str!("../../muninn-core/tests/fixtures/board/draw.excalidraw"),
        )
        .unwrap();
        state.reload(None);
        state.refresh_boards();
        let draw = state.vault.root.join("Draw.excalidraw");
        state.select_board(draw);
        {
            let open = state.board_open.as_mut().expect("board open");
            open.model
                .as_mut()
                .expect("readable board")
                .elements
                .pop()
                .expect("an element");
            open.status = crate::BoardStatus::Unsaved;
        }
        assert!(state.board_dirty());
        state.android_sync_now();
        assert_eq!(
            state.android_sync_status(),
            t(TextKey::SyncStatusSaveBeforeSync)
        );
        assert_eq!(state.android_sync.phase, AndroidSyncPhase::Idle);
        let prepared = state.prepare_android_sync().expect("prepared");
        assert!(
            prepared
                .request
                .protected
                .contains(&muninn_sync::RelativePath::parse("Draw.excalidraw").unwrap()),
            "the dirty board is protected"
        );

        uninstall_for_tests();
        let _ = fs::remove_dir_all(&base);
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
            clear_authorization: Arc::new(|| {}),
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
