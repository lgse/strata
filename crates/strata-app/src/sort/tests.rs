// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_core::model::{Location, SortDirection, SortKey};

use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of,
        remote::{RemoteFileSource, remote_file_entry},
        view::{self, hosted_in, hosted_in_with_source, idle, press, shift},
    },
};

const MODULE: &str = "sort::tests";
const NAME: &str = "sort-field-name";
const SIZE: &str = "sort-field-size";
const FOLDERS_FIRST: &str = "sort-folders-first";

fn node<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

fn drawn(host: &Offscreen, key: &str) -> bool {
    node(&host.tree(), key).is_some()
}

fn is_disabled(host: &Offscreen, key: &str) -> bool {
    node(&host.tree(), key)
        .and_then(|n| n["states"].as_array())
        .is_some_and(|s| s.iter().any(|st| st == "disabled"))
}

fn focused(host: &mut Offscreen) -> Option<String> {
    focused_state(host).0
}

fn focused_state(host: &mut Offscreen) -> (Option<String>, bool) {
    let mut out = (None, false);
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        out = (tx.focused().map(str::to_owned), tx.focus_visible())
    });
    idle(host);
    out
}

fn click_at(host: &mut Offscreen, (cx, cy): (f32, f32)) {
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    idle(host);
}

fn click(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    click_at(host, (x + w / 2.0, y + h / 2.0));
}

fn click_outside_menu(host: &mut Offscreen) {
    let [x, _, w, _] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("sort-menu"))
        .unwrap()
        .visible;
    let px = if x > 16.0 { 8.0 } else { x + w + 16.0 };
    click_at(host, (px, 8.0));
}

fn sorted_by(host: &Offscreen, depth: usize) -> Option<SortKey> {
    host.app()
        .browser()
        .column_preferences(depth)
        .map(|p| p.sort_key)
}

fn open_menu(host: &mut Offscreen, button: &str) {
    click(host, button);
    assert!(host.run_until(PATIENCE, |h| drawn(h, NAME)));
    assert_eq!(focused(host).as_deref(), Some(NAME));
}

fn switch_view(host: &mut Offscreen, cmd: &'static str) {
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        assert_eq!(run(app, cmd, On::Focus, tx), Outcome::Ran)
    });
    idle(host);
}

#[test]
fn sort_menu_across_columns_icons_and_list_views() {
    hosted_in(
        MODULE,
        "columns",
        "sort_menu_across_columns_icons_and_list_views",
        test_sort_views,
    );
}

fn test_sort_views(mut host: Offscreen) {
    let plain = Mods::default();
    let folder = folder_of(&[]);
    let inner = folder.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    for n in ["a.txt", "bb.txt", "ccc.txt"] {
        std::fs::write(inner.join(n), n).unwrap();
    }
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| view::drawn(h).contains(&"inner".into())));
    idle(&mut host);

    // Columns: per-column sort at depth 1 leaves depth 0 untouched.
    press(&mut host, Key::Right, plain);
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_depth() == Some(1)
            && view::drawn(h).contains(&"ccc.txt".into()))
    );
    idle(&mut host);
    open_menu(&mut host, "columns-sort-1");
    press(&mut host, Key::Down, plain);
    press(&mut host, Key::Enter, plain);
    assert!(
        host.run_until(PATIENCE, |h| sorted(
            h,
            1,
            SortKey::Size,
            SortDirection::Descending
        )) && sorted_by(&host, 0) == Some(SortKey::Name),
        "a newly chosen Size sorts largest first"
    );
    press(&mut host, Key::Escape, plain);
    assert_eq!(focused(&mut host).as_deref(), Some("columns-sort-1"));

    // Icons: keyboard wrap, folders-first toggle, reset & make-default focus recovery.
    switch_view(&mut host, "view-icons");
    let depth = host.app().browser().active_depth().unwrap();
    open_menu(&mut host, "icons-sort");
    for (k, m, lands) in [
        (Key::Up, plain, "sort-reset"),
        (Key::Tab, plain, NAME),
        (Key::Tab, shift(), "sort-reset"),
    ] {
        press(&mut host, k, m);
        assert_eq!(focused(&mut host).as_deref(), Some(lands));
    }
    let before = host
        .app()
        .browser()
        .column_preferences(depth)
        .unwrap()
        .folders_first;
    click(&mut host, FOLDERS_FIRST);
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_preferences(depth)
            .is_some_and(|p| p.folders_first != before)
    }));
    click(&mut host, "sort-reset");
    assert!(
        host.run_until(PATIENCE, |h| !drawn(h, "sort-reset"))
            && focused(&mut host).as_deref() == Some("sort-menu")
    );
    click(&mut host, SIZE);
    assert!(host.run_until(PATIENCE, |h| drawn(h, "sort-make-default")));
    click(&mut host, "sort-make-default");
    assert!(
        host.run_until(PATIENCE, |h| !drawn(h, "sort-make-default"))
            && focused(&mut host).as_deref() == Some("sort-menu")
    );
    press(&mut host, Key::Escape, plain);
    assert_eq!(focused(&mut host).as_deref(), Some("icons-sort"));

    // List: Icons' direction button and menu, plus the heading's direction toggle.
    switch_view(&mut host, "view-list");
    open_menu(&mut host, "list-sort");
    assert!(drawn(&host, "sort-field-duration") && drawn(&host, "sort-field-dimensions"));
    let ascending = SortDirection::Ascending;
    let descending = SortDirection::Descending;
    click(&mut host, "sort-field-duration");
    assert!(host.run_until(PATIENCE, |h| sorted(
        h,
        depth,
        SortKey::Duration,
        descending
    )));
    press(&mut host, Key::Escape, plain);
    click(&mut host, "list-sort-direction");
    assert!(host.run_until(PATIENCE, |h| sorted(h, depth, SortKey::Duration, ascending)));
    // A heading for another field starts in that field's own direction, not the current one.
    click(&mut host, "head-size");
    assert!(host.run_until(PATIENCE, |h| sorted(h, depth, SortKey::Size, descending)));
    click(&mut host, "head-name");
    assert!(host.run_until(PATIENCE, |h| sorted(h, depth, SortKey::Name, ascending)));

    host.runtime().update(|app: &mut App, _| {
        shell::saved(app).change(|s| {
            s.list_shown_columns = vec![strata_desktop::settings::ListColumnId::Duration]
        });
        let prefs = shell::preferences(app).clone();
        app.list.sync_columns(&prefs, false);
    });
    idle(&mut host);
    assert!(host.run_until(PATIENCE, |h| drawn(h, "head-duration")));
    click(&mut host, "head-duration");
    assert!(host.run_until(PATIENCE, |h| sorted(
        h,
        depth,
        SortKey::Duration,
        descending
    )));
    click(&mut host, "head-duration");
    assert!(host.run_until(PATIENCE, |h| sorted(h, depth, SortKey::Duration, ascending)));
}

fn sorted(h: &Offscreen, depth: usize, key: SortKey, direction: SortDirection) -> bool {
    h.app()
        .browser()
        .column_preferences(depth)
        .is_some_and(|p| p.sort() == (key, direction))
}

#[test]
fn folders_first_disabled_in_recent_under_all_sorts() {
    let source = RemoteFileSource::new();
    source.mark_mounted("recent:///");
    source.set_listing(
        "recent:///",
        ["alpha.txt", "beta.txt"]
            .map(|n| remote_file_entry(Location::uri(format!("recent:///{n}")), n))
            .into(),
    );
    hosted_in_with_source(
        (MODULE, "folders_first_disabled_in_recent_under_all_sorts"),
        "list",
        move || Rc::new(source),
        test_recent,
    );
}

fn test_recent(mut host: Offscreen) {
    host.app().open(Location::uri("recent:///"));
    assert!(
        host.run_until(PATIENCE, |h| sorted_by(h, 0) == Some(SortKey::Recency)
            && view::drawn(h).contains(&"beta.txt".into()))
    );
    idle(&mut host);
    open_menu(&mut host, "list-sort");
    for (k, sort) in [
        (None, SortKey::Recency),
        (Some(SIZE), SortKey::Size),
        (Some(NAME), SortKey::Name),
    ] {
        if let Some(key) = k {
            click(&mut host, key);
            assert!(host.run_until(PATIENCE, |h| sorted_by(h, 0) == Some(sort)));
            idle(&mut host);
        }
        assert!(
            is_disabled(&host, FOLDERS_FIRST)
                && !super::menu::stops(host.app()).contains(&FOLDERS_FIRST)
        );
    }
    click(&mut host, "sort-field-recency");
    assert!(
        host.run_until(PATIENCE, |h| sorted(
            h,
            0,
            SortKey::Recency,
            SortDirection::Descending
        )),
        "returning to Recency lists the most recent first again"
    );
    idle(&mut host);
    click(&mut host, NAME);
    assert!(host.run_until(PATIENCE, |h| sorted_by(h, 0) == Some(SortKey::Name)));
    idle(&mut host);
    press(&mut host, Key::End, Mods::default());
    assert_eq!(focused(&mut host).as_deref(), Some("sort-case-sensitive"));
}

fn open_menu_by_keys(host: &mut Offscreen, button: &str) {
    let key = button.to_owned();
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    idle(host);
    press(host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| drawn(h, NAME)));
    assert_eq!(focused_state(host), (Some(NAME.into()), true));
}

struct SortCase {
    button: &'static str,
    item: &'static str,
    depth: usize,
    expected: SortKey,
}

fn check_sort_button_focus_ring(host: &mut Offscreen, case: SortCase) {
    let plain = Mods::default();

    // Pointer open + item pick + outside click leaves no visible focus ring on the button.
    click(host, case.button);
    assert!(host.run_until(PATIENCE, |h| drawn(h, NAME)));
    assert_eq!(focused_state(host), (Some(NAME.into()), false));
    click(host, case.item);
    assert!(host.run_until(PATIENCE, |h| sorted_by(h, case.depth)
        == Some(case.expected)));
    click_outside_menu(host);
    assert!(host.run_until(PATIENCE, |h| !drawn(h, NAME)));
    assert_eq!(focused_state(host), (Some(case.button.into()), false));

    // Pointer open + item pick + Escape leaves no visible focus ring on the button.
    click(host, case.button);
    assert!(host.run_until(PATIENCE, |h| drawn(h, NAME)));
    click(host, NAME);
    assert!(host.run_until(PATIENCE, |h| sorted_by(h, case.depth)
        == Some(SortKey::Name)));
    press(host, Key::Escape, plain);
    assert!(host.run_until(PATIENCE, |h| !drawn(h, NAME)));
    assert_eq!(focused_state(host), (Some(case.button.into()), false));

    // Keyboard open + Escape preserves the keyboard focus ring on the button.
    open_menu_by_keys(host, case.button);
    press(host, Key::Escape, plain);
    assert!(host.run_until(PATIENCE, |h| !drawn(h, NAME)));
    assert_eq!(focused_state(host), (Some(case.button.into()), true));

    // Keyboard open + outside pointer click clears the focus ring on the button.
    open_menu_by_keys(host, case.button);
    click_outside_menu(host);
    assert!(host.run_until(PATIENCE, |h| !drawn(h, NAME)));
    assert_eq!(focused_state(host), (Some(case.button.into()), false));
}

#[test]
fn sort_menu_focus_ring_follows_pointer_vs_keyboard_across_views() {
    hosted_in(
        MODULE,
        "columns",
        "sort_menu_focus_ring_follows_pointer_vs_keyboard_across_views",
        |mut host| {
            let folder = folder_of(&[]);
            let inner = folder.path().join("inner");
            std::fs::create_dir(&inner).unwrap();
            std::fs::write(inner.join("a.txt"), "a").unwrap();
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| view::drawn(h).contains(&"inner".into())));
            idle(&mut host);

            press(&mut host, Key::Right, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_depth() == Some(1)
                    && view::drawn(h).contains(&"a.txt".into())
            }));
            idle(&mut host);

            check_sort_button_focus_ring(
                &mut host,
                SortCase {
                    button: "columns-sort-1",
                    item: SIZE,
                    depth: 1,
                    expected: SortKey::Size,
                },
            );

            switch_view(&mut host, "view-list");
            let depth = host.app().browser().active_depth().unwrap();
            check_sort_button_focus_ring(
                &mut host,
                SortCase {
                    button: "list-sort",
                    item: "sort-field-duration",
                    depth,
                    expected: SortKey::Duration,
                },
            );

            switch_view(&mut host, "view-icons");
            let depth = host.app().browser().active_depth().unwrap();
            check_sort_button_focus_ring(
                &mut host,
                SortCase {
                    button: "icons-sort",
                    item: SIZE,
                    depth,
                    expected: SortKey::Size,
                },
            );
        },
    );
}
