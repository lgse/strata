// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;

use super::{match_ranges, within_reach};
use crate::{
    host::offscreen::Offscreen,
    icons::Icons,
    list::List,
    shell,
    startup::{UiThread, load_settings},
    tenxer::tests::{focus_listing, k, key, tap},
    test_support::{PATIENCE, in_own_process},
};

const MODULE: &str = "tenxer::highlight::tests";
const NAMES: [&str; 4] = ["alpha.txt", "Alphabet.md", "beta.txt", "canal.txt"];
type Pair = (usize, usize);

fn drawn(h: &Offscreen, root: &Path, name: &str) -> Vec<Pair> {
    let app = h.app();
    let id = shell::id_of(app, &Location::local(root.join(name)));
    let res = app.filter.pane.shows();
    let m = match shell::preferences(app).browser_mode.as_str() {
        "list" if res => crate::single::result_marks(app, id),
        "list" => crate::single::listing_marks::<List>(app, id),
        "icons" if res => crate::single::result_marks(app, id),
        "icons" => crate::single::listing_marks::<Icons>(app, id),
        _ => crate::columns::row_marks(app, 0, id),
    };
    m.name_matches.ranges().map(|r| (r.start, r.end)).collect()
}

fn type_and_enter(h: &mut Offscreen, trigger: &str, query: &str) {
    k(h, trigger);
    for ch in query.chars() {
        h.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    while h.turn() {}
    key(h, Key::Enter);
}

#[test]
fn find_and_filter_highlights_mark_and_clear_across_views() {
    in_own_process(
        &format!("{MODULE}::find_and_filter_highlights_mark_and_clear_across_views"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let root = tempfile::tempdir().unwrap();
            for n in NAMES {
                std::fs::write(root.path().join(n), n).unwrap();
            }
            let none: Vec<Vec<Pair>> = vec![vec![]; NAMES.len()];
            let marked = vec![vec![(0, 2)], vec![(0, 2)], vec![], vec![(3, 5)]];
            let mut toggle = Mods::default();
            (toggle.ctrl, toggle.cmd, toggle.shift) = (true, true, true);

            for mode in ["columns", "list", "icons"] {
                let f = strata_core::storage::config_directory().join("settings.toml");
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::fs::write(
                    f,
                    format!("browser_mode = \"{mode}\"\ntenxer_mode = true\n"),
                )
                .unwrap();
                let mut h = Offscreen::new(ui, load_settings());
                h.app().open(Location::local(root.path()));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().column_entry_counts(0).is_some()
                }));
                while h.turn() {}
                focus_listing(&mut h);

                let all_drawn = |h: &Offscreen| {
                    NAMES
                        .iter()
                        .map(|n| drawn(h, root.path(), n))
                        .collect::<Vec<_>>()
                };
                assert_eq!(all_drawn(&h), none, "{mode}");
                type_and_enter(&mut h, "/", "AL");
                assert_eq!(all_drawn(&h), marked, "{mode}");
                key(&mut h, Key::Escape);
                assert_eq!(all_drawn(&h), none, "{mode}");
                k(&mut h, "n");
                assert_eq!(all_drawn(&h), marked, "{mode}");

                if mode != "icons" {
                    key(&mut h, Key::Escape);
                    type_and_enter(&mut h, "f", "alp");
                    let shows = |h: &Offscreen| {
                        h.app().columns.shows_hits(0) || h.app().filter.pane.shows()
                    };
                    let alpha =
                        shell::id_of(h.app(), &Location::local(root.path().join("alpha.txt")));
                    assert!(h.run_until(PATIENCE, |h| shows(h)
                        && crate::filter::entry(h.app(), alpha).is_some()));
                    while h.turn() {}
                    assert_eq!(
                        (
                            drawn(&h, root.path(), "alpha.txt"),
                            drawn(&h, root.path(), "Alphabet.md")
                        ),
                        (vec![(0, 3)], vec![(0, 3)])
                    );

                    type_and_enter(&mut h, "/", "ph");
                    assert_eq!(drawn(&h, root.path(), "alpha.txt"), [(2, 4)]);
                    key(&mut h, Key::Escape);
                    assert!(!shows(&h) && drawn(&h, root.path(), "alpha.txt") == [(2, 4)]);
                    key(&mut h, Key::Escape);
                    assert!(drawn(&h, root.path(), "alpha.txt").is_empty());
                    type_and_enter(&mut h, "/", "AL");
                }
                tap(&mut h, Key::Command('m'), toggle);
                assert_eq!(all_drawn(&h), none, "{mode}");
            }
        },
    );
}

#[test]
fn match_ranges_and_reach_clamping() {
    for (name, q, want) in [
        ("Alpha", "AL", &[(0, 2)][..]),
        ("aaaa", "aa", &[(0, 2), (2, 4)]),
        ("aaa", "aa", &[(0, 2)]),
        ("Écran-écran", "écr", &[(0, 4), (7, 11)]),
        ("İstanbul", "is", &[(0, 3)]),
        ("SIRALAMA", "sıra", &[(0, 4)]),
        ("beta", "", &[]),
    ] {
        let got: Vec<Pair> = match_ranges(name, q)
            .into_iter()
            .map(|r| (r.start, r.end))
            .collect();
        assert_eq!(got, want, "{name}/{q}");
    }
    let name = format!("{}é{}", "a".repeat(511), "a".repeat(20));
    let clamped: Vec<Pair> = within_reach(&name, vec![500..513, 520..530])
        .ranges()
        .map(|r| (r.start, r.end))
        .collect();
    assert_eq!(clamped, [(500, 511)]);
}
