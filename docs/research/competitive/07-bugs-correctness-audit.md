# 07 — Bugs, Correctness & Data-Integrity Audit

**Repository:** `/mnt/development/muninn` (branch `main`, HEAD `02e82ff`, workspace version `0.22.1`)
**Audit date:** 2026-12-30
**Scope:** repo-internal audit only; no app code, tests or config changed; no full build started.

---

## 1. Scope & method

I audited the shared app logic (`crates/muninn-ui`), vault/format core (`crates/muninn-core`), sync engine (`crates/muninn-sync`), graph layout (`crates/muninn-graph`), and platform/docs surfaces (Android, web, desktop distribution, `ARCHITECTURE.md`, `README.md`, `CHANGELOG.md`, `docs/`). I traced save/autosave/conflict/recovery/trash, per-note encryption, sync plan/apply, wikilink parse/rewrite, Kanban/Board preservation, frontmatter, i18n/a11y and platform paths.

Labels: **Verified** = directly supported by cited source/doc lines; **Inference** = consequence reasoned from verified code, not executed. Confidence is High/Medium/Low. External validation (three official references, 2026-12-30) is listed in §10; no competitor claims are made here.

---

## 2. Executive summary — top 10 issues/risks

1. **C-01 (Critical, Verified, High): Unsaved text can be dropped after a failed save or pending conflict.** `State::load_note` calls `flush()` without checking `dirty()`; `load_note_at` clears `conflict`; `take_editor` discards any parked snapshot whose text differs from disk (`state.rs:3202-3205, 3237-3262, 3307`). The same unchecked `flush()` appears in create/rename/move/delete/import paths. A conflicting buffer can be lost unless a recovery copy happened to persist.
2. **H-01 (High, Verified, High): Locked-note rollback mark is not raised on save or Keep mine.** `SessionKey::seal` increments `rev`, but `lock_revs.record` runs only on unlock and locked rename/move (`state.rs:5350-5387, 5676-5678, 6354-6393, 7288, 7725`). Saving rev 2 then restoring rev 1 passes unlock as `Same` vs recorded 1, contradicting `docs/per-note-encryption.md:216-223, 660-674`.
3. **H-02 (High, Verified, High): Shared UI/core flows bypass `VaultStore` via `std::fs`.** Note conflict Save copy/Load theirs, missing-note recovery, template insertion, New Kanban and Convert-to-Kanban use direct `std::fs`/`OpenOptions` (`state.rs:6198-6224, 6471, 6508, 8097-8108`; `kanban.rs:455-476, 483-491`). On web OPFS and Android SAF folder vaults these are logical paths (`docs/android.md:369-384`), so the flows fail; on native they also skip the atomic writer.
4. **H-03 (High, Verified, High): Unlocking a note is undone by any generic reload/refresh/rescan.** `Vault::open` rebuilds from disk envelopes with no overlay; `reload` and `refresh_index_only` discard `unlocked_source` while keeping `lock_sessions` (`state.rs:6574-6588, 6646-6690, 6843-6890`). Only locked rename/move call `restore_unlocked_after_reload` (`7329, 7347, 7745`). Renaming/creating/deleting another note, watcher reload or Refresh shows the lock page and drops tags/links/search for a note the session believes unlocked.
5. **H-04 (High, Verified, High): `refresh_index_only` keeps a stale positional `selected` id.** Note ids are vault indices (`ARCHITECTURE.md:178-179`), but `refresh_index_only` keeps `selected` after reopening (`state.rs:6574-6587`). Web sync calls it while dirty/conflicted (`web_sync.rs:1251-1257`); an earlier sorting add/delete makes `selected` name another note. `kanban_save_copy` works around this (`kanban_sync.rs:583-591`).
6. **M-01 (Medium, Verified, High): Several paths lose the atomic-write/fsync guarantee.** Conflict copy, missing-note restore and template use `fs::write` (`state.rs:6471, 6217, 8107`). `create_note_file`/`create_board_in` use `exists()` then replacing `write_atomic` (`vault.rs:1324-1365`), violating “never overwritten” (`1308-1311`) and the invariant in `ARCHITECTURE.md:315-319`.
7. **M-02 (Medium, Verified, High): Ambiguous path-qualified wikilinks resolve to the first candidate instead of missing.** Docs promise exact stem then a **unique** `/`-suffixed tail (`vault.rs:17-21, 640-653`; `ARCHITECTURE.md:325-333`), but `resolve` sorts matches and returns the first (`vault.rs:656-672`), mirrored by `resolve_in_old_layout` (`1106-1150`). Ambiguity is hidden from `--check` and folder-rename rewrites pick an arbitrary target.
8. **M-03 (Medium, Verified, High): Note/board creation is race-prone and note creation/move lack symlink containment.** `create_note_file`/`create_board_in` still overwrite under a race (`vault.rs:1324-1365`); contrast exclusive claim in `kanban.rs:451-477`. `create_note_file` and `move_note` do not call `require_inside` (`vault.rs:1324-1340, 1795-1821`), unlike board/folder/kanban helpers (`1371-1377, 1839-1852`).
9. **M-04 (Medium, Verified, High): Trash pruning can delete the just-deleted note, breaking Undo.** A note over the 100 MiB budget creates its slot, then `prune_trash` removes every slot including that new one (`vault.rs:1644-1674, 1709-1737`); UI still sets `trash_undo` (`state.rs:7431-7475`). README promises “a trash you can undo” (`README.md:70-71`).
10. **M-05 (Medium, Verified, High): Sync ignores dirty Board/Kanban and does not pause their autosave.** `sync_now` checks only `dirty()`/conflict (`sync_ui.rs:904-908`); import also checks `board_dirty()`/`kanban_dirty()` (`vault_transfer.rs:125-129`); `RunRequest.protected` is always empty (`sync_session.rs:97`). Only `save_now`/`watch_tick` check `sync_ui.phase.is_running()` (`state.rs:5313-5316, 6264-6268`); board/kanban autosave does not (`board_sync.rs:53-85`, `kanban_edit.rs:583-653`), contradicting `docs/sync-safety.md:17-18`.

Lower items: ASCII-only heading case fold, lock action writing during sync, watcher full walk cost, several stale docs, unwired RTL, and platform blockers (Android rotation #514, window geometry, Windows self-update, macOS signing, web Tailscale parity).

---

## 3. Issue register

| ID | Sev | Conf. | Area | Issue | Evidence (file:line) | Proposed fix | Effort |
|---|---|---|---|---|---|---|---|
| C-01 | Critical | High (V) | Save/conflict/nav | Unsaved buffer dropped on navigation/mutation after failed flush; conflict cleared | `state.rs:3202-3205, 3237-3262, 3307, 7076, 7431, 7562, 7817, 8076`; intended guards `6135-6138, 6319-6323, 2753-2757` | Refuse navigation/mutation while dirty after flush; retain per-note dirty buffer/conflict until resolved | M |
| H-01 | High | High (V) | Encryption | Rollback mark not raised on save/Keep mine | `state.rs:5350-5387, 5676-5678, 6354-6393`; `lock_session.rs:242-250`; docs `per-note-encryption.md:216-223, 660-674` | Record sealed revision after every locked write; test save→rollback | S/M |
| H-02 | High | High (V) | Store seam | Direct `std::fs` in shared flows breaks OPFS/SAF | `state.rs:6198-6224, 6471, 6508, 8097-8108`; `kanban.rs:455-476, 483-491`; seam `doc_sync.rs:75-99` | Route all through `VaultStore`/`doc_sync::read_text`; store exclusive create; `inside_vault` | M |
| H-03 | High | High (V) | Lock/reload | Unlocked overlay lost on reload/refresh/rescan; session key remains | `state.rs:6574-6588, 6646-6690, 6843-6890, 7329, 7347, 7745` | Snapshot/reinstall overlays after every reopen; clear stale sessions | M |
| H-04 | High | High (V) | Index/selection | `refresh_index_only` keeps stale positional `selected` | `state.rs:6574-6587`; `ARCHITECTURE.md:178-179`; caller `web_sync.rs:1251-1257`; workaround `kanban_sync.rs:583-591` | Rebind selection by path/rel after reopen | S/M |
| M-01 | Medium | High (V) | Atomic writes | `fs::write` paths non-atomic; note/board create race | `state.rs:6217, 6471, 8107`; `vault.rs:1335-1337, 1360-1362`; invariant `ARCHITECTURE.md:315-319` | Store atomic writer everywhere; exclusive create/claim | M |
| M-02 | Medium | High (V) | Wikilinks | Ambiguous `/` suffix picks first candidate | `vault.rs:17-21, 640-672, 1106-1150`; `ARCHITECTURE.md:325-333` | Return `None` unless exactly one suffix match; mirror old layout | S |
| M-03 | Medium | High (V) | Vault safety | Missing `require_inside` for note create/move; create race | `vault.rs:1324-1340, 1795-1821`; contrast `1371-1377, 1839-1852` | Add `require_inside`; store-level containment | S |
| M-04 | Medium | High (V) | Trash/undo | Prune may remove just-deleted slot; Undo target gone | `vault.rs:1644-1674, 1709-1737`; `state.rs:7431-7475`; `README.md:70-71` | Never prune newest/current slot; test over-budget undo | S |
| M-05 | Medium | High (V) | Sync safety | Dirty Board/Kanban not blocked; autosave not paused during apply; `protected` empty | `sync_ui.rs:904-908`; `vault_transfer.rs:125-129`; `sync_session.rs:97`; `state.rs:5314, 6266`; `board_sync.rs:53-85`; `kanban_edit.rs:583-653` | Block Sync Now on board/kanban dirty; populate protected; pause autosave while running | S/M |
| M-06 | Medium | High (V) | Lock/sync | Lock action writes during running sync batch | `state.rs:5313-5316, 5840-5878` | Refuse/defer lock while Running | S |
| M-07 | Medium | High (V) | Heading links | Non-ASCII heading deep links ASCII-case-sensitive | `wikilink.rs:145-153`; compare Unicode titles `vault.rs:2711-2740` | Compare lowercase Unicode; accented/CJK tests | S |
| L-01 | Low | High (V) | Doc drift | Windows sync “moved aside” claim false | `docs/sync-safety.md:12-16`; `apply.rs:267-301`; `store.rs:1112-1141` | Correct doc or implement explicit move-aside | S |
| L-02 | Low | High (V) | Doc drift | i18n says `set_locale` not called; Rune rev stale | `docs/i18n.md:337-340, 895, 915-918`; `state.rs:4425-4426, 4539-4546`; `ARCHITECTURE.md:162`; `Cargo.toml:67` | Reconcile with current pin/wiring | S |
| L-03 | Low | High (V) | Doc drift | Settings contract omits newer keys; atomic creation overclaim | `docs/compatibility.md:102-108`; `settings.rs:1180-1225`; `ARCHITECTURE.md:315-319` | Update named key list and invariant | S |
| L-04 | Low | Med (I) | Performance | Watcher full `vault.files()` walk every 1.5 s; linear search | `watch.rs:81-117`; `search.rs:54-84` | Cache image list; debounce/index search; benchmark 5k notes | M |
| L-05 | Low | High (V) | i18n/RTL | RTL layout unwired; no RTL pack | `state.rs:4539-4546`; `docs/i18n.md:826-836`; `docs/a11y-checklist.md` RTL | Wire `El::dir`/unmirrored canvases; add RTL pack/tests | L |
| L-06 | Low | High (V) | Platform | Rotation #514, window geometry blocked, Windows self-update, macOS unsigned, Android background/SAF limits, web Tailscale desktop-only | `docs/research/android/06-parity-status.md:35-36, 160-166`; `ARCHITECTURE.md:161-174`; `self_update.rs:39-40`; `docs/web.md:428-439`; `web_sync.rs:160` | Track upstream/fix or document decision; add 16 KB device test | L/X |
| L-07 | Low | High (V) | A11y | Spoken AT pass and checklist items unverified | `docs/a11y-checklist.md:8-14, 77-90` | Run Orca/VoiceOver/TalkBack listening pass | M |
| L-08 | Low | High (V) | Sync tests | No dedicated keep-both resolve regression for RenameRename/RenameDelete | `plan.rs:1040-1185`; `provider_tests.rs:2443-2520` | Add all-conflict-kind resolve cases | S |

---

## 4. Detailed analysis (Critical / High / Medium)

### C-01 — Unsaved text dropped after failed flush on navigation/mutation

**Trigger.** With a conflict pending (or IO failure), click another note: `load_note` flushes, ignores `dirty()`, stashes the dirty editor, loads the target; `load_note_at` clears `conflict` (`state.rs:3253, 3307`). Returning to the original calls `take_editor(&path, &source)`, which removes the snapshot and returns `None` when text≠disk (`3202-3205`), discarding edits unless the 0.2 s recovery debounce had already persisted a copy. Creating/renaming/moving/deleting notes or folders after the same failed flush also reloads/rewrites and discards the buffer (`7076, 7431, 7562, 7817, 8076`). Existing guards in restore/switch/watch (`6135-6138, 6319-6323, 2753-2757`) show the intended rule.

**Fix.** Add `flush_or_refuse()` used by `load_note`, history navigation, create/delete/rename/move/folder-rename, import/drop, board rename (`board_rename.rs:192`). Don’t clear a conflict on note swap; park dirty buffers with a dirty flag and restore them even when disk changed. If refusal blocks navigation, surface why while keeping the conflict bar.

**Tests.** Conflict/IO-failure + navigate away/return, create note, delete/rename other note → buffer must survive or action must refuse; recovery disabled variant proves no reliance on `.txt`.

### H-01 — Rollback high-water mark stale after saves

**Trigger.** Lock rev 1 → unlock records 1 → edit/save seals rev 2 but no `lock_revs.record` (`state.rs:5355-5387`; only unlock `5676-5678` and rename/move `7288, 7725`). Restart, restore rev 1: `compare` sees recorded 1 vs rev 1 → `Same` (`lock_session.rs:293-300`), so old envelope opens. Same gap in locked `resolve_conflict_keep_mine` (`6354-6393`).

**Impact.** Anti-rollback guarantee fails after the most common operation (save); AES-GCM envelope protection itself remains intact.

**Fix.** Return the session revision from `seal_for_write` (or read `SessionKey::rev`) and call `lock_revs.record(rel, rev)` after every successful sealed write/keep-mine, before releasing the session; log/persist failure, keep in-memory mark.

**Tests.** Save-sealed note then fresh `State` → write rev 1 back → unlock must return `Rollback { found:1, recorded:2 }`; repeat via Keep mine; check persisted JSON.

### H-02 — Shared flows bypass `VaultStore` with `std::fs`

**Trigger (web OPFS / Android SAF folder vault; logical root):**
- Save copy creates copy via store then `fs::write(&path, mine)` (`state.rs:6463-6472`): fails, leaving an empty `# Title` copy and conflict.
- Load theirs uses `fs::read_to_string` (`6508`): fails, conflict remains.
- Missing-note recovery uses `fs::create_dir_all`/`fs::write` (`6210-6218`): fails; also only `safe_rel`, no `inside_vault`, so a tampered sidecar could follow a symlink on native.
- Template insertion uses `fs::read_to_string`/`fs::write` (`8097-8108`): template fails/omitted.
- New Kanban uses `OpenOptions::create_new` + `fs::remove_file` (`kanban.rs:455-476`): fails.
- Convert-to-Kanban checks disk via `fs::read_to_string` (`kanban.rs:483-491`): fails.
- `kanban_written` calls `load_disk_into_editor` and ignores the error (`kanban_edit.rs:667-670`), leaving the Write editor stale on web/SAF after a Kanban save.

**Fix.** Use `doc_sync::read_text` / `vault.store().read_to_string` for reads and `store.write_atomic` for writes; add a store exclusive-create primitive for New Kanban/notes/boards; add `inside_vault` to restore; update `kanban_written`. On conflict Save copy, write the intended body through the store in one atomic step.

**Tests.** Same flows over `MemoryStore` and SAF in-memory backend; symlinked-folder recovery refusal; verify empty copy is never orphaned on failure.

### H-03 — Unlocked locked-note overlay lost on reload/refresh/rescan

**Trigger.** Unlock `Secret`, then rename/create/delete another note, use Refresh, finish an import, or let the watcher reload on an external change. `reload()`/`refresh_index_only()` call `Vault::open` (fresh notes from envelopes, no `unlocked_source`) and never restore overlays (`state.rs:6574-6588, 6646-6690`); `install_scanned_vault` resets editors/selection/conflict but leaves `lock_sessions` (`6843-6910`). Only locked rename/move call `restore_unlocked_after_reload` (`7329, 7347-7356, 7745`). The view then shows the lock page (`view.rs:3976`) while `is_note_unlocked()` still returns true.

**Fix.** Before reopening, snapshot `(rel, plaintext)` for unlocked notes; after open call `Vault::set_unlocked_source` for surviving rels and drop sessions for missing ones. Centralize in one `reopen_vault_and_rebind` hook.

**Tests.** Unlock, rename another note / create note / `reload` / rescan → `readable_source()` Some, plaintext editor, tags/links/search present, session consistent.

### H-04 — `refresh_index_only` leaves stale positional selection

**Trigger.** Web sync ends while dirty/conflicted (`web_sync.rs:1251-1257`). A remote add/delete changes sorted ids; `refresh_index_only` replaces `self.vault` but not `self.selected`/editor (`state.rs:6578-6586`). Subsequent saves/conflicts address the wrong id. `kanban_save_copy` recomputes selection explicitly (`kanban_sync.rs:583-591`).

**Fix.** Remap `selected` by `selected_path`/rel in every reopen path; clear if gone. Extract shared `reopen_vault_and_rebind` with H-03.

**Tests.** Selected dirty `B.md`; add earlier-sorting `A.md`; call refresh; assert selected resolves to `B.md`; save writes `B.md`.

### M-01 — Atomic-write invariant broken on copy/recovery/template/create

`fs::write` at `state.rs:6217, 6471, 8107` is non-atomic (no temp/fsync/rename) and bypasses stores. `create_note_file`/`create_board_in` check `exists()` then `write_atomic` (`vault.rs:1324-1365`), so a racing file can be overwritten despite the “never overwritten” doc (`1308-1311`) and invariant (`ARCHITECTURE.md:315-319`). Fix with store atomic writes and exclusive create; test concurrent creation and interrupted writes.

### M-02 — Ambiguous suffix wikilink resolves arbitrarily

`resolve` collects all stems ending `/{target}`, sorts and returns the first (`vault.rs:656-672`); `resolve_in_old_layout` copies this (`1106-1150`). Docs require uniqueness (`vault.rs:18-20, 640-642`; `ARCHITECTURE.md:325-333`). Result: arbitrary link target in preview/graph/rewrite, clean `--check`. Fix: return `None` when `candidates.len() != 1` in both resolvers; test two notes at `one/shared/note.md` and `two/shared/note.md` with `[[shared/note]]`.

### M-03 — Symlink containment gaps in note create/move

`create_note_file` and `move_note` skip `require_inside` (`vault.rs:1324-1340, 1795-1821`), unlike board/folder/kanban paths (`1371-1377, 1839-1852, 1895-1905`). A folder replaced by an out-of-vault symlink can redirect new-note/import/template/move writes. Fix: check `require_inside` before create/move and after `create_dir_all`; add symlink tests.

### M-04 — Trash budget can delete the just-deleted note and Undo

`delete_note_to_trash` prunes immediately after moving (`vault.rs:1665-1674`); `prune_trash` removes oldest slots until within 500 files/100 MiB, including the new slot if it alone exceeds 100 MiB (`1724-1737`). UI still sets `trash_undo` (`state.rs:7457-7475`), so Undo reports “no longer in trash”. Fix: never prune the just-created slot; prune older slots only; keep an over-budget newest slot until next delete/Empty trash. Test over-budget delete + undo.

### M-05 — Sync does not guard dirty Board/Kanban or pause their autosave

`sync_now` only blocks editor `dirty()`/conflict (`sync_ui.rs:904-908`), unlike import (`vault_transfer.rs:125-129`); `protected` is empty (`sync_session.rs:97`). Only `save_now`/`watch_tick` check running phase (`state.rs:5313-5316, 6264-6268`), not `board_autosave_tick`/`save_kanban`/`apply_lock_note` (`board_sync.rs:53-85`; `kanban_edit.rs:583-653`; `state.rs:5840`). This contradicts `docs/sync-safety.md:17-18` and can race sync apply. Fix: block Sync Now on `board_dirty()`/`kanban_dirty()`; populate protected paths; gate all autosave/lock writes on sync running; test with phase Running.

### M-06 — Lock action writes during a running sync batch

`apply_lock_note` calls `flush()` then proceeds to `write_note_if_unmodified` even when sync is Running (`state.rs:5837-5878`; guard only in `save_now` `5313-5316`). Fix: refuse/defer while Running. Test lock during Running phase.

### M-07 — Non-ASCII heading links use ASCII-only case matching

`heading_offset` uses `eq_ignore_ascii_case` (`wikilink.rs:145-153`), unlike Unicode title resolution (`vault.rs:2711-2740`). `[[Note#café]]` misses `## Café`/`## CAFÉ` on non-ASCII case changes. Fix Unicode lowercase comparison; add accented/CJK tests.

---

## 5. Incomplete features / known limitations worth fixing

- **Per-note encryption v1** (`docs/per-note-encryption.md:536-560`, `README.md:324-328`): Kanban closed; links inside unlocked locked notes not rewritten on other renames; no recovery key; rollback mark local/not synced (and stale after saves, H-01); conflict copies keep old `note=` id and fail `WrongNote` until renamed back (a re-seal-on-conflict with `SessionKey::seal_as` would remove this sharp edge); Save copy refused; crash recovery suppressed so unsaved edits rely on autosave; password normalization/remember-device deferred.
- **Frontmatter reader** (`docs/compatibility.md:52-59`; `frontmatter.rs:1-17`): deliberately flat/read-only; nested maps ignored, no write path; nested YAML values appear missing in UI.
- **Kanban limits**: archive checkbox reads modifiers one frame late (`kanban_archive.rs:17-20`); selection by content can move to a twin for duplicate text without block id (`kanban_edit.rs:58-61`); open format points include new-file blank-line layout unconfirmed against Obsidian (`docs/kanban-format.md:421`).
- **Android SAF folder vault** (`docs/android.md:369-412`): no atomic replace (in-place write), no inode identity, no reliable mtime/change notify (watcher empty; explicit Refresh), copy+delete cross-folder moves non-transactional, no content observer, no sync, no cross-app locking; legacy board migration best effort. H-02 turns some degradation into outright failures.
- **Android platform** (`docs/research/android/06-parity-status.md`): rotation #514 leaves blank window on Pixel 10/Android 17; landscape, on-device 200% text, TalkBack/Scanner, force-stop/resume and 16 KB device tests pending; background sync/biometrics deferred; app-private vault hidden from other editors.
- **Desktop/platform**: window geometry blocked on Rune getter (`ARCHITECTURE.md:161-174`); Windows self-update `Unsupported` (`self_update.rs:39-40`; `docs/windows-distribution.md:35`); macOS binaries unsigned/unnotarized (README Gatekeeper note); autostart Linux/Windows only (`autostart.rs:1-29`); web Tailscale desktop-only (`web_sync.rs:160`; `docs/web.md:428-439`).
- **Web**: OPFS mirror-to-durable flush window; §10 Tailscale decision text still called “open” though code refuses it; PWA offline/eviction checks manual.
- **i18n/RTL**: five LTR packs ship; `apply_language` wires `set_locale`/`set_direction` (`state.rs:4539-4546`), but no `El::dir` wiring exists, so RTL mirroring is unimplemented.
- **A11y**: headless roles/names/contrast tests exist; no spoken Orca/VoiceOver/Narrator pass; bare-URL labels limited upstream (`docs/a11y-checklist.md:77-90`).

---

## 6. Technical debt / maintainability risks

- **Giant modules + scattered invariants.** `state.rs` (9,030 lines) and `view.rs` (9,702) concentrate too much state. `flush()` appears at 13 sites (`state.rs:2753, 3253, 3522, 5840, 6135, 6319, 6598, 7076, 7431, 7562, 7817, 8076, 8381`) with guards in only some. C-01/H-03/H-04 are symptoms; a session/reopen module with explicit save-or-refuse/reopen-and-rebind/dirty-buffer invariants would prevent recurrence.
- **Store seam not enforced.** `VaultStore` exists to abstract hosts (`store.rs:1-40, 168-265`), yet `state.rs`/`kanban.rs` import `std::fs` unconditionally. `doc_sync::read_text` shows the right pattern (`75-99`) but `load_disk_into_editor` ignores it. Add a shared-crate lint/module boundary for `std::fs` and require logical-store tests for every new flow.
- **Recovery masks loss.** Recovery persists only after 0.2 s idle (`ARCHITECTURE.md:118-127`), so C-01 can lose edits before any copy exists; conflict tests (`tests/conflict.rs`) only use FsStore and don’t navigate away.
- **Coverage holes.** No tests for C-01, H-01 save rollback, H-02 logical-store flows, H-03 overlay reload, H-04 selection remap, M-02 ambiguity, M-04 over-budget undo, M-05 sync/dirty-board, 16 KB/rotation. `store_conformance.rs` covers create/write/rename/move/trash/restore/case/guarded-write/budget but not Kanban create/convert, conflict copy or recovery.
- **Watcher cost.** `watch::snapshot` builds note/folder metadata and then calls `vault.files()` (`watch.rs:81-117`), walking every directory every 1.5 s for images despite docs claiming ~2,000 stats and no walk (`watch.rs:8-12`). Cache the image list or fold image metadata into folder diffs.
- **Search cost.** `Vault::search` lowercases/scans every note body per call (`search.rs:54-84`); acceptable for small vaults, but large vaults/image-OCR need debouncing or caching.
- **Docs drift** (see §7): invariants are stated more strongly than code enforces.

---

## 7. Doc/code inconsistencies and stale claims

1. **Rune rev:** `ARCHITECTURE.md:162` cites `b39c24f`; `Cargo.toml:67` pins `f3e914e…` and `RUNE_REV` is `"f3e914e"` (`state.rs:552`). Re-verify the window-geometry analysis at the current pin or mark it historical.
2. **Windows sync model:** `docs/sync-safety.md:12-16` claims the old file is moved aside first; implementation only calls `store.write_atomic` (`apply.rs:267-301`, `store.rs:1112-1141`), i.e. `std::fs::rename` replacing the destination where supported (§10). No move-aside stage exists.
3. **i18n self-contradiction:** `docs/i18n.md:12-16, 689-694` says `set_locale` is wired; `895, 915-918` still list it as not yet called. `state.rs:4425-4426` comment says the pinned revision lacks `set_locale`, directly above the call at `4539`. `docs/i18n.md:337-342` says no direction handling while §4.1/§6.3 describe Rune support; clarify “Rune has it, app views don’t wire it yet”.
4. **Atomic creation overclaim:** `ARCHITECTURE.md:315-319` promises temp+fsync+rename for every creation; conflict copy/template/recovery use `fs::write` (`state.rs:6217, 6471, 8107`), New Kanban uses exclusive create then atomic write (`kanban.rs:465-468`), and note/board create can overwrite after check (`vault.rs:1335-1337, 1360-1362`).
5. **Settings contract list stale:** `docs/compatibility.md:102-108` omits persisted user keys `accent`, `density`, `properties_visibility`, `insert_dates`, `tray_icon`, `close_to_tray`, `auto_start`, `show_shortcut`, `recognize_text_in_images` (`settings.rs:1180-1225`). Document them or declare non-contract.
6. **Watcher wording:** `ARCHITECTURE.md:128-130` still describes `fs::metadata`; code uses `VaultStore` (`watch.rs:14-30`) and also walks all files for images (`watch.rs:107`).
7. **Web Tailscale:** `docs/web.md:428-439` calls the decision open and says “before first web release”, while `web_sync.rs:12, 160` and `docs/web.md:295` implement it as desktop-only/refused. Record the decision as made.
8. **Trash promise:** `README.md:70-71` says trash is undoable, but M-04 can prune the new file immediately. Either protect the newest slot or qualify the statement.
9. **Per-note-encryption integration prose:** `docs/per-note-encryption.md:325-326` still says “Nothing below is implemented in this slice except the envelope itself”, contradicting the status at the top and landed sections; clean up historical slice text.

---

## 8. Recommended fix order

**Next release:** C-01; H-01; H-02 + M-01; H-03 + H-04; M-02; M-03; M-04; M-05 + M-06; M-07.

**30–90 days:** add the regression tests in §9; make logical-store flows part of conformance; update docs in §7; fix Kanban archive modifier timing; add locked conflict-copy `seal_as` recovery; reduce watcher/search cost; run 16 KB emulator/device + Android manual gates.

**90–180 days:** platform work (Rune window geometry getter, Android rotation #514, Windows packaging/self-update policy, macOS signing/notarization/app bundle, Android background sync, web Tailscale decision/relay); wire RTL and add an RTL pack; spoken AT pass; split `state.rs`/`view.rs` around session/reopen hooks and add a `std::fs` boundary lint.

---

## 9. Verification plan

**Tests to add:**
- `muninn-ui/tests/conflict.rs`: dirty buffer + conflict/IO failure → navigate, create, rename other, delete other; assert buffer preserved or refusal; conflict remains. Save copy/Load theirs via `MemoryStore`.
- `lock_session.rs`/`lock_rename.rs`: save-sealed note raises mark; rollback refused after save; unlock → reload/rename-other/rescan retains overlay/tags/links; Keep mine raises mark.
- `recovery_watch.rs`: missing-note restore via `MemoryStore`; symlink-out-of-vault refusal; template via store.
- `muninn-core` + `muninn-saf`: New Kanban, Convert-to-Kanban, conflict copy, template, create race/exclusive claim, symlink containment for create/move, ambiguous suffix resolve, over-budget trash keeps newest slot.
- `muninn-ui`: `refresh_index_only` selection remap; sync_now refuses dirty Board/Kanban; board/kanban autosave no write while Running; lock refused while Running; Unicode heading case.
- `muninn-sync/plan.rs`: keep-both resolve for every `ConflictKind` (including RenameRename/RenameDelete).

**Commands once fixed (not run during audit):**

```sh
cargo test -p muninn-core
cargo test -p muninn-ui --test conflict --test lock_session --test lock_rename --test recovery_watch --test kanban_sync --test kanban_open
cargo test -p muninn-saf
cargo test -p muninn-sync
cargo run -p xtask -- wasm-check
cargo test -p muninn-android
```

Manual/device: Android rotation/16 KB/page-size, SAF conflict copy/New Kanban/template/recovery, pause/stop flush, TalkBack/200%; web OPFS conflict flows, wasm check, Tailscale refusal; macOS Gatekeeper/self-update; Windows Store/unpackaged launch.

---

## 10. Evidence / source list

**Internal source:** `crates/muninn-ui/src/{state,lock_session,recovery,poll,sync_ui,sync_session,vault_transfer,web_sync,android_sync,kanban*,board*,doc_sync,watch,settings,view}.rs`; `crates/muninn-core/src/{vault,store,kanban,note_lock,note,wikilink,frontmatter,search,tags,preview}.rs`, `core/src/kanban/{parse,archive,edit}.rs`; `crates/muninn-sync/src/{plan,apply,engine,inventory,limits,fsutil}.rs`; `crates/muninn-graph/src/layout.rs`; `crates/muninn-android/AndroidManifest.xml`, `scripts/android-build.sh`, `crates/muninn-web/src/{lib,opfs,store}.rs`; tests `crates/muninn-ui/tests/{conflict,safety,lock_session,lock_rename,kanban_sync,recovery_watch,kanban_open}.rs`, `core/src/store_conformance.rs`, `sync/src/provider_tests.rs`.

**Docs:** `README.md`, `ARCHITECTURE.md`, `CHANGELOG.md` (0.22.1), `docs/{compatibility,sync-safety,sync-architecture,per-note-encryption,kanban-format,a11y-checklist,i18n,android,windows-distribution,web}.md`, `docs/research/android/06-parity-status.md`.

**External validation (fetched 2026-12-30):**
- Google Play target API: new apps/updates must target Android 16 (API 36) from 2026-08-31 (extension to 2026-11-01 possible) — <https://developer.android.com/google/play/requirements/target-sdk>. Manifest declares `minSdkVersion=26`, `targetSdkVersion=36` (`AndroidManifest.xml:15-16`), currently compliant; Play Console acceptance not proven.
- 16 KB page sizes: apps targeting API 35+ must support 16 KB on 64-bit; update block from 2027-02-01 — <https://developer.android.com/guide/practices/page-sizes>. `scripts/android-build.sh:137-152, 465-471` enforces NDK r28+/build-tools 35+/`zipalign -P 16`; no 16 KB emulator/device run recorded.
- Rust `std::fs::rename`: replaces destination when it exists; Windows uses `MoveFileExW` with `SetFileInformationByHandle` fallback — <https://doc.rust-lang.org/std/fs/fn.rename.html>. Supports L-01 (no separate move-aside implementation).

**Method note:** Verified claims are reproducible from the cited lines; Inferences depend on runtime interaction not executed here. Only this report file was written.
