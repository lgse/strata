// SPDX-License-Identifier: MIT

use std::{os::unix::fs::symlink, path::Path};

use rune::{Key, Tx};
use strata_core::model::Location;

use super::{
    Chosen, MODULE, active, chooser_request, click_node_by_key, finish_uris, focus_name_field, key,
    open_one, open_req, pat_filter, path_input::select_entry, spawn_chooser, type_text, upd,
};
use crate::{
    App,
    chooser::NAME_KEY,
    host::offscreen::Offscreen,
    portal::{ChooserKind, PortalError, local_uri},
    shell,
    startup::UiThread,
    test_support::{PATIENCE, fixture, in_own_process, view::idle},
};

fn labels(names: &[&str]) -> Option<Vec<String>> {
    Some(names.iter().map(|name| (*name).to_owned()).collect())
}

/// What the list shows, or nothing while it is closed.
fn shown(h: &Offscreen) -> Option<Vec<String>> {
    let suggestions = &active(h).suggestions;
    suggestions.is_open().then(|| {
        let held = suggestions.model().shown();
        held.iter().map(|c| c.label.clone()).collect()
    })
}

fn settled(h: &mut Offscreen) -> Option<Vec<String>> {
    assert!(h.run_until(PATIENCE, |h| {
        !active(h).suggestions.model().is_pending()
    }));
    idle(h);
    shown(h)
}

/// Types `text` into the emptied Name field, and gives what the list then shows.
fn retyped(h: &mut Offscreen, text: &str) -> Option<Vec<String>> {
    upd(h, |a, _| {
        let _ = a.chooser.active.as_mut().unwrap().clear_filename();
    });
    focus_name_field(h);
    type_text(h, text);
    settled(h)
}

fn name(h: &Offscreen) -> &str {
    &active(h).name.text
}

fn in_name(h: &mut Offscreen) -> bool {
    h.runtime().presented_focus_key() == Some(NAME_KEY)
}

fn highlighted(h: &Offscreen) -> Option<usize> {
    active(h).suggestions.model().highlighted()
}

fn focus_files(h: &mut Offscreen) {
    upd(h, |a: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(a).unwrap();
        tx.focus(view, true);
    });
}

fn shows(h: &mut Offscreen, folder: &Path) {
    let location = Location::local(folder);
    h.app().open(location.clone());
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == Some(location.clone())
            && h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(h);
}

fn unanswered(chosen: &Chosen) -> bool {
    chosen.borrow().is_none()
}

fn open_request_lists_and_steps(ui: UiThread, dir: &Path) {
    let (mut h, chosen) = spawn_chooser(ui, "list", "", open_req(dir, false, false), None);
    // A hidden name waits for its dot, and a name typed in full has nothing left to offer.
    assert_eq!(retyped(&mut h, "."), labels(&[".hidden.txt"]));
    assert_eq!(retyped(&mut h, "zz"), None);
    assert_eq!(retyped(&mut h, "todo.txt"), None);
    key(&mut h, Key::Tab);
    assert!(!in_name(&mut h), "Tab leaves the field while no list shows");

    // Case is ignored, and the list closes with the field's focus.
    let re = ["Reading list.md", "readme.md", "recipes/", "report.pdf"];
    assert_eq!(retyped(&mut h, "RE"), labels(&re));
    focus_files(&mut h);
    assert_eq!(shown(&h), None);

    // A typed path lists the folder it leads to; a URL lists nothing.
    let folder = dir.file_name().unwrap().to_string_lossy();
    for path in [format!("{}/re", dir.display()), format!("../{folder}/re")] {
        assert_eq!(retyped(&mut h, &path), labels(&re), "{path}");
    }
    assert_eq!(retyped(&mut h, "escape/"), labels(&["outside.md"]));
    assert_eq!(
        retyped(&mut h, &format!("file://{}/re", dir.display())),
        None
    );

    // Only a name the typed text would be read back as is offered.
    let files = ["plain.txt", "Tax Return.pdf"];
    assert_eq!(retyped(&mut h, "My Files/"), labels(&files));
    assert_eq!(retyped(&mut h, r"My\ Files/"), labels(&files[..1]));

    // Tab stops where the matches part ways, those past the list's end included.
    let many = retyped(&mut h, "many/a").unwrap();
    assert!(many.len() < 60 && many.last().unwrap() == "ab9", "{many:?}");
    key(&mut h, Key::Tab);
    assert_eq!((name(&h), highlighted(&h)), ("many/a", Some(0)));

    // The arrow and page keys move the highlight, and Enter takes it without answering.
    assert_eq!(retyped(&mut h, "re"), labels(&re));
    for (pressed, lands_on) in [
        (Key::Down, 0),
        (Key::PageDown, 1),
        (Key::PageUp, 0),
        (Key::Up, 3),
    ] {
        key(&mut h, pressed);
        assert_eq!(highlighted(&h), Some(lands_on));
    }
    key(&mut h, Key::Enter);
    assert_eq!((name(&h), shown(&h)), ("report.pdf", None));
    assert!(unanswered(&chosen));
}

fn open_request_takes_and_completes(ui: UiThread, dir: &Path) {
    let (mut h, chosen) = spawn_chooser(ui, "list", "", open_req(dir, false, false), None);
    // A press takes a suggestion, and neither the keyboard nor the request's answer.
    assert_eq!(
        retyped(&mut h, "rea"),
        labels(&["Reading list.md", "readme.md"])
    );
    click_node_by_key(&mut h, "chooser-name-option-1");
    assert_eq!((name(&h), shown(&h)), ("readme.md", None));
    assert!(in_name(&mut h) && active(&h).filename_edited && unanswered(&chosen));

    // Escape closes the list before it cancels the request, and Down brings it back.
    let re = ["Reading list.md", "readme.md", "recipes/", "report.pdf"];
    assert_eq!(retyped(&mut h, "re"), labels(&re));
    key(&mut h, Key::Escape);
    assert!(shown(&h).is_none() && unanswered(&chosen));
    key(&mut h, Key::Down);
    assert_eq!(settled(&mut h), labels(&re));

    // Down and Enter take a folder, which goes on to what it holds.
    for _ in 0..3 {
        key(&mut h, Key::Down);
    }
    key(&mut h, Key::Enter);
    assert_eq!(settled(&mut h), labels(&["soup.txt"]));
    assert!(name(&h) == "recipes/" && unanswered(&chosen));

    // Tab completes the only match, then the name inside it; Enter then opens the file.
    assert_eq!(retyped(&mut h, "doc"), labels(&["documents/"]));
    key(&mut h, Key::Tab);
    assert_eq!(
        settled(&mut h),
        labels(&["notes.txt", "report.md", "spreadsheet.csv"])
    );
    type_text(&mut h, "n");
    assert_eq!(settled(&mut h), labels(&["notes.txt"]));
    key(&mut h, Key::Tab);
    assert_eq!((name(&h), shown(&h)), ("documents/notes.txt", None));
    assert!(in_name(&mut h));
    key(&mut h, Key::Enter);
    assert_eq!(
        finish_uris(&mut h, &chosen),
        [local_uri(&dir.join("documents/notes.txt")).unwrap()]
    );
}

fn filter_and_root_limit_what_is_offered(ui: UiThread, dir: &Path) {
    let request = open_one(dir, vec![pat_filter("Markdown", "*.md")]);
    let (mut h, chosen) = spawn_chooser(ui, "list", "", request, Some(dir.to_path_buf()));
    let re = ["Reading list.md", "readme.md", "recipes/"];
    assert_eq!(retyped(&mut h, "documents/"), labels(&["report.md"]));
    // Each of these lists something in a request that is not confined.
    for outside_root in ["escape/", "../", "/"] {
        assert_eq!(retyped(&mut h, outside_root), None, "{outside_root}");
    }
    // The first Escape closes the list, the second cancels the request.
    assert_eq!(retyped(&mut h, "re"), labels(&re));
    key(&mut h, Key::Escape);
    assert!(unanswered(&chosen));
    key(&mut h, Key::Escape);
    assert!(matches!(
        *chosen.borrow(),
        Some(Err(PortalError::Cancelled(_)))
    ));
}

fn save_request_matches_what_was_typed_where_it_would_land(ui: UiThread, dir: &Path) {
    let kind = ChooserKind::SaveFile {
        current_name: Some("draft.txt".into()),
    };
    let request = chooser_request(dir.to_path_buf(), kind, vec![]);
    let (mut h, chosen) = spawn_chooser(ui, "list", "", request, None);
    assert_eq!(settled(&mut h), None, "the suggested name was not typed");

    // Typing replaces the selected stem, and the extension after the caret is no part of
    // what is matched. Tab completes as far as both agree, keeps it, and lists again.
    let both = labels(&["todo-old.txt", "todo.txt"]);
    type_text(&mut h, "to");
    assert_eq!(settled(&mut h), both);
    assert_eq!(name(&h), "to.txt");
    key(&mut h, Key::Tab);
    assert_eq!(settled(&mut h), both);
    assert!(name(&h) == "todo.txt" && in_name(&mut h));

    // Another folder's names go away with it, while the field keeps the keyboard.
    shows(&mut h, &dir.join("documents"));
    assert!(shown(&h).is_none() && in_name(&mut h));
    shows(&mut h, dir);

    // A bare name is saved in the selected folder, so that is the folder listed. Enter
    // with nothing highlighted saves what is typed.
    assert_eq!(retyped(&mut h, "to"), both);
    select_entry(&mut h, &Location::local(dir.join("recipes")));
    assert_eq!(shown(&h), None);
    assert_eq!(retyped(&mut h, "so"), labels(&["soup.txt"]));
    key(&mut h, Key::Enter);
    assert_eq!(
        finish_uris(&mut h, &chosen),
        [local_uri(&dir.join("recipes/so")).unwrap()]
    );
}

fn tenxer_tab_completes_while_the_list_shows(ui: UiThread, dir: &Path) {
    let request = open_req(dir, false, false);
    let settings = "tenxer_mode = true\nshow_hidden = true\n";
    let (mut h, chosen) = spawn_chooser(ui, "list", settings, request, None);
    assert_eq!(retyped(&mut h, "doc"), labels(&["documents/"]));
    key(&mut h, Key::Tab);
    assert!(settled(&mut h).is_some() && name(&h) == "documents/" && in_name(&mut h));
    key(&mut h, Key::Escape);
    assert!(shown(&h).is_none() && in_name(&mut h) && unanswered(&chosen));
    key(&mut h, Key::Tab);
    assert!(
        !in_name(&mut h),
        "Tab leaves the field once the list is closed"
    );
    // Hidden names need no dot once hidden files are shown.
    assert_eq!(
        retyped(&mut h, "recipes/"),
        labels(&[".secret", "soup.txt"])
    );
}

fn plant(dir: &Path, outside: &Path) {
    for folder in ["recipes", "My Files", "many"] {
        std::fs::create_dir(dir.join(folder)).unwrap();
    }
    let mut files: Vec<String> = [
        "report.pdf",
        "Reading list.md",
        "todo-old.txt",
        "recipes/soup.txt",
        "recipes/.secret",
        "My Files/plain.txt",
        "My Files/Tax Return.pdf",
    ]
    .map(str::to_owned)
    .into();
    files.extend((0..50).map(|i| format!("many/aa{i:02}")));
    files.extend((0..10).map(|i| format!("many/ab{i}")));
    for file in files {
        std::fs::write(dir.join(file), "body").unwrap();
    }
    std::fs::write(outside.join("outside.md"), "body").unwrap();
    symlink(outside, dir.join("escape")).unwrap();
}

#[test]
fn name_field_suggests_files_and_folders_for_the_typed_name() {
    let test = format!(
        "{MODULE}::name_suggestions::name_field_suggests_files_and_folders_for_the_typed_name"
    );
    in_own_process(&test, &[], || {
        let ui = UiThread::claim().expect("UI thread");
        let folder = fixture();
        let dir = folder.path();
        let outside = tempfile::tempdir().unwrap();
        plant(dir, outside.path());
        open_request_lists_and_steps(ui, dir);
        open_request_takes_and_completes(ui, dir);
        save_request_matches_what_was_typed_where_it_would_land(ui, dir);
        tenxer_tab_completes_while_the_list_shows(ui, dir);
        filter_and_root_limit_what_is_offered(ui, dir);
    });
}
