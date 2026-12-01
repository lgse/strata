// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, PointerButton};
use strata_components::scroll::autoscroll::{ANCHOR, SHIELD};
use strata_core::model::Location;

use crate::{
    App,
    chooser::source::ChooserFileSource,
    events::{Change, Marks},
    host::offscreen::Offscreen,
    listing::Load,
    portal::{ChooserKind, ChooserRequest},
    single,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, in_own_process, send_key,
        view::{field, hosted_in, idle},
    },
};

const MODULE: &str = "pointer::tests";

fn has_el(host: &Offscreen, key: &str, prefix: bool) -> bool {
    host.elements().iter().any(|e| {
        !e.exiting
            && e.key
                .as_deref()
                .is_some_and(|k| if prefix { k.starts_with(key) } else { k == key })
    })
}
fn rect(host: &mut Offscreen, key: &str) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .visible
}
fn make_files(n: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    for i in 0..n {
        std::fs::write(dir.path().join(format!("{i:03}.txt")), b"x\n").expect("w");
    }
    dir
}
fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}
fn switch_view(host: &mut Offscreen, mode: &'static str) {
    host.runtime().update(move |a: &mut App, tx| {
        crate::shell::show_view(a, mode, tx);
    });
    idle(host);
}
fn pane(a: &App, icons: bool) -> &crate::pane::Pane {
    if icons {
        &a.icons.single.pane
    } else {
        &a.list.single.pane
    }
}
fn auto_active(a: &App, icons: bool) -> bool {
    if icons {
        a.icons.autoscroll().active()
    } else {
        a.list.autoscroll().active()
    }
}

fn open_wait(host: &mut Offscreen, icons: bool, path: &Path, count: usize) {
    let loc = Location::local(path);
    host.app().open(loc.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&loc)
            && pane(h.app(), icons).source().len() == count
            && pane(h.app(), icons).load() == Some(&Load::Listed)
    }));
    idle(host);
}
fn start_auto(host: &mut Offscreen, icons: bool, glide: bool) {
    let vp = pane(host.app(), icons).collection().viewport();
    let (ax, ay) = (vp.x + 2.0, vp.y + vp.h / 2.0);
    host.runtime().pointer_move(ax, ay);
    host.runtime().button_down(ax, ay, PointerButton::Middle);
    host.turn();
    host.runtime().button_up(ax, ay, PointerButton::Middle);
    idle(host);
    assert!(auto_active(host.app(), icons) && has_el(host, SHIELD, false));
    if glide {
        host.runtime().pointer_move(ax, ay + 120.0);
        for _ in 0..6 {
            host.turn();
            host.runtime().frame(1.0 / 60.0);
        }
        assert!(pane(host.app(), icons).collection().scroll_offset() > 0.0);
    }
}
fn assert_stopped(host: &mut Offscreen, icons: bool, ctx: &str) {
    assert!(
        !auto_active(host.app(), icons)
            && !has_el(host, SHIELD, false)
            && !has_el(host, ANCHOR, false),
        "{ctx}"
    );
}
fn select_file(host: &mut Offscreen, path: &Path) {
    let loc = Location::local(path);
    host.runtime().update(move |a: &mut App, tx| {
        let id = crate::shell::id_of(a, &loc);
        (crate::shell::shown_view(a).expect("v").rows.select_only)(a, (0, id), tx);
        crate::shell::publish(a);
    });
    idle(host);
}
fn selected(host: &Offscreen) -> Vec<String> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|e| e.display_name)
        .collect()
}
fn entry_rect(host: &mut Offscreen, path: &Path) -> [f32; 4] {
    rect(
        host,
        &strata_components::collection::element::row_key(crate::shell::id_of(
            host.app(),
            &Location::local(path),
        )),
    )
}
fn drag(host: &mut Offscreen, a: (f32, f32), b: (f32, f32)) -> bool {
    host.runtime().pointer_move(a.0, a.1);
    host.runtime().pointer_down(a.0, a.1);
    host.turn();
    let mut banded = false;
    for i in 1..=6 {
        let k = i as f32 / 6.0;
        host.runtime()
            .pointer_move(a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        host.turn();
        let app = host.app();
        banded |= app.list.single.in_band()
            || app.icons.single.in_band()
            || app.columns.in_band()
            || app.filter.pane.in_band();
    }
    host.runtime().pointer_up(b.0, b.1);
    idle(host);
    banded
}

#[test]
fn autoscroll_and_marquee_lifecycle_across_views() {
    hosted_in(
        MODULE,
        "list",
        "autoscroll_and_marquee_lifecycle_across_views",
        |mut host| {
            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };

            let root = make_files(80);
            let (child, empty) = (root.path().join("child"), root.path().join("empty"));
            std::fs::create_dir(&child).expect("child");
            std::fs::create_dir(&empty).expect("empty");
            for i in 0..80 {
                std::fs::write(child.join(format!("{i:03}.txt")), b"c\n").expect("w");
            }

            // 1) Autoscroll cancellation matrix: Escape, nav, Busy survives, empty, Load::Failed, commands, Icons nav.
            open_wait(&mut host, false, root.path(), 82);
            start_auto(&mut host, false, true);
            press(&mut host, Key::Escape, Mods::default());
            assert_stopped(&mut host, false, "Escape");

            open_wait(&mut host, false, &child, 80);
            for (key, lbl) in [(Key::Left, "Alt+Left"), (Key::Up, "Alt+Up")] {
                if key == Key::Up {
                    open_wait(&mut host, false, &child, 80);
                }
                start_auto(&mut host, false, false);
                let target = Location::local(root.path());
                send_key(&mut host, KeyEvent { key, mods: alt });
                assert!(
                    host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                        == Some(&target))
                );
                idle(&mut host);
                assert_stopped(&mut host, false, lbl);
            }

            start_auto(&mut host, false, false);
            let d = pane(host.app(), false).depth().expect("d");
            host.runtime().update(|a, tx| {
                single::apply::<crate::list::List>(
                    a,
                    Change::Busy {
                        depth: d,
                        busy: true,
                    },
                    tx,
                );
                single::apply::<crate::list::List>(
                    a,
                    Change::Busy {
                        depth: d,
                        busy: false,
                    },
                    tx,
                );
            });
            idle(&mut host);
            assert!(auto_active(host.app(), false) && has_el(&host, SHIELD, false));

            open_wait(&mut host, false, &empty, 0);
            assert_stopped(&mut host, false, "empty");

            open_wait(&mut host, false, &child, 80);
            start_auto(&mut host, false, true);
            let d = pane(host.app(), false).depth().expect("d");
            host.runtime().update(|a, tx| {
                single::apply::<crate::list::List>(
                    a,
                    Change::Loaded {
                        depth: d,
                        load: Load::Failed("denied".into()),
                        truncated: false,
                        marks: Marks::default(),
                        grouping: None,
                    },
                    tx,
                );
            });
            host.turn();
            assert_stopped(&mut host, false, "Failed");

            let cmd_dir = make_files(80);
            let first = cmd_dir.path().join("000.txt");
            open_wait(&mut host, false, cmd_dir.path(), 80);
            for (sel, key, mods, lbl) in [
                (false, Key::Command('l'), ctrl, "Ctrl+L"),
                (true, Key::Function(2), Mods::default(), "F2"),
                (true, Key::Delete, Mods::default(), "Delete"),
            ] {
                if sel {
                    select_file(&mut host, &first);
                }
                start_auto(&mut host, false, true);
                press(&mut host, key, mods);
                assert_stopped(&mut host, false, lbl);
                match lbl {
                    "Ctrl+L" => {
                        assert!(field(&host).is_some_and(|(_, f)| f));
                        press(&mut host, Key::Escape, Mods::default());
                    }
                    "F2" => {
                        assert!(
                            host.run_until(PATIENCE, |h| field(h)
                                == Some(("000.txt".into(), true)))
                        );
                        press(&mut host, Key::Escape, Mods::default());
                    }
                    _ => assert!(host.run_until(PATIENCE, |_| !first.exists())),
                }
            }

            switch_view(&mut host, "icons");
            open_wait(&mut host, true, &child, 80);
            start_auto(&mut host, true, true);
            open_wait(&mut host, true, &empty, 0);
            assert_stopped(&mut host, true, "icons nav");

            // 2) Sidebar blank drag preserves scroll; backward marquee updates Shift anchor (List & Icons).
            switch_view(&mut host, "list");
            let many = make_files(80);
            open_wait(&mut host, false, many.path(), 80);
            host.runtime().update(|_: &mut App, tx| {
                tx.scroll_to_instant("list/viewport", 0.0, 260.0);
                tx.focus("sidebar-place-home", true);
            });
            idle(&mut host);
            let before = host.app().list.single.pane.collection().scroll_offset();
            let [sx, sy, sw, sh] = rect(&mut host, "sidebar-scroll");
            let vp = host.app().list.single.pane.collection().viewport();
            let start = (sx + sw / 2.0, (sy + sh - 30.0).min(vp.y + vp.h - 40.0));
            drag(&mut host, start, (vp.x + 80.0, start.1 - 52.0));
            assert!(
                (host.app().list.single.pane.collection().scroll_offset() - before).abs() < 1.0
                    && selected(&host).len() >= 2
            );

            let dir = make_files(6);
            let loc = Location::local(dir.path());
            host.app().open(loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&loc)
                    && h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 6)
            }));
            idle(&mut host);
            for (mode, n1, n2, exp_b, exp_e, key) in [
                (
                    "list",
                    "004.txt",
                    "005.txt",
                    vec!["004.txt", "005.txt"],
                    vec!["003.txt", "004.txt", "005.txt"],
                    Key::Up,
                ),
                (
                    "icons",
                    "002.txt",
                    "003.txt",
                    vec!["002.txt", "003.txt"],
                    vec!["001.txt", "002.txt", "003.txt"],
                    Key::Left,
                ),
            ] {
                switch_view(&mut host, mode);
                select_file(&mut host, &dir.path().join("000.txt"));
                let last = entry_rect(&mut host, &dir.path().join("005.txt"));
                let (r1, r2) = (
                    entry_rect(&mut host, &dir.path().join(n1)),
                    entry_rect(&mut host, &dir.path().join(n2)),
                );
                drag(
                    &mut host,
                    (r2[0] + r2[2] / 2.0, last[1] + last[3] + 40.0),
                    (r1[0] + r1[2] / 2.0, r1[1] + r1[3] / 2.0),
                );
                assert_eq!(selected(&host), exp_b, "{mode}");
                press(&mut host, key, shift);
                assert_eq!(selected(&host), exp_e, "{mode}");
            }
        },
    );
}

#[test]
fn chooser_marquee_rules_for_single_and_multi_selection() {
    in_own_process(
        &format!("{MODULE}::chooser_marquee_rules_for_single_and_multi_selection"),
        &[],
        || {
            let cfg = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(cfg.parent().expect("dir")).expect("mkdir");
            std::fs::write(
                &cfg,
                "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n",
            )
            .expect("s");
            let ui = UiThread::claim().expect("ui");
            let dir = make_files(6);
            let first = dir.path().join("000.txt");
            let loc = Location::local(dir.path());

            for (tag, multi) in [("single", false), ("multi", true)] {
                let req = ChooserRequest {
                    token: format!("pointer-{tag}"),
                    title: "Choose".into(),
                    accept_label: "Accept".into(),
                    modal: true,
                    parent: None,
                    parent_size_hint: None,
                    initial_directory: dir.path().to_path_buf(),
                    kind: ChooserKind::Open {
                        multiple: multi,
                        directory: false,
                    },
                    filters: Vec::new(),
                    current_filter: None,
                    choices: Vec::new(),
                };
                let app = App::new_chooser(
                    &ui,
                    startup::load_settings(),
                    (req, ChooserFileSource::new(None), None, Box::new(|_| {})),
                );
                let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
                host.app().open(loc.clone());
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&loc)
                        && h.app()
                            .browser()
                            .column_entry_counts(0)
                            .is_some_and(|c| c.total == 6)
                }));
                idle(&mut host);

                for mode in ["list", "columns"] {
                    switch_view(&mut host, mode);
                    let [sx, sy, sw, sh] = rect(&mut host, "sidebar-scroll");
                    let r = entry_rect(&mut host, &first);
                    let (start, end) = (
                        (sx + sw / 2.0, sy + sh - 30.0),
                        (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0),
                    );
                    if multi {
                        assert!(
                            drag(&mut host, start, end) && selected(&host).len() >= 2,
                            "{tag} {mode}"
                        );
                    } else {
                        select_file(&mut host, &first);
                        assert!(
                            !drag(&mut host, start, end) && selected(&host).is_empty(),
                            "{tag} {mode}"
                        );
                        if mode == "list" {
                            select_file(&mut host, &first);
                            host.modifiers(Mods {
                                ctrl: true,
                                ..Mods::default()
                            });
                            assert!(!drag(&mut host, start, end));
                            host.modifiers(Mods::default());
                            assert_eq!(selected(&host), vec!["000.txt"]);
                        }
                    }
                }
            }
        },
    );
}
