// SPDX-License-Identifier: MIT

use strata_components::{collection::element::RowMarks, contract::EntrySource};
use strata_core::model::Location;

use super::prune_now;
use crate::{
    columns::Columns,
    events::Change,
    icons::Icons,
    shelf, shell,
    slots::{Part, Place},
    test_support::{PATIENCE, fixture, hosted, remote::remote_file_entry},
};

#[test]
fn pending_rename_target_id_survives_pruning() {
    hosted(
        "shell::ids_prune::tests",
        "pending_rename_target_id_survives_pruning",
        |mut host| {
            let folder = fixture();
            host.app()
                .browser()
                .navigate_location(Location::local(folder.path()), false);
            assert!(host.run_until(PATIENCE, |h| h.app().columns.rows_shown(0) > 0));

            host.runtime()
                .update(|app, tx| assert!(shell::show_view(app, "icons", tx)));
            assert!(
                host.app()
                    .icons
                    .single
                    .pane
                    .listing()
                    .is_some_and(|c| !c.is_empty())
            );

            let loc = |name: &str| Location::local(folder.path().join(name));
            let (from_loc, col_loc, pane_loc, stale_loc) = (
                loc("readme.md"),
                loc("readme-col-renamed.md"),
                loc("readme-pane-renamed.md"),
                loc("never-referenced.txt"),
            );
            let (from_id, col_id, pane_id, stale_id) = {
                let ids = &host.app().window.ids;
                (
                    ids.of(&from_loc),
                    ids.of(&col_loc),
                    ids.of(&pane_loc),
                    ids.of(&stale_loc),
                )
            };

            let (Place::View(col_view), Place::View(icons_view)) = (Columns::PLACE, Icons::PLACE)
            else {
                unreachable!()
            };
            host.runtime().update(|app, tx| {
                (col_view.apply)(
                    app,
                    Change::Moved {
                        from: from_id,
                        to: col_id,
                    },
                    tx,
                );
                (icons_view.apply)(
                    app,
                    Change::Moved {
                        from: from_id,
                        to: pane_id,
                    },
                    tx,
                );
            });

            prune_now(host.app());

            let ids = &host.app().window.ids;
            assert_eq!(ids.of(&col_loc), col_id);
            assert_eq!(ids.of(&pane_loc), pane_id);
            assert_ne!(ids.of(&stale_loc), stale_id);
        },
    );
}

#[test]
fn navigating_back_to_a_small_folder_prunes_ids_once_the_batch_settles() {
    hosted(
        "shell::ids_prune::tests",
        "navigating_back_to_a_small_folder_prunes_ids_once_the_batch_settles",
        |mut host| {
            let folder = fixture();
            let documents = Location::local(folder.path().join("documents"));
            host.app()
                .browser()
                .navigate_location(Location::local(folder.path()), false);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().columns.rows_shown(0) > 0 && !h.app().has_queued_changes()
            }));

            // Rows of folders visited earlier in this tab are gone, but their ids linger.
            let past = super::PRUNE_THRESHOLD + 1;
            let past_location = |i: usize| Location::uri(format!("sftp://past/{i}"));
            host.app().window.ids.with_batch(past, |batch| {
                for i in 0..past {
                    batch.of(&past_location(i));
                }
            });
            assert!(host.app().window.ids.len() > super::PRUNE_THRESHOLD);

            let notes = Location::local(folder.path().join("documents/notes.txt"));
            host.app().browser().navigate_location(documents, false);
            // Keep work queued when the navigation updates the title.
            host.app().later().then(|_, _| false);
            assert!(host.run_until(PATIENCE, |h| {
                let ids = &h.app().window.ids;
                ids.known(&past_location(0)).is_none() && ids.known(&notes).is_some()
            }));
            let live = shell::known_id(host.app(), &notes).unwrap();
            assert!(host.app().columns.position(0, live).is_some());
        },
    );
}

#[test]
fn a_shelved_file_keeps_its_mark_when_it_is_listed_after_pruning() {
    hosted(
        "shell::ids_prune::tests",
        "a_shelved_file_keeps_its_mark_when_it_is_listed_after_pruning",
        |mut host| {
            // On the shelf from a folder no view lists: only the shelf holds the file's id.
            let shelved = Location::uri("sftp://host/reports/summary.txt");
            let entry = remote_file_entry(shelved.clone(), "summary.txt");
            assert_eq!(shelf::add(host.app_mut(), vec![entry]).added, 1);

            prune_now(host.app());

            // Listing the folder asks for the file's id again, and its row shows the mark.
            let id = shell::id_of(host.app(), &shelved);
            assert!(shelf::with_marks(host.app(), id, RowMarks::default()).staged);
        },
    );
}
