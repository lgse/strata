// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::collection::element::CollectionState;
use strata_core::model::Location;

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
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
}

fn shifted(host: &mut Offscreen, ch: &str) {
    send_key(
        host,
        KeyEvent {
            key: Key::Text(ch.to_owned()),
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        },
    );
    while host.turn() {}
}

fn type_text(host: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        send_key(
            host,
            KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            },
        );
    }
    while host.turn() {}
}

fn focus_listing(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("shown view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
}

fn wait_count(host: &mut Offscreen, expected: usize) {
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|counts| counts.total == expected)
        }),
        "column 0 never reached {expected} entries"
    );
    while host.turn() {}
}

fn wait_settled_disk(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(
        host.run_until(PATIENCE, |h| {
            path.exists() == exists
                && !h.app().browser().has_foreground_operation()
                && h.app().transfer.preparing.is_empty()
        }),
        "expected {} exists={exists} with transfer settled",
        path.display()
    );
    while host.turn() {}
}

fn focused_name(host: &Offscreen) -> Option<String> {
    host.app()
        .browser()
        .focused_entry()
        .map(|entry| entry.display_name)
}

fn selected_names(host: &Offscreen) -> Vec<String> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|entry| entry.display_name)
        .collect()
}

fn shown_collection<'a>(app: &'a App, mode: &str) -> &'a CollectionState {
    match mode {
        "columns" => app.columns.collection(0).expect("column 0 collection"),
        "list" => List::single(app).pane.collection(),
        "icons" => Icons::single(app).pane.collection(),
        other => panic!("unexpected browser_mode: {other}"),
    }
}

fn submit_in_place_prompt(host: &mut Offscreen, key: &str, expected: PromptKind, dest: &str) {
    shifted(host, key);
    assert_eq!(host.app().tenxer.prompt.kind(), Some(expected));
    type_text(host, dest);
    press(host, Key::Enter);
    assert!(
        host.run_until(PATIENCE, |h| h.app().tenxer.prompt.kind().is_none()),
        "prompt {expected:?} did not close after submitting {dest}"
    );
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
    focus_listing(host);
    root
}

fn write_settings(mode: &str, tenxer_mode: bool) {
    let file = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(file.parent().expect("settings dir")).expect("create settings dir");
    std::fs::write(
        file,
        format!("browser_mode = \"{mode}\"\ntenxer_mode = {tenxer_mode}\ntype_to_search = false\n"),
    )
    .expect("write settings");
}

#[test]
fn in_place_move_replaces_cursor_without_filling_neighbor_across_views() {
    hosted_after(
        MODULE,
        "in_place_move_replaces_cursor_without_filling_neighbor_across_views",
        || write_settings("columns", true),
        |mut host| {
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            for (mode, view_shortcut) in [("columns", '1'), ("icons", '2'), ("list", '3')] {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Command(view_shortcut),
                        mods: ctrl,
                    },
                );
                while host.turn() {}
                assert_eq!(shell::preferences(host.app()).browser_mode, mode);

                let root = open_fixture(&mut host, &["alpha.txt", "beta.txt", "gamma.txt"]);
                // Move cursor-only focus from `dest` onto `alpha.txt`.
                let step = if mode == "icons" { "l" } else { "j" };
                press(&mut host, Key::Text(step.to_owned()));
                assert_eq!(
                    focused_name(&host).as_deref(),
                    Some("alpha.txt"),
                    "mode={mode}: cursor should start on alpha.txt"
                );
                assert!(
                    selected_names(&host).is_empty(),
                    "mode={mode}: cursor-only focus must not fill alpha.txt"
                );

                submit_in_place_prompt(&mut host, "M", PromptKind::MoveTo, "./dest/");

                let dest_alpha = root.path().join("dest/alpha.txt");
                wait_settled_disk(&mut host, &dest_alpha, true);
                assert!(!root.path().join("alpha.txt").exists());
                wait_count(&mut host, 3);

                assert_eq!(
                    focused_name(&host).as_deref(),
                    Some("beta.txt"),
                    "mode={mode}: surviving neighbor must take browser cursor focus"
                );
                assert!(
                    selected_names(&host).is_empty(),
                    "mode={mode}: surviving neighbor must stay cursor-only (unfilled)"
                );
                assert!(
                    host.app().browser().filled_entries(0).is_empty(),
                    "mode={mode}: browser filled entries must remain empty"
                );

                let app = host.app();
                let beta_id = shell::id_of(app, &Location::local(root.path().join("beta.txt")));
                let selection = &shown_collection(app, mode).selection;
                assert_eq!(
                    selection.cursor(),
                    Some(beta_id),
                    "mode={mode}: view cursor must match replaced browser cursor"
                );
                assert_eq!(
                    selection.len(),
                    0,
                    "mode={mode}: view must not select surviving neighbor into fill"
                );

                // Subsequent 10xer `M` must immediately target `beta.txt`.
                shifted(&mut host, "M");
                assert_eq!(
                    host.app().tenxer.prompt.kind(),
                    Some(PromptKind::MoveTo),
                    "mode={mode}: follow-up M should immediately open on replaced cursor"
                );
                press(&mut host, Key::Escape);
            }
        },
    );
}

#[test]
fn in_place_move_of_multi_selection_leaves_surviving_neighbor_cursor_only() {
    hosted_after(
        MODULE,
        "in_place_move_of_multi_selection_leaves_surviving_neighbor_cursor_only",
        || write_settings("list", true),
        |mut host| {
            let root = open_fixture(&mut host, &["alpha.txt", "beta.txt", "gamma.txt"]);
            // Step from `dest` to `alpha.txt`, fill `alpha.txt` and `beta.txt`, keep cursor on `beta.txt`.
            press(&mut host, Key::Text("j".to_owned()));
            press(&mut host, Key::Text(" ".to_owned()));
            press(&mut host, Key::Text(" ".to_owned()));
            press(&mut host, Key::Text("k".to_owned()));
            assert_eq!(focused_name(&host).as_deref(), Some("beta.txt"));
            assert_eq!(selected_names(&host), vec!["alpha.txt", "beta.txt"]);

            submit_in_place_prompt(&mut host, "M", PromptKind::MoveTo, "./dest/");

            wait_settled_disk(&mut host, &root.path().join("dest/alpha.txt"), true);
            wait_settled_disk(&mut host, &root.path().join("dest/beta.txt"), true);
            assert!(!root.path().join("alpha.txt").exists());
            assert!(!root.path().join("beta.txt").exists());
            wait_count(&mut host, 2);

            assert_eq!(focused_name(&host).as_deref(), Some("gamma.txt"));
            assert!(
                selected_names(&host).is_empty(),
                "multi-move replacement must not fill gamma.txt"
            );
            let app = host.app();
            let gamma_id = shell::id_of(app, &Location::local(root.path().join("gamma.txt")));
            let selection = &shown_collection(app, "list").selection;
            assert_eq!(selection.cursor(), Some(gamma_id));
            assert_eq!(selection.len(), 0);
        },
    );
}

#[test]
fn in_place_copy_keeps_source_selection_and_cursor_intact() {
    hosted_after(
        MODULE,
        "in_place_copy_keeps_source_selection_and_cursor_intact",
        || write_settings("columns", true),
        |mut host| {
            let root = open_fixture(&mut host, &["alpha.txt", "beta.txt"]);
            press(&mut host, Key::Text("j".to_owned()));
            press(&mut host, Key::Text(" ".to_owned()));
            press(&mut host, Key::Text("k".to_owned()));
            assert_eq!(focused_name(&host).as_deref(), Some("alpha.txt"));
            assert_eq!(selected_names(&host), vec!["alpha.txt"]);

            submit_in_place_prompt(&mut host, "C", PromptKind::CopyTo, "./dest/");

            wait_settled_disk(&mut host, &root.path().join("dest/alpha.txt"), true);
            assert!(root.path().join("alpha.txt").exists());
            assert_eq!(focused_name(&host).as_deref(), Some("alpha.txt"));
            assert_eq!(selected_names(&host), vec!["alpha.txt"]);
            let app = host.app();
            let alpha_id = shell::id_of(app, &Location::local(root.path().join("alpha.txt")));
            let selection = &shown_collection(app, "columns").selection;
            assert_eq!(selection.cursor(), Some(alpha_id));
            assert_eq!(selection.len(), 1);
        },
    );
}

#[test]
fn enabling_tenxer_mode_live_keeps_in_place_move_neighbor_unfilled() {
    hosted_after(
        MODULE,
        "enabling_tenxer_mode_live_keeps_in_place_move_neighbor_unfilled",
        || write_settings("list", false),
        |mut host| {
            let root = open_fixture(&mut host, &["alpha.txt", "beta.txt"]);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                crate::tenxer::set_mode(app, true, tx);
            });
            while host.turn() {}

            press(&mut host, Key::Text("j".to_owned()));
            assert_eq!(focused_name(&host).as_deref(), Some("alpha.txt"));
            assert!(selected_names(&host).is_empty());

            submit_in_place_prompt(&mut host, "M", PromptKind::MoveTo, "./dest/");

            wait_settled_disk(&mut host, &root.path().join("dest/alpha.txt"), true);
            wait_count(&mut host, 2);

            assert_eq!(focused_name(&host).as_deref(), Some("beta.txt"));
            assert!(
                selected_names(&host).is_empty(),
                "live-enabled 10xer mode must preserve cursor-only focus on removal"
            );
        },
    );
}
