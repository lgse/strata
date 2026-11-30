// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{collection::element::CollectionState, contract::EntrySource};
use strata_core::model::Location;

use super::super::Where;
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE,
        view::{all, hosted_with, idle, press},
    },
};

const MODULE: &str = "filter::tests::tenxer_focus";

fn filter_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("fixture");
    std::fs::write(root.path().join("alpha.txt"), "alpha").expect("alpha");
    std::fs::write(root.path().join("beta.txt"), "beta").expect("beta");
    std::fs::write(root.path().join("gamma.md"), "gamma").expect("gamma");
    let sub = root.path().join("sub");
    std::fs::create_dir(&sub).expect("sub");
    std::fs::write(sub.join("nested.txt"), "nested").expect("nested");
    root
}

fn type_text(host: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    while host.turn() {}
}

fn open_tenxer_folder(host: &mut Offscreen, place: Where) -> tempfile::TempDir {
    let root = filter_fixture();
    host.app().open(Location::local(root.path()));
    let listed = host.run_until(PATIENCE, |h| {
        place.listed(h.app(), 0)
            && place
                .listing(h.app(), 0)
                .is_some_and(|listing| listing.len() == 4)
    });
    assert!(listed, "{place:?}: fixture was not listed");
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("view focus").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
    root
}

fn results_collection(app: &App, place: Where) -> &CollectionState {
    match place {
        Where::Columns => app.columns.collection(0).expect("column 0 collection"),
        Where::List | Where::Icons => app.filter.pane.collection(),
    }
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut focused = None;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| focused = tx.focused().map(str::to_owned));
    focused
}

fn cursor_name_and_selected(app: &App, place: Where) -> (Option<usize>, Option<String>, usize) {
    let (source, selection) = place
        .shown_with_selection(app, 0)
        .expect("shown results with selection");
    let index = selection.cursor_index(source);
    let name = index.map(|i| source.entry(i).name.to_owned());
    (index, name, selection.len())
}

fn click_entry_by_name(host: &mut Offscreen, name: &str) {
    let tree = host.tree();
    let entry = all(&tree, &|node| {
        node["name"] == name
            && node["key"]
                .as_str()
                .is_some_and(|key| key.starts_with("row-"))
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("entry `{name}` not found in tree"));
    let bounds = &entry["bounds"];
    let at = |i: usize| bounds[i].as_f64().expect("bound coordinate");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    let runtime = host.runtime();
    runtime.pointer_move(x, y);
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    idle(host);
}

fn assert_filter_return_shows_ring(mode: &'static str, place: Where, name: &str) {
    hosted_with(
        MODULE,
        mode,
        "tenxer_mode = true\n".to_owned(),
        name,
        |mut host| {
            let _root = open_tenxer_folder(&mut host, place);

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "txt");
            let found = host.run_until(PATIENCE, |h| {
                place.shows_hits(h.app(), 0)
                    && place
                        .shown_with_selection(h.app(), 0)
                        .is_some_and(|(source, _)| source.len() == 2)
            });
            assert!(found, "{mode}: expected 2 .txt filter hits");
            assert!(
                !results_collection(host.app(), place).cursor_shown(),
                "{mode}: cursor ring should be off before committing with Return"
            );

            press(&mut host, Key::Enter, Mods::default());

            assert_eq!(
                host.app().tenxer.prompt.kind(),
                None,
                "{mode}: prompt closed"
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(place.view_key()),
                "{mode}: view receives keyboard focus after Return"
            );
            let (index, entry_name, selected) = cursor_name_and_selected(host.app(), place);
            assert_eq!(index, Some(0), "{mode}: cursor placed on first hit");
            assert_eq!(entry_name.as_deref(), Some("alpha.txt"));
            assert_eq!(
                selected, 0,
                "{mode}: Return places cursor without selecting"
            );
            let coll = results_collection(host.app(), place);
            assert!(
                coll.keyboard_mode(),
                "{mode}: keyboard mode must be on immediately after f + Return"
            );
            assert!(
                coll.cursor_shown(),
                "{mode}: cursor focus ring must render immediately after f + Return"
            );

            // Pointer click clears keyboard mode rather than falsely keeping the focus ring on.
            click_entry_by_name(&mut host, "beta.txt");
            let coll = results_collection(host.app(), place);
            assert!(
                !coll.keyboard_mode(),
                "{mode}: pointer click must turn keyboard mode off"
            );
            assert!(
                !coll.cursor_shown(),
                "{mode}: pointer click must not show keyboard cursor ring"
            );
        },
    );
}

fn assert_search_return_shows_ring(mode: &'static str, place: Where, name: &str) {
    hosted_with(
        MODULE,
        mode,
        "tenxer_mode = true\n".to_owned(),
        name,
        |mut host| {
            let _root = open_tenxer_folder(&mut host, place);

            press(&mut host, Key::Text("s".to_owned()), Mods::default());
            type_text(&mut host, "txt");
            let found = host.run_until(PATIENCE, |h| {
                place.shows_hits(h.app(), 0)
                    && place
                        .shown_with_selection(h.app(), 0)
                        .is_some_and(|(source, _)| source.len() == 3)
            });
            assert!(found, "{mode}: expected 3 recursive .txt search hits");
            assert!(
                !results_collection(host.app(), place).cursor_shown(),
                "{mode}: cursor ring should be off before committing s with Return"
            );

            press(&mut host, Key::Enter, Mods::default());

            assert_eq!(
                host.app().tenxer.prompt.kind(),
                None,
                "{mode}: prompt closed"
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(place.view_key()),
                "{mode}: view receives keyboard focus after s + Return"
            );
            let (index, _, selected) = cursor_name_and_selected(host.app(), place);
            assert_eq!(index, Some(0), "{mode}: cursor placed on first search hit");
            assert_eq!(
                selected, 0,
                "{mode}: s + Return places cursor without selecting"
            );
            let coll = results_collection(host.app(), place);
            assert!(
                coll.keyboard_mode(),
                "{mode}: keyboard mode must be on immediately after s + Return"
            );
            assert!(
                coll.cursor_shown(),
                "{mode}: cursor focus ring must render immediately after s + Return"
            );
        },
    );
}

fn assert_search_arrival_after_return_shows_ring(mode: &'static str, place: Where, name: &str) {
    hosted_with(
        MODULE,
        mode,
        "tenxer_mode = true\n".to_owned(),
        name,
        |mut host| {
            let _root = open_tenxer_folder(&mut host, place);

            // Press s, type "nested", and immediately press Return before debounce/results arrive.
            host.runtime().key(KeyEvent {
                key: Key::Text("s".to_owned()),
                mods: Mods::default(),
            });
            for ch in "nested".chars() {
                host.runtime().key(KeyEvent {
                    key: Key::Text(ch.to_string()),
                    mods: Mods::default(),
                });
            }
            host.runtime().key(KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            });
            host.runtime().frame(0.0);
            assert!(
                place
                    .shown_with_selection(host.app(), 0)
                    .is_some_and(|(source, _)| source.is_empty()),
                "{mode}: hits should still be empty right after Return before async delivery"
            );

            let arrived = host.run_until(PATIENCE, |h| {
                place.shows_hits(h.app(), 0)
                    && place
                        .shown_with_selection(h.app(), 0)
                        .is_some_and(|(source, sel)| {
                            source.len() == 1
                                && source.entry(0).name == "nested.txt"
                                && sel.cursor_index(source) == Some(0)
                        })
            });
            assert!(
                arrived,
                "{mode}: async recursive search hit did not arrive and focus index 0"
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(place.view_key()),
                "{mode}: view holds focus when async results arrive"
            );
            let coll = results_collection(host.app(), place);
            assert!(
                coll.keyboard_mode(),
                "{mode}: keyboard mode must be on when results arrive after Return"
            );
            assert!(
                coll.cursor_shown(),
                "{mode}: cursor focus ring must render when results arrive after Return"
            );
        },
    );
}

fn assert_down_in_prompt_then_return_shows_ring(mode: &'static str, place: Where, name: &str) {
    hosted_with(
        MODULE,
        mode,
        "tenxer_mode = true\n".to_owned(),
        name,
        |mut host| {
            let _root = open_tenxer_folder(&mut host, place);

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "txt");
            let found = host.run_until(PATIENCE, |h| {
                place.shows_hits(h.app(), 0)
                    && place
                        .shown_with_selection(h.app(), 0)
                        .is_some_and(|(source, _)| source.len() == 2)
            });
            assert!(found, "{mode}: expected 2 .txt filter hits");

            // Navigate with Down while the prompt is open, then commit with Return.
            // Columns and List pack one entry per line (second Down moves to index 1);
            // Icons packs both matches onto row 0 so Down lands on index 0.
            press(&mut host, Key::Down, Mods::default());
            if place != Where::Icons {
                press(&mut host, Key::Down, Mods::default());
            }
            press(&mut host, Key::Enter, Mods::default());

            let (expected_index, expected_name) = if place == Where::Icons {
                (0, "alpha.txt")
            } else {
                (1, "beta.txt")
            };
            let (index, entry_name, _) = cursor_name_and_selected(host.app(), place);
            assert_eq!(
                index,
                Some(expected_index),
                "{mode}: cursor stays on hit chosen via Down in prompt"
            );
            assert_eq!(entry_name.as_deref(), Some(expected_name));
            assert!(
                results_collection(host.app(), place).cursor_shown(),
                "{mode}: cursor focus ring shows on chosen hit after Down + Return"
            );

            // Even if the cursor already existed from a pointer click (keyboard_mode == false),
            // re-opening f and committing with Return restores the keyboard focus ring.
            click_entry_by_name(&mut host, "beta.txt");
            assert!(
                !results_collection(host.app(), place).cursor_shown(),
                "{mode}: pointer click turns cursor ring off"
            );
            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            press(&mut host, Key::Enter, Mods::default());

            let (index, entry_name, _) = cursor_name_and_selected(host.app(), place);
            assert_eq!(index, Some(1), "{mode}: cursor stays on existing hit");
            assert_eq!(entry_name.as_deref(), Some("beta.txt"));
            assert!(
                results_collection(host.app(), place).cursor_shown(),
                "{mode}: Return restores cursor focus ring on pre-existing cursor"
            );
        },
    );
}

#[test]
fn f_filter_return_shows_cursor_ring_in_columns() {
    assert_filter_return_shows_ring(
        "columns",
        Where::Columns,
        "f_filter_return_shows_cursor_ring_in_columns",
    );
}

#[test]
fn f_filter_return_shows_cursor_ring_in_list() {
    assert_filter_return_shows_ring(
        "list",
        Where::List,
        "f_filter_return_shows_cursor_ring_in_list",
    );
}

#[test]
fn f_filter_return_shows_cursor_ring_in_icons() {
    assert_filter_return_shows_ring(
        "icons",
        Where::Icons,
        "f_filter_return_shows_cursor_ring_in_icons",
    );
}

#[test]
fn s_search_return_shows_cursor_ring_in_columns() {
    assert_search_return_shows_ring(
        "columns",
        Where::Columns,
        "s_search_return_shows_cursor_ring_in_columns",
    );
}

#[test]
fn s_search_return_shows_cursor_ring_in_list() {
    assert_search_return_shows_ring(
        "list",
        Where::List,
        "s_search_return_shows_cursor_ring_in_list",
    );
}

#[test]
fn s_search_return_shows_cursor_ring_in_icons() {
    assert_search_return_shows_ring(
        "icons",
        Where::Icons,
        "s_search_return_shows_cursor_ring_in_icons",
    );
}

#[test]
fn s_search_arrival_after_return_shows_cursor_ring_in_columns() {
    assert_search_arrival_after_return_shows_ring(
        "columns",
        Where::Columns,
        "s_search_arrival_after_return_shows_cursor_ring_in_columns",
    );
}

#[test]
fn s_search_arrival_after_return_shows_cursor_ring_in_list() {
    assert_search_arrival_after_return_shows_ring(
        "list",
        Where::List,
        "s_search_arrival_after_return_shows_cursor_ring_in_list",
    );
}

#[test]
fn s_search_arrival_after_return_shows_cursor_ring_in_icons() {
    assert_search_arrival_after_return_shows_ring(
        "icons",
        Where::Icons,
        "s_search_arrival_after_return_shows_cursor_ring_in_icons",
    );
}

#[test]
fn down_in_prompt_then_return_shows_cursor_ring_in_columns() {
    assert_down_in_prompt_then_return_shows_ring(
        "columns",
        Where::Columns,
        "down_in_prompt_then_return_shows_cursor_ring_in_columns",
    );
}

#[test]
fn down_in_prompt_then_return_shows_cursor_ring_in_list() {
    assert_down_in_prompt_then_return_shows_ring(
        "list",
        Where::List,
        "down_in_prompt_then_return_shows_cursor_ring_in_list",
    );
}

#[test]
fn down_in_prompt_then_return_shows_cursor_ring_in_icons() {
    assert_down_in_prompt_then_return_shows_ring(
        "icons",
        Where::Icons,
        "down_in_prompt_then_return_shows_cursor_ring_in_icons",
    );
}
