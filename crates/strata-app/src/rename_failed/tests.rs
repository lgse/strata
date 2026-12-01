// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;

use crate::{
    App,
    commands::{On, Outcome, run},
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{all, field, idle, press, text},
    },
};

fn focused_field(host: &Offscreen) -> Option<String> {
    field(host).and_then(|(v, f)| f.then_some(v))
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn retype_and(host: &mut Offscreen, name: &str, commit: Key) {
    assert!(host.run_until(PATIENCE, |h| focused_field(h).is_some()));
    press(host, Key::Command('a'), ctrl());
    for ch in name.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    idle(host);
    press(host, commit, Mods::default());
}

fn wait_err_and_close(host: &mut Offscreen, expect_detail: Option<&str>) {
    assert!(host.run_until(PATIENCE, |h| {
        error_dialog::shown_details(h.app()).is_some_and(|d| d.2 == "Unable to rename item")
    }));
    if let Some(detail) = expect_detail {
        assert_eq!(error_dialog::shown_details(host.app()).unwrap().4, detail);
    }
    press(host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_none()));
}

#[test]
fn failed_rename_undo_and_tab_commit_show_dialog_and_restore_focus() {
    hosted(
        "rename_failed::tests",
        "failed_rename_undo_and_tab_commit_show_dialog_and_restore_focus",
        test_rename_failed,
    );
}

fn test_rename_failed(mut host: Offscreen) {
    let plain = Mods::default();
    let folder = fixture();
    let root = folder.path();
    host.app().open(Location::local(root));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(&mut host);

    let read = |n: &str| std::fs::read_to_string(root.join(n)).ok();
    let start = |h: &mut Offscreen, name: &str| {
        let loc = Location::local(root.join(name));
        h.runtime().update(|app: &mut App, tx| {
            assert_eq!(
                run(app, "rename", On::Row((0, shell::id_of(app, &loc))), tx),
                Outcome::Ran
            )
        });
    };

    // Conflicting rename shows dialog, preserves files, allows F2 retry.
    start(&mut host, "todo.txt");
    retype_and(&mut host, "readme.md", Key::Enter);
    wait_err_and_close(&mut host, Some("“readme.md” already exists"));
    assert!(
        focused_field(&host).is_none()
            && read("todo.txt").as_deref() == Some("todo.txt")
            && read("readme.md").as_deref() == Some("readme.md")
    );

    press(&mut host, Key::Function(2), plain);
    retype_and(&mut host, "free.txt", Key::Enter);
    assert!(host.run_until(PATIENCE, |h| {
        root.join("free.txt").exists()
            && h.app()
                .browser()
                .focused_entry()
                .is_some_and(|e| e.display_name == "free.txt")
    }));
    let tree = host.tree();
    let shown: HashSet<_> = all(&tree, &|n| n["role"] == "list-box-option")
        .into_iter()
        .map(|n| text(n, "name"))
        .collect();
    assert!(shown.contains("free.txt") && !shown.contains("todo.txt"));

    // Failed undo of rename shows dialog and preserves obstructing file.
    std::fs::write(root.join("todo.txt"), "in the way").unwrap();
    press(&mut host, Key::Command('z'), ctrl());
    wait_err_and_close(&mut host, None);
    assert_eq!(read("todo.txt").as_deref(), Some("in the way"));

    // Tab-committed conflicting rename closes Tab's editor and returns focus to view.
    start(&mut host, "readme.md");
    retype_and(&mut host, "todo.txt", Key::Tab);
    wait_err_and_close(&mut host, None);
    assert_eq!(focused_field(&host), None);
    let mut kb = None;
    host.runtime()
        .update(|_: &mut App, tx| kb = tx.focused().map(str::to_owned));
    assert_eq!(kb, shell::view_focus(host.app()).map(str::to_owned));
}
