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
    chooser::source::ChooserFileSource,
    events::{Change, Marks},
    host::offscreen::Offscreen,
    listing::{Edit, Load},
    portal::{ChooserKind, ChooserRequest},
    single,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, in_own_process, send_key,
        view::{field, hosted_in},
    },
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

fn start_gliding(host: &mut Offscreen, mode: SingleMode) {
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
        "autoscroll moved the viewport before command in {}",
        mode.mode()
    );
}

fn assert_no_background_glide(host: &mut Offscreen, mode: SingleMode, context: &str) {
    let before = mode.pane(host.app()).collection().scroll_offset();
    for _ in 0..6 {
        host.turn();
        host.runtime().frame(1.0 / 60.0);
    }
    let after = mode.pane(host.app()).collection().scroll_offset();
    assert!(
        (after - before).abs() < 0.5,
        "viewport kept gliding in {} after {context} ({before} -> {after})",
        mode.mode()
    );
}

fn has_key_prefix(tree: &Value, prefix: &str) -> bool {
    if tree["key"].as_str().is_some_and(|k| k.starts_with(prefix)) {
        return true;
    }
    let children = tree["children"].as_array().map_or(&[][..], Vec::as_slice);
    children.iter().any(|child| has_key_prefix(child, prefix))
}

fn select_file(host: &mut Offscreen, path: &std::path::Path) {
    let location = Location::local(path);
    host.runtime().update(move |app: &mut App, tx| {
        let id = crate::shell::id_of(app, &location);
        let view = crate::shell::shown_view(app).expect("shown view");
        (view.rows.select_only)(app, (0, id), tx);
        crate::shell::publish(app);
    });
    idle(host);
}

fn commands_stop_autoscroll_cleanly_in(mode: SingleMode, name: &str) {
    hosted_in(MODULE, mode.mode(), name, |mut host| {
        let dir = make_many_files(80);
        let first_file = dir.path().join("000.txt");
        open_location_and_wait(&mut host, mode, dir.path(), 80);

        // Ctrl+L stops gliding, unmounts autoscroll-shield, and focuses the location field.
        start_gliding(&mut host, mode);
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Command('l'),
                mods: Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            },
        );
        idle(&mut host);
        assert_autoscroll_stopped(&host, mode, "Ctrl+L");
        assert!(
            field(&host).is_some_and(|(_, focused)| focused),
            "location field took focus instead of trapping behind autoscroll-shield"
        );
        assert_no_background_glide(&mut host, mode, "Ctrl+L");
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        idle(&mut host);
        assert!(field(&host).is_none(), "Escape closed location field");

        // F2 stops gliding, unmounts autoscroll-shield, and focuses the inline rename input.
        select_file(&mut host, &first_file);
        start_gliding(&mut host, mode);
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Function(2),
                mods: Mods::default(),
            },
        );
        idle(&mut host);
        assert_autoscroll_stopped(&host, mode, "F2");
        let renamed = host.run_until(PATIENCE, |host| {
            field(host) == Some(("000.txt".to_owned(), true))
        });
        assert!(
            renamed,
            "rename editor took focus without trapping behind autoscroll-shield: {:?}",
            field(&host)
        );
        idle(&mut host);
        assert_no_background_glide(&mut host, mode, "F2");
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        idle(&mut host);
        assert!(field(&host).is_none(), "Escape cancelled rename editor");

        assert_delete_shortcuts_stop_autoscroll(&mut host, mode, &first_file);
    });
}

fn assert_delete_shortcuts_stop_autoscroll(
    host: &mut Offscreen,
    mode: SingleMode,
    target: &std::path::Path,
) {
    // Shift+Delete opens the confirmation dialog (registered before Pointer) with shield gone.
    select_file(host, target);
    start_gliding(host, mode);
    send_key(
        host,
        KeyEvent {
            key: Key::Delete,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        },
    );
    idle(host);
    assert_autoscroll_stopped(host, mode, "Shift+Delete");
    assert!(
        has_key_prefix(&host.tree(), "delete-confirm-"),
        "delete confirmation modal opened cleanly without autoscroll-shield on top"
    );
    assert_no_background_glide(host, mode, "Shift+Delete");
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    idle(host);
    assert!(
        !has_key_prefix(&host.tree(), "delete-confirm-"),
        "Escape dismissed delete confirmation dialog"
    );
    assert!(target.exists(), "cancelled Shift+Delete kept file intact");

    // Plain Delete stops autoscroll immediately so nothing glides while trashing.
    select_file(host, target);
    start_gliding(host, mode);
    send_key(
        host,
        KeyEvent {
            key: Key::Delete,
            mods: Mods::default(),
        },
    );
    idle(host);
    assert_autoscroll_stopped(host, mode, "Delete");
    assert_no_background_glide(host, mode, "Delete");
    let trashed = host.run_until(PATIENCE, |_| !target.exists());
    assert!(trashed, "Delete moved selected file to Trash cleanly");
}

#[test]
fn command_shortcuts_stop_autoscroll_without_focus_trap_in_icons() {
    commands_stop_autoscroll_cleanly_in(
        SingleMode::Icons,
        "command_shortcuts_stop_autoscroll_without_focus_trap_in_icons",
    );
}

#[test]
fn command_shortcuts_stop_autoscroll_without_focus_trap_in_list() {
    commands_stop_autoscroll_cleanly_in(
        SingleMode::List,
        "command_shortcuts_stop_autoscroll_without_focus_trap_in_list",
    );
}

fn entry_rect_at(host: &mut Offscreen, path: &std::path::Path) -> [f32; 4] {
    let id = crate::shell::id_of(host.app(), &Location::local(path));
    let key = strata_components::collection::element::row_key(id);
    visible_rect(host, &key)
}

#[test]
fn marquee_updates_range_anchor_and_cursor_across_views() {
    hosted_in(
        MODULE,
        "list",
        "marquee_updates_range_anchor_and_cursor_across_views",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            for file in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
                std::fs::write(dir.path().join(file), file).expect("write");
            }
            let location = Location::local(dir.path());
            host.app().open(location.clone());
            let ready = host.run_until(PATIENCE, |host| {
                host.app().browser().active_location().as_ref() == Some(&location)
                    && host
                        .app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|counts| counts.total == 6)
            });
            assert!(ready, "listed 6 entries");
            idle(&mut host);

            for mode in ["list", "icons", "columns"] {
                host.runtime().update(move |app: &mut App, tx| {
                    crate::shell::show_view(app, mode, tx);
                });
                idle(&mut host);

                // Click a.txt to set initial cursor & anchor at index 0.
                let a = entry_rect_at(&mut host, &dir.path().join("a.txt"));
                let (ax, ay) = (a[0] + a[2] / 2.0, a[1] + a[3] / 2.0);
                host.runtime().pointer_move(ax, ay);
                host.runtime().pointer_down(ax, ay);
                host.turn();
                host.runtime().pointer_up(ax, ay);
                idle(&mut host);
                assert_eq!(
                    host.app()
                        .browser()
                        .selected_entries()
                        .into_iter()
                        .map(|e| e.display_name)
                        .collect::<Vec<_>>(),
                    vec!["a.txt"],
                    "{mode}: initial click selects a.txt"
                );

                // Drag a marquee backward from blank space across two non-first entries so
                // anchor and cursor move away from a.txt (index 0).
                let (first_name, second_name, expected_marquee, expected_extended, extend_key) =
                    if mode == "icons" {
                        (
                            "c.txt",
                            "d.txt",
                            vec!["c.txt", "d.txt"],
                            vec!["b.txt", "c.txt", "d.txt"],
                            Key::Left,
                        )
                    } else {
                        (
                            "e.txt",
                            "f.txt",
                            vec!["e.txt", "f.txt"],
                            vec!["d.txt", "e.txt", "f.txt"],
                            Key::Up,
                        )
                    };
                let last = entry_rect_at(&mut host, &dir.path().join("f.txt"));
                let first = entry_rect_at(&mut host, &dir.path().join(first_name));
                let second = entry_rect_at(&mut host, &dir.path().join(second_name));
                let start_x = second[0] + second[2] / 2.0;
                let start_y = last[1] + last[3] + 40.0;
                let end_x = first[0] + first[2] / 2.0;
                let end_y = first[1] + first[3] / 2.0;
                host.runtime().pointer_move(start_x, start_y);
                host.runtime().pointer_down(start_x, start_y);
                host.turn();
                host.runtime().pointer_move(end_x, end_y);
                idle(&mut host);
                host.runtime().pointer_up(end_x, end_y);
                idle(&mut host);

                let after_marquee: Vec<String> = host
                    .app()
                    .browser()
                    .selected_entries()
                    .into_iter()
                    .map(|entry| entry.display_name)
                    .collect();
                assert_eq!(
                    after_marquee, expected_marquee,
                    "{mode}: backward marquee selected target entries"
                );

                send_key(
                    &mut host,
                    KeyEvent {
                        key: extend_key,
                        mods: Mods {
                            shift: true,
                            ..Mods::default()
                        },
                    },
                );
                idle(&mut host);
                let extended: Vec<String> = host
                    .app()
                    .browser()
                    .selected_entries()
                    .into_iter()
                    .map(|entry| entry.display_name)
                    .collect();
                assert_eq!(
                    extended, expected_extended,
                    "{mode}: Shift+arrow extends from the marquee boundary instead of stale a.txt"
                );
            }
        },
    );
}

fn any_in_band(app: &App) -> bool {
    app.list.single.in_band()
        || app.icons.single.in_band()
        || app.columns.in_band()
        || app.filter.pane.in_band()
}

fn selected_names(host: &Offscreen) -> Vec<String> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|entry| entry.display_name)
        .collect()
}

fn entry_center(host: &mut Offscreen, path: &std::path::Path) -> (f32, f32) {
    let rect = entry_rect_at(host, path);
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn sidebar_blank_point(host: &mut Offscreen) -> (f32, f32) {
    let [sx, sy, sw, sh] = visible_rect(host, "sidebar-scroll");
    (sx + sw / 2.0, sy + sh - 30.0)
}

fn header_blank_point(host: &mut Offscreen, mode: &str) -> (f32, f32) {
    let header = visible_rect(host, &format!("{mode}-header"));
    let actions = visible_rect(host, &format!("{mode}-header-actions"));
    (actions[0] - 24.0, header[1] + header[3] / 2.0)
}

fn drag_between(host: &mut Offscreen, start: (f32, f32), end: (f32, f32)) -> bool {
    host.runtime().pointer_move(start.0, start.1);
    host.runtime().pointer_down(start.0, start.1);
    host.turn();
    let mut banded = false;
    for step in 1..=6 {
        let k = step as f32 / 6.0;
        host.runtime().pointer_move(
            start.0 + (end.0 - start.0) * k,
            start.1 + (end.1 - start.1) * k,
        );
        host.turn();
        banded |= any_in_band(host.app());
    }
    host.runtime().pointer_up(end.0, end.1);
    idle(host);
    banded
}

fn hosted_chooser(name: &str, kind: ChooserKind, body: impl FnOnce(Offscreen, tempfile::TempDir)) {
    in_own_process(&format!("{MODULE}::{name}"), &[], || {
        let config_file = strata_core::storage::config_directory().join("settings.toml");
        std::fs::create_dir_all(config_file.parent().expect("config dir")).expect("dir");
        std::fs::write(
            config_file,
            "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n",
        )
        .expect("settings");
        let settings = startup::load_settings();
        let ui = UiThread::claim().expect("UI thread");
        let dir = make_many_files(6);
        let request = ChooserRequest {
            token: format!("pointer-chooser-{name}"),
            title: "Choose".into(),
            accept_label: "Accept".into(),
            modal: true,
            parent: None,
            parent_size_hint: None,
            initial_directory: dir.path().to_path_buf(),
            kind,
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
        };
        let app = App::new_chooser(
            &ui,
            settings,
            (
                request,
                ChooserFileSource::new(None),
                None,
                Box::new(|_| {}),
            ),
        );
        let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
        let location = Location::local(dir.path());
        host.app().open(location.clone());
        let listed = host.run_until(PATIENCE, |host| {
            host.app().browser().active_location().as_ref() == Some(&location)
                && host
                    .app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total == 6)
        });
        assert!(listed, "listed 6 chooser entries");
        idle(&mut host);
        body(host, dir);
    });
}

fn switch_view(host: &mut Offscreen, mode: &'static str) {
    host.runtime().update(move |app: &mut App, tx| {
        crate::shell::show_view(app, mode, tx);
    });
    idle(host);
}

struct OriginDragCase<'a> {
    mode: &'a str,
    origin: &'a str,
    start: (f32, f32),
    end: (f32, f32),
}

fn assert_origin_blocked(host: &mut Offscreen, dir: &tempfile::TempDir, case: &OriginDragCase<'_>) {
    let first = dir.path().join("000.txt");
    select_file(host, &first);
    let banded = drag_between(host, case.start, case.end);
    assert!(
        !banded,
        "{} ({}): single-selection chooser must not start a marquee band",
        case.mode, case.origin
    );
    assert!(
        selected_names(host).is_empty(),
        "{} ({}): plain press clears and drag leaves no selection: {:?}",
        case.mode,
        case.origin,
        selected_names(host)
    );

    select_file(host, &first);
    host.modifiers(Mods {
        ctrl: true,
        ..Mods::default()
    });
    let ctrl_banded = drag_between(host, case.start, case.end);
    host.modifiers(Mods::default());
    assert!(
        !ctrl_banded,
        "{} ({}): Ctrl-drag in single-selection chooser must not start a marquee band",
        case.mode, case.origin
    );
    assert_eq!(
        selected_names(host),
        vec!["000.txt"],
        "{} ({}): Ctrl-drag keeps the existing single selection without banding",
        case.mode,
        case.origin
    );
}

fn assert_single_chooser_blocks_leading_origins(name: &str, kind: ChooserKind) {
    hosted_chooser(name, kind, |mut host, dir| {
        for mode in ["list", "icons", "columns"] {
            switch_view(&mut host, mode);
            let sidebar = OriginDragCase {
                mode,
                origin: "sidebar",
                start: sidebar_blank_point(&mut host),
                end: entry_center(
                    &mut host,
                    &dir.path().join(if mode == "icons" {
                        "002.txt"
                    } else {
                        "000.txt"
                    }),
                ),
            };
            assert_origin_blocked(&mut host, &dir, &sidebar);

            if mode != "columns" {
                let header = OriginDragCase {
                    mode,
                    origin: "pane-header",
                    start: header_blank_point(&mut host, mode),
                    end: entry_center(
                        &mut host,
                        &dir.path().join(if mode == "icons" {
                            "000.txt"
                        } else {
                            "003.txt"
                        }),
                    ),
                };
                assert_origin_blocked(&mut host, &dir, &header);
            }
        }
    });
}

#[test]
fn single_selection_open_chooser_blocks_sidebar_and_header_marquee() {
    assert_single_chooser_blocks_leading_origins(
        "single_selection_open_chooser_blocks_sidebar_and_header_marquee",
        ChooserKind::Open {
            multiple: false,
            directory: false,
        },
    );
}

#[test]
fn save_chooser_blocks_sidebar_and_header_marquee() {
    assert_single_chooser_blocks_leading_origins(
        "save_chooser_blocks_sidebar_and_header_marquee",
        ChooserKind::SaveFile {
            current_name: Some("out.txt".into()),
        },
    );
}

#[test]
fn multi_selection_chooser_allows_sidebar_and_header_marquee() {
    hosted_chooser(
        "multi_selection_chooser_allows_sidebar_and_header_marquee",
        ChooserKind::Open {
            multiple: true,
            directory: false,
        },
        |mut host, dir| {
            for mode in ["list", "icons", "columns"] {
                switch_view(&mut host, mode);
                let sidebar_start = sidebar_blank_point(&mut host);
                let sidebar_end = entry_center(
                    &mut host,
                    &dir.path().join(if mode == "icons" {
                        "002.txt"
                    } else {
                        "000.txt"
                    }),
                );
                let banded = drag_between(&mut host, sidebar_start, sidebar_end);
                let selected = selected_names(&host);
                assert!(
                    banded && selected.len() >= 2,
                    "{mode} (sidebar): multi-selection chooser must band and select multiple entries (banded={banded}, selected={selected:?})"
                );

                if mode != "columns" {
                    let header_start = header_blank_point(&mut host, mode);
                    let header_end = entry_center(
                        &mut host,
                        &dir.path().join(if mode == "icons" {
                            "000.txt"
                        } else {
                            "003.txt"
                        }),
                    );
                    let banded = drag_between(&mut host, header_start, header_end);
                    let selected = selected_names(&host);
                    assert!(
                        banded && selected.len() >= 2,
                        "{mode} (pane-header): multi-selection chooser must band and select multiple entries (banded={banded}, selected={selected:?})"
                    );
                }
            }
        },
    );
}
