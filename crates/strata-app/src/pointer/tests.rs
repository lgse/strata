// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, PointerButton};
use serde_json::Value;
use strata_components::scroll::{
    Autoscroll,
    autoscroll::{ANCHOR, SHIELD},
};
use strata_core::model::Location;

use crate::{
    App,
    events::{Change, Marks},
    host::offscreen::Offscreen,
    listing::{Edit, Load},
    single,
    test_support::{PATIENCE, send_key, view::hosted_in},
};

const MODULE: &str = "pointer::tests";

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn node<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    if tree["key"] == key {
        return Some(tree);
    }
    let children = tree["children"].as_array().map_or(&[][..], Vec::as_slice);
    children.iter().find_map(|child| node(child, key))
}

fn visible_rect(host: &mut Offscreen, key: &str) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is mounted"))
        .visible
}

fn make_many_files(count: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    for i in 0..count {
        std::fs::write(dir.path().join(format!("{i:03}.txt")), b"line\n").expect("write");
    }
    dir
}

fn open_and_wait(host: &mut Offscreen, dir: &tempfile::TempDir, count: usize) {
    let location = Location::local(dir.path());
    host.app().open(location.clone());
    let listed = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location().as_ref() == Some(&location)
            && host.app().list.source().len() == count
    });
    assert!(listed, "listed {count} entries");
    idle(host);
}

#[test]
fn middle_click_on_scrollable_background_starts_autoscroll_shield_and_escape_stops_it() {
    let name = "middle_click_on_scrollable_background_starts_autoscroll_shield_and_escape_stops_it";
    hosted_in(MODULE, "list", name, |mut host| {
        let dir = make_many_files(80);
        open_and_wait(&mut host, &dir, 80);

        let vp = host.app().list.single.pane.collection().viewport();
        let (ax, ay) = (vp.x + 2.0, vp.y + vp.h / 2.0);
        host.runtime().pointer_move(ax, ay);
        host.runtime().button_down(ax, ay, PointerButton::Middle);
        host.turn();
        host.runtime().button_up(ax, ay, PointerButton::Middle);
        idle(&mut host);

        assert!(host.app().list.autoscroll().active(), "autoscroll started");
        let tree = host.tree();
        let shield = node(&tree, SHIELD).expect("shield mounted");
        assert_eq!(shield["name"], "Autoscroll");

        host.runtime().pointer_move(ax, ay + 120.0);
        for _ in 0..10 {
            host.turn();
            host.runtime().frame(1.0 / 60.0);
        }
        let scrolled = host.app().list.single.pane.collection().scroll_offset();
        assert!(scrolled > 0.0, "autoscroll moved the viewport: {scrolled}");

        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        idle(&mut host);
        assert!(!host.app().list.autoscroll().active(), "Escape stopped it");
        assert!(node(&host.tree(), SHIELD).is_none(), "shield unmounted");
    });
}

#[test]
fn sidebar_blank_drag_bands_scrolled_list_without_resetting_scroll() {
    let name = "sidebar_blank_drag_bands_scrolled_list_without_resetting_scroll";
    hosted_in(MODULE, "list", name, |mut host| {
        let dir = make_many_files(80);
        open_and_wait(&mut host, &dir, 80);

        host.runtime().update(|_: &mut App, tx| {
            tx.scroll_to_instant("list/viewport", 0.0, 260.0);
            tx.focus("sidebar-place-home", true);
        });
        idle(&mut host);
        let before = host.app().list.single.pane.collection().scroll_offset();
        assert!(
            (before - 260.0).abs() < 1.0,
            "scrolled before drag: {before}"
        );

        let [sx, sy, sw, sh] = visible_rect(&mut host, "sidebar-scroll");
        let vp = host.app().list.single.pane.collection().viewport();
        let start = (sx + sw / 2.0, (sy + sh - 30.0).min(vp.y + vp.h - 40.0));
        let end = (vp.x + 80.0, start.1 - 52.0);

        host.runtime().pointer_move(start.0, start.1);
        host.runtime().pointer_down(start.0, start.1);
        host.turn();
        for step in 1..=8 {
            let k = step as f32 / 8.0;
            host.runtime().pointer_move(
                start.0 + (end.0 - start.0) * k,
                start.1 + (end.1 - start.1) * k,
            );
            host.turn();
        }
        host.runtime().pointer_up(end.0, end.1);
        idle(&mut host);

        let after = host.app().list.single.pane.collection().scroll_offset();
        assert!(
            (after - before).abs() < 1.0,
            "sidebar marquee kept scroll offset ({before} -> {after})"
        );
        let selected: Vec<String> = host
            .app()
            .browser()
            .selected_entries()
            .into_iter()
            .map(|entry| entry.display_name)
            .collect();
        assert!(
            selected.len() >= 2 && selected.iter().all(|name| name.as_str() >= "010.txt"),
            "selected only scrolled rows: {selected:?}"
        );
    });
}

#[derive(Clone, Copy)]
enum SingleMode {
    Icons,
    List,
}

impl SingleMode {
    fn mode(self) -> &'static str {
        match self {
            Self::Icons => "icons",
            Self::List => "list",
        }
    }

    fn autoscroll(self, app: &App) -> &Autoscroll {
        match self {
            Self::Icons => app.icons.autoscroll(),
            Self::List => app.list.autoscroll(),
        }
    }

    fn pane(self, app: &App) -> &crate::pane::Pane {
        match self {
            Self::Icons => &app.icons.single.pane,
            Self::List => &app.list.single.pane,
        }
    }

    fn apply(self, app: &mut App, change: Change, tx: &mut rune::Tx) -> bool {
        match self {
            Self::Icons => single::apply::<crate::icons::Icons>(app, change, tx),
            Self::List => single::apply::<crate::list::List>(app, change, tx),
        }
    }
}

fn open_location_and_wait(
    host: &mut Offscreen,
    mode: SingleMode,
    path: &std::path::Path,
    count: usize,
) {
    let location = Location::local(path);
    host.app().open(location.clone());
    let listed = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location().as_ref() == Some(&location)
            && mode.pane(host.app()).source().len() == count
            && mode.pane(host.app()).load() == Some(&Load::Listed)
    });
    assert!(listed, "listed {count} entries at {}", path.display());
    idle(host);
}

fn start_autoscroll(host: &mut Offscreen, mode: SingleMode) {
    let vp = mode.pane(host.app()).collection().viewport();
    let (ax, ay) = (vp.x + 2.0, vp.y + vp.h / 2.0);
    host.runtime().pointer_move(ax, ay);
    host.runtime().button_down(ax, ay, PointerButton::Middle);
    host.turn();
    host.runtime().button_up(ax, ay, PointerButton::Middle);
    idle(host);
    assert!(
        mode.autoscroll(host.app()).active(),
        "autoscroll started in {}",
        mode.mode()
    );
    assert!(
        node(&host.tree(), SHIELD).is_some(),
        "autoscroll shield mounted in {}",
        mode.mode()
    );
}

fn assert_autoscroll_stopped(host: &Offscreen, mode: SingleMode, context: &str) {
    assert!(
        !mode.autoscroll(host.app()).active(),
        "autoscroll stopped in {} after {context}",
        mode.mode()
    );
    let tree = host.tree();
    assert!(
        node(&tree, SHIELD).is_none(),
        "autoscroll shield removed in {} after {context}",
        mode.mode()
    );
    assert!(
        node(&tree, ANCHOR).is_none(),
        "autoscroll anchor removed in {} after {context}",
        mode.mode()
    );
}

fn send_alt_nav(host: &mut Offscreen, key: Key, expected: &std::path::Path, label: &str) {
    let target = Location::local(expected);
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods {
                alt: true,
                ..Mods::default()
            },
        },
    );
    let arrived = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location().as_ref() == Some(&target)
    });
    assert!(arrived, "{label} navigated to {}", expected.display());
    idle(host);
}

fn navigation_stops_autoscroll_in(mode: SingleMode, name: &str) {
    hosted_in(MODULE, mode.mode(), name, |mut host| {
        let root = tempfile::tempdir().expect("tempdir");
        let child = root.path().join("child");
        let empty = root.path().join("empty");
        std::fs::create_dir(&child).expect("child dir");
        std::fs::create_dir(&empty).expect("empty dir");
        for i in 0..80 {
            std::fs::write(root.path().join(format!("{i:03}.txt")), b"root\n").expect("write");
            std::fs::write(child.join(format!("{i:03}.txt")), b"child\n").expect("write");
        }

        // Visit root then child so history has root -> child.
        open_location_and_wait(&mut host, mode, root.path(), 82);
        open_location_and_wait(&mut host, mode, &child, 80);

        // Alt+Left (history back), Alt+Right (history forward), Alt+Up (parent), and entering
        // an empty folder all stop autoscroll and unmount the shield + anchor immediately.
        start_autoscroll(&mut host, mode);
        send_alt_nav(&mut host, Key::Left, root.path(), "Alt+Left");
        assert_autoscroll_stopped(&host, mode, "Alt+Left");

        start_autoscroll(&mut host, mode);
        send_alt_nav(&mut host, Key::Right, &child, "Alt+Right");
        assert_autoscroll_stopped(&host, mode, "Alt+Right");

        start_autoscroll(&mut host, mode);
        send_alt_nav(&mut host, Key::Up, root.path(), "Alt+Up");
        assert_autoscroll_stopped(&host, mode, "Alt+Up");

        // Harmless in-place busy updates on the same non-empty folder keep autoscroll alive.
        start_autoscroll(&mut host, mode);
        let depth = mode.pane(host.app()).depth().expect("active depth");
        host.runtime().update(|app, tx| {
            mode.apply(app, Change::Busy { depth, busy: true }, tx);
            mode.apply(app, Change::Busy { depth, busy: false }, tx);
        });
        idle(&mut host);
        assert!(
            mode.autoscroll(host.app()).active(),
            "in-place busy update kept autoscroll alive in {}",
            mode.mode()
        );
        assert!(
            node(&host.tree(), SHIELD).is_some(),
            "autoscroll shield stayed mounted after in-place busy update in {}",
            mode.mode()
        );

        open_location_and_wait(&mut host, mode, &empty, 0);
        assert_autoscroll_stopped(&host, mode, "entering empty folder");

        assert_listing_loss_stops_autoscroll(&mut host, mode, root.path(), &child);
    });
}

fn assert_listing_loss_stops_autoscroll(
    host: &mut Offscreen,
    mode: SingleMode,
    root: &std::path::Path,
    child: &std::path::Path,
) {
    // Active glide halted immediately when the shown listing enters Load::Failed.
    open_location_and_wait(host, mode, child, 80);
    start_autoscroll(host, mode);
    let vp = mode.pane(host.app()).collection().viewport();
    host.runtime()
        .pointer_move(vp.x + 2.0, vp.y + vp.h / 2.0 + 120.0);
    for _ in 0..4 {
        host.turn();
        host.runtime().frame(1.0 / 60.0);
    }
    assert!(
        mode.pane(host.app()).collection().scroll_offset() > 0.0,
        "autoscroll moved the viewport before Load::Failed in {}",
        mode.mode()
    );
    let depth = mode.pane(host.app()).depth().expect("active depth");
    host.runtime().update(|app, tx| {
        mode.apply(
            app,
            Change::Loaded {
                depth,
                load: Load::Failed("Permission denied".to_owned()),
                truncated: false,
                marks: Marks::default(),
                grouping: None,
            },
            tx,
        );
    });
    host.turn();
    assert_autoscroll_stopped(host, mode, "Load::Failed (same turn)");

    // Emptying the shown listing in place (e.g. full reload or all items removed) stops autoscroll.
    open_location_and_wait(host, mode, root, 82);
    start_autoscroll(host, mode);
    let depth = mode.pane(host.app()).depth().expect("active depth");
    host.runtime().update(|app, tx| {
        mode.apply(
            app,
            Change::Rows {
                depth,
                edit: Edit::Replace(Vec::new()),
                marks: Some(Marks::default()),
                grouping: None,
            },
            tx,
        );
    });
    host.turn();
    assert_autoscroll_stopped(host, mode, "emptying listing (same turn)");
}

#[test]
fn folder_navigation_and_listing_loss_stop_autoscroll_in_icons() {
    navigation_stops_autoscroll_in(
        SingleMode::Icons,
        "folder_navigation_and_listing_loss_stop_autoscroll_in_icons",
    );
}

#[test]
fn folder_navigation_and_listing_loss_stop_autoscroll_in_list() {
    navigation_stops_autoscroll_in(
        SingleMode::List,
        "folder_navigation_and_listing_loss_stop_autoscroll_in_list",
    );
}
