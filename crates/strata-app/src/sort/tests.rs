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
                && !super::menu::stops(host.app())
                    .iter()
                    .any(|stop| stop.as_ref() == FOLDERS_FIRST)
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

fn git_status_annotation(ranks: &[(&str, f64)]) -> crate::plugins::ComposedDirectoryAnnotation {
    use crate::plugins::{ComposedColumn, annotations::compose::ComposedItemAnnotation};
    use std::collections::BTreeMap;
    use strata_plugin_ir::{AnnotationTone, ColumnAlign, ColumnCell, ColumnSortDir};

    let col_id = "plugin:strata.git-status:status".to_owned();
    let col = ComposedColumn {
        column_id: col_id.clone(),
        plugin_id: "strata.git-status".into(),
        col_key: "status".into(),
        title: "Git status".into(),
        width: 110,
        min_width: 72,
        align: ColumnAlign::Start,
        sortable: true,
        default_sort_dir: ColumnSortDir::Desc,
        default_sort_rank: Some(20.0),
        auto_show: true,
        default_after: "name".into(),
        plugin_priority: 100,
    };
    let mut items = BTreeMap::new();
    for &(name, rank) in ranks {
        let mut cells = BTreeMap::new();
        cells.insert(
            col_id.clone(),
            ColumnCell {
                text: format!("rank-{rank}"),
                tone: Some(AnnotationTone::Warning),
                color: None,
                muted: false,
                mono: false,
                sort_rank: Some(rank),
                sort_text: None,
            },
        );
        items.insert(
            name.to_owned(),
            ComposedItemAnnotation {
                cells,
                ..ComposedItemAnnotation::default()
            },
        );
    }
    crate::plugins::ComposedDirectoryAnnotation {
        columns: vec![col],
        header_badges: Vec::new(),
        items,
    }
}

fn is_checked(host: &Offscreen, key: &str) -> bool {
    node(&host.tree(), key)
        .and_then(|n| n["states"].as_array())
        .is_some_and(|s| s.iter().any(|st| st == "checked"))
}

fn list_shown_names(host: &Offscreen) -> Vec<String> {
    let src = host.app().list.source();
    (0..src.len())
        .map(|i| src.entry(i).name.to_owned())
        .collect()
}

#[test]
fn plugin_sort_menu_controls_footer_history_and_global_toggle() {
    const PLUGIN_ROW: &str = "sort-field-plugin:strata.git-status:status";
    hosted_in(
        MODULE,
        "list",
        "plugin_sort_menu_controls_footer_history_and_global_toggle",
        |mut host| {
            let root = tempfile::tempdir().expect("tempdir");
            let repo = root.path().join("repo");
            let plain = root.path().join("plain");
            std::fs::create_dir(&repo).unwrap();
            std::fs::create_dir(&plain).unwrap();
            for name in ["clean.rs", "modified.rs", "conflict.rs"] {
                std::fs::write(repo.join(name), name).unwrap();
            }
            std::fs::write(plain.join("note.txt"), "note").unwrap();

            let repo_loc = Location::local(&repo);
            let plain_loc = Location::local(&plain);
            host.app().open(repo_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&repo_loc)
                    && h.app().list.source().len() == 3
            }));
            idle(&mut host);

            // Set underlying browser sort to Unsorted, inject Git status annotation.
            host.runtime().update({
                let repo_loc = repo_loc.clone();
                let root_path = repo.clone();
                move |app, tx| {
                    app.browser.set_sort_key(0, SortKey::Unsorted);
                    app.plugins.set_globally_enabled(true);
                    app.plugins.inject_annotation_for_test(
                        repo_loc,
                        Some(root_path),
                        git_status_annotation(&[("conflict.rs", 70.0), ("modified.rs", 60.0)]),
                    );
                    let _ = crate::list::sync_plugin_columns(app);
                    let _ = super::sync_plugin_sorts(app, false, tx);
                }
            });
            assert!(host.run_until(PATIENCE, |h| sorted_by(h, 0) == Some(SortKey::Unsorted)));
            idle(&mut host);
            assert!(!super::direction_enabled(host.app(), 0));
            assert!(!drawn(&host, "footer-sort"));

            // Open Sort menu and activate the plugin sort row.
            click(&mut host, "list-sort");
            assert!(drawn(&host, PLUGIN_ROW));
            assert!(
                super::menu::stops(host.app())
                    .iter()
                    .any(|s| s.as_ref() == PLUGIN_ROW)
            );
            click(&mut host, PLUGIN_ROW);
            assert!(super::active_plugin_sort(host.app(), 0).is_some());
            assert!(
                super::direction_enabled(host.app(), 0),
                "direction button must be enabled for ActivePluginSort even when browser is Unsorted"
            );
            assert_eq!(
                list_shown_names(&host),
                vec!["conflict.rs", "modified.rs", "clean.rs"]
            );
            assert!(drawn(&host, "footer-sort"));
            assert!(is_checked(&host, PLUGIN_ROW));
            assert!(!is_checked(&host, NAME));
            assert!(!drawn(&host, "sort-make-default"));

            // Close menu, flip direction via sort direction control -> Ascending.
            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "list-sort-direction");
            assert_eq!(
                super::active_plugin_sort(host.app(), 0).map(|a| a.direction),
                Some(SortDirection::Ascending)
            );
            assert_eq!(
                list_shown_names(&host),
                vec!["clean.rs", "modified.rs", "conflict.rs"]
            );

            // Navigate to plain (non-Git) directory: plugin sort suspends.
            host.app().open(plain_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&plain_loc)
                    && h.app().list.source().len() == 1
            }));
            idle(&mut host);
            assert!(super::active_plugin_sort(host.app(), 0).is_none());
            assert!(!drawn(&host, "footer-sort"));

            // Navigate Back: per-tab history restores ActivePluginSort (still Ascending).
            host.runtime().update(|app, tx| {
                let _ = run(app, "history-back", On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&repo_loc)
                    && h.app().list.source().len() == 3
            }));
            idle(&mut host);
            assert_eq!(
                super::active_plugin_sort(host.app(), 0).map(|a| a.direction),
                Some(SortDirection::Ascending)
            );
            assert!(drawn(&host, "footer-sort"));

            // Toggling plugins_enabled = false clears ActivePluginSort live.
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|p| p.plugins_enabled = false);
                shell::sync_live_preferences(app, tx);
            });
            idle(&mut host);
            assert!(super::active_plugin_sort(host.app(), 0).is_none());
            assert!(!drawn(&host, "footer-sort"));
        },
    );
}

#[test]
fn columns_multi_column_plugin_sort_hits_transfer_and_active_depth_chrome() {
    use strata_components::contract::EntrySource;
    const PLUGIN_ROW: &str = "sort-field-plugin:strata.git-status:status";
    hosted_in(
        MODULE,
        "columns",
        "columns_multi_column_plugin_sort_hits_transfer_and_active_depth_chrome",
        |mut host| {
            let root = tempfile::tempdir().expect("tempdir");
            let repo = root.path().join("repo");
            std::fs::create_dir(&repo).unwrap();
            for name in ["a_clean.rs", "z_conflict.rs"] {
                std::fs::write(repo.join(name), name).unwrap();
            }
            let repo_loc = Location::local(&repo);

            host.app().open(Location::local(root.path()));
            assert!(host.run_until(PATIENCE, |h| view::drawn(h).contains(&"repo".into())));
            idle(&mut host);
            press(&mut host, Key::Right, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_depth() == Some(1) && h.app().columns.rows_shown(1) == 2
            }));
            idle(&mut host);

            host.runtime().update({
                let repo_loc = repo_loc.clone();
                let root_path = repo.clone();
                move |app, tx| {
                    app.plugins.set_globally_enabled(true);
                    app.plugins.inject_annotation_for_test(
                        repo_loc,
                        Some(root_path),
                        git_status_annotation(&[("z_conflict.rs", 70.0)]),
                    );
                    let _ = super::sync_plugin_sorts(app, false, tx);
                }
            });
            idle(&mut host);

            // Activate plugin sort on column depth 1 via its Sort menu.
            click(&mut host, "columns-sort-1");
            assert!(drawn(&host, PLUGIN_ROW));
            click(&mut host, PLUGIN_ROW);
            press(&mut host, Key::Escape, Mods::default());

            let col1_names = |h: &Offscreen| -> Vec<String> {
                let col = h.app().columns.shown(1).expect("col 1");
                (0..col.len())
                    .map(|i| col.entry(i).name.to_owned())
                    .collect()
            };
            assert_eq!(col1_names(&host), vec!["z_conflict.rs", "a_clean.rs"]);
            assert!(drawn(&host, "footer-sort"));

            // Deferral on Columns::sync_plugin_sort queues and flushes cleanly.
            host.runtime().update(|app, tx| {
                let plan = app
                    .columns
                    .listing(1)
                    .and_then(|c| c.plugin_sort())
                    .cloned();
                assert!(!app.columns.sync_plugin_sort(1, plan, true, tx));
                assert!(app.columns.has_pending_plugin_sort(1));
                let _ = app.columns.flush_pending_plugin_sort(false, tx);
                assert!(!app.columns.has_pending_plugin_sort(1));
            });

            // Moving focus left to non-Git parent column 0 hides footer-sort immediately,
            // while column 1 stays sorted by Git status.
            host.runtime().update(|_, tx| {
                tx.focus(crate::columns::VIEW, false);
            });
            idle(&mut host);
            press(&mut host, Key::Left, Mods::default());
            assert!(host.run_until(PATIENCE, |h| h.app().browser().active_depth() == Some(0)));
            idle(&mut host);
            assert!(super::active_plugin_sort(host.app(), 0).is_none());
            assert!(!drawn(&host, "footer-sort"));
            assert!(super::active_plugin_sort(host.app(), 1).is_some());

            // Focus back on column 1: footer-sort reappears; view switch transfers ActivePluginSort to List!
            press(&mut host, Key::Right, Mods::default());
            assert!(host.run_until(PATIENCE, |h| h.app().browser().active_depth() == Some(1)));
            idle(&mut host);
            assert!(drawn(&host, "footer-sort"));

            switch_view(&mut host, "view-list");
            assert!(host.run_until(PATIENCE, |h| {
                shell::view_focus(h.app()) == Some(crate::list::VIEW)
            }));
            idle(&mut host);
            let list_depth = host.app().browser().active_depth().unwrap();
            assert!(super::active_plugin_sort(host.app(), list_depth).is_some());
            assert_eq!(list_shown_names(&host), vec!["z_conflict.rs", "a_clean.rs"]);
            assert!(drawn(&host, "footer-sort"));
        },
    );
}

#[test]
fn plugin_sort_updates_live_for_name_order_and_folders_first_including_unsorted() {
    const PLUGIN_ROW: &str = "sort-field-plugin:strata.git-status:status";
    hosted_in(
        MODULE,
        "list",
        "plugin_sort_updates_live_for_name_order_and_folders_first_including_unsorted",
        |mut host| {
            let repo = tempfile::tempdir().expect("tempdir");
            std::fs::create_dir(repo.path().join("z_dir")).unwrap();
            for name in ["item2.rs", "item10.rs", "A_item.rs", "a_item.rs"] {
                std::fs::write(repo.path().join(name), name).unwrap();
            }
            let repo_loc = Location::local(repo.path());
            host.app().open(repo_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&repo_loc)
                    && h.app().list.source().len() == 5
            }));
            idle(&mut host);

            // Underlying SortKey::Unsorted + equal plugin rank (default_sort_rank=20.0) so
            // folders_first and name_comparison govern ordering.
            host.runtime().update({
                let repo_loc = repo_loc.clone();
                let root_path = repo.path().to_path_buf();
                move |app, tx| {
                    app.browser.set_sort_key(0, SortKey::Unsorted);
                    app.plugins.set_globally_enabled(true);
                    app.plugins.inject_annotation_for_test(
                        repo_loc,
                        Some(root_path),
                        git_status_annotation(&[]),
                    );
                    let _ = crate::list::sync_plugin_columns(app);
                    let _ = super::sync_plugin_sorts(app, false, tx);
                }
            });
            assert!(host.run_until(PATIENCE, |h| sorted_by(h, 0) == Some(SortKey::Unsorted)));
            idle(&mut host);

            // Activate plugin sort while underlying sort_key is Unsorted.
            click(&mut host, "list-sort");
            click(&mut host, PLUGIN_ROW);
            assert!(is_checked(&host, "sort-folders-first"));
            assert!(is_checked(&host, "sort-natural"));
            let names = list_shown_names(&host);
            assert_eq!(names[0], "z_dir");
            assert!(
                names.iter().position(|n| n == "item2.rs")
                    < names.iter().position(|n| n == "item10.rs")
            );

            // Toggle Folders first off: checkmark and row order update immediately.
            click(&mut host, "sort-folders-first");
            assert!(!is_checked(&host, "sort-folders-first"));
            assert_eq!(
                list_shown_names(&host).last().map(String::as_str),
                Some("z_dir")
            );

            // Switch Name order to Alphabetical even while underlying sort_key == Unsorted.
            click(&mut host, "sort-alphabetical");
            assert!(is_checked(&host, "sort-alphabetical"));
            let names = list_shown_names(&host);
            assert!(
                names.iter().position(|n| n == "item10.rs")
                    < names.iter().position(|n| n == "item2.rs"),
                "alphabetical order must put item10.rs before item2.rs: {names:?}"
            );

            // Enable Case-sensitive names: A_item.rs sorts before a_item.rs immediately.
            click(&mut host, "sort-case-sensitive");
            assert!(is_checked(&host, "sort-case-sensitive"));
            let names = list_shown_names(&host);
            assert!(
                names.iter().position(|n| n == "A_item.rs")
                    < names.iter().position(|n| n == "a_item.rs"),
                "case-sensitive order must put A_item.rs before a_item.rs: {names:?}"
            );

            // Toggle Folders first back on and verify SortingFinished preserves it.
            click(&mut host, "sort-folders-first");
            assert!(is_checked(&host, "sort-folders-first"));
            idle(&mut host);
            assert_eq!(list_shown_names(&host)[0], "z_dir");
        },
    );
}

#[test]
fn parked_tab_restores_collection_and_list_groups_when_plugins_disabled() {
    const PLUGIN_ROW: &str = "sort-field-plugin:strata.git-status:status";
    hosted_in(
        MODULE,
        "list",
        "parked_tab_restores_collection_and_list_groups_when_plugins_disabled",
        |mut host| {
            let repo = tempfile::tempdir().expect("tempdir");
            std::fs::create_dir(repo.path().join("dir_a")).unwrap();
            std::fs::write(repo.path().join("alpha.txt"), "alpha").unwrap();
            std::fs::write(repo.path().join("zebra.rs"), "zebra").unwrap();
            let repo_loc = Location::local(repo.path());

            host.runtime().update(|app, tx| {
                shell::saved(app).change(|p| p.group_by_type = true);
                shell::regroup(app, tx);
            });
            host.app().open(repo_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&repo_loc)
                    && h.app().list.source().len() == 3
                    && h.app()
                        .list
                        .single
                        .pane
                        .collection()
                        .groups()
                        .groups()
                        .len()
                        >= 2
            }));
            idle(&mut host);
            assert!(
                view::all(&host.tree(), &|n| n["role"] == "heading").len() >= 2,
                "grouped List should render group headings"
            );

            // Inject Git status ranking `zebra.rs` above everything and activate plugin sort on tab 1.
            host.runtime().update({
                let repo_loc = repo_loc.clone();
                let root_path = repo.path().to_path_buf();
                move |app, tx| {
                    app.plugins.set_globally_enabled(true);
                    app.plugins.inject_annotation_for_test(
                        repo_loc,
                        Some(root_path),
                        git_status_annotation(&[("zebra.rs", 70.0)]),
                    );
                    let _ = crate::list::sync_plugin_columns(app);
                    let _ = super::sync_plugin_sorts(app, false, tx);
                }
            });
            idle(&mut host);

            click(&mut host, "list-sort");
            click(&mut host, PLUGIN_ROW);
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(list_shown_names(&host)[0], "zebra.rs");
            assert!(
                host.app().list.single.pane.collection().groups().is_empty(),
                "grouping is suspended while plugin sort is active"
            );
            assert!(
                view::all(&host.tree(), &|n| n["role"] == "heading").is_empty(),
                "group headings are hidden while plugin sort is active"
            );

            // Part A: park tab 1 by opening tab 2, disable just `strata.git-status`, return to tab 1.
            host.runtime().update(|app, tx| {
                let _ = run(app, "tab-new", On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| shell::tabs::tabs(h.app()).len() == 2));
            idle(&mut host);

            host.runtime().update(|app, tx| {
                super::clear_plugin_by_id(app, "strata.git-status", tx);
            });
            idle(&mut host);

            host.runtime().update(|app, tx| {
                let _ = run(app, "tab-previous", On::Focus, tx);
            });
            idle(&mut host);
            assert!(super::active_plugin_sort(host.app(), 0).is_none());
            assert!(host.app().list.single.pane.listing().unwrap().is_grouped());
            assert!(
                host.app()
                    .list
                    .single
                    .pane
                    .collection()
                    .groups()
                    .groups()
                    .len()
                    >= 2,
                "List group headers must be restored on returning to parked tab after single-plugin disable"
            );
            assert!(
                view::all(&host.tree(), &|n| n["role"] == "heading").len() >= 2,
                "rendered List group headings must reappear after single-plugin disable on parked tab"
            );
            assert_eq!(list_shown_names(&host)[0], "dir_a");

            // Part B: re-activate plugin sort on tab 1, park it, disable `plugins_enabled = false`, return.
            click(&mut host, "list-sort");
            click(&mut host, PLUGIN_ROW);
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(list_shown_names(&host)[0], "zebra.rs");
            assert!(host.app().list.single.pane.collection().groups().is_empty());

            host.runtime().update(|app, tx| {
                let _ = run(app, "tab-next", On::Focus, tx);
            });
            idle(&mut host);

            host.runtime().update(|app, tx| {
                shell::saved(app).change(|p| p.plugins_enabled = false);
                shell::sync_live_preferences(app, tx);
            });
            idle(&mut host);

            host.runtime().update(|app, tx| {
                let _ = run(app, "tab-previous", On::Focus, tx);
            });
            idle(&mut host);
            assert!(super::active_plugin_sort(host.app(), 0).is_none());
            assert!(host.app().list.single.pane.listing().unwrap().is_grouped());
            assert!(
                host.app()
                    .list
                    .single
                    .pane
                    .collection()
                    .groups()
                    .groups()
                    .len()
                    >= 2,
                "List group headers must be restored on returning to parked tab after disabling plugins"
            );
            assert!(
                view::all(&host.tree(), &|n| n["role"] == "heading").len() >= 2,
                "rendered List group headings must reappear after disabling plugins on parked tab"
            );
            assert_eq!(list_shown_names(&host)[0], "dir_a");
            assert!(!drawn(&host, "footer-sort"));
        },
    );
}
