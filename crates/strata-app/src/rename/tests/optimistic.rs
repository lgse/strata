// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Key, Mods};
use strata_components::{
    collection::element::{LABEL, row_key},
    contract::EntryId,
};
use strata_core::model::{FileEntry, Location};
use strata_fs::{services::OperationEvent, test_support::operations::HeldOperations};

use super::{press, replace_field, type_into_field};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, folder_of, hosted},
};

const MODULE: &str = "rename::tests::optimistic";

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

fn rename_first_row(host: &mut Offscreen, typed: &str) {
    press(host, Key::Home, Mods::default());
    press(host, Key::Function(2), Mods::default());
    assert!(host.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
    while host.turn() {}
    replace_field(host, typed);
    press(host, Key::Enter, Mods::default());
    assert!(!host.app().rename.state.is_open());
}

#[test]
fn optimistic_rename_commit_revert_superseded_navigation_and_filtered_list() {
    hosted(
        MODULE,
        "optimistic_rename_commit_revert_superseded_navigation_and_filtered_list",
        run_optimistic,
    );
}

fn open_two(host: &mut Offscreen, mode: &str, path: &std::path::Path) {
    let m = mode.to_owned();
    host.runtime().update(move |app, tx| {
        let _ = shell::show_view(app, &m, tx);
    });
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0) == Some(Location::local(path))
            && h.app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|s| !s.loading && s.count == 2)
    }));
    while host.turn() {}
}

fn run_optimistic(mut host: Offscreen) {
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());

    // 1. Optimistic commit + refresh and failure revert across columns and icons.
    for mode in ["columns", "icons"] {
        let folder = folder_of(&["alpha.txt", "beta.txt"]);
        let path = folder.path();
        open_two(&mut host, mode, path);

        let old_id = shell::id_of(host.app(), &Location::local(path.join("alpha.txt")));
        let new_id = shell::id_of(host.app(), &Location::local(path.join("renamed.txt")));
        let sib_id = shell::id_of(host.app(), &Location::local(path.join("beta.txt")));

        rename_first_row(&mut host, "blocked.txt");
        assert_eq!(
            rendered_label(&host, old_id).as_deref(),
            Some("blocked.txt")
        );
        let req = host.app().browser().last_started_operation().expect("req");
        held.emit(
            req,
            OperationEvent::Failed {
                request_id: req,
                message: "Permission denied".into(),
                password_failure: None,
            },
        );
        assert!(
            host.run_until(PATIENCE, |h| rendered_label(h, old_id).as_deref()
                == Some("alpha.txt")
                && crate::rename::pending_name(h.app(), old_id).is_none())
        );
        press(&mut host, Key::Escape, Mods::default());

        rename_first_row(&mut host, "renamed.txt");
        assert_eq!(
            (
                rendered_label(&host, old_id).as_deref(),
                rendered_label(&host, sib_id).as_deref()
            ),
            (Some("renamed.txt"), Some("beta.txt"))
        );
        std::fs::rename(path.join("alpha.txt"), path.join("renamed.txt")).expect("rename");
        let req = host.app().browser().last_started_operation().expect("req");
        held.emit(req, OperationEvent::Renamed { request_id: req });
        assert!(host.run_until(PATIENCE, |h| {
            rendered_label(h, new_id).as_deref() == Some("renamed.txt")
                && crate::rename::pending_name(h.app(), old_id).is_none()
                && crate::rename::pending_name(h.app(), new_id).is_none()
        }));
    }

    // 2. Typed-path stays unoverridden; superseded rename reverts; navigating away clears override.
    let folder = folder_of(&["alpha.txt", "beta.txt"]);
    let path = folder.path();
    open_two(&mut host, "columns", path);

    let alpha_id = shell::id_of(host.app(), &Location::local(path.join("alpha.txt")));
    let beta_id = shell::id_of(host.app(), &Location::local(path.join("beta.txt")));
    let get = |h: &Offscreen, n: &str| {
        h.app()
            .browser()
            .with_column_entries(0, |es| {
                es.iter()
                    .find(|e| e.display_name == n)
                    .map(|e| FileEntry::clone(e))
            })
            .flatten()
            .expect(n)
    };
    let (alpha, beta) = (get(&host, "alpha.txt"), get(&host, "beta.txt"));

    let a_move = alpha.clone();
    host.runtime().update(move |app, _| {
        crate::rename::start_typed_rename(app, 0, a_move, "nested/alpha.txt".into())
    });
    while host.turn() {}
    assert!(
        rendered_label(&host, alpha_id).as_deref() == Some("alpha.txt")
            && crate::rename::pending_name(host.app(), alpha_id).is_none()
    );

    host.runtime().update(move |app, _| {
        crate::rename::start_typed_rename(app, 0, alpha, "alpha-new.txt".into())
    });
    while host.turn() {}
    assert_eq!(
        rendered_label(&host, alpha_id).as_deref(),
        Some("alpha-new.txt")
    );
    host.runtime().update(move |app, _| {
        crate::rename::start_typed_rename(app, 0, beta, "beta-new.txt".into())
    });
    while host.turn() {}
    assert_eq!(
        (
            rendered_label(&host, alpha_id).as_deref(),
            rendered_label(&host, beta_id).as_deref()
        ),
        (Some("alpha.txt"), Some("beta-new.txt"))
    );
    let beta_req = host.app().browser().last_started_operation().expect("beta");

    let other = folder_of(&["other.txt"]);
    host.app().open(Location::local(other.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0) == Some(Location::local(other.path()))
            && crate::rename::pending_name(h.app(), beta_id).is_none()
    }));
    held.emit(
        beta_req,
        OperationEvent::Renamed {
            request_id: beta_req,
        },
    );
    while host.turn() {}

    // 3. Filtered List results show optimistic rename and revert on failure.
    open_two(&mut host, "list", path);
    press(
        &mut host,
        Key::Text("f".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    type_into_field(&mut host, "alpha");
    assert!(host.run_until(
        PATIENCE,
        |h| crate::filter::targets::at(h.app(), 0, alpha_id).is_some()
            && rendered_label(h, alpha_id).as_deref() == Some("alpha.txt")
    ));
    press(&mut host, Key::Down, Mods::default());
    press(&mut host, Key::Function(2), Mods::default());
    assert!(host.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
    while host.turn() {}
    replace_field(&mut host, "alpha-next.txt");
    press(&mut host, Key::Enter, Mods::default());
    assert_eq!(
        rendered_label(&host, alpha_id).as_deref(),
        Some("alpha-next.txt")
    );
    let req = host.app().browser().last_started_operation().expect("req");
    held.emit(
        req,
        OperationEvent::Failed {
            request_id: req,
            message: "Target exists".into(),
            password_failure: None,
        },
    );
    assert!(
        host.run_until(PATIENCE, |h| rendered_label(h, alpha_id).as_deref()
            == Some("alpha.txt")
            && crate::rename::pending_name(h.app(), alpha_id).is_none())
    );
}
