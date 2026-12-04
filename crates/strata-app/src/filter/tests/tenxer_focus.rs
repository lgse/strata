// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{collection::element::CollectionState, contract::EntrySource};
use strata_core::model::Location;

use super::super::Where;
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    startup::{UiThread, load_settings},
    test_support::{
        PATIENCE, in_own_process,
        view::{all, idle, press},
    },
};

const MODULE: &str = "filter::tests::tenxer_focus";

fn type_text(h: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        h.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    while h.turn() {}
}
fn results_coll(a: &App, place: Where) -> &CollectionState {
    match place {
        Where::Columns => a.columns.collection(0).unwrap(),
        Where::List | Where::Icons => a.filter.pane.collection(),
    }
}
fn focused_key(h: &mut Offscreen) -> Option<String> {
    let mut f = None;
    h.runtime()
        .update(|_: &mut App, tx: &mut Tx| f = tx.focused().map(str::to_owned));
    f
}
fn cursor_info(a: &App, place: Where) -> (Option<usize>, Option<String>, usize) {
    let (src, sel) = place.shown_with_selection(a, 0).unwrap();
    let idx = sel.cursor_index(src);
    (idx, idx.map(|i| src.entry(i).name.to_owned()), sel.len())
}
fn click_entry(h: &mut Offscreen, name: &str) {
    let tree = h.tree();
    let b = &all(&tree, &|n| {
        n["name"] == name && n["key"].as_str().is_some_and(|k| k.starts_with("row-"))
    })[0]["bounds"];
    let at = |i: usize| b[i].as_f64().unwrap();
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    let rt = h.runtime();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    idle(h);
}
fn open_view(ui: UiThread, place: Where, root: &Path) -> Offscreen {
    let mut h = Offscreen::new(ui, load_settings());
    h.app().open(Location::local(root));
    assert!(h.run_until(PATIENCE, |h| place.listed(h.app(), 0)
        && place.listing(h.app(), 0).is_some_and(|l| l.len() == 4)));
    while h.turn() {}
    h.runtime().update(|a: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(a).unwrap().to_owned(), true)
    });
    while h.turn() {}
    h
}
fn key(h: &mut Offscreen, k: Key) {
    press(h, k, Mods::default());
}

#[test]
fn tenxer_filter_and_search_return_shows_cursor_ring_across_views() {
    in_own_process(
        &format!("{MODULE}::tenxer_filter_and_search_return_shows_cursor_ring_across_views"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let root = tempfile::tempdir().unwrap();
            for (f, c) in [("alpha.txt", "a"), ("beta.txt", "b"), ("gamma.md", "g")] {
                std::fs::write(root.path().join(f), c).unwrap();
            }
            let sub = root.path().join("sub");
            std::fs::create_dir(&sub).unwrap();
            std::fs::write(sub.join("nested.txt"), "n").unwrap();
            let cfg = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();

            for (mode, place) in [
                ("columns", Where::Columns),
                ("list", Where::List),
                ("icons", Where::Icons),
            ] {
                std::fs::write(
                    &cfg,
                    format!("browser_mode = \"{mode}\"\ntenxer_mode = true\n"),
                )
                .unwrap();
                let mut h = open_view(ui, place, root.path());

                // 1. `f` + Return shows ring without selecting; click clears; reopen+Return restores ring.
                key(&mut h, Key::Text("f".into()));
                type_text(&mut h, "txt");
                assert!(h.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && place
                            .shown_with_selection(h.app(), 0)
                            .is_some_and(|(s, _)| s.len() == 2)
                }));
                assert!(!results_coll(h.app(), place).cursor_shown());
                key(&mut h, Key::Enter);
                assert_eq!(h.app().tenxer.prompt.kind(), None);
                assert_eq!(focused_key(&mut h).as_deref(), Some(place.view_key()));
                assert_eq!(
                    cursor_info(h.app(), place),
                    (Some(0), Some("alpha.txt".into()), 0)
                );
                assert!(
                    results_coll(h.app(), place).keyboard_mode()
                        && results_coll(h.app(), place).cursor_shown()
                );

                click_entry(&mut h, "beta.txt");
                assert!(
                    !results_coll(h.app(), place).keyboard_mode()
                        && !results_coll(h.app(), place).cursor_shown()
                );

                key(&mut h, Key::Text("f".into()));
                key(&mut h, Key::Enter);
                assert_eq!(cursor_info(h.app(), place).0, Some(1));
                assert!(results_coll(h.app(), place).cursor_shown());

                // 2. Down in prompt then Return keeps chosen hit with ring.
                key(&mut h, Key::Escape);
                key(&mut h, Key::Text("f".into()));
                type_text(&mut h, "txt");
                assert!(h.run_until(PATIENCE, |h| {
                    place
                        .shown_with_selection(h.app(), 0)
                        .is_some_and(|(s, _)| s.len() == 2)
                }));
                key(&mut h, Key::Down);
                if place != Where::Icons {
                    key(&mut h, Key::Down);
                }
                key(&mut h, Key::Enter);
                let want = if place == Where::Icons {
                    (Some(0), Some("alpha.txt".into()))
                } else {
                    (Some(1), Some("beta.txt".into()))
                };
                let cur = cursor_info(h.app(), place);
                assert_eq!((cur.0, cur.1), want, "{mode}");
                assert!(results_coll(h.app(), place).cursor_shown());

                // 3. `s` + Return after results arrive shows ring on first search hit.
                key(&mut h, Key::Escape);
                key(&mut h, Key::Text("s".into()));
                type_text(&mut h, "txt");
                assert!(h.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && place
                            .shown_with_selection(h.app(), 0)
                            .is_some_and(|(s, _)| s.len() == 3)
                }));
                assert!(!results_coll(h.app(), place).cursor_shown());
                key(&mut h, Key::Enter);
                assert_eq!(
                    (cursor_info(h.app(), place).0, cursor_info(h.app(), place).2),
                    (Some(0), 0)
                );
                assert!(results_coll(h.app(), place).cursor_shown());

                // 4. `s` + immediate Return before async results arrive shows ring upon arrival.
                drop(h);
                let mut h = open_view(ui, place, root.path());
                for ch in "snested".chars() {
                    h.runtime().key(KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    });
                }
                h.runtime().key(KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                });
                h.runtime().frame(0.0);
                assert!(
                    place
                        .shown_with_selection(h.app(), 0)
                        .is_some_and(|(s, _)| s.is_empty())
                );
                assert!(h.run_until(PATIENCE, |h| {
                    place.shows_hits(h.app(), 0)
                        && place
                            .shown_with_selection(h.app(), 0)
                            .is_some_and(|(s, sel)| {
                                s.len() == 1
                                    && s.entry(0).name == "nested.txt"
                                    && sel.cursor_index(s) == Some(0)
                            })
                }));
                assert_eq!(focused_key(&mut h).as_deref(), Some(place.view_key()));
                assert!(results_coll(h.app(), place).cursor_shown());
            }
        },
    );
}
