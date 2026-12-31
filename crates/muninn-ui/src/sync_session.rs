//! The run request and the status copy shared by both native sync surfaces.
//!
//! The desktop's `sync_ui` and the Android host's `android_sync` hand the same
//! [`RunRequest`] to `muninn_sync::run_sync`, and both show `SyncError` in the
//! same words. Keeping the two helpers here means a second host cannot drift
//! from the desktop's conflict policy or its catalog mapping.
//!
//! Compiled when either native surface exists: the desktop `native` feature or
//! the Android host's `android-sync` feature. A browser build links neither and
//! keeps its own wire-request builder in `muninn-web`.

use std::collections::BTreeSet;

use muninn_i18n::{
    Key as TextKey, sync_authentication_needed, sync_credentials_unavailable, sync_dirty_buffer,
    sync_file_error, sync_limit_exceeded, sync_listing_incomplete, sync_local_changed,
    sync_not_configured, sync_oauth_scope_rejected, sync_offline, sync_outcome_unknown,
    sync_permission_denied, sync_provider_error, sync_rate_limited_after, sync_remote_changed,
    sync_remote_scope_not_found, sync_unsupported, t,
};
use muninn_sync::{
    BindingId, Conflict, Exclusion, OperationId, ProviderKind, RelativePath, Resolution,
    RunRequest, TailnetRole, TailnetScope,
};

use crate::State;
use crate::settings::{Settings, VaultSyncBinding};

/// This vault's saved binding, optionally narrowed to one provider.
pub(crate) fn current_binding<'a>(
    root: &std::path::Path,
    settings: &'a Settings,
    provider: Option<&str>,
) -> Option<&'a VaultSyncBinding> {
    let identity = muninn_sync::VaultIdentity::of_canonical(root).ok()?;
    settings.sync.vaults.iter().find(|binding| {
        binding.identity == identity.as_str() && provider.is_none_or(|p| binding.provider == p)
    })
}

/// The mutable twin of [`current_binding`].
pub(crate) fn current_binding_mut<'a>(
    root: &std::path::Path,
    settings: &'a mut Settings,
    provider: Option<&str>,
) -> Option<&'a mut VaultSyncBinding> {
    let identity = muninn_sync::VaultIdentity::of_canonical(root).ok()?;
    let key = identity.as_str().to_owned();
    settings
        .sync
        .vaults
        .iter_mut()
        .find(|binding| binding.identity == key && provider.is_none_or(|p| binding.provider == p))
}

/// Vault-relative paths of open buffers that hold unsaved changes or a
/// conflict. A sync apply must never overwrite them; `sync_now` refuses to
/// start while any is present, so this set is normally empty, but carrying it
/// on [`RunRequest::protected`] keeps the protection explicit for every host
/// that builds a run.
pub(crate) fn protected_paths(state: &State) -> BTreeSet<RelativePath> {
    fn add_path(
        paths: &mut BTreeSet<RelativePath>,
        root: &std::path::Path,
        path: &std::path::Path,
    ) {
        if let Some(rel) =
            muninn_core::rel_path(path, root).and_then(|rel| RelativePath::parse(&rel).ok())
        {
            paths.insert(rel);
        }
    }

    let mut paths = BTreeSet::new();
    if let Some(note) = state
        .conflict
        .as_ref()
        .and_then(|conflict| state.vault.notes.get(conflict.note_id))
    {
        add_path(&mut paths, &state.vault.root, &note.path);
    }
    if state.dirty()
        && let Some(path) = &state.selected_path
    {
        add_path(&mut paths, &state.vault.root, path);
    }
    if state.board_dirty()
        && let Some(open) = &state.board_open
    {
        add_path(&mut paths, &state.vault.root, &open.path);
    }
    if state.kanban_dirty()
        && let Some(rel) = state.kanban.as_ref().map(|shown| shown.rel.as_str())
        && let Ok(path) = RelativePath::parse(rel)
    {
        paths.insert(path);
    }
    // C-01: a dirty/conflicted draft parked by the Kanban navigation exception
    // belongs to a note that is no longer selected, but sync must still never
    // overwrite it.
    for rel in state.parked_draft_rels() {
        if let Ok(path) = RelativePath::parse(&rel) {
            paths.insert(path);
        }
    }
    paths
}

/// Build the one run a binding describes.
///
/// `sync_home` is `<state_home>/sync`. Each binding runs in its own state dir
/// under it; a Tailscale host's store stays at its existing path.
pub(crate) fn run_request(
    binding: &VaultSyncBinding,
    root: std::path::PathBuf,
    sync_home: std::path::PathBuf,
) -> Result<RunRequest, String> {
    let binding_id =
        BindingId::parse(&binding.binding_id).map_err(|error| sync_error_text(&error))?;
    let state_dir = muninn_sync::binding_state_dir(&sync_home, &binding_id)
        .map_err(|error| sync_error_text(&error))?;
    let provider =
        ProviderKind::parse(&binding.provider).map_err(|error| sync_error_text(&error))?;
    let github = (provider == ProviderKind::GitHub).then(|| muninn_sync::GitHubScope {
        owner: binding.github_owner.clone(),
        repo: binding.github_repo.clone(),
        branch: binding.github_branch.clone(),
        prefix: binding.github_prefix.clone(),
    });
    let drive = (provider == ProviderKind::GoogleDrive).then(|| muninn_sync::DriveScope {
        store: binding.drive_store.clone(),
    });
    let tailnet = (provider == ProviderKind::Tailscale).then(|| TailnetScope {
        role: if binding.tailnet_role == "host" {
            TailnetRole::Host {
                store_dir: muninn_sync::tailnet_store_dir(&sync_home, &binding_id),
            }
        } else {
            TailnetRole::Peer {
                host: binding.tailnet_host.clone(),
            }
        },
    });
    Ok(RunRequest {
        root,
        state_dir,
        binding: binding_id,
        provider,
        github,
        drive,
        tailnet,
        operation: OperationId::fresh(),
        protected: Default::default(),
        // There are no per-file choices in the app yet. Keep both versions
        // of a note edited on two devices so sync never stops on it: the
        // local one keeps the path, the remote one lands beside it as
        // `<name> (remote).md`, and the status names the copies.
        resolutions: Vec::new(),
        default_resolution: Some(Resolution::KeepBoth),
    })
}

/// The status line for a sync failure, in the UI's words.
///
/// [`muninn_sync::SyncError`]'s `Display` is the diagnostic rendering used by
/// logs and by the developer-facing variants below. The sentences a person
/// reads are the catalog's; each keeps the provider's `detail`, path or
/// status as written.
pub(crate) fn sync_error_text(error: &muninn_sync::SyncError) -> String {
    use muninn_sync::SyncError;
    match error {
        SyncError::Offline { detail } => sync_offline(detail),
        SyncError::Timeout { mutation: true } => t(TextKey::SyncErrorTimedOutAfterSend).to_owned(),
        SyncError::Timeout { mutation: false } => {
            t(TextKey::SyncErrorTimedOutBeforeResponse).to_owned()
        }
        SyncError::Cancelled => t(TextKey::SyncErrorCancelled).to_owned(),
        SyncError::RateLimited { retry_after_ms } => match retry_after_ms {
            Some(ms) => sync_rate_limited_after(*ms),
            None => t(TextKey::SyncErrorRateLimited).to_owned(),
        },
        SyncError::Server { status, detail } => sync_provider_error(*status, detail),
        SyncError::Auth { detail } => sync_authentication_needed(detail),
        SyncError::Permission { detail } => sync_permission_denied(detail),
        SyncError::Scope { detail } => sync_oauth_scope_rejected(detail),
        SyncError::NotFound { detail } => sync_remote_scope_not_found(detail),
        SyncError::ConflictRemote { detail } => sync_remote_changed(detail),
        SyncError::OutcomeUnknown { detail } => sync_outcome_unknown(detail),
        SyncError::ListingIncomplete { detail } => sync_listing_incomplete(detail),
        SyncError::Unsupported { path, detail } => sync_unsupported(path, detail),
        SyncError::Limit { detail } => sync_limit_exceeded(detail),
        SyncError::Credentials { detail } => sync_credentials_unavailable(detail),
        SyncError::LeaseBusy => t(TextKey::SyncErrorLeaseBusy).to_owned(),
        SyncError::DirtyBuffer { path } => sync_dirty_buffer(path),
        SyncError::LocalChanged { path } => sync_local_changed(path),
        SyncError::Config { detail } => sync_not_configured(detail),
        SyncError::Io { detail } => sync_file_error(detail),
        // Developer diagnostics: they name an internal invariant rather than
        // a person's next step, so they keep the diagnostic rendering.
        SyncError::Path { .. }
        | SyncError::Inventory { .. }
        | SyncError::Journal { .. }
        | SyncError::Protocol { .. }
        | SyncError::InjectedFault { .. } => error.to_string(),
    }
}

/// The success line both native surfaces show after one run.
pub(crate) fn succeeded_status(
    head: &str,
    exclusions: &[Exclusion],
    conflict_copies: &[RelativePath],
) -> String {
    let mut status = muninn_i18n::last_sync(head);
    if !exclusions.is_empty() {
        status.push(' ');
        status.push_str(&muninn_i18n::sync_excluded(exclusions.len()));
    }
    if !conflict_copies.is_empty() {
        let names: Vec<&str> = conflict_copies.iter().map(|path| path.as_str()).collect();
        status.push(' ');
        status.push_str(&muninn_i18n::sync_conflict_copies(&names.join(", ")));
    }
    status
}

/// The conflict-stop line both native surfaces show.
pub(crate) fn conflicts_status(conflicts: &[Conflict]) -> String {
    let names: Vec<&str> = conflicts
        .iter()
        .map(|conflict| conflict.path.as_str())
        .collect();
    muninn_i18n::sync_conflicts(conflicts.len(), &names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{remove_temp, temp_state};

    #[test]
    fn protected_paths_lists_dirty_open_buffers() {
        let (mut state, root) = temp_state("protected");
        assert!(protected_paths(&state).is_empty());
        let id = state.vault.resolve("Note").expect("Note");
        state.load_note(id, false);
        state.editor.replace_text("edited");
        assert!(state.dirty());
        assert!(protected_paths(&state).contains(&RelativePath::parse("Note.md").unwrap()));
        let saved = state.saved.clone();
        state.editor.replace_text(saved);
        assert!(protected_paths(&state).is_empty());
        remove_temp(&root);
    }

    #[test]
    fn protected_paths_lists_parked_drafts() {
        let (mut state, root) = temp_state("protected-parked");
        std::fs::write(
            root.join("Board.md"),
            include_str!("../../muninn-core/tests/fixtures/kanban/edit-board.md"),
        )
        .unwrap();
        state.reload(None);
        let board = state.vault.resolve("Board").expect("Board");
        let note = state.vault.resolve("Note").expect("Note");
        state.open_kanban(board);
        state.load_note(note, false);
        state.editor.replace_text("unsaved draft");
        state.conflict = Some(crate::ConflictState {
            note_id: note,
            expected: state.expected_disk,
            observed: None,
            reason: crate::ConflictReason::Modified,
        });
        state.load_note(board, false);
        assert!(state.has_parked_drafts());
        assert_eq!(state.parked_draft_rels(), vec!["Note.md".to_owned()]);
        assert!(!state.dirty(), "the parked draft is not the active buffer");
        assert!(
            protected_paths(&state).contains(&RelativePath::parse("Note.md").unwrap()),
            "parked drafts are protected from sync apply"
        );
        remove_temp(&root);
    }
}
