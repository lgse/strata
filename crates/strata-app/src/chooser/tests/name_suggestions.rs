// SPDX-License-Identifier: MIT

use std::{os::unix::fs::symlink, path::Path};

use rune::{Key, Tx};

use super::{
    Chosen, MODULE, active, chooser_request, click_node_by_key, finish_uris, focus_name_field, key,
    open_one, open_req, pat_filter, spawn_chooser, type_text, upd,
};
use crate::{
    App,
    chooser::{ChooserPrompt, NAME_KEY},
    host::offscreen::Offscreen,
    portal::{ChooserKind, local_uri},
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

fn focus_files(h: &mut Offscreen) {
    upd(h, |a: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(a).unwrap();
        tx.focus(view, true);
    });
}

fn unanswered(chosen: &Chosen) -> bool {
    chosen.borrow().is_none()
}

fn open_request_lists_completes_and_takes(ui: UiThread, dir: &Path) {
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

    // A press takes a suggestion, and neither the keyboard nor the request's answer.
    assert_eq!(
        retyped(&mut h, "rea"),
        labels(&["Reading list.md", "readme.md"])
    );
    click_node_by_key(&mut h, "chooser-name-option-1");
    assert_eq!((name(&h), shown(&h)), ("readme.md", None));
    assert!(in_name(&mut h) && active(&h).filename_edited && unanswered(&chosen));

    // Escape closes the list before it cancels the request.
    assert_eq!(retyped(&mut h, "re"), labels(&re));
    key(&mut h, Key::Escape);
    assert!(shown(&h).is_none() && unanswered(&chosen));

    // Down and Enter take a folder, which goes on to what it holds.
    assert_eq!(retyped(&mut h, "re"), labels(&re));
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

fn filter_and_root_limit_what_is_offered(ui: UiThread, dir: &Path, outside: &Path) {
    symlink(outside, dir.join("escape")).unwrap();
    let request = open_one(dir, vec![pat_filter("Markdown", "*.md")]);
    let (mut h, _chosen) = spawn_chooser(ui, "list", "", request, Some(dir.to_path_buf()));
    assert_eq!(
        retyped(&mut h, "re"),
        labels(&["Reading list.md", "readme.md", "recipes/"])
    );
    assert_eq!(retyped(&mut h, "documents/"), labels(&["report.md"]));
    for outside_root in ["escape/", "../", "/", "~/"] {
        assert_eq!(retyped(&mut h, outside_root), None, "{outside_root}");
    }
}

fn save_request_completes_onto_an_existing_file(ui: UiThread, dir: &Path) {
    let kind = ChooserKind::SaveFile {
        current_name: Some("draft.txt".into()),
    };
    let request = chooser_request(dir.to_path_buf(), kind, vec![]);
    let (mut h, _chosen) = spawn_chooser(ui, "list", "", request, None);
    assert_eq!(settled(&mut h), None, "the suggested name was not typed");
    assert_eq!(retyped(&mut h, "to"), labels(&["todo.txt"]));
    key(&mut h, Key::Tab);
    assert_eq!(name(&h), "todo.txt");
    key(&mut h, Key::Enter);
    assert!(h.run_until(PATIENCE, |h| {
        matches!(
            h.app().chooser_dialog.prompt,
            Some(ChooserPrompt::Overwrite(_))
        )
    }));
}

fn tenxer_tab_completes_while_the_list_shows(ui: UiThread, dir: &Path) {
    let request = open_req(dir, false, false);
    let (mut h, chosen) = spawn_chooser(ui, "list", "tenxer_mode = true\n", request, None);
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
        std::fs::create_dir(dir.join("recipes")).unwrap();
        for file in ["report.pdf", "Reading list.md", "recipes/soup.txt"] {
            std::fs::write(dir.join(file), "body").unwrap();
        }
        std::fs::write(outside.path().join("outside.md"), "body").unwrap();
        open_request_lists_completes_and_takes(ui, dir);
        save_request_completes_onto_an_existing_file(ui, dir);
        tenxer_tab_completes_while_the_list_shows(ui, dir);
        filter_and_root_limit_what_is_offered(ui, dir, outside.path());
    });
}
