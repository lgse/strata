// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{GesturePhase, Key, KeyEvent, Mods, Tx, WheelEvent};
use serde_json::Value;
use strata_core::model::{Location, SortKey};

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of,
        remote::{RemoteFileSource, remote_file_entry},
        send_key,
        view::{self, hosted_in, hosted_in_with_source, hosted_with},
    },
};

const MODULE: &str = "sort::tests";

const NAME: &str = "sort-field-name";
const SIZE: &str = "sort-field-size";
const FOLDERS_FIRST: &str = "sort-folders-first";

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn node<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn drawn(host: &Offscreen, key: &str) -> bool {
    node(&host.tree(), key).is_some()
}

fn is_disabled(host: &Offscreen, key: &str) -> bool {
    let tree = host.tree();
    node(&tree, key)
        .and_then(|item| item["states"].as_array())
        .is_some_and(|states| states.iter().any(|state| state == "disabled"))
}

fn focused(host: &mut Offscreen) -> Option<String> {
    let mut said = None;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| said = tx.focused().map(str::to_owned));
    idle(host);
    said
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

fn click(host: &mut Offscreen, key: &str) {
    let elements = host.runtime().elements();
    let found = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key));
    let [x, y, w, h] = found.unwrap_or_else(|| panic!("{key} is drawn")).visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

/// A folder of three files of different sizes, listed and drawn.
fn listed(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = folder_of(&["a.txt", "bb.txt", "ccc.txt"]);
    host.app().open(Location::local(folder.path()));
    let drawn = |host: &Offscreen| view::drawn(host).contains(&"ccc.txt".to_owned());
    assert!(host.run_until(PATIENCE, drawn), "the folder's files");
    idle(host);
    folder
}

/// The sort key of the browser's column at `depth`.
fn sorted_by(host: &Offscreen, depth: usize) -> Option<SortKey> {
    let browser = host.app().browser();
    browser
        .column_preferences(depth)
        .map(|prefs| prefs.sort_key)
}

fn opened(host: &mut Offscreen, button: &str) {
    click(host, button);
    let open = host.run_until(PATIENCE, |host| drawn(host, NAME));
    assert!(open, "the menu opened");
    assert_eq!(
        focused(host).as_deref(),
        Some(NAME),
        "the menu opens on its first row"
    );
}

#[test]
fn the_menus_keys_wrap_and_a_row_leaves_it_open() {
    let name = "the_menus_keys_wrap_and_a_row_leaves_it_open";
    hosted_in(MODULE, "icons", name, |mut host| {
        let _folder = listed(&mut host);
        opened(&mut host, "icons-sort");
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        let plain = Mods::default();
        let steps = [
            (Key::Up, plain, FOLDERS_FIRST),
            (Key::Down, plain, NAME),
            (Key::Tab, plain, SIZE),
            (Key::Tab, shift, NAME),
            (Key::Tab, shift, FOLDERS_FIRST),
            (Key::Home, plain, NAME),
            (Key::End, plain, FOLDERS_FIRST),
            (Key::Home, plain, NAME),
            (Key::Down, plain, SIZE),
        ];
        for (key, mods, lands) in steps {
            press(&mut host, key.clone(), mods);
            assert_eq!(
                focused(&mut host).as_deref(),
                Some(lands),
                "{key:?} {mods:?}"
            );
        }
        press(&mut host, Key::Enter, plain);
        let sized = host.run_until(PATIENCE, |host| sorted_by(host, 0) == Some(SortKey::Size));
        assert!(sized, "Return on Size sorts by size");
        assert!(drawn(&host, SIZE), "the menu stays open after a row ran");
        assert_eq!(focused(&mut host).as_deref(), Some(SIZE));

        press(&mut host, Key::Escape, plain);
        let closed = host.run_until(PATIENCE, |host| !drawn(host, NAME));
        assert!(closed, "Escape closed the menu");
        assert_eq!(focused(&mut host).as_deref(), Some("icons-sort"));
    });
}

#[test]
fn a_columns_menu_sorts_its_own_column() {
    let name = "a_columns_menu_sorts_its_own_column";
    hosted_in(MODULE, "columns", name, |mut host| {
        let folder = folder_of(&[]);
        let inner = folder.path().join("inner");
        std::fs::create_dir(&inner).expect("folder");
        for name in ["a.txt", "bb.txt", "ccc.txt"] {
            std::fs::write(inner.join(name), name).expect("file");
        }
        host.app().open(Location::local(folder.path()));
        let parent = |host: &Offscreen| view::drawn(host).contains(&"inner".to_owned());
        assert!(host.run_until(PATIENCE, parent), "the parent's folder");
        idle(&mut host);
        // Right enters the selected folder in a column of its own.
        press(&mut host, Key::Right, Mods::default());
        let entered = |host: &Offscreen| {
            host.app().browser().active_depth() == Some(1)
                && view::drawn(host).contains(&"ccc.txt".to_owned())
        };
        assert!(
            host.run_until(PATIENCE, entered),
            "the inner folder's column"
        );
        idle(&mut host);
        let depth = 1;

        opened(&mut host, &format!("columns-sort-{depth}"));
        press(&mut host, Key::Down, Mods::default());
        press(&mut host, Key::Enter, Mods::default());
        let sized = host.run_until(PATIENCE, |host| {
            sorted_by(host, depth) == Some(SortKey::Size)
        });
        assert!(sized, "Size sorts the column the menu opened from");
        assert_eq!(
            sorted_by(&host, depth - 1),
            Some(SortKey::Name),
            "its parent keeps its sort"
        );

        press(&mut host, Key::Escape, Mods::default());
        let closed = host.run_until(PATIENCE, |host| !drawn(host, NAME));
        assert!(closed, "Escape closed the menu");
        assert_eq!(
            focused(&mut host).as_deref(),
            Some(format!("columns-sort-{depth}").as_str()),
            "Escape returns focus to the column's sort button"
        );
    });
}

#[test]
fn hiding_make_default_or_reset_keeps_the_menu_open_and_focused() {
    let name = "hiding_make_default_or_reset_keeps_the_menu_open_and_focused";
    hosted_in(MODULE, "icons", name, |mut host| {
        let _folder = listed(&mut host);
        opened(&mut host, "icons-sort");

        click(&mut host, SIZE);
        assert!(host.run_until(PATIENCE, |host| drawn(host, "sort-reset")));
        click(&mut host, "sort-reset");
        assert!(host.run_until(PATIENCE, |host| !drawn(host, "sort-reset")));
        assert!(drawn(&host, NAME), "the menu stays open after Reset");
        assert_eq!(focused(&mut host).as_deref(), Some("sort-menu"));

        press(&mut host, Key::Down, Mods::default());
        assert_eq!(focused(&mut host).as_deref(), Some(NAME));

        click(&mut host, SIZE);
        assert!(host.run_until(PATIENCE, |host| drawn(host, "sort-make-default")));
        press(&mut host, Key::End, Mods::default());
        press(&mut host, Key::Up, Mods::default());
        assert_eq!(focused(&mut host).as_deref(), Some("sort-make-default"));
        press(&mut host, Key::Enter, Mods::default());
        assert!(host.run_until(PATIENCE, |host| !drawn(host, "sort-make-default")));
        assert_eq!(focused(&mut host).as_deref(), Some("sort-menu"));

        press(&mut host, Key::Up, Mods::default());
        assert_eq!(focused(&mut host).as_deref(), Some(FOLDERS_FIRST));
    });
}

#[test]
fn optional_column_sorts_follow_column_visibility_and_headings() {
    let name = "optional_column_sorts_follow_column_visibility_and_headings";
    hosted_in(MODULE, "list", name, |mut host| {
        let _folder = listed(&mut host);
        opened(&mut host, "list-sort");
        assert!(drawn(&host, "sort-field-duration"));
        assert!(drawn(&host, "sort-field-dimensions"));

        click(&mut host, "sort-field-duration");
        let sorted = host.run_until(PATIENCE, |host| {
            sorted_by(host, 0) == Some(SortKey::Duration)
        });
        assert!(sorted, "Duration sort activates from the Sort menu");
        press(&mut host, Key::Escape, Mods::default());

        let label_shown = host.run_until(PATIENCE, |host| {
            node(&host.tree(), "list-sort")
                .is_some_and(|button| view::text(button, "name") == "Sort: Duration ↑")
        });
        assert!(
            label_shown,
            "List shows Sort: Duration ↑ while the Duration column is hidden"
        );

        // Opt Duration in via preferences and resync the List columns: the toolbar label clears.
        host.runtime().update(|app: &mut App, _| {
            shell::saved(app).change(|settings| {
                settings.list_shown_columns =
                    vec![strata_desktop::settings::ListColumnId::Duration];
            });
            let prefs = shell::preferences(app).clone();
            app.list.sync_columns(&prefs, false);
        });
        idle(&mut host);
        let label_cleared = host.run_until(PATIENCE, |host| {
            node(&host.tree(), "list-sort")
                .is_some_and(|button| view::text(button, "name") == "Choose sort field")
        });
        assert!(
            label_cleared,
            "showing the Duration column clears the toolbar sort label"
        );

        // Clicking the visible Duration column heading flips the direction to Descending.
        let heading_key = "head-duration";
        assert!(
            host.run_until(PATIENCE, |host| drawn(host, heading_key)),
            "Duration heading is drawn once enabled"
        );
        click(&mut host, heading_key);
        let flipped = host.run_until(PATIENCE, |host| {
            host.app()
                .browser()
                .column_preferences(0)
                .is_some_and(|prefs| {
                    prefs.sort_key == SortKey::Duration
                        && prefs.sort_direction == strata_core::model::SortDirection::Descending
                })
        });
        assert!(flipped, "clicking Duration heading toggles Descending");
    });
}

#[test]
fn large_text_size_scales_rows_widens_surface_and_scrolls_within_viewport() {
    let name = "large_text_size_scales_rows_widens_surface_and_scrolls_within_viewport";
    hosted_with(
        MODULE,
        "list",
        "text_size = 24\n".to_owned(),
        name,
        |mut host| {
            let _folder = listed(&mut host);
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            idle(&mut host);

            opened(&mut host, "list-sort");
            let surface = host
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("sort-menu"))
                .expect("sort-menu surface")
                .visible;
            assert!(
                surface[0] >= 0.0
                    && surface[1] >= 0.0
                    && surface[0] + surface[2] <= 1200.0 + 0.5
                    && surface[1] + surface[3] <= 760.0 + 0.5,
                "sort-menu {surface:?} stays within 1200x760 viewport"
            );

            let line = strata_kit::typography::line_of(host.app().look.kit.ty.ui_medium);
            let row_keys = [
                "sort-field-name",
                "sort-field-size",
                "sort-field-modified",
                "sort-field-type",
                "sort-field-extension",
                "sort-field-created",
                "sort-field-duration",
                "sort-field-dimensions",
                "sort-ascending",
                "sort-descending",
                "sort-natural",
                "sort-alphabetical",
                "sort-case-sensitive",
                "sort-folders-first",
            ];
            let mut rects: Vec<(&str, [f32; 4])> = row_keys
                .iter()
                .map(|&key| {
                    let el = host
                        .elements()
                        .into_iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                        .unwrap_or_else(|| panic!("{key} drawn"));
                    assert!(
                        el.rect[3] >= line,
                        "{key} height {} must cover scaled line height {line}",
                        el.rect[3]
                    );
                    (key, el.rect)
                })
                .collect();
            rects.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
            for pair in rects.windows(2) {
                let (a_key, a) = pair[0];
                let (b_key, b) = pair[1];
                assert!(
                    a[1] + a[3] <= b[1] + 0.5,
                    "rows {a_key} {a:?} and {b_key} {b:?} must not overlap"
                );
            }

            let surface_right = surface[0] + surface[2];
            let ui_medium = host.app().look.kit.ty.ui_medium;
            let case_el = host
                .elements()
                .into_iter()
                .find(|e| {
                    !e.exiting
                        && e.path.contains("/sort-menu/")
                        && e.text.as_deref() == Some("Case-sensitive names")
                })
                .expect("Case-sensitive names label");
            let case_advance = rune::text::advance("Case-sensitive names", ui_medium);
            assert!(
                case_el.rect[2] + 1.0 >= case_advance,
                "Case-sensitive names should fit untruncated at 1200x760: box {} < advance {case_advance} (surface {surface:?})",
                case_el.rect[2]
            );
            for el in host.elements().into_iter().filter(|e| {
                !e.exiting && e.opacity > 0.0 && e.text.is_some() && e.path.contains("/sort-menu/")
            }) {
                assert!(
                    el.rect[0] >= surface[0] - 0.5
                        && el.rect[0] + el.rect[2] <= surface_right + 0.5,
                    "sort text {:?} rect {:?} bleeds outside sort-menu {surface:?}",
                    el.text,
                    el.rect
                );
            }

            // Scroll to the bottom of the menu and click Folders first to verify pointer reachability.
            let (cx, cy) = (surface[0] + surface[2] / 2.0, surface[1] + surface[3] / 2.0);
            for _ in 0..8 {
                host.runtime().wheel_event(
                    WheelEvent::new(0.0, -240.0)
                        .at(cx, cy)
                        .phase(GesturePhase::Began),
                );
                host.runtime().wheel_event(
                    WheelEvent::new(0.0, 0.0)
                        .at(cx, cy)
                        .phase(GesturePhase::Ended),
                );
                idle(&mut host);
            }
            let before = host
                .app()
                .browser()
                .column_preferences(0)
                .expect("prefs")
                .folders_first;
            click(&mut host, FOLDERS_FIRST);
            let toggled = host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_preferences(0)
                    .is_some_and(|p| p.folders_first != before)
            });
            assert!(toggled, "scrolled Folders first row is clickable");

            // At 48 px in a short 420x320 viewport, Sort by stays bounded and scrolls cleanly.
            press(&mut host, Key::Escape, Mods::default());
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|s| {
                    s.text_size = strata_desktop::settings::TextSize::new(48);
                });
                shell::follow_look(app);
            });
            host.runtime().set_viewport((420.0, 320.0), 1.0);
            idle(&mut host);
            opened(&mut host, "list-sort");
            let small = host
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("sort-menu"))
                .expect("sort-menu at 420x320")
                .visible;
            assert!(
                small[0] >= 0.0
                    && small[1] >= 0.0
                    && small[0] + small[2] <= 420.0 + 0.5
                    && small[1] + small[3] <= 320.0 + 0.5,
                "sort-menu {small:?} must stay within 420x320 at 48 px"
            );
        },
    );
}

fn assert_folders_first_disabled(host: &Offscreen, context: &str) {
    assert!(
        is_disabled(host, FOLDERS_FIRST),
        "Folders first is disabled {context}"
    );
    assert!(
        !super::menu::stops(host.app()).contains(&FOLDERS_FIRST),
        "Folders first is omitted from stops {context}"
    );
}

#[test]
fn folders_first_stays_disabled_in_recent_under_non_recency_sorts() {
    let name = "folders_first_stays_disabled_in_recent_under_non_recency_sorts";
    let source = RemoteFileSource::new();
    source.mark_mounted("recent:///");
    source.set_listing(
        "recent:///",
        vec![
            remote_file_entry(Location::uri("recent:///alpha.txt"), "alpha.txt"),
            remote_file_entry(Location::uri("recent:///beta.txt"), "beta.txt"),
        ],
    );
    hosted_in_with_source(
        (MODULE, name),
        "list",
        move || Rc::new(source),
        |mut host| {
            host.app().open(Location::uri("recent:///"));
            let ready = |host: &Offscreen| {
                sorted_by(host, 0) == Some(SortKey::Recency)
                    && view::drawn(host).contains(&"beta.txt".to_owned())
            };
            assert!(host.run_until(PATIENCE, ready), "recent:/// listing loads");
            idle(&mut host);

            opened(&mut host, "list-sort");
            assert_folders_first_disabled(&host, "in recent:/// under Recency sort");

            click(&mut host, SIZE);
            assert!(
                host.run_until(PATIENCE, |host| sorted_by(host, 0) == Some(SortKey::Size)),
                "recent:/// switches to Size sort"
            );
            idle(&mut host);
            assert_folders_first_disabled(&host, "in recent:/// after switching to Size");

            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |host| !drawn(host, NAME)));
            opened(&mut host, "list-sort");
            assert_folders_first_disabled(&host, "when reopening Sort by in recent:/// by Size");
            press(&mut host, Key::End, Mods::default());
            assert_eq!(
                focused(&mut host).as_deref(),
                Some("sort-case-sensitive"),
                "End skips disabled Folders first in recent:///"
            );

            click(&mut host, NAME);
            assert!(
                host.run_until(PATIENCE, |host| sorted_by(host, 0) == Some(SortKey::Name)),
                "recent:/// switches to Name sort"
            );
            idle(&mut host);
            assert_folders_first_disabled(&host, "in recent:/// under Name sort");
        },
    );
}

#[test]
fn folders_first_stays_enabled_in_normal_directory_sorted_by_size() {
    let name = "folders_first_stays_enabled_in_normal_directory_sorted_by_size";
    hosted_in(MODULE, "list", name, |mut host| {
        let _folder = listed(&mut host);
        opened(&mut host, "list-sort");

        click(&mut host, SIZE);
        assert!(
            host.run_until(PATIENCE, |host| sorted_by(host, 0) == Some(SortKey::Size)),
            "normal directory switches to Size sort"
        );
        idle(&mut host);

        press(&mut host, Key::Escape, Mods::default());
        assert!(host.run_until(PATIENCE, |host| !drawn(host, NAME)));
        opened(&mut host, "list-sort");

        assert!(
            !is_disabled(&host, FOLDERS_FIRST),
            "Folders first stays enabled in a normal directory sorted by Size"
        );
        assert!(
            super::menu::stops(host.app()).contains(&FOLDERS_FIRST),
            "Folders first stays in stops in a normal directory sorted by Size"
        );
        let before = host
            .app()
            .browser()
            .column_preferences(0)
            .expect("prefs")
            .folders_first;
        click(&mut host, FOLDERS_FIRST);
        assert!(
            host.run_until(PATIENCE, |host| {
                host.app()
                    .browser()
                    .column_preferences(0)
                    .is_some_and(|p| p.folders_first != before)
            }),
            "Folders first toggles in a normal directory sorted by Size"
        );
    });
}
