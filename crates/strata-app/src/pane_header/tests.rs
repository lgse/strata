// SPDX-License-Identifier: MIT

use std::{cell::Cell, ffi::OsString, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
};

use crate::{
    commands::{self, On},
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, hosted_with_source, send_key, view::hosted_in},
};

const MODULE: &str = "pane_header::tests";

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

/// The node keyed `key` in the accessibility tree.
fn node<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    if tree["key"] == key {
        return Some(tree);
    }
    let children = tree["children"].as_array().map_or(&[][..], Vec::as_slice);
    children.iter().find_map(|child| node(child, key))
}

fn greyed(host: &Offscreen, key: &str) -> bool {
    let tree = host.tree();
    let states = node(&tree, key).map(|node| node["states"].clone());
    states
        .and_then(|states| states.as_array().cloned())
        .is_some_and(|states| states.iter().any(|state| state == "disabled"))
}

fn centre(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let elements = host.runtime().elements();
    let button = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key));
    let [x, y, w, h] = button.expect("the button is drawn").visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click(host: &mut Offscreen, key: &str) {
    idle(host);
    let (x, y) = centre(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn shows(host: &mut Offscreen, folder: &Location, after: &str) {
    let reached = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location().as_ref() == Some(folder)
    });
    assert!(reached, "after {after}, the view shows {folder:?}");
    idle(host);
}

#[test]
fn each_button_goes_where_gtks_does_and_a_held_back_leaves_the_next_click_alone() {
    let name = "each_button_goes_where_gtks_does_and_a_held_back_leaves_the_next_click_alone";
    hosted_in(MODULE, "icons", name, |mut host| {
        let folder = fixture();
        let root = Location::local(folder.path());
        let parent = Location::local(folder.path().parent().expect("a parent"));
        let documents = Location::local(folder.path().join("documents"));
        host.app().open(documents.clone());
        shows(&mut host, &documents, "opening documents");
        assert!(greyed(&host, "icons-back"), "Back with no history");
        assert!(greyed(&host, "icons-forward"), "Forward with nothing ahead");

        click(&mut host, "icons-up");
        shows(&mut host, &root, "Parent folder");
        click(&mut host, "icons-back");
        shows(&mut host, &documents, "Back");
        assert!(greyed(&host, "icons-back"), "Back at the history's start");
        click(&mut host, "icons-forward");
        shows(&mut host, &root, "Forward");
        assert!(
            greyed(&host, "icons-forward"),
            "Forward at the history's end"
        );

        // A press held on Back lists the history; Escape closes it without going anywhere.
        let (x, y) = centre(&mut host, "icons-back");
        host.runtime().pointer_move(x, y);
        host.runtime().pointer_down(x, y);
        let listed = host.run_until(PATIENCE, |host| host.app().pane_header.menu.is_open());
        assert!(listed, "the held press listed the history");
        // Let go off Back, as onto the menu's scrim: Back hears no release.
        host.runtime().pointer_move(x, y + 200.0);
        host.runtime().pointer_up(x, y + 200.0);
        idle(&mut host);
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        idle(&mut host);
        assert!(!host.app().pane_header.menu.is_open(), "Escape closed it");
        shows(&mut host, &root, "the held press");

        click(&mut host, "icons-up");
        shows(&mut host, &parent, "Parent folder after the held press");
        // Space on the focused Back: no press of the pointer starts anew to clear anything.
        host.runtime()
            .update(|_: &mut crate::App, tx| tx.focus("icons-back", true));
        idle(&mut host);
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Text(" ".to_owned()),
                mods: Mods::default(),
            },
        );
        shows(&mut host, &root, "Space on Back after the held press");
    });
}

#[test]
fn back_long_press_cancels_when_pointer_drags_past_threshold() {
    let name = "back_long_press_cancels_when_pointer_drags_past_threshold";
    hosted_in(MODULE, "list", name, |mut host| {
        let folder = fixture();
        let root = Location::local(folder.path());
        let documents = Location::local(folder.path().join("documents"));
        host.app().open(documents.clone());
        shows(&mut host, &documents, "opening documents");
        click(&mut host, "list-up");
        shows(&mut host, &root, "Parent folder");

        let (x, y) = centre(&mut host, "list-back");
        let hold = super::history::HOLD;
        // 0.75 * threshold stays below threshold per axis while its diagonal exceeds it (~1.06x).
        let diagonal_past = rune::drag_out::DRAG_THRESHOLD * 0.75;

        for (label, dx, dy, return_to_button) in [
            ("far drag off Back", 80.0_f32, 80.0_f32, true),
            (
                "diagonal drag past threshold",
                diagonal_past,
                diagonal_past,
                false,
            ),
        ] {
            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            host.step_virtual(0.0);
            host.step_virtual(hold * 0.5);
            assert!(
                !host.app().pane_header.menu.is_open(),
                "{label}: menu must not open before hold duration"
            );

            host.runtime().pointer_move(x + dx, y + dy);
            host.step_virtual(0.0);
            host.step_virtual(hold + 0.1);
            assert!(
                !host.app().pane_header.menu.is_open(),
                "{label}: dragging past threshold must cancel the Back hold menu"
            );

            if return_to_button {
                host.runtime().pointer_move(x, y);
                host.step_virtual(0.0);
                host.step_virtual(hold + 0.1);
                assert!(
                    !host.app().pane_header.menu.is_open(),
                    "{label}: returning onto Back without a fresh press must not restart hold"
                );
            }

            host.runtime().pointer_move(x + 80.0, y + 80.0);
            host.runtime().pointer_up(x + 80.0, y + 80.0);
            idle(&mut host);
            assert!(!host.app().pane_header.menu.is_open());
            shows(&mut host, &root, label);
        }
    });
}

#[test]
fn back_long_press_survives_micro_jitter_within_drag_threshold() {
    let name = "back_long_press_survives_micro_jitter_within_drag_threshold";
    hosted_in(MODULE, "list", name, |mut host| {
        let folder = fixture();
        let root = Location::local(folder.path());
        let documents = Location::local(folder.path().join("documents"));
        host.app().open(documents.clone());
        shows(&mut host, &documents, "opening documents");
        click(&mut host, "list-up");
        shows(&mut host, &root, "Parent folder");

        let (x, y) = centre(&mut host, "list-back");
        let hold = super::history::HOLD;
        // Diagonal travel is ~0.71 * threshold, staying within drag slop.
        let jitter = rune::drag_out::DRAG_THRESHOLD * 0.5;

        host.runtime().pointer_move(x, y);
        host.runtime().pointer_down(x, y);
        host.step_virtual(0.0);
        host.runtime().pointer_move(x + jitter, y + jitter);
        host.step_virtual(0.0);
        host.step_virtual(hold * 0.5);
        assert!(
            !host.app().pane_header.menu.is_open(),
            "menu must wait for the hold duration"
        );

        host.runtime().pointer_move(x - jitter, y);
        host.step_virtual(0.0);
        host.step_virtual(hold * 0.6);
        assert!(
            host.app().pane_header.menu.is_open(),
            "micro-jitter within drag threshold must still open the back-history menu"
        );

        host.runtime().pointer_up(x - jitter, y);
        idle(&mut host);
        assert!(
            host.app().pane_header.menu.is_open(),
            "releasing after the menu opened must leave the menu open"
        );
        shows(&mut host, &root, "releasing after jittered hold");
    });
}

#[test]
fn localized_selection_announcement_and_menu_names_propagate_in_french() {
    crate::test_support::view::hosted_with(
        MODULE,
        "icons",
        "language = \"fr\"\n".to_owned(),
        "localized_selection_announcement_and_menu_names_propagate_in_french",
        |mut host| {
            let folder = crate::test_support::fixture();
            let root = Location::local(folder.path());
            let docs = Location::local(folder.path().join("documents"));
            host.app().open(docs.clone());
            shows(&mut host, &docs, "documents");
            host.app().open(root.clone());
            shows(&mut host, &root, "root");

            // Select all entries and verify Collection's live-region status uses French, not English.
            host.app().browser().select_all(0);
            idle(&mut host);
            let count = host.app().browser().selected_entries().len();
            assert!(count > 1, "expected multiple entries selected");
            let expected_status = rust_i18n::t!(
                "%{items} selected",
                locale = "fr",
                items = strata_core::i18n::count("items", count)
            )
            .into_owned();
            assert!(
                !expected_status.contains("items selected"),
                "French translation must differ from English: {expected_status}"
            );
            let status_text = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("status") && !e.exiting)
                .and_then(|e| e.text)
                .unwrap_or_default();
            assert_eq!(status_text, expected_status);

            // Hold Back to open the back-history menu and verify its localized accessible name.
            let (x, y) = centre(&mut host, "icons-back");
            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            assert!(
                host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()),
                "back history menu opened"
            );
            host.runtime().pointer_up(x, y);
            idle(&mut host);
            let menu_label = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("pane-history-menu") && !e.exiting)
                .and_then(|e| e.label)
                .unwrap_or_default();
            let expected_menu = rust_i18n::t!("Back history", locale = "fr").into_owned();
            assert_ne!(expected_menu, "Context menu");
            assert_eq!(menu_label, expected_menu);
        },
    );
}

const PARTIAL_MESSAGE: &str =
    "This directory has more entries than could be loaded; showing a partial listing.";

struct TruncatingSource {
    partial_path: std::path::PathBuf,
    partial_truncated: Rc<Cell<bool>>,
}

impl TruncatingSource {
    fn entry(parent: &Location, name: &str, kind: EntryKind) -> FileEntry {
        FileEntry {
            location: parent.child(std::ffi::OsStr::new(name)).expect("child"),
            thumbnail_path: None,
            native_name: OsString::from(name),
            display_name: name.to_owned(),
            kind,
            size: MetadataValue::Known(42),
            modified_unix_seconds: MetadataValue::Unavailable,
            created_unix_seconds: MetadataValue::Unavailable,
            recent_unix_seconds: MetadataValue::Unavailable,
            recent_uri: None,
            mode: MetadataValue::Unavailable,
            image_dimensions: MetadataValue::Unavailable,
            child_count: MetadataValue::Unavailable,
            duration_seconds: MetadataValue::Unavailable,
            listable: MetadataValue::Unavailable,
            is_hidden: false,
        }
    }
}

impl FileSource for TruncatingSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let is_partial = request.location.native_path() == Some(self.partial_path.as_path());
        let entries = if is_partial {
            vec![
                Self::entry(&request.location, "sub", EntryKind::Directory),
                Self::entry(&request.location, "item.txt", EntryKind::File),
            ]
        } else {
            vec![Self::entry(&request.location, "leaf.txt", EntryKind::File)]
        };
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries,
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: is_partial && self.partial_truncated.get(),
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

fn run_command(host: &mut Offscreen, name: &'static str) {
    host.runtime().update(move |app, tx| {
        assert_eq!(
            commands::run(app, name, On::Focus, tx),
            commands::Outcome::Ran,
            "command {name} did not run"
        );
    });
    idle(host);
}

fn truncated_nodes(tree: &Value) -> Vec<Value> {
    crate::test_support::view::all(tree, &|n| {
        n["key"]
            .as_str()
            .is_some_and(|key| key.ends_with("-truncated"))
    })
    .into_iter()
    .cloned()
    .collect()
}

fn hover_tooltip(host: &mut Offscreen, key: &str) -> Option<String> {
    let (x, y) = centre(host, key);
    let rt = host.runtime();
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    let delay = rt.help_delay;
    rt.frame(delay + 0.1);
    rt.help_tooltip().map(|(tip, _)| tip.to_owned())
}

fn assert_warning_shown(host: &mut Offscreen, expected_key: &str, context: &str) {
    let tree = host.tree();
    let badge = node(&tree, expected_key)
        .unwrap_or_else(|| panic!("{context}: missing warning icon {expected_key:?}"));
    assert_eq!(badge["role"], "image", "{context}: role");
    assert_eq!(badge["name"], PARTIAL_MESSAGE, "{context}: accessible name");
    assert_eq!(
        badge["description"], PARTIAL_MESSAGE,
        "{context}: accessible description"
    );
    assert_eq!(
        hover_tooltip(host, expected_key).as_deref(),
        Some(PARTIAL_MESSAGE),
        "{context}: hover tooltip"
    );
}

#[test]
fn truncated_listing_warning_shows_in_all_views_survives_switches_and_clears_on_reload() {
    let name =
        "truncated_listing_warning_shows_in_all_views_survives_switches_and_clears_on_reload";
    let partial_truncated = Rc::new(Cell::new(true));
    let partial_path = std::path::PathBuf::from("/virtual/very-long-partial-directory-name");
    let sub_path = partial_path.join("sub");
    let complete_path = std::path::PathBuf::from("/virtual/complete");

    let flag = partial_truncated.clone();
    let source_path = partial_path.clone();
    hosted_with_source(
        MODULE,
        name,
        move || {
            Rc::new(TruncatingSource {
                partial_path: source_path,
                partial_truncated: flag,
            })
        },
        |mut host| {
            let partial = Location::local(&partial_path);
            let sub = Location::local(&sub_path);
            let complete = Location::local(&complete_path);

            // Columns view: depth 0 is truncated; opening non-truncated child depth 1 shows
            // warning only on depth 0.
            run_command(&mut host, "view-columns");
            host.app().open(partial.clone());
            shows(&mut host, &partial, "open partial in Columns");
            let col0_key = truncated_nodes(&host.tree())
                .into_iter()
                .next()
                .and_then(|n| n["key"].as_str().map(str::to_owned))
                .expect("Columns depth 0 warning icon");
            assert_warning_shown(&mut host, &col0_key, "Columns depth 0");

            // Open non-truncated child column: only depth 0 has a warning icon.
            host.app().browser().activate(0, 0);
            shows(&mut host, &sub, "open non-truncated child column");
            assert_eq!(
                truncated_nodes(&host.tree()).len(),
                1,
                "only the truncated parent column should display the warning icon"
            );

            // Switch back to depth 0 as active column so single-pane views show /partial.
            host.app().open(partial.clone());
            shows(&mut host, &partial, "re-open partial root");

            // Icons view: warning icon survives view switch and shows accessible label + tooltip.
            run_command(&mut host, "view-icons");
            assert_warning_shown(&mut host, "icons-truncated", "Icons view");

            // List view: warning icon survives view switch and shows accessible label + tooltip.
            run_command(&mut host, "view-list");
            assert_warning_shown(&mut host, "list-truncated", "List view");

            // Tab switch preserves truncated state via replay.
            run_command(&mut host, "tab-new");
            host.app().open(complete.clone());
            shows(&mut host, &complete, "open complete folder in second tab");
            assert!(
                truncated_nodes(&host.tree()).is_empty(),
                "second tab on non-truncated folder must not show warning icon"
            );
            run_command(&mut host, "tab-next");
            shows(&mut host, &partial, "switch back to truncated tab");
            assert_warning_shown(&mut host, "list-truncated", "List view after tab switch");

            // Navigating to a normal non-truncated folder hides the warning icon.
            host.app().open(complete.clone());
            shows(&mut host, &complete, "open complete folder");
            assert!(
                truncated_nodes(&host.tree()).is_empty(),
                "non-truncated folder must not show warning icon"
            );

            // Re-open truncated folder, flip source to non-truncated, and verify refresh clears
            // the warning icon in List, Icons, and Columns.
            for cmd in ["view-list", "view-icons", "view-columns"] {
                partial_truncated.set(true);
                run_command(&mut host, cmd);
                host.app().open(complete.clone());
                shows(&mut host, &complete, "reset to complete");
                host.app().open(partial.clone());
                shows(&mut host, &partial, "open partial before reload");
                assert!(
                    !truncated_nodes(&host.tree()).is_empty(),
                    "{cmd}: warning icon present before reload"
                );

                partial_truncated.set(false);
                run_command(&mut host, "refresh");
                let cleared = host.run_until(PATIENCE, |h| truncated_nodes(&h.tree()).is_empty());
                assert!(
                    cleared,
                    "{cmd}: warning icon must clear after non-truncated refresh"
                );
            }
        },
    );
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_: &mut crate::App, tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}

fn focus_visible(host: &mut Offscreen) -> bool {
    let mut visible = false;
    host.runtime()
        .update(|_: &mut crate::App, tx| visible = tx.focus_visible());
    idle(host);
    visible
}

fn send_plain(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    idle(host);
}

fn right_click(host: &mut Offscreen, key: &str) {
    idle(host);
    let (x, y) = centre(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.runtime().secondary_up(x, y);
    idle(host);
}

fn open_history_with_shift_f10(host: &mut Offscreen, back_button: &str, view: &str) {
    host.runtime().update({
        let key = back_button.to_owned();
        move |_: &mut crate::App, tx| tx.focus(key, true)
    });
    idle(host);
    send_key(
        host,
        KeyEvent {
            key: Key::Function(10),
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        },
    );
    assert!(
        host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()),
        "{view}: Shift+F10 on Back opened back-history menu"
    );
    idle(host);
}

fn assert_backspace_dismisses(
    host: &mut Offscreen,
    view: &str,
    current: &Location,
    back_button: &str,
) {
    open_history_with_shift_f10(host, back_button, view);
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-0"),
        "{view}: menu opens focused on the most recent history item"
    );

    // Ctrl+Backspace must not dismiss the menu.
    send_key(
        host,
        KeyEvent {
            key: Key::Backspace,
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        },
    );
    idle(host);
    assert!(
        host.app().pane_header.menu.is_open(),
        "{view}: Ctrl+Backspace must leave the back-history menu open"
    );

    // Plain Backspace dismisses the menu without navigating Back or Up and returns focus.
    send_plain(host, Key::Backspace);
    assert!(
        !host.app().pane_header.menu.is_open(),
        "{view}: Backspace closed the back-history menu"
    );
    assert_eq!(
        host.app().browser().active_location().as_ref(),
        Some(current),
        "{view}: Backspace dismissal must not navigate Back or Up"
    );
    assert_eq!(
        focused_key(host).as_deref(),
        Some(back_button),
        "{view}: Backspace dismissal returns focus to the Back button"
    );
}

fn assert_pointer_opened_vim_and_shift_backspace(
    host: &mut Offscreen,
    view: &'static str,
    current: &Location,
    back_button: &str,
) {
    host.runtime()
        .update(move |_: &mut crate::App, tx| tx.focus(view, true));
    idle(host);
    right_click(host, back_button);
    assert!(
        host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()),
        "{view}: right-click on Back opened back-history menu"
    );
    idle(host);
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-0")
    );
    assert!(
        !focus_visible(host),
        "{view}: pointer-opened menu hides focus highlight until keyboard navigation"
    );

    // First `j` reveals keyboard highlight on item 0 (matching Down); second `j` advances.
    send_plain(host, Key::Text("j".into()));
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-0"),
        "{view}: first j after right-click highlights item 0 like Down"
    );
    assert!(
        focus_visible(host),
        "{view}: first j after right-click makes keyboard focus highlight visible"
    );
    send_plain(host, Key::Text("j".into()));
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-1"),
        "{view}: second j after right-click advances to item 1"
    );
    send_plain(host, Key::Text("k".into()));
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-0"),
        "{view}: k moves back to item 0"
    );

    send_key(
        host,
        KeyEvent {
            key: Key::Backspace,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        },
    );
    idle(host);
    assert!(
        !host.app().pane_header.menu.is_open(),
        "{view}: Shift+Backspace closed the back-history menu"
    );
    assert_eq!(
        host.app().browser().active_location().as_ref(),
        Some(current),
        "{view}: Shift+Backspace dismissal must not navigate"
    );
    assert_eq!(
        focused_key(host).as_deref(),
        Some(view),
        "{view}: Shift+Backspace dismissal returns focus to the listing"
    );
}

fn assert_keyboard_opened_vim_and_return(
    host: &mut Offscreen,
    view: &str,
    back_button: &str,
    expected_target: &Location,
) {
    open_history_with_shift_f10(host, back_button, view);
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-0")
    );

    send_plain(host, Key::Text("j".into()));
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-1"),
        "{view}: j moves focus down to entry 1"
    );
    send_plain(host, Key::Text("h".into()));
    send_plain(host, Key::Text("l".into()));
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-1"),
        "{view}: h and l leave focus on the current history item"
    );
    send_plain(host, Key::Text("j".into()));
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-2"),
        "{view}: second j moves focus down to entry 2"
    );
    send_plain(host, Key::Text("k".into()));
    assert_eq!(
        focused_key(host).as_deref(),
        Some("pane-history-item-back-1"),
        "{view}: k moves focus back up to entry 1"
    );

    send_plain(host, Key::Enter);
    assert!(
        !host.app().pane_header.menu.is_open(),
        "{view}: Return closed the back-history menu"
    );
    shows(host, expected_target, "Return on j/k-focused history entry");
}

#[test]
fn back_history_menu_supports_vim_focus_keys_and_backspace_dismiss() {
    let name = "back_history_menu_supports_vim_focus_keys_and_backspace_dismiss";
    hosted_in(MODULE, "list", name, |mut host| {
        let folder = fixture();
        let root = Location::local(folder.path());
        let archive = Location::local(folder.path().join("archive"));
        let documents = Location::local(folder.path().join("documents"));
        let pictures = Location::local(folder.path().join("pictures"));

        for (view, switch_cmd) in [("list", "view-list"), ("icons", "view-icons")] {
            run_command(&mut host, switch_cmd);
            let back_button = format!("{view}-back");

            // Build a 3-entry back history: root -> archive -> documents -> pictures.
            // Most recent first in Back history: [documents (0), archive (1), root (2)].
            for (loc, label) in [
                (&root, "root"),
                (&archive, "archive"),
                (&documents, "documents"),
                (&pictures, "pictures"),
            ] {
                host.app().open(loc.clone());
                shows(&mut host, loc, label);
            }
            assert!(
                host.app().browser().back_locations().len() >= 3,
                "{view}: expected at least 3 back-history entries, got {:?}",
                host.app().browser().back_locations()
            );

            assert_backspace_dismisses(&mut host, view, &pictures, &back_button);
            assert_pointer_opened_vim_and_shift_backspace(&mut host, view, &pictures, &back_button);
            assert_keyboard_opened_vim_and_return(&mut host, view, &back_button, &archive);
        }
    });
}

fn live_element(host: &mut Offscreen, key: &str) -> rune::runtime::ElementInfo {
    host.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected live element {key}"))
}

#[test]
fn back_history_menu_caps_height_pins_header_above_scrollbar_and_abbreviates_home() {
    let name = "back_history_menu_caps_height_pins_header_above_scrollbar_and_abbreviates_home";
    hosted_in(MODULE, "list", name, |mut host| {
        let folder = fixture();
        let home = Location::local(glib::home_dir());
        host.app().open(home.clone());
        shows(&mut host, &home, "home");

        for i in 1..=20 {
            let sub = folder.path().join(format!("d{i:02}"));
            std::fs::create_dir(&sub).expect("create history folder");
            let loc = Location::local(sub);
            host.app().open(loc.clone());
            shows(&mut host, &loc, "subfolder");
        }

        // Right-click Back to open the 20-entry back-history menu (index 19 is Home).
        right_click(&mut host, "list-back");
        assert!(
            host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()),
            "right-click on Back opened history menu"
        );
        idle(&mut host);

        let menu = live_element(&mut host, "pane-history-menu");
        let header_before = live_element(&mut host, "pane-history-header");
        let sep = live_element(&mut host, "pane-history-sep-header");
        let bar = live_element(&mut host, "pane-history-scrollbar");
        let sep_bottom = sep.rect[1] + sep.rect[3];

        assert!(
            menu.rect[3] <= super::history::MAX_HEIGHT + 0.5,
            "back-history menu must respect {} px cap, got {}",
            super::history::MAX_HEIGHT,
            menu.rect[3]
        );
        assert!(
            bar.opacity > 0.5,
            "overflowing back-history menu shows scrollbar: opacity={}",
            bar.opacity
        );
        assert!(
            bar.rect[1] >= sep_bottom - 0.5,
            "scrollbar top ({}) must start below header divider bottom ({sep_bottom})",
            bar.rect[1]
        );

        // End scrolls to the oldest entry (Home) while the BACK TO header remains pinned.
        send_plain(&mut host, Key::End);
        let header_after = live_element(&mut host, "pane-history-header");
        assert!(
            (header_after.rect[1] - header_before.rect[1]).abs() < 0.5,
            "BACK TO header must stay pinned on scroll ({} vs {})",
            header_before.rect[1],
            header_after.rect[1]
        );

        let tree = host.tree();
        let home_item = node(&tree, "pane-history-item-back-19").expect("Home history entry");
        assert_eq!(home_item["name"], "~");
        assert_eq!(home_item["description"], "~");

        send_plain(&mut host, Key::Enter);
        assert!(!host.app().pane_header.menu.is_open());
        shows(&mut host, &home, "jumping back to Home from history menu");
    });
}

fn wheel_down_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    let runtime = host.runtime();
    runtime.wheel_event(
        rune::WheelEvent::new(0.0, -120.0)
            .at(x, y)
            .phase(rune::GesturePhase::Began),
    );
    runtime.wheel_event(
        rune::WheelEvent::new(0.0, 0.0)
            .at(x, y)
            .phase(rune::GesturePhase::Ended),
    );
    idle(host);
}

#[test]
fn back_history_wheel_scrolls_inside_dismisses_over_sidebar_and_forwards_over_listing() {
    let name = "back_history_wheel_scrolls_inside_dismisses_over_sidebar_and_forwards_over_listing";
    hosted_in(MODULE, "list", name, |mut host| {
        let folder = fixture();
        let tall = folder.path().join("tall");
        std::fs::create_dir(&tall).expect("create tall folder");
        for i in 1..=120 {
            std::fs::write(tall.join(format!("file-{i:03}.txt")), "x").expect("write file");
        }

        // Build 20 history entries so the Back history menu overflows its max height,
        // ending on the scrollable `tall` folder.
        for i in 1..=20 {
            let sub = folder.path().join(format!("hist-{i:02}"));
            std::fs::create_dir(&sub).expect("create history folder");
            let loc = Location::local(sub);
            host.app().open(loc.clone());
            shows(&mut host, &loc, "history step");
        }
        let tall_loc = Location::local(&tall);
        host.app().open(tall_loc.clone());
        shows(&mut host, &tall_loc, "tall listing");
        assert!(
            host.run_until(PATIENCE, |h| {
                h.app().list.single.pane.source().len() == 120
            }),
            "all 120 rows listed"
        );
        idle(&mut host);

        let list_scroll = |h: &Offscreen| h.app().list.single.pane.collection().scroll_offset();
        assert_eq!(list_scroll(&host), 0.0);

        // 1. Wheel inside Back history scrolls the history menu without closing it.
        right_click(&mut host, "list-back");
        assert!(
            host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()),
            "Back history opened"
        );
        idle(&mut host);
        let item0_before = live_element(&mut host, "pane-history-item-back-0").rect[1];
        let menu_box = live_element(&mut host, "pane-history-menu").visible;
        wheel_down_at(
            &mut host,
            (
                menu_box[0] + menu_box[2] / 2.0,
                menu_box[1] + menu_box[3] / 2.0,
            ),
        );
        assert!(
            host.app().pane_header.menu.is_open(),
            "wheel inside Back history keeps it open"
        );
        let item0_after = live_element(&mut host, "pane-history-item-back-0").rect[1];
        assert!(
            item0_after < item0_before,
            "wheel inside Back history scrolls its items ({item0_before} -> {item0_after})"
        );
        assert_eq!(
            list_scroll(&host),
            0.0,
            "wheel inside Back history does not scroll the listing"
        );

        // 2. Wheel outside over the sidebar closes Back history without scrolling the listing or sidebar.
        let sidebar_home = centre(&mut host, "sidebar-place-home");
        let sidebar_before = live_element(&mut host, "sidebar-place-home").rect[1];
        wheel_down_at(&mut host, sidebar_home);
        assert!(
            host.run_until(PATIENCE, |h| !h.app().pane_header.menu.is_open()),
            "wheel over sidebar closes Back history"
        );
        assert_eq!(
            list_scroll(&host),
            0.0,
            "wheel over sidebar does not scroll the listing"
        );
        assert_eq!(
            live_element(&mut host, "sidebar-place-home").rect[1],
            sidebar_before,
            "wheel over sidebar does not scroll the sidebar"
        );

        // 3. Wheel outside over the listing closes Back history and scrolls the listing.
        right_click(&mut host, "list-back");
        assert!(
            host.run_until(PATIENCE, |h| h.app().pane_header.menu.is_open()),
            "Back history reopened"
        );
        idle(&mut host);
        let list_rect = live_element(&mut host, "list").visible;
        let menu_box = live_element(&mut host, "pane-history-menu").visible;
        let outside_x = (menu_box[0] + menu_box[2] + 40.0).min(list_rect[0] + list_rect[2] - 20.0);
        let outside_y = list_rect[1] + list_rect[3] - 40.0;
        wheel_down_at(&mut host, (outside_x, outside_y));
        assert!(
            host.run_until(PATIENCE, |h| !h.app().pane_header.menu.is_open()),
            "wheel over listing closes Back history"
        );
        assert!(
            host.run_until(PATIENCE, |h| list_scroll(h) > 0.0),
            "wheel over listing forwards and scrolls the listing"
        );
    });
}
