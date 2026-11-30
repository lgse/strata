// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use strata_components::{
    collection::element::{LABEL, row_key},
    contract::EntryId,
};
use strata_core::model::Location;
use strata_fs::services::{
    CompressRequest, CreateDirectoryRequest, CreateFileRequest, DeleteRequest, ExtractRequest,
    LoadHandle, OperationEvent, OperationProvider, PasteRequest, PlaceEntryRequest, RecoverRequest,
    RenameRequest, RestoreRequest, UndoCopyRequest, UndoMergeRequest, UndoMoveRequest,
    UndoRenameRequest,
};

use super::{press, replace_field};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, folder_of, hosted_after},
};

const MODULE: &str = "rename::tests::optimistic";

type Emit = Rc<dyn Fn(OperationEvent)>;

#[derive(Default)]
struct HeldRenames {
    renames: RefCell<Vec<(RenameRequest, Emit)>>,
    placed: RefCell<Vec<(PlaceEntryRequest, Emit)>>,
}

impl HeldRenames {
    fn rename_count(&self) -> usize {
        self.renames.borrow().len()
    }

    fn placed_count(&self) -> usize {
        self.placed.borrow().len()
    }

    fn emit_completed_only(&self) -> (std::path::PathBuf, std::path::PathBuf) {
        let (request, emit) = self
            .renames
            .borrow_mut()
            .pop()
            .expect("a held rename request");
        let from = request
            .entry
            .location
            .native_path()
            .expect("local rename source")
            .to_path_buf();
        let to = from
            .parent()
            .expect("source parent")
            .join(&request.new_name);
        emit(OperationEvent::Renamed {
            request_id: request.id,
        });
        (from, to)
    }

    fn fail_last(&self, message: &str) {
        let (request, emit) = self
            .renames
            .borrow_mut()
            .pop()
            .expect("a held rename request");
        emit(OperationEvent::Failed {
            request_id: request.id,
            message: message.to_owned(),
            password_failure: None,
        });
    }
}

macro_rules! unexpected_operation {
    ($($method:ident: $request:ty),* $(,)?) => {
        $(fn $method(&self, _: $request, _: Emit) -> LoadHandle {
            unreachable!(concat!("unexpected operation ", stringify!($method)))
        })*
    };
}

impl OperationProvider for HeldRenames {
    fn rename(&self, request: RenameRequest, emit: Emit) -> LoadHandle {
        self.renames.borrow_mut().push((request, emit));
        LoadHandle::new(|| {})
    }

    fn place_entry(&self, request: PlaceEntryRequest, emit: Emit) -> LoadHandle {
        self.placed.borrow_mut().push((request, emit));
        LoadHandle::new(|| {})
    }

    unexpected_operation!(
        create_directory: CreateDirectoryRequest,
        create_file: CreateFileRequest,
        delete: DeleteRequest,
        paste: PasteRequest,
        undo_move: UndoMoveRequest,
        undo_rename: UndoRenameRequest,
        undo_copy: UndoCopyRequest,
        undo_merge: UndoMergeRequest,
        restore: RestoreRequest,
        recover: RecoverRequest,
        compress: CompressRequest,
        extract: ExtractRequest,
    );
}

fn rendered_label(host: &Offscreen, id: EntryId) -> Option<String> {
    let row = format!("/{}/", row_key(id));
    host.elements().into_iter().find_map(|el| {
        (!el.exiting
            && el.key.as_deref() == Some(LABEL)
            && el.path.contains(&row)
            && !el.path.ends_with("/path/label")
            && !el.path.ends_with("/detail/label"))
        .then_some(el.text)
        .flatten()
    })
}

fn with_mode(
    test: &str,
    mode: &str,
    run: impl FnOnce(Offscreen, Rc<HeldRenames>, &Path) + 'static,
) {
    let folder = folder_of(&["alpha.txt", "beta.txt"]);
    let path = folder.path().to_owned();
    let saved = format!("mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"{mode}\"\n");
    hosted_after(
        MODULE,
        test,
        move || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("settings dir")).expect("create settings");
            std::fs::write(file, saved).expect("write settings");
        },
        move |mut host| {
            let _keep_dir = folder;
            let ops = Rc::new(HeldRenames::default());
            host.app().browser().set_operation_provider(ops.clone());
            host.app().open(Location::local(&path));
            let listed = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 2)
            });
            assert!(listed, "folder did not list in {mode}");
            while host.turn() {}
            run(host, ops, &path);
        },
    );
}

fn begin_rename_on_first_row(host: &mut Offscreen, typed: &str) {
    press(host, Key::Home, Mods::default());
    press(host, Key::Function(2), Mods::default());
    assert!(
        host.run_until(PATIENCE, |host| host.app().rename.state.is_open()),
        "rename editor did not open"
    );
    while host.turn() {}
    replace_field(host, typed);
    press(host, Key::Enter, Mods::default());
    assert!(
        !host.app().rename.state.is_open(),
        "rename editor did not close on Enter"
    );
}

fn assert_optimistic_commit_and_refresh(mode: &'static str) {
    let name = format!("plain_rename_displays_optimistically_and_clears_after_refresh_in_{mode}");
    with_mode(&name, mode, move |mut host, ops, path| {
        let old_location = Location::local(path.join("alpha.txt"));
        let new_location = Location::local(path.join("renamed.txt"));
        let sibling_location = Location::local(path.join("beta.txt"));
        let old_id = shell::id_of(host.app(), &old_location);
        let sibling_id = shell::id_of(host.app(), &sibling_location);

        assert_eq!(rendered_label(&host, old_id).as_deref(), Some("alpha.txt"));
        begin_rename_on_first_row(&mut host, "renamed.txt");

        assert_eq!(ops.rename_count(), 1, "rename must be held in flight");
        assert_eq!(
            rendered_label(&host, old_id).as_deref(),
            Some("renamed.txt"),
            "row must display the submitted name optimistically before completion in {mode}"
        );
        assert_eq!(
            rendered_label(&host, sibling_id).as_deref(),
            Some("beta.txt"),
            "other rows must remain unaffected in {mode}"
        );
        assert_eq!(
            crate::rename::pending_name(host.app(), old_id),
            Some("renamed.txt")
        );

        // Even after Answer::Completed arrives, the optimistic label stays up until
        // the directory listing actually replaces the old entry.
        let (from, to) = ops.emit_completed_only();
        while host.turn() {}
        assert_eq!(
            rendered_label(&host, old_id).as_deref(),
            Some("renamed.txt"),
            "row must not flicker back to the old name between completion and listing refresh in {mode}"
        );
        assert_eq!(
            crate::rename::pending_name(host.app(), old_id),
            Some("renamed.txt")
        );

        std::fs::rename(&from, &to).expect("apply rename on disk");
        let new_id = shell::id_of(host.app(), &new_location);
        let refreshed = host.run_until(PATIENCE, |host| {
            rendered_label(host, new_id).as_deref() == Some("renamed.txt")
                && crate::rename::pending_name(host.app(), old_id).is_none()
        });
        assert!(
            refreshed,
            "renamed row must stay rendered and clear its pending override after refresh in {mode}"
        );

        // Recreating a file at the old path must render its real name with no stale override.
        std::fs::write(path.join("alpha.txt"), "recreated").expect("recreate old file");
        let recreated = host.run_until(PATIENCE, |host| {
            rendered_label(host, old_id).as_deref() == Some("alpha.txt")
        });
        assert!(
            recreated,
            "recreating the original filename must not inherit a stale optimistic override in {mode}"
        );
    });
}

fn assert_failed_rename_reverts(mode: &'static str) {
    let name = format!("failed_rename_reverts_optimistic_label_in_{mode}");
    with_mode(&name, mode, move |mut host, ops, path| {
        let old_location = Location::local(path.join("alpha.txt"));
        let old_id = shell::id_of(host.app(), &old_location);

        begin_rename_on_first_row(&mut host, "blocked.txt");
        assert_eq!(ops.rename_count(), 1);
        assert_eq!(
            rendered_label(&host, old_id).as_deref(),
            Some("blocked.txt"),
            "row must show optimistic name while in flight in {mode}"
        );

        ops.fail_last("Permission denied");
        let reverted = host.run_until(PATIENCE, |host| {
            rendered_label(host, old_id).as_deref() == Some("alpha.txt")
                && crate::rename::pending_name(host.app(), old_id).is_none()
        });
        assert!(
            reverted,
            "failed rename must revert cleanly to the original filename in {mode}"
        );
    });
}

#[test]
fn plain_rename_displays_optimistically_and_clears_after_refresh_in_columns() {
    assert_optimistic_commit_and_refresh("columns");
}

#[test]
fn plain_rename_displays_optimistically_and_clears_after_refresh_in_list() {
    assert_optimistic_commit_and_refresh("list");
}

#[test]
fn plain_rename_displays_optimistically_and_clears_after_refresh_in_icons() {
    assert_optimistic_commit_and_refresh("icons");
}

#[test]
fn failed_rename_reverts_optimistic_label_in_columns() {
    assert_failed_rename_reverts("columns");
}

#[test]
fn failed_rename_reverts_optimistic_label_in_list() {
    assert_failed_rename_reverts("list");
}

#[test]
fn failed_rename_reverts_optimistic_label_in_icons() {
    assert_failed_rename_reverts("icons");
}

#[test]
fn filtered_results_display_optimistic_rename_and_revert_on_failure() {
    with_mode(
        "filtered_results_display_optimistic_rename_and_revert_on_failure",
        "list",
        |mut host, ops, path| {
            let old_location = Location::local(path.join("alpha.txt"));
            let old_id = shell::id_of(host.app(), &old_location);

            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Text("f".to_owned()), ctrl);
            for ch in "alpha".chars() {
                host.runtime().key(KeyEvent {
                    key: Key::Text(ch.to_string()),
                    mods: Mods::default(),
                });
            }
            while host.turn() {}
            let shown = host.run_until(PATIENCE, |host| {
                rendered_label(host, old_id).as_deref() == Some("alpha.txt")
            });
            assert!(shown, "filtered entry must render");

            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Function(2), Mods::default());
            assert!(
                host.run_until(PATIENCE, |host| host.app().rename.state.is_open()),
                "rename editor did not open on filtered entry"
            );
            while host.turn() {}
            replace_field(&mut host, "alpha-next.txt");
            press(&mut host, Key::Enter, Mods::default());

            assert_eq!(ops.rename_count(), 1);
            assert_eq!(
                rendered_label(&host, old_id).as_deref(),
                Some("alpha-next.txt"),
                "filtered row must display the submitted name optimistically"
            );

            ops.fail_last("Target exists");
            let reverted = host.run_until(PATIENCE, |host| {
                rendered_label(host, old_id).as_deref() == Some("alpha.txt")
                    && crate::rename::pending_name(host.app(), old_id).is_none()
            });
            assert!(
                reverted,
                "failed rename in filtered view must revert cleanly"
            );
        },
    );
}

#[test]
fn typed_path_move_skips_optimistic_label_and_navigation_clears_pending() {
    with_mode(
        "typed_path_move_skips_optimistic_label_and_navigation_clears_pending",
        "columns",
        |mut host, ops, path| {
            let old_location = Location::local(path.join("alpha.txt"));
            let old_id = shell::id_of(host.app(), &old_location);

            // Cross-directory typed-path move must not override the row's label.
            begin_rename_on_first_row(&mut host, "sub/alpha.txt");
            assert_eq!(ops.placed_count(), 1);
            assert_eq!(
                rendered_label(&host, old_id).as_deref(),
                Some("alpha.txt"),
                "typed-path move must keep the original row label until moved"
            );
            assert_eq!(crate::rename::pending_name(host.app(), old_id), None);

            // Abandoning the held placement via a fresh plain rename sets the optimistic label,
            // and navigating away to another folder clears it cleanly.
            let entry = host.app().browser().entry_at(0, 0).expect("first entry");
            host.runtime().update(|app, _| {
                crate::rename::start_typed_rename(app, 0, entry, "moving.txt".to_owned());
            });
            while host.turn() {}
            assert_eq!(ops.rename_count(), 1);
            assert_eq!(
                rendered_label(&host, old_id).as_deref(),
                Some("moving.txt"),
                "plain rename must display optimistically"
            );

            let other = folder_of(&["other.txt"]);
            host.app().open(Location::local(other.path()));
            let navigated = host.run_until(PATIENCE, |host| {
                host.app().browser().location_at(0) == Some(Location::local(other.path()))
                    && crate::rename::pending_name(host.app(), old_id).is_none()
            });
            assert!(
                navigated,
                "navigating away must clear the optimistic rename override"
            );
        },
    );
}

#[test]
fn abandoned_rename_reverts_optimistic_label() {
    with_mode(
        "abandoned_rename_reverts_optimistic_label",
        "columns",
        |mut host, ops, path| {
            let alpha_location = Location::local(path.join("alpha.txt"));
            let beta_location = Location::local(path.join("beta.txt"));
            let alpha_id = shell::id_of(host.app(), &alpha_location);
            let beta_id = shell::id_of(host.app(), &beta_location);

            begin_rename_on_first_row(&mut host, "alpha-new.txt");
            assert_eq!(ops.rename_count(), 1);
            assert_eq!(
                rendered_label(&host, alpha_id).as_deref(),
                Some("alpha-new.txt")
            );

            // Starting a second rename supersedes and abandons the first operation.
            let beta_entry = host
                .app()
                .browser()
                .with_column_entries(0, |entries| {
                    entries
                        .iter()
                        .find(|entry| entry.display_name == "beta.txt")
                        .cloned()
                })
                .flatten()
                .expect("beta entry");
            host.runtime().update(|app, _| {
                crate::rename::start_typed_rename(app, 0, beta_entry, "beta-new.txt".to_owned());
            });
            while host.turn() {}

            assert_eq!(ops.rename_count(), 2);
            assert_eq!(
                rendered_label(&host, alpha_id).as_deref(),
                Some("alpha.txt"),
                "superseded rename must revert to its original label"
            );
            assert_eq!(
                rendered_label(&host, beta_id).as_deref(),
                Some("beta-new.txt"),
                "new rename must show its own optimistic label"
            );
        },
    );
}
