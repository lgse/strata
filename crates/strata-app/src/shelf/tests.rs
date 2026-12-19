// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use rune::{Key, Mods};
use strata_components::{
    collection::element::RowMarks,
    contract::dnd::{DropAction, DropActions, DropOffer},
    shelf_drawer::LIST_KEY,
};
use strata_core::model::Location;
use strata_fs::adapters::{FsQuirks, Quirks};

use super::drawer;
use crate::{
    clipboard,
    host::offscreen::Offscreen,
    portal::local_uri,
    preview, shell,
    test_support::{
        PATIENCE, fixture,
        remote::remote_file_entry,
        view::{all, hosted_in, hosted_with, idle, press, text},
    },
};

const MODULE: &str = "shelf::tests";

fn hosted_tenxer(name: &str, run: impl FnOnce(Offscreen)) {
    hosted_with(MODULE, "list", "tenxer_mode = true\n".into(), name, run);
}

fn focus_files(host: &mut Offscreen) {
    host.runtime()
        .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
    idle(host);
}

fn focus_folder(host: &mut Offscreen, folder: &Path) {
    let location = Location::local(folder);
    host.app().open(location.clone());
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.active_location().as_ref() == Some(&location)
            && browser.column_snapshot(0).is_some_and(|c| !c.loading)
    }));
    idle(host);
    focus_files(host);
}

fn focus_entry(host: &mut Offscreen, name: &str) {
    assert!(
        host.app()
            .browser()
            .select_entries_by_name_at(0, &[name.to_owned()])
    );
    focus_files(host);
}

fn key(host: &mut Offscreen, text: &str) {
    let mods = Mods {
        shift: text.chars().all(char::is_uppercase),
        ..Mods::default()
    };
    press(host, Key::Text(text.to_owned()), mods);
}

/// Presses the keys of a chord one after another.
fn chord(host: &mut Offscreen, keys: &str) {
    for text in keys.split(' ') {
        key(host, text);
        wait_added(host);
    }
}

fn wait_added(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| !h.app().shelf.pending.any()));
    idle(host);
}

/// Fills `rows` rows from the cursor down: Space toggles one and moves on.
fn fill(host: &mut Offscreen, rows: usize) {
    for _ in 0..rows {
        key(host, " ");
    }
}

fn show_or_hide(host: &mut Offscreen) {
    let mods = Mods {
        ctrl: true,
        alt: true,
        ..Mods::default()
    };
    press(host, Key::Command('b'), mods);
}

fn names(host: &Offscreen) -> Vec<String> {
    let items = &host.app().shelf.items;
    items
        .iter()
        .map(|item| item.entry.display_name.clone())
        .collect()
}

fn focused(host: &Offscreen) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|element| element.focused)
        .and_then(|element| element.key)
}

fn in_files(host: &Offscreen) -> bool {
    focused(host).as_deref() == shell::view_focus(host.app())
}

fn drawn(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .into_iter()
        .any(|element| !element.exiting && element.key.as_deref() == Some(key))
}

/// The key of every row drawn, the listing's and the drawer's alike.
fn row_keys(host: &Offscreen) -> Vec<String> {
    host.elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| element.key)
        .filter(|key| key.starts_with("row-"))
        .collect()
}

fn flash(host: &Offscreen) -> Option<String> {
    host.app().tenxer.flash.text().map(str::to_owned)
}

fn copied_or_cut(host: &Offscreen, path: &Path) -> bool {
    let id = shell::id_of(host.app(), &Location::local(path));
    let marks = clipboard::marks(host.app(), id);
    marks.copied || marks.cut
}

fn staged(host: &Offscreen, path: &Path) -> bool {
    let id = shell::id_of(host.app(), &Location::local(path));
    super::with_marks(host.app(), id, RowMarks::default()).staged
}

#[test]
fn the_chord_adds_from_any_folder_and_leaves_the_selection_alone() {
    hosted_tenxer(
        "the_chord_adds_from_any_folder_and_leaves_the_selection_alone",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let documents = root.path().join("documents");

            // With no fill, the item under the cursor goes in.
            focus_folder(&mut host, &pictures);
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["diagram.txt"]);
            assert_eq!(flash(&host).as_deref(), Some("Added to shelf: 1 item"));
            assert!(staged(&host, &pictures.join("diagram.txt")));
            assert!(!staged(&host, &pictures.join("photo.txt")));
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["diagram.txt"]);
            assert_eq!(flash(&host).as_deref(), Some("Already on the shelf"));

            // A fill goes in whole, and stays the folder's fill.
            focus_folder(&mut host, &documents);
            fill(&mut host, 2);
            let filled = host.app().browser().filled_entries(0).len();
            assert_eq!(filled, 2);
            chord(&mut host, "b b");
            assert_eq!(names(&host).len(), 3);
            assert_eq!(host.app().browser().filled_entries(0).len(), filled);

            // A folder replaces what the shelf held from inside it, and covers the rest of it.
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "pictures");
            chord(&mut host, "b b");
            assert_eq!(names(&host).len(), 3);
            assert!(names(&host).contains(&"pictures".to_owned()));
            assert!(!names(&host).contains(&"diagram.txt".to_owned()));
            focus_folder(&mut host, &pictures);
            focus_entry(&mut host, "photo.txt");
            chord(&mut host, "b b");
            assert_eq!(names(&host).len(), 3);
            assert_eq!(flash(&host).as_deref(), Some("Already on the shelf"));
        },
    );
}

#[test]
fn a_copy_keeps_the_shelf_and_a_move_takes_what_it_moved() {
    hosted_tenxer(
        "a_copy_keeps_the_shelf_and_a_move_takes_what_it_moved",
        |mut host| {
            let root = fixture();
            let (archive, moved) = (root.path().join("archive"), root.path().join("moved"));
            fs::create_dir(&moved).unwrap();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");
            focus_folder(&mut host, &root.path().join("documents"));
            focus_entry(&mut host, "notes.txt");
            chord(&mut host, "b b");

            focus_folder(&mut host, &archive);
            chord(&mut host, "b p");
            assert!(host.run_until(PATIENCE, |_| {
                archive.join("todo.txt").exists() && archive.join("notes.txt").exists()
            }));
            idle(&mut host);
            assert_eq!(names(&host), ["todo.txt", "notes.txt"]);
            assert!(root.path().join("todo.txt").exists());

            focus_folder(&mut host, &moved);
            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| h.app().shelf.items.is_empty()));
            assert!(moved.join("todo.txt").exists() && moved.join("notes.txt").exists());
            assert!(!root.path().join("todo.txt").exists());

            chord(&mut host, "b m");
            assert_eq!(flash(&host).as_deref(), Some("The shelf is empty"));
        },
    );
}

fn chord_labels(host: &Offscreen) -> Vec<(String, String)> {
    host.app()
        .tenxer
        .chord
        .armed()
        .map(|map| {
            map.options
                .iter()
                .map(|option| (option.keycap.clone(), option.label.clone()))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn digits_do_not_take_items_out_and_shift_x_empties_the_shelf() {
    hosted_tenxer(
        "digits_do_not_take_items_out_and_shift_x_empties_the_shelf",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, &root.path().join("documents"));
            fill(&mut host, 3);
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["notes.txt", "report.md", "spreadsheet.csv"]);
            assert!(drawn(&host, "header-shelf"));

            key(&mut host, "b");
            let labels = chord_labels(&host);
            assert!(
                !labels.iter().any(|(cap, _)| cap == "1" || cap == "2"),
                "shelf chord must not offer numbered take-out steps: {labels:?}"
            );
            key(&mut host, "2");
            assert_eq!(names(&host), ["notes.txt", "report.md", "spreadsheet.csv"]);
            assert_eq!(flash(&host).as_deref(), Some("Unknown chord"));

            chord(&mut host, "b X");
            assert_eq!(names(&host), Vec::<String>::new());
            assert_eq!(flash(&host).as_deref(), Some("Shelf emptied"));
            idle(&mut host);
            assert!(!drawn(&host, "header-shelf"));
            assert!(root.path().join("documents/report.md").exists());
        },
    );
}

#[test]
fn b_l_shows_close_the_shelf_and_closes_when_open_and_focused() {
    hosted_tenxer(
        "b_l_shows_close_the_shelf_and_closes_when_open_and_focused",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, &root.path().join("documents"));
            focus_entry(&mut host, "notes.txt");
            chord(&mut host, "b b");

            // Closed: `b` offers "Show the shelf", and `b l` opens and focuses the drawer.
            key(&mut host, "b");
            assert!(chord_labels(&host).contains(&("l".to_owned(), "Show the shelf".to_owned())));
            key(&mut host, "l");
            assert!(super::is_open(host.app()));
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            // Open and focused: `b` offers "Close the shelf", and `b l` closes it.
            key(&mut host, "b");
            let labels = chord_labels(&host);
            assert!(
                labels.contains(&("l".to_owned(), "Close the shelf".to_owned())),
                "expected Close the shelf in drawer chord: {labels:?}"
            );
            key(&mut host, "l");
            assert!(!super::is_open(host.app()) && in_files(&host));
            assert_eq!(names(&host), ["notes.txt"]);

            // Open, non-empty, focus back in files: `b` offers "Show the shelf" and `b l` enters.
            chord(&mut host, "b l");
            key(&mut host, "h");
            assert!(in_files(&host) && super::is_open(host.app()));
            key(&mut host, "b");
            assert!(chord_labels(&host).contains(&("l".to_owned(), "Show the shelf".to_owned())));
            key(&mut host, "l");
            assert!(super::is_open(host.app()));
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            // Emptying leaves focus on Close; `b l` still offers and runs Close the shelf.
            chord(&mut host, "b X");
            key(&mut host, "h");
            assert!(in_files(&host) && super::is_open(host.app()));
            key(&mut host, "b");
            assert!(chord_labels(&host).contains(&("l".to_owned(), "Close the shelf".to_owned())));
            key(&mut host, "l");
            assert!(!super::is_open(host.app()) && in_files(&host));
        },
    );
}

#[test]
fn the_drawer_keeps_its_keys_from_the_files_behind_it() {
    hosted_tenxer(
        "the_drawer_keeps_its_keys_from_the_files_behind_it",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            focus_folder(&mut host, &documents);
            fill(&mut host, 3);
            chord(&mut host, "b b");
            let filled = host.app().browser().filled_entries(0).len();
            assert_eq!(names(&host), ["notes.txt", "report.md", "spreadsheet.csv"]);

            chord(&mut host, "b l");
            assert!(super::is_open(host.app()));
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            // `d` takes a row out; nothing is trashed and no confirmation takes the keyboard.
            key(&mut host, "d");
            assert_eq!(names(&host), ["report.md", "spreadsheet.csv"]);
            assert!(documents.join("notes.txt").exists());
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            // The listing's verbs do nothing from here.
            for verb in ["y", "x", "r", "a", "p", " ", "D"] {
                key(&mut host, verb);
            }
            for name in ["notes.txt", "report.md", "spreadsheet.csv"] {
                assert!(documents.join(name).exists(), "{name}");
                assert!(!copied_or_cut(&host, &documents.join(name)), "{name}");
            }
            assert_eq!(host.app().browser().filled_entries(0).len(), filled);
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            // `j` moves the drawer's cursor, not the listing's.
            key(&mut host, "j");
            key(&mut host, "d");
            assert_eq!(names(&host), ["report.md"]);

            // `h` hands the keys back and leaves the drawer open; the shortcut returns to it.
            key(&mut host, "h");
            assert!(in_files(&host) && super::is_open(host.app()));
            show_or_hide(&mut host);
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            press(&mut host, Key::Escape, Mods::default());
            assert!(!super::is_open(host.app()) && in_files(&host));
            assert_eq!(names(&host), ["report.md"]);
        },
    );
}

#[test]
fn in_the_default_map_delete_takes_out_and_never_trashes() {
    hosted_in(
        MODULE,
        "list",
        "in_the_default_map_delete_takes_out_and_never_trashes",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let photo = pictures.join("photo.txt");
            focus_folder(&mut host, &pictures);
            focus_entry(&mut host, "photo.txt");
            let add = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('s'), add);
            wait_added(&mut host);
            assert_eq!(names(&host), ["photo.txt"]);
            let selected = host.app().browser().selected_entries();
            assert_eq!(selected.len(), 1);

            show_or_hide(&mut host);
            assert!(super::is_open(host.app()));
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            // The drawer's row is its own and not the listing's row for the same file: a row is
            // cached by its key, so a key drawn twice in a frame is built again every frame.
            let mut keys = row_keys(&host);
            let rows = keys.len();
            keys.sort();
            keys.dedup();
            assert_eq!(keys.len(), rows, "a row key is drawn twice");
            assert!(staged(&host, &photo));

            // Copy and Delete are the listing's commands: from the drawer, Copy does nothing
            // and Delete only takes the row out.
            let copy = Mods {
                ctrl: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('c'), copy);
            assert!(!copied_or_cut(&host, &photo));
            press(&mut host, Key::Delete, Mods::default());
            assert_eq!(names(&host), Vec::<String>::new());
            assert!(photo.exists() && !staged(&host, &photo));
            assert_eq!(focused(&host).as_deref(), Some("shelf-close"));
            press(&mut host, Key::Command('n'), add);
            assert_eq!(focused(&host).as_deref(), Some("shelf-close"));
            press(&mut host, Key::Left, Mods::default());
            assert!(in_files(&host) && super::is_open(host.app()));

            show_or_hide(&mut host);
            assert!(!super::is_open(host.app()) && in_files(&host));

            // What is in Trash is refused: it cannot be copied out as it is.
            let trashed = Location::uri("trash:///gone.txt");
            let entry = remote_file_entry(trashed, "gone.txt");
            host.runtime()
                .update(|app, tx| super::add(app, vec![entry], tx));
            assert!(names(&host).is_empty() && !host.app().shelf.pending.any());
        },
    );
}

#[test]
fn the_drawer_takes_the_previews_place_and_a_preview_key_takes_it_back() {
    hosted_in(
        MODULE,
        "list",
        "the_drawer_takes_the_previews_place_and_a_preview_key_takes_it_back",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                preview::is_open(h.app()) && drawn(h, "preview-drawer")
            }));
            let add = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('s'), add);
            wait_added(&mut host);

            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| !drawn(h, "preview-drawer")));
            assert!(drawn(&host, LIST_KEY));
            // Hidden, not closed: the preview is still the window's.
            assert!(preview::is_open(host.app()));

            // The preview key takes the slot back, and that is all it does.
            press(&mut host, Key::Left, Mods::default());
            assert!(in_files(&host));
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(!super::is_open(host.app()));
            assert!(host.run_until(PATIENCE, |h| {
                drawn(h, "preview-drawer") && !drawn(h, LIST_KEY)
            }));
            assert!(preview::is_open(host.app()));
            assert_eq!(names(&host), ["todo.txt"]);

            // Closing the shelf from inside gives a hidden preview its place back as well.
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                drawn(h, LIST_KEY) && !drawn(h, "preview-drawer")
            }));
            show_or_hide(&mut host);
            assert!(!super::is_open(host.app()));
            assert!(host.run_until(PATIENCE, |h| drawn(h, "preview-drawer")));
        },
    );
}

#[test]
fn in_columns_the_drawer_takes_the_slot_a_closed_preview_keeps() {
    // The line Columns draws along the slot it keeps free for a preview.
    const KEPT_SLOT: &str = "preview-empty-line";
    hosted_in(
        MODULE,
        "columns",
        "in_columns_the_drawer_takes_the_slot_a_closed_preview_keeps",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| drawn(h, "preview-drawer")));
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                !preview::is_open(h.app()) && drawn(h, KEPT_SLOT)
            }));
            let add = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('s'), add);
            wait_added(&mut host);

            // An empty slot beside the drawer would only push the parent columns out.
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| { drawn(h, LIST_KEY) && !drawn(h, KEPT_SLOT) }));

            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| { !drawn(h, LIST_KEY) && drawn(h, KEPT_SLOT) }));
        },
    );
}

fn previews(host: &Offscreen, name: &str) -> bool {
    drawn(host, "preview-drawer")
        && preview::current_entry(host.app()).is_some_and(|entry| entry.display_name == name)
}

fn assert_tenxer_l_and_b_l_hand_the_slot_back_and_forth(mode: &'static str, test_name: &str) {
    hosted_with(
        MODULE,
        mode,
        "tenxer_mode = true\n".into(),
        test_name,
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");

            // The shelf shows and the keyboard is back in the files: `l` on a file closes the
            // shelf and enters that file's preview.
            chord(&mut host, "b l");
            assert!(super::is_open(host.app()));
            key(&mut host, "h");
            assert!(in_files(&host) && super::is_open(host.app()));

            key(&mut host, "l");
            assert!(
                !super::is_open(host.app()),
                "{mode}: l on a file must close the shelf"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    previews(h, "todo.txt") && !drawn(h, LIST_KEY) && preview::owns_focus(h.app())
                }),
                "{mode}: l must show and focus the preview of todo.txt in the shelf's place"
            );

            // From inside the focused preview, `b l` puts the shelf in its place and takes the
            // keyboard with it. The preview is hidden, not closed.
            chord(&mut host, "b l");
            assert!(
                host.run_until(PATIENCE, |h| {
                    drawn(h, LIST_KEY) && !drawn(h, "preview-drawer")
                }),
                "{mode}: b l must show the shelf in the preview's place"
            );
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));
            assert!(preview::is_open(host.app()));

            // `b l` from inside closes the shelf, and the preview comes back as it was.
            chord(&mut host, "b l");
            assert!(!super::is_open(host.app()) && in_files(&host));
            assert!(
                host.run_until(PATIENCE, |h| previews(h, "todo.txt")),
                "{mode}: closing the shelf must bring the preview back"
            );
        },
    );
}

#[test]
fn tenxer_l_and_b_l_hand_the_slot_back_and_forth_in_list() {
    assert_tenxer_l_and_b_l_hand_the_slot_back_and_forth(
        "list",
        "tenxer_l_and_b_l_hand_the_slot_back_and_forth_in_list",
    );
}

#[test]
fn tenxer_l_and_b_l_hand_the_slot_back_and_forth_in_columns() {
    assert_tenxer_l_and_b_l_hand_the_slot_back_and_forth(
        "columns",
        "tenxer_l_and_b_l_hand_the_slot_back_and_forth_in_columns",
    );
}

#[test]
fn an_empty_shelf_over_a_focused_preview_returns_the_keys_to_the_files() {
    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\n".into(),
        "an_empty_shelf_over_a_focused_preview_returns_the_keys_to_the_files",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            key(&mut host, "l");
            assert!(host.run_until(PATIENCE, |h| {
                previews(h, "todo.txt") && focused(h).is_some_and(|key| key.starts_with("preview"))
            }));

            // Nothing on the shelf to move onto, and the preview the keys were in is hidden.
            show_or_hide(&mut host);
            assert!(super::is_open(host.app()));
            assert!(host.run_until(PATIENCE, |h| { !drawn(h, "preview-drawer") && in_files(h) }));
        },
    );
}

#[test]
fn a_drop_on_the_shelf_never_moves_the_files() {
    hosted_in(
        MODULE,
        "list",
        "a_drop_on_the_shelf_never_moves_the_files",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            let add = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('s'), add);
            wait_added(&mut host);
            let held = local_uri(&root.path().join("todo.txt")).unwrap();
            let new = local_uri(&root.path().join("readme.md")).unwrap();
            let uri_list = ["text/uri-list".into()];
            let text = ["text/plain".into()];
            let (copy, moving, link) = (DropActions::COPY, DropActions::MOVE, DropActions::LINK);

            for (mime, actions, uris, expected) in [
                (&uri_list, copy | moving, Some(&new), Some(DropAction::Copy)),
                (&uri_list, moving | link, Some(&new), Some(DropAction::Link)),
                // A source that only moves keeps its files: the shelf refuses.
                (&uri_list, moving, Some(&new), None),
                // Nothing new to take.
                (&uri_list, copy | moving, Some(&held), None),
                // Unread until the drop: another application's files are taken on trust.
                (&uri_list, copy, None, Some(DropAction::Copy)),
                (&text, copy, None, None),
            ] {
                let mut offer = DropOffer::new(mime.to_vec(), actions);
                offer.uris = uris.map(|uri| vec![uri.clone()]);
                let answered = drawer::drop_action(host.app(), &offer, Mods::default());
                assert_eq!(answered, expected, "{actions:?} {uris:?}");
            }
        },
    );
}

#[test]
fn a_file_removed_outside_strata_leaves_the_shelf() {
    hosted_tenxer(
        "a_file_removed_outside_strata_leaves_the_shelf",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            focus_folder(&mut host, &documents);
            fill(&mut host, 2);
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["notes.txt", "report.md"]);

            fs::remove_file(documents.join("notes.txt")).unwrap();
            assert!(host.run_until(PATIENCE, |h| names(h) == ["report.md"]));
        },
    );
}

#[test]
fn preview_grip_shelf_copy_preserves_the_clipboard_cut() {
    hosted_tenxer(
        "preview_grip_shelf_copy_preserves_the_clipboard_cut",
        |mut host| {
            let root = fixture();
            let archive = root.path().join("archive");
            let cut = root.path().join("documents/notes.txt");
            let staged = root.path().join("todo.txt");
            fs::write(archive.join("view.txt"), "view").unwrap();
            focus_folder(&mut host, cut.parent().unwrap());
            focus_entry(&mut host, "notes.txt");
            key(&mut host, "x");
            assert!(copied_or_cut(&host, &cut));
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");
            focus_folder(&mut host, &archive);
            focus_entry(&mut host, "view.txt");
            key(&mut host, "l");
            assert!(host.run_until(PATIENCE, |h| previews(h, "view.txt")));
            press(&mut host, Key::Function(8), Mods::default());
            assert_eq!(focused(&host).as_deref(), Some("preview-grip"));
            chord(&mut host, "b p");
            assert!(
                host.run_until(PATIENCE, |_| archive.join("todo.txt").exists()
                    || !cut.exists())
            );
            assert!(cut.exists() && !archive.join("notes.txt").exists());
            assert!(
                clipboard::marks(host.app(), shell::id_of(host.app(), &Location::local(cut))).cut
            );
            assert_eq!(
                fs::read(archive.join("todo.txt")).unwrap(),
                fs::read(staged).unwrap()
            );
            chord(&mut host, "b X b p");
            assert_eq!(flash(&host).as_deref(), Some("The shelf is empty"));
        },
    );
}

#[test]
fn drawer_buttons_keep_the_second_shelf_key() {
    hosted_tenxer("drawer_buttons_keep_the_second_shelf_key", |mut host| {
        let root = fixture();
        focus_folder(&mut host, root.path());
        focus_entry(&mut host, "todo.txt");
        chord(&mut host, "b b b l");
        for control in [
            LIST_KEY,
            "shelf-copy-here",
            "shelf-move-here",
            "shelf-close",
        ] {
            host.runtime().update(|_, tx| tx.focus(control, true));
            idle(&mut host);
            assert_eq!(focused(&host).as_deref(), Some(control));
            press(
                &mut host,
                Key::Command('n'),
                Mods {
                    ctrl: true,
                    shift: true,
                    ..Mods::default()
                },
            );
            assert_eq!(focused(&host).as_deref(), Some(control));
            key(&mut host, "b");
            press(&mut host, Key::Escape, Mods::default());
            assert!(super::is_open(host.app()));
            assert_eq!(names(&host), ["todo.txt"]);
        }
        key(&mut host, "d");
        assert_eq!(focused(&host).as_deref(), Some("shelf-close"));
        for k in [
            Key::Escape,
            Key::Enter,
            Key::Text(" ".into()),
            Key::Text("d".into()),
        ] {
            key(&mut host, "b");
            press(&mut host, k, Mods::default());
            assert!(super::is_open(host.app()));
            assert!(host.app().tenxer.armed.is_none());
        }
        chord(&mut host, "b l");
        assert!(in_files(&host) && !super::is_open(host.app()));
    });
}

fn stall_first_lookup(
    host: &mut Offscreen,
    locations: Vec<Location>,
    budget: Duration,
) -> Rc<Cell<bool>> {
    let started = Rc::new(Cell::new(false));
    let signal = started.clone();
    let first = locations[0].clone();
    let metadata = super::admission::Metadata {
        budget,
        query: async move |loc| {
            if loc == first {
                signal.set(true);
                std::future::pending::<()>().await;
            }
            strata_fs::adapters::query_file_entry(loc).await
        },
    };
    let offered = locations.into_iter().map(|loc| (loc, None)).collect();
    assert!(super::admission::enqueue_with(
        host.app_mut(),
        offered,
        None,
        metadata
    ));
    started
}

#[test]
fn an_unlisted_exfat_drop_is_for_inspection_only() {
    hosted_tenxer(
        "an_unlisted_exfat_drop_is_for_inspection_only",
        |mut host| {
            let root = fixture();
            let folder = root.path().join("documents");
            let _mount = FsQuirks::install(&folder, Quirks::exfat());
            let source = folder.join("notes.txt");
            let dest = root.path().join("archive");
            focus_folder(&mut host, &dest);

            super::add_locations(host.app_mut(), vec![Location::local(&source)]);
            wait_added(&mut host);
            assert_eq!(names(&host), ["notes.txt"]);
            let warning = "The item's location could not be verified.";
            assert_eq!(host.app().shelf.items[0].detail(), warning);
            assert!(crate::error_dialog::shown_details(host.app()).is_none());
            for moving in [false, true] {
                assert!(super::transfer_here(host.app_mut(), moving));
                assert!(host.run_until(PATIENCE, |h| {
                    crate::error_dialog::shown_details(h.app()).is_some_and(|d| d.4 == warning)
                }));
                assert!(source.exists());
                assert!(!dest.join("notes.txt").exists());
                press(&mut host, Key::Escape, Mods::default());
                assert!(crate::error_dialog::shown_details(host.app()).is_none());
            }

            let snapshot = super::snapshot(host.app()).unwrap();
            assert!(super::empty(host.app_mut()));
            let guarded = crate::dnd::DropSources {
                locations: snapshot.locations(),
                expected: Some(snapshot.expected),
            };
            super::add_drop(host.app_mut(), guarded);
            wait_added(&mut host);
            assert!(names(&host).is_empty());
        },
    );
}

#[test]
fn a_guarded_drop_must_stay_verified_through_metadata_lookup() {
    hosted_tenxer(
        "a_guarded_drop_must_stay_verified_through_metadata_lookup",
        |mut host| {
            let root = fixture();
            let folder = root.path().join("documents");
            let source = Location::local(folder.join("notes.txt"));
            super::add_locations(host.app_mut(), vec![source.clone()]);
            wait_added(&mut host);
            let guard = super::snapshot(host.app()).unwrap().expected;
            assert!(super::empty(host.app_mut()));

            // Lose stable identity only after the initial guard check succeeds.
            let mount = Rc::new(std::cell::OnceCell::new());
            let lookup = mount.clone();
            let metadata = super::admission::Metadata {
                budget: PATIENCE,
                query: async move |loc| {
                    lookup.get_or_init(|| FsQuirks::install(&folder, Quirks::vfat()));
                    strata_fs::adapters::query_file_entry(loc).await
                },
            };
            assert!(super::admission::enqueue_with(
                host.app_mut(),
                vec![(source, None)],
                Some(guard),
                metadata,
            ));
            wait_added(&mut host);
            assert!(mount.get().is_some());
            assert!(names(&host).is_empty());
            assert!(crate::error_dialog::shown_details(host.app()).is_some());
        },
    );
}

#[test]
fn a_metadata_timeout_releases_later_drops() {
    hosted_tenxer("a_metadata_timeout_releases_later_drops", |mut host| {
        let root = fixture();
        let path = |name: &str| Location::local(root.path().join(name));
        let started =
            stall_first_lookup(&mut host, vec![path("documents/notes.txt")], Duration::ZERO);
        super::add_locations(host.app_mut(), vec![path("pictures/photo.txt")]);
        wait_added(&mut host);
        assert!(started.get());
        assert!(crate::error_dialog::shown_details(host.app()).is_some());
        assert_eq!(names(&host), ["photo.txt"]);
        assert!(super::snapshot(host.app()).is_some());
    });
}

#[test]
fn forgetting_one_lookup_preserves_its_siblings_and_submission_order() {
    hosted_tenxer(
        "forgetting_one_lookup_preserves_its_siblings_and_submission_order",
        |mut host| {
            let root = fixture();
            let path = |name: &str| Location::local(root.path().join(name));
            std::os::unix::fs::symlink("documents", root.path().join("alias")).unwrap();
            let first = path("alias/notes.txt");
            let last = path("pictures/photo.txt");
            let started = stall_first_lookup(
                &mut host,
                vec![
                    first.clone(),
                    path("todo.txt"),
                    path("documents/report.md"),
                    path("readme.md"),
                ],
                PATIENCE * 2,
            );
            super::add_locations(host.app_mut(), vec![last.clone()]);
            assert!(host.run_until(PATIENCE, |h| started.get()
                && h.app().shelf.pending.finished(&last)));
            assert!(names(&host).is_empty());
            assert!(super::forget_locations(
                host.app_mut(),
                &[path("documents")]
            ));
            assert!(!host.app().shelf.pending.contains(&first));
            wait_added(&mut host);
            assert_eq!(names(&host), ["todo.txt", "readme.md", "photo.txt"]);
            assert!(crate::error_dialog::shown_details(host.app()).is_none());
        },
    );
}

#[test]
fn forgetting_the_head_drains_ready_drops_without_another_completion() {
    hosted_tenxer(
        "forgetting_the_head_drains_ready_drops_without_another_completion",
        |mut host| {
            let root = fixture();
            let path = |name: &str| Location::local(root.path().join(name));
            let first = path("documents/notes.txt");
            let last = path("pictures/photo.txt");
            let started = stall_first_lookup(&mut host, vec![first.clone()], PATIENCE * 2);
            super::add_locations(host.app_mut(), vec![last.clone()]);
            assert!(host.run_until(PATIENCE, |h| started.get()
                && h.app().shelf.pending.finished(&last)));
            host.runtime().update_if(shell::settle);
            assert!(names(&host).is_empty());
            assert!(super::forget_locations(host.app_mut(), &[first]));
            host.runtime().update_if(shell::settle);
            assert_eq!(names(&host), ["photo.txt"]);
            assert!(super::snapshot(host.app()).is_some());
        },
    );
}

#[test]
fn forgetting_a_queued_completion_cannot_claim_a_new_reservation() {
    hosted_tenxer(
        "forgetting_a_queued_completion_cannot_claim_a_new_reservation",
        |mut host| {
            let root = fixture();
            let file = root.path().join("todo.txt");
            let location = Location::local(&file);
            super::add_locations(host.app_mut(), vec![location.clone()]);
            // Dispatch GLib only, leaving the completed result in the window inbox.
            let deadline = Instant::now() + PATIENCE;
            while !host.app().shelf.pending.finished(&location) {
                assert!(Instant::now() < deadline);
                host.wait_glib(Duration::from_millis(5));
            }
            let mut old = super::Departures::default();
            old.record(std::slice::from_ref(&location));
            assert!(old.apply(host.app_mut()));
            assert!(!host.app().shelf.pending.any());
            fs::rename(&file, root.path().join("saved")).unwrap();
            fs::write(&file, "replacement").unwrap();
            super::add_locations(host.app_mut(), vec![location]);
            assert!(!old.apply(host.app_mut()));
            host.runtime().update_if(shell::settle);
            assert!(names(&host).is_empty() && host.app().shelf.pending.any());
            wait_added(&mut host);
            assert_eq!(names(&host), ["todo.txt"]);
            assert_eq!(host.app().shelf.items[0].size.unwrap().bytes(), 11);
        },
    );
}

#[test]
fn empty_revokes_even_a_queued_drop_on_an_empty_shelf() {
    hosted_tenxer(
        "empty_revokes_even_a_queued_drop_on_an_empty_shelf",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            let path = |s: &str| Location::local(root.path().join(s));
            host.runtime().update(|app, _| {
                super::add_locations(app, vec![path("documents/notes.txt")]);
                assert!(super::empty(app));
                super::add_locations(app, vec![path("pictures/photo.txt")]);
            });
            assert!(host.run_until(PATIENCE, |h| !h.app().shelf.pending.any()));
            assert_eq!(names(&host), ["photo.txt"]);
            assert!(!staged(&host, &root.path().join("documents/notes.txt")));
        },
    );
}

#[test]
fn moving_a_parent_covers_a_child_reached_through_a_link_and_undo_restores_both() {
    hosted_tenxer(
        "moving_a_parent_covers_a_child_reached_through_a_link_and_undo_restores_both",
        |mut host| {
            let root = fixture();
            let alias = root.path().join("alias");
            std::os::unix::fs::symlink("documents", &alias).unwrap();
            let child = alias.join("notes.txt");
            let bytes = fs::read(&child).unwrap();
            let parent = Location::local(root.path().join("documents"));
            for batch in [
                vec![parent.clone(), Location::local(&child)],
                vec![Location::local(&child), parent.clone()],
            ] {
                super::add_locations(host.app_mut(), batch);
                wait_added(&mut host);
                assert_eq!(names(&host), ["documents"]);
                super::empty(host.app_mut());
            }
            super::add_locations(host.app_mut(), vec![Location::local(&child)]);
            wait_added(&mut host);
            super::add_locations(host.app_mut(), vec![parent]);
            wait_added(&mut host);
            assert_eq!(names(&host), ["documents"]);
            let archive = root.path().join("archive");
            focus_folder(&mut host, &archive);
            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()
                && !h.app().browser().has_foreground_operation()));
            assert!(!archive.join("notes.txt").exists());
            assert_eq!(
                fs::read(archive.join("documents/notes.txt")).unwrap(),
                bytes
            );
            press(
                &mut host,
                Key::Command('z'),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            assert!(host.run_until(PATIENCE, |_| child.exists()));
            assert_eq!(fs::read(child).unwrap(), bytes);
        },
    );
}

#[test]
fn replacing_a_staged_file_while_replace_is_focused_aborts_the_batch() {
    hosted_tenxer(
        "replacing_a_staged_file_while_replace_is_focused_aborts_the_batch",
        |mut host| {
            let root = fixture();
            let source = root.path().join("todo.txt");
            let dest = root.path().join("archive");
            let target = dest.join("todo.txt");
            fs::write(&source, "first").unwrap();
            fs::write(&target, "keep").unwrap();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");
            focus_folder(&mut host, &dest);
            chord(&mut host, "b m");
            assert!(host.run_until(PATIENCE, |h| crate::conflict_dialog::is_open(h.app())));
            assert_eq!(fs::read(&target).unwrap(), b"keep");
            fs::rename(&source, root.path().join("saved")).unwrap();
            fs::write(&source, "other").unwrap();
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                crate::error_dialog::shown_details(h.app()).is_some()
            }));
            assert_eq!(fs::read(target).unwrap(), b"keep");
            assert_eq!(fs::read(source).unwrap(), b"other");
        },
    );
}

#[test]
fn shelf_footer_captures_all_staged_rows_and_stays_in_place() {
    hosted_tenxer(
        "shelf_footer_captures_all_staged_rows_and_stays_in_place",
        |mut host| {
            use crate::tenxer::PromptKind;
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "readme.md");
            super::add_locations(
                host.app_mut(),
                vec![
                    Location::local(root.path().join("documents/notes.txt")),
                    Location::local(root.path().join("todo.txt")),
                ],
            );
            wait_added(&mut host);
            chord(&mut host, "b l b M");
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::MoveTo));
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(names(&host).len(), 2);
            chord(&mut host, "b C");
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::CopyTo));
            for c in "./archive/".chars() {
                key(&mut host, &c.to_string());
            }
            press(&mut host, Key::Enter, Mods::default());
            let archive = root.path().join("archive");
            assert!(
                host.run_until(PATIENCE, |_| archive.join("todo.txt").exists()
                    && archive.join("notes.txt").exists())
            );
            assert!(!archive.join("readme.md").exists());
            assert_eq!(
                host.app().browser().active_location(),
                Some(Location::local(root.path()))
            );
            assert_eq!(names(&host).len(), 2);
        },
    );
}

fn wait_for_shelf_checks(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| {
        let shelf = &h.app().shelf;
        shelf.items.iter().all(|item| !shelf.checking(item.id))
    }));
}

/// Drop the source watches after the last check, simulating a missed notification.
fn stop_watching_shelf(host: &mut Offscreen) {
    wait_for_shelf_checks(host);
    assert_eq!(focused(host).as_deref(), Some(LIST_KEY));
    host.app_mut().shelf.refresh = Default::default();
}

#[test]
fn drawer_uses_the_rebound_refresh_shortcut() {
    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\n[keymap.tenxer]\nrefresh = [\"F7\"]\n".into(),
        "drawer_uses_the_rebound_refresh_shortcut",
        |mut host| {
            let root = fixture();
            let file = root.path().join("todo.txt");
            focus_folder(&mut host, &root.path().join("archive"));
            super::add_locations(host.app_mut(), vec![Location::local(&file)]);
            wait_added(&mut host);
            show_or_hide(&mut host);
            stop_watching_shelf(&mut host);
            fs::remove_file(file).unwrap();
            press(&mut host, Key::Function(5), Mods::default());
            wait_for_shelf_checks(&mut host);
            assert_eq!(names(&host), ["todo.txt"]);
            press(&mut host, Key::Function(7), Mods::default());
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
        },
    );
}

#[test]
fn folder_measurement_survives_parent_refreshes_and_file_growth() {
    hosted_tenxer(
        "folder_measurement_survives_parent_refreshes_and_file_growth",
        |mut host| {
            let root = fixture();
            let folder = root.path().join("archive");
            let busy = root.path().join("documents");
            let file = busy.join("notes.txt");
            fs::write(folder.join("child"), "hello").unwrap();
            fs::write(&file, "abc").unwrap();
            super::add_locations(
                host.app_mut(),
                vec![Location::local(folder), Location::local(&file)],
            );
            wait_added(&mut host);
            show_or_hide(&mut host);
            wait_for_shelf_checks(&mut host);

            // Hold the real measurement's result while parent notifications overtake it.
            let delayed = crate::slots::Inbox::new();
            let shelf = &mut host.app_mut().shelf;
            let normal = std::mem::replace(&mut shelf.later, delayed.later());
            shelf.invalidate_measurements();
            shelf.measure();
            shelf.later = normal;
            assert!(host.run_until(PATIENCE, |_| !delayed.is_empty()));
            for growth in [None, None, Some("abcdef"), Some("abcdefghi")] {
                if let Some(contents) = growth {
                    fs::write(&file, contents).unwrap();
                }
                host.app_mut().shelf.refresh_parent(&Location::local(&busy));
                let shelf = &host.app().shelf;
                assert!(shelf.checking(shelf.items[1].id));
                wait_for_shelf_checks(&mut host);
            }
            idle(&mut host);
            let size = strata_core::i18n::file_size(9);
            assert!(
                all(&host.tree(), &|row| row["name"] == "notes.txt")
                    .iter()
                    .any(|row| text(row, "description").contains(&size))
            );

            assert!(host.runtime().update_if(delayed.pop().unwrap().update));
            assert_eq!(
                host.app().shelf.size_label(),
                strata_core::i18n::file_size(14)
            );
            assert_eq!(
                host.app().shelf.items[0].detail(),
                crate::details::item_count(1)
            );
        },
    );
}

#[test]
fn folder_total_recovers_after_source_verification_fails() {
    hosted_tenxer(
        "folder_total_recovers_after_source_verification_fails",
        |mut host| {
            let root = fixture();
            let parent = Location::local(root.path());
            let folder = root.path().join("archive");
            let child = folder.join("child");
            fs::write(&child, "old").unwrap();
            super::add_locations(host.app_mut(), vec![Location::local(&folder)]);
            wait_added(&mut host);
            show_or_hide(&mut host);
            let shows = |h: &Offscreen, bytes| {
                h.app().shelf.size_label() == strata_core::i18n::file_size(bytes)
            };
            assert!(host.run_until(PATIENCE, |h| shows(h, 3)));
            wait_for_shelf_checks(&mut host);

            let unstable = FsQuirks::install(root.path(), Quirks::exfat());
            host.app_mut().shelf.refresh_parent(&parent);
            wait_for_shelf_checks(&mut host);
            assert_eq!(names(&host), ["archive"]);
            assert_eq!(host.app().shelf.size_label(), "unknown size");
            assert_eq!(
                host.app().shelf.items[0].detail(),
                "The item's location could not be verified."
            );

            fs::write(child, "updated").unwrap();
            drop(unstable);
            host.app_mut().shelf.refresh_parent(&parent);
            assert!(host.run_until(PATIENCE, |h| shows(h, 7)));
            assert_eq!(
                host.app().shelf.items[0].detail(),
                crate::details::item_count(1)
            );
        },
    );
}

#[test]
fn folder_contents_are_remeasured_on_refresh_and_reopen() {
    hosted_tenxer(
        "folder_contents_are_remeasured_on_refresh_and_reopen",
        |mut host| {
            let root = fixture();
            let folder = root.path().join("archive");
            let draft = folder.join("draft.txt");
            let file = root.path().join("documents/notes.txt");
            fs::write(&draft, [0; 10]).unwrap();
            fs::write(&file, [0; 5]).unwrap();
            super::add_locations(
                host.app_mut(),
                vec![Location::local(&folder), Location::local(&file)],
            );
            wait_added(&mut host);
            show_or_hide(&mut host);
            let shows = |h: &Offscreen, bytes, count| {
                h.app().shelf.size_label() == strata_core::i18n::file_size(bytes)
                    && h.app().shelf.items[0].detail() == crate::details::item_count(count)
            };
            assert!(host.run_until(PATIENCE, |h| shows(h, 15, 1)));
            fs::write(&file, [0; 8]).unwrap();
            assert!(host.run_until(PATIENCE, |h| shows(h, 18, 1)));
            stop_watching_shelf(&mut host);
            fs::write(&draft, [0; 14]).unwrap();
            press(&mut host, Key::Function(5), Mods::default());
            assert!(host.run_until(PATIENCE, |h| shows(h, 22, 1)));
            show_or_hide(&mut host);
            fs::remove_file(draft).unwrap();
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| shows(h, 8, 0)));
        },
    );
}

#[test]
fn edit_refreshes_shelf_description_and_total_after_navigation() {
    hosted_tenxer(
        "edit_refreshes_shelf_description_and_total_after_navigation",
        |mut host| {
            let root = fixture();
            let file = root.path().join("todo.txt");
            fs::write(&file, "first").unwrap();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");
            focus_folder(&mut host, &root.path().join("archive"));
            show_or_hide(&mut host);
            let shows = |h: &Offscreen, bytes: u64| {
                let size = strata_core::i18n::file_size(bytes);
                h.app().shelf.size_label() == size
                    && h.app()
                        .shelf
                        .items
                        .first()
                        .is_some_and(|item| item.row().described.contains(&size))
            };
            assert!(host.run_until(PATIENCE, |h| shows(h, 5)));
            fs::write(&file, [1; 35]).unwrap();
            assert!(host.run_until(PATIENCE, |h| shows(h, 35)));
            stop_watching_shelf(&mut host);
            fs::write(&file, "").unwrap();
            key(&mut host, "b");
            press(&mut host, Key::Function(5), Mods::default());
            assert_eq!(flash(&host).as_deref(), Some("Unknown chord"));
            wait_for_shelf_checks(&mut host);
            assert!(shows(&host, 35));
            press(&mut host, Key::Function(5), Mods::default());
            assert!(host.run_until(PATIENCE, |h| shows(h, 0)));
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));
            show_or_hide(&mut host);
            fs::write(&file, "abc").unwrap();
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| shows(h, 3)));
            show_or_hide(&mut host);
            fs::rename(&file, root.path().join("old")).unwrap();
            fs::write(&file, "xyz").unwrap();
            assert!(host.run_until(PATIENCE, |h| names(h).is_empty()));
            assert!(in_files(&host));
        },
    );
}

#[test]
fn a_shelf_drag_remembers_its_sources_through_ask() {
    use strata_components::contract::dnd::{DragPayload, DropData};
    hosted_tenxer(
        "a_shelf_drag_remembers_its_sources_through_ask",
        |mut host| {
            let root = fixture();
            let path = root.path().join("todo.txt");
            let dest = root.path().join("archive");
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");
            let snapshot = super::snapshot(host.app()).unwrap();
            let mut payload = DragPayload::new(snapshot.ids, vec![local_uri(&path).unwrap()])
                .with_context(snapshot.expected);
            let drop_sources =
                |payload| crate::dnd::dropped_sources(&DropData::new(Vec::new()).local(payload));
            let sources = drop_sources(payload.clone()).unwrap();
            payload.uris[0] = local_uri(&root.path().join("readme.md")).unwrap();
            assert!(drop_sources(payload).is_none());
            super::empty(host.app_mut());
            host.runtime().update(|app, _| {
                crate::drop_dialog::prompt(
                    app,
                    Location::local(&dest),
                    sources,
                    strata_fs::services::VolumeRelation::Different,
                )
            });
            idle(&mut host);
            assert!(crate::drop_dialog::is_open(host.app()));
            fs::rename(&path, root.path().join("saved")).unwrap();
            fs::write(&path, "replacement").unwrap();
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                crate::error_dialog::shown_details(h.app()).is_some()
            }));
            assert_eq!(fs::read(path).unwrap(), b"replacement");
            assert!(!dest.join("todo.txt").exists());
        },
    );
}

#[test]
fn delayed_departure_cannot_take_a_later_drop_at_the_same_path() {
    hosted_tenxer(
        "delayed_departure_cannot_take_a_later_drop_at_the_same_path",
        |mut host| {
            let root = fixture();
            let file = root.path().join("todo.txt");
            let location = Location::local(&file);
            focus_folder(&mut host, &root.path().join("archive"));
            super::add_locations(host.app_mut(), vec![location.clone()]);
            wait_added(&mut host);
            let mut old = super::Departures::default();
            old.record(std::slice::from_ref(&location));
            assert!(old.apply(host.app_mut()));
            super::add_locations(host.app_mut(), vec![location]);
            assert!(!old.apply(host.app_mut()));
            wait_added(&mut host);
            assert!(!old.apply(host.app_mut()));
            assert_eq!(names(&host), ["todo.txt"]);
            chord(&mut host, "b p");
            assert!(host.run_until(PATIENCE, |_| root.path().join("archive/todo.txt").exists()));
        },
    );
}

#[test]
fn a_shelf_conflict_waits_for_confirmation_and_escape_preserves_both_files() {
    hosted_tenxer(
        "a_shelf_conflict_waits_for_confirmation_and_escape_preserves_both_files",
        |mut host| {
            let root = fixture();
            let dest = root.path().join("archive");
            let file = root.path().join("todo.txt");
            let target = dest.join("todo.txt");
            fs::write(&file, "staged").unwrap();
            fs::write(&target, "keep").unwrap();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b");
            focus_folder(&mut host, &dest);
            for choice in [Key::Escape, Key::Enter] {
                chord(&mut host, "b p");
                assert!(host.run_until(PATIENCE, |h| crate::conflict_dialog::is_open(h.app())));
                assert_eq!(fs::read(&target).unwrap(), b"keep");
                press(&mut host, choice, Mods::default());
                assert!(host.run_until(PATIENCE, |h| !crate::conflict_dialog::is_open(h.app())));
                assert_eq!(fs::read(&file).unwrap(), b"staged");
                assert_eq!(names(&host), ["todo.txt"]);
            }
            assert!(host.run_until(PATIENCE, |_| {
                fs::read(&target).is_ok_and(|bytes| bytes == b"staged")
            }));
        },
    );
}

#[test]
fn the_footer_rejects_a_new_row_at_the_captured_path() {
    hosted_tenxer(
        "the_footer_rejects_a_new_row_at_the_captured_path",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            chord(&mut host, "b b b M");
            assert!(super::empty(host.app_mut()));
            super::add_locations(
                host.app_mut(),
                vec![Location::local(root.path().join("todo.txt"))],
            );
            wait_added(&mut host);
            for c in "./archive/".chars() {
                key(&mut host, &c.to_string());
            }
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| h.app().tenxer.prompt.hint()
                == Some("The item's location could not be verified.")));
            assert_eq!(names(&host), ["todo.txt"]);
            assert!(root.path().join("todo.txt").exists());
            assert!(!root.path().join("archive/todo.txt").exists());
        },
    );
}
