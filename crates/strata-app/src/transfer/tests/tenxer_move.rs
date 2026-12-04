// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::collection::element::CollectionState;
use strata_core::model::Location;

use super::ctrl;
use crate::{
    App,
    host::offscreen::Offscreen,
    icons::Icons,
    list::List,
    shell,
    single::SinglePane,
    tenxer::PromptKind,
    test_support::{PATIENCE, hosted_after, send_key},
};

const MODULE: &str = "transfer::tests::tenxer_move";

fn press(host: &mut Offscreen, key: Key) {
    send_key(host, KeyEvent::from(key));
    while host.turn() {}
}

fn wait_count(host: &mut Offscreen, n: usize) {
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == n)
    }));
    while host.turn() {}
}

fn wait_settled(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(host.run_until(PATIENCE, |h| {
        path.exists() == exists
            && !h.app().browser().has_foreground_operation()
            && h.app().transfer.preparing.is_empty()
    }));
    while host.turn() {}
}

fn collection<'a>(app: &'a App, mode: &str) -> &'a CollectionState {
    match mode {
        "columns" => app.columns.collection(0).expect("col 0"),
        "list" => List::single(app).pane.collection(),
        "icons" => Icons::single(app).pane.collection(),
        other => panic!("unexpected mode: {other}"),
    }
}

fn submit_prompt(host: &mut Offscreen, ch: &str, expected: PromptKind, dest: &str) {
    send_key(
        host,
        KeyEvent {
            key: Key::Text(ch.into()),
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        },
    );
    while host.turn() {}
    assert_eq!(host.app().tenxer.prompt.kind(), Some(expected));
    for c in dest.chars() {
        send_key(host, KeyEvent::from(Key::Text(c.to_string())));
    }
    while host.turn() {}
    press(host, Key::Enter);
    assert!(host.run_until(PATIENCE, |h| h.app().tenxer.prompt.kind().is_none()));
    while host.turn() {}
}

fn open_fixture(host: &mut Offscreen, files: &[&str]) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(root.path().join("dest")).expect("dest");
    for name in files {
        std::fs::write(root.path().join(name), name).expect("file");
    }
    host.app().open(Location::local(root.path()));
    wait_count(host, files.len() + 1);
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(app).expect("view").to_owned(), true)
    });
    while host.turn() {}
    root
}

#[test]
fn in_place_move_and_copy_preserve_tenxer_cursor_and_selection_rules() {
    hosted_after(
        MODULE,
        "in_place_move_and_copy_preserve_tenxer_cursor_and_selection_rules",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("dir")).expect("mkdir");
            std::fs::write(
                file,
                "browser_mode = \"list\"\ntenxer_mode = false\ntype_to_search = false\n",
            )
            .expect("settings");
        },
        run_tenxer_move,
    );
}

fn run_tenxer_move(mut host: Offscreen) {
    let focused = |h: &Offscreen| h.app().browser().focused_entry().map(|e| e.display_name);
    let selected = |h: &Offscreen| {
        h.app()
            .browser()
            .selected_entries()
            .into_iter()
            .map(|e| e.display_name)
            .collect::<Vec<_>>()
    };
    host.runtime()
        .update(|app: &mut App, tx: &mut Tx| crate::tenxer::set_mode(app, true, tx));
    while host.turn() {}

    // 1. Live-enabled 10xer single-item M move replaces cursor without filling neighbor across all views.
    for (mode, shortcut) in [("columns", '1'), ("icons", '2'), ("list", '3')] {
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Command(shortcut),
                mods: ctrl(),
            },
        );
        while host.turn() {}
        let root = open_fixture(&mut host, &["alpha.txt", "beta.txt", "gamma.txt"]);
        press(
            &mut host,
            Key::Text(if mode == "icons" { "l" } else { "j" }.into()),
        );
        submit_prompt(&mut host, "M", PromptKind::MoveTo, "./dest/");
        wait_settled(&mut host, &root.path().join("dest/alpha.txt"), true);
        wait_count(&mut host, 3);
        let beta_id = shell::id_of(host.app(), &Location::local(root.path().join("beta.txt")));
        let sel = &collection(host.app(), mode).selection;
        assert!(
            !root.path().join("alpha.txt").exists()
                && focused(&host).as_deref() == Some("beta.txt")
        );
        assert!(
            selected(&host).is_empty()
                && host.app().browser().filled_entries(0).is_empty()
                && (sel.cursor(), sel.len()) == (Some(beta_id), 0)
        );
    }

    // 2. Multi-selection M move leaves surviving neighbor cursor-only; C copy keeps selection intact.
    let root = open_fixture(&mut host, &["alpha.txt", "beta.txt", "gamma.txt"]);
    for k in ["j", " ", " ", "k"] {
        press(&mut host, Key::Text(k.into()));
    }
    submit_prompt(&mut host, "M", PromptKind::MoveTo, "./dest/");
    wait_settled(&mut host, &root.path().join("dest/beta.txt"), true);
    wait_count(&mut host, 2);
    let gamma_id = shell::id_of(host.app(), &Location::local(root.path().join("gamma.txt")));
    let sel = &collection(host.app(), "list").selection;
    assert!(
        focused(&host).as_deref() == Some("gamma.txt")
            && (sel.cursor(), sel.len()) == (Some(gamma_id), 0)
    );

    send_key(
        &mut host,
        KeyEvent {
            key: Key::Command('1'),
            mods: ctrl(),
        },
    );
    while host.turn() {}
    let root = open_fixture(&mut host, &["alpha.txt", "beta.txt"]);
    for k in ["j", " ", "k"] {
        press(&mut host, Key::Text(k.into()));
    }
    submit_prompt(&mut host, "C", PromptKind::CopyTo, "./dest/");
    wait_settled(&mut host, &root.path().join("dest/alpha.txt"), true);
    let alpha_id = shell::id_of(host.app(), &Location::local(root.path().join("alpha.txt")));
    let sel = &collection(host.app(), "columns").selection;
    assert!(
        root.path().join("alpha.txt").exists() && (sel.cursor(), sel.len()) == (Some(alpha_id), 1)
    );
}
