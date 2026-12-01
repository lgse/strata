// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc};

use rune::{ElementInfo, Key, KeyEvent, Mods};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
};

use super::{MODULE, find, folder_name, hosted, idle, open, text, wait};
use crate::{
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{open as open_tab, show as show_tab, shown_tab},
    },
    slots::TabKey,
    test_support::{PATIENCE, fixture, hosted_with_source, send_key},
};

fn visible_rect(
    host: &mut Offscreen,
    what: &str,
    wanted: impl Fn(&ElementInfo) -> bool,
) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && wanted(el))
        .unwrap_or_else(|| panic!("missing element {what}"))
        .visible
}

fn row_point(host: &mut Offscreen, depth: usize, name: &str) -> (f32, f32) {
    let col_key = host
        .app()
        .columns
        .column_key(depth)
        .unwrap_or_else(|| panic!("missing column {depth}"));
    let col_seg = format!("/{col_key}/");
    let [x, y, w, h] = visible_rect(host, &format!("row `{name}` in column {depth}"), |el| {
        el.text.as_deref() == Some(name)
            && el.path.contains(&col_seg)
            && el.path.contains("/viewport/rows/")
    });
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}

fn row_icon_point(host: &mut Offscreen, depth: usize, name: &str) -> (f32, f32) {
    let col_key = host
        .app()
        .columns
        .column_key(depth)
        .unwrap_or_else(|| panic!("missing column {depth}"));
    let col_seg = format!("/{col_key}/");
    let [x, y, _w, h] = visible_rect(host, &format!("row `{name}` in column {depth}"), |el| {
        el.text.as_deref() == Some(name)
            && el.path.contains(&col_seg)
            && el.path.contains("/viewport/rows/")
    });
    ((x - 10.0).max(1.0), y + h / 2.0)
}

fn tab_labels(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    find(&tree, &|node| node["role"] == "tab")
        .into_iter()
        .map(|node| text(node, "name"))
        .collect()
}

fn click_row(host: &mut Offscreen, depth: usize, name: &str) {
    let (x, y) = row_point(host, depth, name);
    host.runtime().pointer_move(x, y);
    host.turn();
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    host.turn();
    idle(host);
}

fn open_two_tabs_with_documents_active(
    host: &mut Offscreen,
    root: &Path,
) -> (TabKey, TabKey, String) {
    let parent_name = folder_name(root);
    open(host, root);
    let first = shown_tab(host.app());
    let second_dir = root.join("archive");
    let second = {
        let mut key = None;
        host.runtime().update(|app, tx| {
            key = Some(open_tab(app, Some(Location::local(&second_dir)), 1, tx));
        });
        idle(host);
        key.expect("second tab")
    };
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location() == Some(Location::local(&second_dir))
        }),
        "second tab opens archive"
    );
    host.runtime().update(|app, tx| {
        assert!(show_tab(app, first, tx));
    });
    idle(host);

    // Open `documents` in column 1 and click a file inside it so column 1 is active.
    click_row(host, 0, "documents");
    wait(host, "documents column listing", |seen| {
        seen.pane("documents")
            .is_some_and(|pane| pane.names().contains(&"report.md"))
    });
    click_row(host, 1, "report.md");
    idle(host);

    assert_eq!(host.app().title(), "documents — Strata");
    assert_eq!(tab_labels(host), vec!["documents", "archive"]);
    (first, second, parent_name)
}

#[test]
fn holding_primary_button_on_parent_column_folder_holds_tab_name_and_window_title_until_release() {
    hosted(
        "tab_location::holding_primary_button_on_parent_column_folder_holds_tab_name_and_window_title_until_release",
        |mut host| {
            let root = fixture();
            let (_first, _second, _parent_name) =
                open_two_tabs_with_documents_active(&mut host, root.path());

            let (x, y) = row_point(&mut host, 0, "archive");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            idle(&mut host);

            // While primary button is held down on sibling folder `archive` in column 0,
            // neither the tab label nor the window title flickers to the parent folder.
            assert_eq!(
                host.app().title(),
                "documents — Strata",
                "window title must stay on documents during press"
            );
            assert_eq!(
                tab_labels(&host),
                vec!["documents", "archive"],
                "tab label must stay on documents during press"
            );

            // Releasing settles directly onto `archive`.
            host.runtime().pointer_up(x, y);
            host.turn();
            wait(&mut host, "archive column opens", |seen| {
                seen.pane("archive").is_some()
            });
            idle(&mut host);

            assert_eq!(host.app().title(), "archive — Strata");
            assert_eq!(tab_labels(&host), vec!["archive", "archive"]);
        },
    );
}

#[test]
fn dragging_away_from_held_parent_column_folder_releases_hold_cleanly() {
    hosted(
        "tab_location::dragging_away_from_held_parent_column_folder_releases_hold_cleanly",
        |mut host| {
            let root = fixture();
            let (_first, _second, parent_name) =
                open_two_tabs_with_documents_active(&mut host, root.path());

            let (x, y) = row_point(&mut host, 0, "archive");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            idle(&mut host);

            assert_eq!(host.app().title(), "documents — Strata");
            assert_eq!(tab_labels(&host), vec!["documents", "archive"]);

            // Dragging past threshold begins a drag and releases the location hold to the parent.
            for step in 1..=6 {
                host.runtime()
                    .pointer_move(x + step as f32 * 8.0, y + step as f32 * 4.0);
                host.turn();
            }
            idle(&mut host);

            assert_eq!(
                host.app().title(),
                format!("{parent_name} — Strata"),
                "dragging away must release the hold instead of sticking on documents"
            );
            assert_eq!(tab_labels(&host), vec![parent_name.as_str(), "archive"]);

            // Clean up drag gesture.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            host.turn();
            host.runtime().pointer_up(x + 48.0, y + 24.0);
            host.turn();
            idle(&mut host);
            assert_eq!(host.app().title(), format!("{parent_name} — Strata"));
        },
    );
}

#[test]
fn escape_tab_switch_and_view_mode_switch_never_leave_a_stuck_hold() {
    hosted(
        "tab_location::escape_tab_switch_and_view_mode_switch_never_leave_a_stuck_hold",
        |mut host| {
            let root = fixture();
            let (first, second, parent_name) =
                open_two_tabs_with_documents_active(&mut host, root.path());

            // 1. Escape while button is held down releases the hold cleanly.
            let (x, y) = row_point(&mut host, 0, "archive");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            idle(&mut host);
            assert_eq!(host.app().title(), "documents — Strata");

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            host.turn();
            idle(&mut host);
            assert_eq!(
                host.app().title(),
                format!("{parent_name} — Strata"),
                "Escape must release the pressed hold"
            );
            host.runtime().pointer_up(x, y);
            host.turn();
            idle(&mut host);

            // Re-open documents and make column 1 active again.
            click_row(&mut host, 0, "documents");
            wait(&mut host, "documents column listing", |seen| {
                seen.pane("documents")
                    .is_some_and(|pane| pane.names().contains(&"report.md"))
            });
            click_row(&mut host, 1, "report.md");
            idle(&mut host);
            assert_eq!(host.app().title(), "documents — Strata");

            // 2. Switching tabs while button is held down releases Tab 1's pressed hold and
            // does not leak onto Tab 2.
            let (x, y) = row_point(&mut host, 0, "archive");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            idle(&mut host);
            assert_eq!(host.app().title(), "documents — Strata");

            host.runtime().update(|app, tx| {
                assert!(show_tab(app, second, tx));
            });
            idle(&mut host);
            assert_eq!(
                host.app().title(),
                "archive — Strata",
                "Tab 2 must show its own title with no hold leak from Tab 1"
            );
            assert_eq!(
                tab_labels(&host),
                vec![parent_name.as_str(), "archive"],
                "Tab 1's pressed hold must release on tab leave"
            );

            // Return to Tab 1, re-open documents, and verify view-mode switch releases a hold.
            host.runtime().pointer_up(x, y);
            host.turn();
            host.runtime().update(|app, tx| {
                assert!(show_tab(app, first, tx));
            });
            idle(&mut host);
            click_row(&mut host, 0, "documents");
            wait(&mut host, "documents column listing", |seen| {
                seen.pane("documents")
                    .is_some_and(|pane| pane.names().contains(&"report.md"))
            });
            click_row(&mut host, 1, "report.md");
            idle(&mut host);
            assert_eq!(host.app().title(), "documents — Strata");

            let (x, y) = row_point(&mut host, 0, "archive");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            idle(&mut host);
            assert_eq!(host.app().title(), "documents — Strata");

            host.runtime().update(|app, tx| {
                assert!(shell::show_view(app, "list", tx));
            });
            idle(&mut host);
            assert_eq!(
                host.app().title(),
                format!("{parent_name} — Strata"),
                "switching away from Columns must release any pressed hold"
            );
            host.runtime().pointer_up(x, y);
            host.turn();
            idle(&mut host);
        },
    );
}

#[test]
fn clicking_already_open_folder_in_parent_column_does_not_flicker_tab_or_window_title() {
    hosted(
        "tab_location::clicking_already_open_folder_in_parent_column_does_not_flicker_tab_or_window_title",
        |mut host| {
            let root = fixture();
            let (_first, _second, _parent_name) =
                open_two_tabs_with_documents_active(&mut host, root.path());

            let (x, y) = row_icon_point(&mut host, 0, "documents");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            idle(&mut host);

            assert_eq!(host.app().title(), "documents — Strata");
            assert_eq!(tab_labels(&host), vec!["documents", "archive"]);

            host.runtime().pointer_up(x, y);
            host.turn();
            idle(&mut host);

            assert_eq!(host.app().title(), "documents — Strata");
            assert_eq!(tab_labels(&host), vec!["documents", "archive"]);
        },
    );
}

type Validation = Rc<dyn Fn(Result<(), LocationValidationError>)>;

#[derive(Default)]
struct DeferredRemoteValidation {
    pending: RefCell<Option<Validation>>,
}

fn remote_entry(location: Location, kind: EntryKind) -> FileEntry {
    let name = location.display_name();
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

impl FileSource for DeferredRemoteValidation {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn validate_location_async(&self, _: Location, emit: Validation) -> LoadHandle {
        self.pending.replace(Some(emit));
        LoadHandle::new(|| {})
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let entries = match request.location.uri_value() {
            Some("sftp://fixture/parent") => vec![
                remote_entry(
                    Location::uri("sftp://fixture/parent/alpha"),
                    EntryKind::Directory,
                ),
                remote_entry(
                    Location::uri("sftp://fixture/parent/beta"),
                    EntryKind::Directory,
                ),
            ],
            Some("sftp://fixture/parent/alpha") => vec![remote_entry(
                Location::uri("sftp://fixture/parent/alpha/note.txt"),
                EntryKind::File,
            )],
            _ => Vec::new(),
        };
        if !entries.is_empty() {
            emit(DirectoryEvent::Batch {
                request_id: request.id,
                entries,
            });
        }
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }
}

#[test]
fn remote_folder_click_holds_tab_and_window_title_until_validation_settles() {
    let source = Rc::new(DeferredRemoteValidation::default());
    let shared = source.clone();
    hosted_with_source(
        MODULE,
        "tab_location::remote_folder_click_holds_tab_and_window_title_until_validation_settles",
        move || shared.clone(),
        move |mut host| {
            let parent = Location::uri("sftp://fixture/parent");
            let other = Location::uri("sftp://fixture/other");
            host.app().open(parent.clone());
            if let Some(complete) = source.pending.take() {
                complete(Ok(()));
            }
            wait(&mut host, "remote parent lists alpha and beta", |seen| {
                seen.pane("parent")
                    .is_some_and(|pane| pane.names().contains(&"alpha"))
            });
            idle(&mut host);

            let first = shown_tab(host.app());
            host.runtime().update(|app, tx| {
                open_tab(app, Some(other.clone()), 1, tx);
            });
            if let Some(complete) = source.pending.take() {
                complete(Ok(()));
            }
            idle(&mut host);
            host.runtime().update(|app, tx| {
                assert!(show_tab(app, first, tx));
            });
            idle(&mut host);

            // Click `alpha` and complete its validation so column 1 is active on `alpha`.
            click_row(&mut host, 0, "alpha");
            source.pending.take().expect("alpha validation")(Ok(()));
            wait(&mut host, "alpha column opens", |seen| {
                seen.pane("alpha")
                    .is_some_and(|pane| pane.names().contains(&"note.txt"))
            });
            click_row(&mut host, 1, "note.txt");
            idle(&mut host);
            assert_eq!(host.app().title(), "alpha — Strata");
            assert_eq!(tab_labels(&host), vec!["alpha", "other"]);

            // 1. Click `beta` in column 0 -> rejection releases hold to `parent`.
            let (x, y) = row_point(&mut host, 0, "beta");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            idle(&mut host);
            assert_eq!(host.app().title(), "alpha — Strata");
            assert_eq!(tab_labels(&host), vec!["alpha", "other"]);

            host.runtime().pointer_up(x, y);
            host.turn();
            idle(&mut host);
            let reject = source.pending.take().expect("beta validation awaiting");
            assert_eq!(
                host.app().title(),
                "alpha — Strata",
                "title stays held while remote validation awaits"
            );
            assert_eq!(tab_labels(&host), vec!["alpha", "other"]);

            reject(Err(LocationValidationError::Inaccessible));
            idle(&mut host);
            assert_eq!(
                host.app().title(),
                "parent — Strata",
                "rejected remote validation must release the hold to parent"
            );
            assert_eq!(shell::tabs::located(host.app(), first), Some(parent));
            // Dismiss the inaccessible-folder error dialog and let its closing shield settle.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            for _ in 0..30 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            idle(&mut host);
            assert_eq!(tab_labels(&host), vec!["parent", "other"]);

            // 2. Re-focus column 1 (`alpha`), click `beta`, and complete with Ok(()).
            let (ax, ay) = row_icon_point(&mut host, 0, "alpha");
            host.runtime().pointer_move(ax, ay);
            host.turn();
            host.runtime().pointer_down(ax, ay);
            host.turn();
            host.runtime().pointer_up(ax, ay);
            host.turn();
            idle(&mut host);
            assert_eq!(host.app().title(), "alpha — Strata");

            let (x, y) = row_point(&mut host, 0, "beta");
            host.runtime().pointer_move(x, y);
            host.turn();
            host.runtime().pointer_down(x, y);
            host.turn();
            host.runtime().pointer_up(x, y);
            host.turn();
            idle(&mut host);
            let accept = source.pending.take().expect("second beta validation");
            assert_eq!(host.app().title(), "alpha — Strata");
            assert_eq!(tab_labels(&host), vec!["alpha", "other"]);

            accept(Ok(()));
            wait(&mut host, "beta column opens", |seen| {
                seen.pane("beta").is_some()
            });
            idle(&mut host);
            assert_eq!(host.app().title(), "beta — Strata");
            assert_eq!(tab_labels(&host), vec!["beta", "other"]);
        },
    );
}
