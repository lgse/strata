// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::services::OperationRequestId;

use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, held, hosted, hosted_after, send_key},
};

const MODULE: &str = "trash::tests";

fn listed(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "the folder's listing");
    while host.turn() {}
    folder
}

fn key(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

/// Selects the entry at `location` alone, as a click does, with the keyboard on it.
fn select(host: &mut Offscreen, location: &Location) {
    let location = location.clone();
    host.runtime().update(move |app: &mut App, tx| {
        let id = crate::shell::id_of(app, &location);
        let view = crate::shell::shown_view(app).expect("a view");
        (view.rows.select_only)(app, (0, id), tx);
    });
    while host.turn() {}
}

fn trashed_count() -> usize {
    let files = glib::user_data_dir().join("Trash/files");
    std::fs::read_dir(files).map_or(0, Iterator::count)
}

#[test]
fn delete_moves_the_selected_file_to_the_trash() {
    hosted(
        MODULE,
        "delete_moves_the_selected_file_to_the_trash",
        |mut host| {
            let folder = listed(&mut host);
            let todo = folder.path().join("todo.txt");
            select(&mut host, &Location::local(&todo));

            key(&mut host, Key::Function(2), Mods::default());
            let editing = host.run_until(PATIENCE, |host| host.app().rename.state.is_open());
            assert!(editing, "the editor");
            key(&mut host, Key::Delete, Mods::default());
            assert!(todo.exists(), "Delete in the field trashes nothing");
            key(&mut host, Key::Escape, Mods::default());

            key(&mut host, Key::Delete, Mods::default());
            let gone = host.run_until(PATIENCE, |_| !todo.exists());
            assert!(gone, "todo.txt went nowhere");
            assert_eq!(trashed_count(), 1, "the Trash holds it");

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            key(&mut host, Key::Command('z'), ctrl);
            assert!(host.run_until(PATIENCE, |_| todo.exists()), "undo");
        },
    );
}

#[test]
fn a_running_delete_is_a_job_of_its_own_that_the_next_operation_does_not_replace() {
    hosted(
        MODULE,
        "a_running_delete_is_a_job_of_its_own_that_the_next_operation_does_not_replace",
        |mut host| {
            let folder = listed(&mut host);
            select(&mut host, &Location::local(folder.path().join("todo.txt")));
            host.runtime()
                .update(|app: &mut App, _| held::hold_deletes(app.browser()));

            key(&mut host, Key::Delete, Mods::default());

            // The browser's own operation is the one the next rename, paste or delete cancels.
            let browser = host.app().browser();
            assert!(browser.has_background_operations(), "the delete is docked");
            assert!(!browser.has_foreground_operation());
        },
    );
}

#[test]
fn trashing_an_open_folder_from_its_row_moves_on_to_the_next() {
    hosted(
        MODULE,
        "trashing_an_open_folder_from_its_row_moves_on_to_the_next",
        |mut host| {
            let folder = listed(&mut host);
            let archive = Location::local(folder.path().join("archive"));
            // A click on it: selected, and its column open.
            let target = archive.clone();
            host.runtime().update(move |app: &mut App, _| {
                let id = crate::shell::id_of(app, &target);
                let view = crate::shell::shown_view(app).expect("a view");
                let position = (view.rows.position)(app, (0, id)).expect("its row");
                app.browser.activate(0, position);
            });
            let opened = host.run_until(PATIENCE, |host| {
                host.app().browser().location_at(1).as_ref() == Some(&archive)
            });
            assert!(opened, "the folder's column");
            host.runtime().update(|app: &mut App, _| {
                app.browser.set_active_column(1);
            });
            while host.turn() {}

            let mut outcome = None;
            host.runtime().update(|app: &mut App, tx| {
                let row = On::Row((0, crate::shell::id_of(app, &archive)));
                outcome = Some(run(app, "trash", row, tx));
                // Before the deletion lands, the keyboard is on the folder's row above.
                assert_eq!(app.browser.active_depth(), Some(0));
                let focused = app.browser.focused_entry().map(|entry| entry.location);
                assert_eq!(focused.as_ref(), Some(&archive));
            });
            assert_eq!(outcome, Some(Outcome::Ran));
            let path = folder.path().join("archive");
            assert!(
                host.run_until(PATIENCE, |_| !path.exists()),
                "archive went nowhere"
            );
            let documents = Location::local(folder.path().join("documents"));
            let next = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .focused_entry()
                    .is_some_and(|entry| entry.location == documents)
            });
            assert!(next, "the cursor on the next folder");
        },
    );
}

#[test]
fn outside_columns_delete_with_nothing_selected_trashes_nothing() {
    hosted_after(
        MODULE,
        "outside_columns_delete_with_nothing_selected_trashes_nothing",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let folder = listed(&mut host);
            let todo = folder.path().join("todo.txt");
            select(&mut host, &Location::local(&todo));
            key(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().browser().selected_entries().is_empty(),
                "Escape cleared the selection"
            );

            key(&mut host, Key::Delete, Mods::default());
            host.run_until(std::time::Duration::from_millis(500), |_| false);
            assert!(todo.exists(), "Delete trashed the cursor's entry");
            assert_eq!(trashed_count(), 0);
        },
    );
}

fn nodes<'a>(node: &'a serde_json::Value, role: &str, found: &mut Vec<&'a serde_json::Value>) {
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if child["role"] == role {
            found.push(child);
        }
        nodes(child, role, found);
    }
}

/// The open dialog's name and the name of the button that has the keyboard.
fn dialog(host: &Offscreen) -> Option<(String, Option<String>)> {
    let tree = host.tree();
    let mut dialogs = Vec::new();
    nodes(&tree, "dialog", &mut dialogs);
    let dialog = dialogs.first()?;
    let mut buttons = Vec::new();
    nodes(dialog, "button", &mut buttons);
    nodes(dialog, "default-button", &mut buttons);
    let focused = buttons.iter().find(|button| {
        button["states"]
            .as_array()
            .is_some_and(|states| states.iter().any(|state| state == "focused"))
    });
    let name = |node: &serde_json::Value| node["name"].as_str().unwrap_or_default().to_owned();
    Some((name(dialog), focused.map(|button| name(button))))
}

fn wait_for_dialog(host: &mut Offscreen) -> (String, Option<String>) {
    let shown = host.run_until(PATIENCE, |host| dialog(host).is_some());
    let opened = dialog(host);
    assert!(shown, "no dialog");
    opened.expect("the dialog")
}

fn wait_for_no_dialog(host: &mut Offscreen) {
    let closed = host.run_until(PATIENCE, |host| dialog(host).is_none());
    assert!(closed, "the dialog stayed: {:?}", dialog(host));
}

#[test]
fn shift_delete_asks_and_deletes_for_good_only_when_confirmed() {
    hosted(
        MODULE,
        "shift_delete_asks_and_deletes_for_good_only_when_confirmed",
        |mut host| {
            let folder = listed(&mut host);
            let todo = folder.path().join("todo.txt");
            select(&mut host, &Location::local(&todo));
            key(&mut host, Key::Delete, shift());
            let (name, focused) = wait_for_dialog(&mut host);
            assert_eq!(name, "Permanently delete 1 item?");
            assert_eq!(focused.as_deref(), Some("Permanently delete 1 item"));
            let button = |host: &mut Offscreen, key: &str| {
                host.runtime()
                    .elements()
                    .into_iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("expected dialog button {key}"))
            };
            let primary = button(&mut host, "delete-confirm-1-primary");
            assert!(
                primary.focused && primary.focus_visible,
                "Shift+Delete confirmation must immediately show the focus ring on the confirm button"
            );
            key(&mut host, Key::Left, Mods::default());
            let secondary = button(&mut host, "delete-confirm-1-secondary");
            let primary = button(&mut host, "delete-confirm-1-primary");
            assert!(secondary.focused && secondary.focus_visible);
            assert!(!primary.focused && !primary.focus_visible);
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            host.run_until(std::time::Duration::from_millis(300), |_| false);
            assert!(todo.exists(), "Escape deleted it");

            key(&mut host, Key::Delete, shift());
            wait_for_dialog(&mut host);
            key(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |_| !todo.exists()), "not deleted");
            wait_for_no_dialog(&mut host);
            assert_eq!(trashed_count(), 0, "it went past the Trash");
        },
    );
}

#[test]
fn a_trash_the_location_refused_asks_to_delete_for_good() {
    hosted(
        MODULE,
        "a_trash_the_location_refused_asks_to_delete_for_good",
        |mut host| {
            let folder = listed(&mut host);
            let todo = Location::local(folder.path().join("todo.txt"));
            host.runtime().update(|app: &mut App, _| {
                let entry = app
                    .browser
                    .entries_named(&std::collections::HashSet::from(["todo.txt".to_owned()]))
                    .pop()
                    .expect("the entry");
                let request_id = OperationRequestId(1);
                app.trash.foreground_trashing = Some((request_id, vec![entry]));
                super::delete_error::completed_with_errors(
                    app,
                    Some(request_id),
                    super::delete_error::Failed {
                        message: "todo.txt: This location doesn't support Trash.".into(),
                        retryable: vec![todo.clone()],
                        others_failed: false,
                        blocker: None,
                    },
                );
            });
            let (name, focused) = wait_for_dialog(&mut host);
            assert_eq!(name, "Permanently delete 1 item?");
            assert_eq!(focused.as_deref(), Some("Cancel"));
            key(&mut host, Key::Enter, Mods::default());
            wait_for_no_dialog(&mut host);
            assert!(folder.path().join("todo.txt").exists(), "Cancel deleted it");
        },
    );
}

/// The key of the element that has the keyboard.
fn focused_key(host: &mut Offscreen) -> Option<String> {
    host.runtime()
        .elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .and_then(|element| element.key)
}

fn view_key(host: &Offscreen) -> String {
    crate::shell::view_focus(host.app())
        .expect("a view")
        .to_owned()
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

#[test]
fn the_delete_is_no_default_button() {
    hosted(MODULE, "the_delete_is_no_default_button", |mut host| {
        let folder = listed(&mut host);
        select(&mut host, &Location::local(folder.path().join("todo.txt")));
        key(&mut host, Key::Delete, shift());
        wait_for_dialog(&mut host);

        let tree = host.tree();
        let mut defaults = Vec::new();
        nodes(&tree, "default-button", &mut defaults);
        let names: Vec<&str> = defaults
            .iter()
            .filter_map(|node| node["name"].as_str())
            .collect();
        assert_eq!(
            names,
            Vec::<&str>::new(),
            "a default button in the confirmation"
        );
    });
}

#[test]
fn a_confirmation_asked_while_one_is_open_waits_for_it() {
    hosted(
        MODULE,
        "a_confirmation_asked_while_one_is_open_waits_for_it",
        |mut host| {
            let folder = listed(&mut host);
            let (todo, readme) = (
                folder.path().join("todo.txt"),
                folder.path().join("readme.md"),
            );
            select(&mut host, &Location::local(&todo));
            key(&mut host, Key::Delete, shift());
            wait_for_dialog(&mut host);

            let retry = Location::local(&readme);
            let refused = move |app: &mut App| {
                let names = std::collections::HashSet::from(["readme.md".to_owned()]);
                let request_id = OperationRequestId(1);
                app.trash.foreground_trashing =
                    Some((request_id, app.browser.entries_named(&names)));
                super::delete_error::completed_with_errors(
                    app,
                    Some(request_id),
                    super::delete_error::Failed {
                        message: "readme.md: This location doesn't support Trash.".into(),
                        retryable: vec![retry.clone()],
                        others_failed: false,
                        blocker: None,
                    },
                );
            };
            let first = refused.clone();
            host.runtime().update(move |app: &mut App, _| first(app));
            while host.turn() {}
            let (name, focused) = dialog(&host).expect("the first dialog");
            assert_eq!(name, "Permanently delete 1 item?");
            assert_eq!(focused.as_deref(), Some("Permanently delete 1 item"));

            // The confirm, and the event racing it before the part's poll.
            host.runtime().update(move |app: &mut App, _| {
                super::confirmed(app);
                refused(app);
            });
            while host.turn() {}
            assert!(
                host.run_until(PATIENCE, |_| !todo.exists()),
                "the confirm was dropped"
            );
            let reopened = host.run_until(PATIENCE, |host| {
                dialog(host).is_some_and(|(_, focused)| focused.as_deref() == Some("Cancel"))
            });
            assert!(
                reopened,
                "the retry opened with Cancel: {:?}",
                dialog(&host)
            );
            key(&mut host, Key::Enter, Mods::default());
            wait_for_no_dialog(&mut host);
            assert!(readme.exists(), "Return deleted the retry set");
        },
    );
}

#[test]
fn closing_the_confirmation_gives_the_keyboard_back_to_the_listing() {
    hosted(
        MODULE,
        "closing_the_confirmation_gives_the_keyboard_back_to_the_listing",
        |mut host| {
            let folder = listed(&mut host);
            let todo = folder.path().join("todo.txt");
            select(&mut host, &Location::local(&todo));
            let view = view_key(&host);

            key(&mut host, Key::Delete, shift());
            wait_for_dialog(&mut host);
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            while host.turn() {}
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(view.as_str()),
                "after Cancel"
            );

            key(&mut host, Key::Delete, shift());
            wait_for_dialog(&mut host);
            key(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |_| !todo.exists()), "the delete");
            wait_for_no_dialog(&mut host);
            while host.turn() {}
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(view.as_str()),
                "after the delete"
            );
        },
    );
}

/// Clicks the open menu's row named `name`, as a person does.
fn click_menu_row(host: &mut Offscreen, name: &str) {
    let tree = host.tree();
    let mut rows = Vec::new();
    nodes(&tree, "menu-item", &mut rows);
    let row = rows
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no menu row {name}"));
    let key = row["key"].as_str().expect("a keyed row").to_owned();
    let elements = host.runtime().elements();
    let shown = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key.as_str()))
        .expect("the row is drawn");
    let [x, y, w, h] = shown.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    while host.turn() {}
}

#[test]
fn a_confirmation_from_the_menu_gives_the_keyboard_back_to_the_listing() {
    hosted(
        MODULE,
        "a_confirmation_from_the_menu_gives_the_keyboard_back_to_the_listing",
        |mut host| {
            let folder = listed(&mut host);
            let todo = Location::local(folder.path().join("todo.txt"));
            select(&mut host, &todo);
            let view = view_key(&host);
            host.runtime().update(|app: &mut App, tx| {
                let request = crate::menus::Request {
                    depth: 0,
                    entry: Some(crate::shell::id_of(app, &todo)),
                    anchor: strata_components::contract::Rect::new(60.0, 60.0, 0.0, 0.0),
                };
                crate::menus::open(app, request, tx);
            });
            while host.turn() {}
            click_menu_row(&mut host, "Permanently delete");
            wait_for_dialog(&mut host);

            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            while host.turn() {}
            assert_eq!(focused_key(&mut host).as_deref(), Some(view.as_str()));
        },
    );
}

#[test]
fn a_waiting_retry_for_what_was_just_deleted_does_not_open() {
    hosted(
        MODULE,
        "a_waiting_retry_for_what_was_just_deleted_does_not_open",
        |mut host| {
            let folder = listed(&mut host);
            let todo = folder.path().join("todo.txt");
            let location = Location::local(&todo);
            select(&mut host, &location);
            key(&mut host, Key::Delete, shift());
            wait_for_dialog(&mut host);

            host.runtime().update(move |app: &mut App, _| {
                let names = std::collections::HashSet::from(["todo.txt".to_owned()]);
                let request_id = OperationRequestId(1);
                app.trash.foreground_trashing =
                    Some((request_id, app.browser.entries_named(&names)));
                super::delete_error::completed_with_errors(
                    app,
                    Some(request_id),
                    super::delete_error::Failed {
                        message: "todo.txt: This location doesn't support Trash.".into(),
                        retryable: vec![location],
                        others_failed: false,
                        blocker: None,
                    },
                );
                super::confirmed(app);
            });
            while host.turn() {}
            assert!(host.run_until(PATIENCE, |_| !todo.exists()), "the delete");
            wait_for_no_dialog(&mut host);
            host.run_until(std::time::Duration::from_millis(300), |_| false);
            assert!(
                dialog(&host).is_none(),
                "a retry opened for what was deleted"
            );
        },
    );
}

fn home() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("HOME").expect("the test's home"))
}

fn seeded_trash(items: usize) -> std::path::PathBuf {
    let trash = home().join("seeded-trash");
    std::fs::create_dir_all(&trash).expect("the Trash");
    for n in 0..items {
        std::fs::write(trash.join(format!("item-{n}.txt")), "hello").expect("an item");
    }
    if items > 0 {
        std::fs::create_dir_all(trash.join("folder")).expect("a folder");
    }
    super::empty::use_test_root(&trash);
    trash
}

fn held(trash: &std::path::Path) -> usize {
    std::fs::read_dir(trash).map_or(0, Iterator::count)
}

fn empty_trash(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx| {
        assert_eq!(run(app, "empty-trash", On::Focus, tx), Outcome::Ran);
    });
    while host.turn() {}
}

#[test]
fn empty_trash_asks_and_empties_only_when_confirmed() {
    hosted_after(
        MODULE,
        "empty_trash_asks_and_empties_only_when_confirmed",
        || {
            seeded_trash(2);
        },
        |mut host| {
            let trash = home().join("seeded-trash");
            assert_eq!(held(&trash), 3);
            empty_trash(&mut host);
            let (name, focused) = wait_for_dialog(&mut host);
            let confirming = host.run_until(PATIENCE, |host| {
                dialog(host).is_some_and(|(name, _)| name == "Empty Trash?")
            });
            assert!(confirming, "the confirmation, not {name:?}");
            let (_, focused_now) = dialog(&host).expect("the confirmation");
            assert_eq!(
                focused_now.as_deref(),
                Some("Empty Trash"),
                "first {focused:?}"
            );
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            host.run_until(std::time::Duration::from_millis(300), |_| false);
            assert_eq!(held(&trash), 3, "Escape emptied the Trash");

            empty_trash(&mut host);
            let confirming = host.run_until(PATIENCE, |host| {
                dialog(host).is_some_and(|(name, _)| name == "Empty Trash?")
            });
            assert!(confirming, "the confirmation again");
            key(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| held(&trash) == 0),
                "the Trash still holds {}",
                held(&trash)
            );
            wait_for_no_dialog(&mut host);
            assert!(trash.exists(), "the Trash itself stays");
        },
    );
}

#[test]
fn only_the_open_confirmation_empties_the_trash() {
    hosted_after(
        MODULE,
        "only_the_open_confirmation_empties_the_trash",
        || {
            seeded_trash(1);
        },
        |mut host| {
            let trash = home().join("seeded-trash");
            host.runtime().update(|app: &mut App, tx| {
                run(app, "empty-trash", On::Focus, tx);
                super::empty::confirmed(app);
                assert_eq!(super::empty::shown(app), Some((true, "measuring")));
            });
            let confirming = host.run_until(PATIENCE, |host| {
                dialog(host).is_some_and(|(name, _)| name == "Empty Trash?")
            });
            assert!(confirming, "the confirmation");
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            host.runtime()
                .update(|app: &mut App, _| super::empty::confirmed(app));
            host.run_until(std::time::Duration::from_millis(300), |_| false);
            assert_eq!(
                held(&trash),
                2,
                "a press off the open confirmation emptied the Trash"
            );
        },
    );
}

/// An empty Trash asks nothing: the measuring dialog closes when the walk finds nothing.
#[test]
fn an_empty_trash_asks_nothing() {
    hosted_after(
        MODULE,
        "an_empty_trash_asks_nothing",
        || {
            seeded_trash(0);
        },
        |mut host| {
            empty_trash(&mut host);
            let closed = host.run_until(PATIENCE, |host| {
                super::empty::shown(host.app()) == Some((false, "measuring"))
            });
            assert!(
                closed,
                "the measuring dialog closes: {:?}",
                super::empty::shown(host.app())
            );
        },
    );
}

/// A Trash that cannot be read says so (`finish_trash_summary`).
#[test]
fn a_trash_that_cannot_be_read_says_so() {
    hosted_after(
        MODULE,
        "a_trash_that_cannot_be_read_says_so",
        || super::empty::use_test_root(&home().join("no-such-trash")),
        |mut host| {
            empty_trash(&mut host);
            let said = host.run_until(PATIENCE, |host| {
                dialog(host).is_some_and(|(name, _)| name == "Unable to read Trash")
            });
            assert!(said, "the error, not {:?}", dialog(&host));
        },
    );
}

struct DirectoryWalkGuard;

impl DirectoryWalkGuard {
    fn hold() -> Self {
        super::sizes::reset_test_directory_walks();
        super::sizes::hold_test_directory_walks(true);
        Self
    }
}

impl Drop for DirectoryWalkGuard {
    fn drop(&mut self) {
        super::sizes::hold_test_directory_walks(false);
        super::sizes::reset_test_directory_walks();
    }
}

fn open_dir_and_wait(host: &mut Offscreen, path: &std::path::Path, expected_count: usize) {
    host.app().open(Location::local(path));
    let listed = host.run_until(PATIENCE, |host| {
        host.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|counts| counts.total == expected_count)
    });
    assert!(listed, "folder listing reached {expected_count} entries");
    while host.turn() {}
}

fn listed_entry(host: &Offscreen, name: &str) -> strata_core::model::FileEntry {
    host.app()
        .browser()
        .entries_named(&std::collections::HashSet::from([name.to_owned()]))
        .pop()
        .unwrap_or_else(|| panic!("expected listed entry {name:?}"))
}

fn symlink_size_label(path: &std::path::Path) -> String {
    let len = std::fs::symlink_metadata(path)
        .expect("symlink metadata")
        .len();
    super::sizes::size_text(&strata_core::model::MetadataValue::Known(len))
}

#[test]
fn trash_confirmation_sizes_visible_file_symlinks_without_walking_directories() {
    hosted(
        MODULE,
        "trash_confirmation_sizes_visible_file_symlinks_without_walking_directories",
        |mut host| {
            let _guard = DirectoryWalkGuard::hold();
            let folder = tempfile::tempdir().expect("tempdir");
            let target = folder.path().join("target.txt");
            let link = folder.path().join("link.txt");
            let sub_dir = folder.path().join("sub_dir");
            std::fs::write(&target, vec![b'a'; 4096]).expect("target");
            std::os::unix::fs::symlink("target.txt", &link).expect("symlink");
            std::fs::create_dir(&sub_dir).expect("sub_dir");
            std::fs::write(sub_dir.join("nested.bin"), vec![b'b'; 2048]).expect("nested");

            open_dir_and_wait(&mut host, folder.path(), 3);
            let dir_entry = listed_entry(&host, "sub_dir");
            let link_entry = listed_entry(&host, "link.txt");
            let target_entry = listed_entry(&host, "target.txt");
            assert_eq!(dir_entry.kind, strata_core::model::EntryKind::Directory);
            assert_eq!(
                link_entry.kind,
                strata_core::model::EntryKind::FileSymbolicLink
            );

            let expected_link_size = symlink_size_label(&link);
            // Put the directory before the symlink so any directory walk would both
            // increment the counter and block on the hold gate before reaching the link.
            let selection = vec![dir_entry, link_entry.clone()];
            host.runtime().update(move |app: &mut App, _| {
                super::show(app, selection, super::Kind::Trash);
                let confirm = app.trash.confirm.as_ref().expect("confirm");
                assert!(!confirm.sizing);
                assert_eq!(confirm.subtitle, "2 items");
                assert_eq!(confirm.metadata, vec!["Folder", "—"]);
            });

            let resolved = host.run_until(PATIENCE, |host| {
                host.app()
                    .trash
                    .confirm
                    .as_ref()
                    .is_some_and(|confirm| confirm.metadata.get(1) == Some(&expected_link_size))
            });
            assert!(
                resolved,
                "Kind::Trash should resolve visible file symlink size without walking directories"
            );
            assert_eq!(
                super::sizes::test_directory_walks(),
                0,
                "Kind::Trash must never walk selected directories"
            );
            let confirm = host.app().trash.confirm.as_ref().expect("confirm");
            assert_eq!(confirm.subtitle, "2 items");
            assert!(!confirm.sizing);

            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);

            // A file symlink past MAX_ROWS does not start a background size task for Kind::Trash.
            let mut hidden_link_selection = vec![target_entry; super::dialog::MAX_ROWS];
            hidden_link_selection.push(link_entry);
            host.runtime().update(move |app: &mut App, _| {
                super::show(app, hidden_link_selection, super::Kind::Trash);
                assert!(
                    app.trash.sizing.is_none(),
                    "Kind::Trash with only hidden symlinks past MAX_ROWS should not spawn sizing"
                );
            });
        },
    );
}

#[test]
fn permanent_delete_streams_symlink_size_before_directory_walk_finishes() {
    hosted(
        MODULE,
        "permanent_delete_streams_symlink_size_before_directory_walk_finishes",
        |mut host| {
            let _guard = DirectoryWalkGuard::hold();
            let folder = tempfile::tempdir().expect("tempdir");
            let target = folder.path().join("target.txt");
            let link = folder.path().join("link.txt");
            let sub_dir = folder.path().join("sub_dir");
            std::fs::write(&target, vec![b'a'; 4096]).expect("target");
            std::os::unix::fs::symlink("target.txt", &link).expect("symlink");
            std::fs::create_dir(&sub_dir).expect("sub_dir");
            std::fs::write(sub_dir.join("nested.bin"), vec![b'b'; 2048]).expect("nested");

            open_dir_and_wait(&mut host, folder.path(), 3);
            let link_entry = listed_entry(&host, "link.txt");
            let dir_entry = listed_entry(&host, "sub_dir");
            let expected_link_size = symlink_size_label(&link);
            let link_len = std::fs::symlink_metadata(&link).expect("symlink").len();
            let expected_total_size = strata_core::i18n::file_size(link_len.saturating_add(2048));

            for kind in [super::Kind::Permanent, super::Kind::TrashUnavailable] {
                super::sizes::reset_test_directory_walks();
                super::sizes::hold_test_directory_walks(true);
                let selection = vec![link_entry.clone(), dir_entry.clone()];
                host.runtime().update(move |app: &mut App, _| {
                    super::show(app, selection, kind);
                });

                // Symlink metadata must publish while the directory walk is still paused.
                let streamed = host.run_until(PATIENCE, |host| {
                    super::sizes::test_directory_walks() == 1
                        && host.app().trash.confirm.as_ref().is_some_and(|confirm| {
                            confirm.metadata.first() == Some(&expected_link_size)
                        })
                });
                assert!(
                    streamed,
                    "{kind:?}: symlink size must publish before directory walk finishes"
                );
                {
                    let confirm = host.app().trash.confirm.as_ref().expect("confirm");
                    assert!(
                        confirm.sizing,
                        "{kind:?}: sizing must still be in progress while directory walk is held"
                    );
                    assert_eq!(confirm.subtitle, "2 items");
                }

                super::sizes::hold_test_directory_walks(false);
                let finished = host.run_until(PATIENCE, |host| {
                    host.app()
                        .trash
                        .confirm
                        .as_ref()
                        .is_some_and(|confirm| !confirm.sizing)
                });
                assert!(finished, "{kind:?}: permanent delete sizing should finish");
                let confirm = host.app().trash.confirm.as_ref().expect("confirm");
                assert_eq!(confirm.metadata.first(), Some(&expected_link_size));
                assert!(
                    confirm.subtitle.contains("2 items")
                        && confirm.subtitle.contains(&expected_total_size)
                        && confirm.subtitle.contains("will be permanently deleted"),
                    "{kind:?}: unexpected permanent delete subtitle {:?}",
                    confirm.subtitle
                );
                assert_eq!(super::sizes::test_directory_walks(), 1);

                key(&mut host, Key::Escape, Mods::default());
                wait_for_no_dialog(&mut host);
            }
        },
    );
}

#[test]
fn stale_confirmation_size_updates_are_discarded_after_close_and_reopen() {
    hosted(
        MODULE,
        "stale_confirmation_size_updates_are_discarded_after_close_and_reopen",
        |mut host| {
            let _guard = DirectoryWalkGuard::hold();
            let folder = tempfile::tempdir().expect("tempdir");
            let target_a = folder.path().join("target_a.txt");
            let link_a = folder.path().join("link_a.txt");
            let dir_a = folder.path().join("dir_a");
            let target_b = folder.path().join("longer_target_b.txt");
            let link_b = folder.path().join("link_b.txt");
            std::fs::write(&target_a, vec![b'a'; 1024]).expect("target_a");
            std::os::unix::fs::symlink("target_a.txt", &link_a).expect("link_a");
            std::fs::create_dir(&dir_a).expect("dir_a");
            std::fs::write(dir_a.join("nested.bin"), vec![b'b'; 2048]).expect("nested");
            std::fs::write(&target_b, vec![b'c'; 512]).expect("target_b");
            std::os::unix::fs::symlink("longer_target_b.txt", &link_b).expect("link_b");

            open_dir_and_wait(&mut host, folder.path(), 5);
            let link_a_entry = listed_entry(&host, "link_a.txt");
            let dir_a_entry = listed_entry(&host, "dir_a");
            let link_b_entry = listed_entry(&host, "link_b.txt");
            let expected_link_b_size = symlink_size_label(&link_b);

            let first = vec![link_a_entry, dir_a_entry];
            host.runtime().update(move |app: &mut App, _| {
                super::show(app, first, super::Kind::Permanent);
            });
            let walking = host.run_until(PATIENCE, |_| super::sizes::test_directory_walks() == 1);
            assert!(walking, "generation 1 directory walk started");

            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);

            let second = vec![link_b_entry];
            host.runtime().update(move |app: &mut App, _| {
                super::show(app, second, super::Kind::Trash);
                super::publish_link_size(
                    &app.trash.later,
                    1,
                    0,
                    &strata_core::model::MetadataValue::Known(999_999),
                );
            });
            super::sizes::hold_test_directory_walks(false);

            let resolved =
                host.run_until(PATIENCE, |host| {
                    host.app().trash.confirm.as_ref().is_some_and(|confirm| {
                        confirm.metadata.first() == Some(&expected_link_b_size)
                    })
                });
            assert!(resolved, "generation 2 link size resolved");
            while host.turn() {}
            {
                let confirm = host.app().trash.confirm.as_ref().expect("confirm");
                assert_eq!(confirm.generation, 2);
                assert_eq!(confirm.metadata, vec![expected_link_b_size.clone()]);
                assert_eq!(confirm.subtitle, "1 file");
                assert!(!confirm.sizing);
            }

            // An update queued after the dialog closes is also ignored.
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);
            host.runtime().update(|app: &mut App, _| {
                super::publish_link_size(
                    &app.trash.later,
                    2,
                    0,
                    &strata_core::model::MetadataValue::Known(888_888),
                );
            });
            while host.turn() {}
            let confirm = host.app().trash.confirm.as_ref().expect("closed confirm");
            assert_eq!(confirm.metadata, vec![expected_link_b_size]);
        },
    );
}

#[test]
fn shift_delete_respects_can_delete_capability_on_readonly_and_writable_folders() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    hosted(
        MODULE,
        "shift_delete_respects_can_delete_capability_on_readonly_and_writable_folders",
        |mut host| {
            use std::os::unix::fs::PermissionsExt;

            let root = tempfile::tempdir().expect("tempdir");
            let ro_dir = root.path().join("readonly-dir");
            std::fs::create_dir(&ro_dir).expect("ro_dir");
            let locked = ro_dir.join("locked.txt");
            std::fs::write(&locked, b"locked").expect("locked file");
            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555))
                .expect("chmod 0555");

            let rw_dir = root.path().join("writable-dir");
            std::fs::create_dir(&rw_dir).expect("rw_dir");
            let ro_file = rw_dir.join("readonly-file.txt");
            std::fs::write(&ro_file, b"readonly").expect("ro_file");
            std::fs::set_permissions(&ro_file, std::fs::Permissions::from_mode(0o444))
                .expect("chmod 0444");

            // 1. Read-only directory (`can_delete == Some(false)`): Shift+Delete and 10xer
            //    permanent delete must NOT open the confirmation dialog.
            open_dir_and_wait(&mut host, &ro_dir, 1);
            assert_eq!(
                host.app().browser().can_delete_at(0),
                Some(false),
                "read-only directory must report can_delete == Some(false)"
            );
            select(&mut host, &Location::local(&locked));
            key(&mut host, Key::Delete, shift());
            assert!(
                dialog(&host).is_none() && !host.app().trash.open,
                "Shift+Delete must not open confirmation when can_delete is false"
            );
            host.runtime().update(|app: &mut App, _| {
                let entry = app
                    .browser
                    .entry_at(0, 0)
                    .expect("listed entry in read-only dir");
                super::request_confirmed_delete(app, vec![entry], true);
            });
            while host.turn() {}
            assert!(
                dialog(&host).is_none() && !host.app().trash.open,
                "confirmed permanent delete must not open when can_delete is false"
            );

            // 2. Writable directory containing a read-only (0o444) file (`can_delete == Some(true)`):
            //    POSIX unlinking depends on parent write permission, so Shift+Delete MUST still open.
            open_dir_and_wait(&mut host, &rw_dir, 1);
            assert_eq!(
                host.app().browser().can_delete_at(0),
                Some(true),
                "writable directory with 0o444 file must report can_delete == Some(true)"
            );
            select(&mut host, &Location::local(&ro_file));
            key(&mut host, Key::Delete, shift());
            let (title, _) = wait_for_dialog(&mut host);
            assert_eq!(title, "Permanently delete 1 item?");
            key(&mut host, Key::Escape, Mods::default());
            wait_for_no_dialog(&mut host);

            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755))
                .expect("restore ro_dir perms");
            std::fs::set_permissions(&ro_file, std::fs::Permissions::from_mode(0o644))
                .expect("restore ro_file perms");
        },
    );
}
