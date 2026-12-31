//! Desktop archive hooks: the import picker stays bound to the vault that
//! opened it even when a later launch switches vaults while it is open.

use std::time::{Duration, Instant};

use muninn_core::FsStore;
use muninn_core::testing::TempVault;
use muninn_i18n::{Key as TextKey, t};
use muninn_transfer::transfer;
use muninn_ui::{State, desktop_transfer, on_key, poll, view};
use rune::{Env, FileHandle, Runtime};

fn runtime(vault: &TempVault, tag: &str) -> Runtime<State> {
    let state = State::with_state_home(
        vault.path().to_path_buf(),
        muninn_core::testing::cleaned_up(vault.path().with_extension(format!("state-{tag}"))),
    );
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 2.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

#[test]
fn import_picker_stays_bound_to_the_vault_that_opened_it() {
    desktop_transfer::install();
    let source = TempVault::new(&[("Imported.md", "# Imported\n")]);
    let archive = transfer::export_zip(&FsStore::new(source.path())).expect("archive");
    let vault_a = TempVault::new(&[("A.md", "# A\n")]);
    let vault_b = TempVault::new(&[("B.md", "# B\n")]);
    let mut rt = runtime(&vault_a, "picker");

    rt.update(|s, tx| {
        assert!(s.import_vault(tx), "the desktop import hook opens a picker");
    });
    assert!(rt.file_dialog().is_some(), "the import picker is pending");

    rt.update(|s, _| {
        assert!(
            s.switch_vault(vault_b.path().to_path_buf()),
            "vault switched"
        );
    });
    assert_eq!(rt.state.vault.root, vault_b.path());

    rt.resolve_file_dialog_handle(Some(FileHandle::from_bytes("vault.zip", archive)))
        .expect("answer the picker");
    rt.frame(0.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while desktop_transfer::busy() {
        assert!(Instant::now() < deadline, "import worker did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    rt.frame(0.0);
    desktop_transfer::drain(&mut rt.state);
    assert!(
        !vault_b.path().join("Imported.md").exists(),
        "the archive must not land in vault B"
    );
    assert_eq!(
        rt.state.error.as_deref(),
        Some(t(TextKey::WebImportFailed)),
        "the stale archive is refused visibly"
    );
}
