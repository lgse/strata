// SPDX-License-Identifier: MIT

use rune::{Color, Key, KeyEvent, Mods, PointerButton};
use strata_core::model::Location;

use super::mouse_history_blocked;
use crate::{
    commands::{self, On},
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, send_key,
        view::{hosted_in, hosted_with, idle},
    },
};

fn center(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .visible;
    (x + w / 2.0, y + h / 2.0)
}
fn click(host: &mut Offscreen, (x, y): (f32, f32), btn: PointerButton) {
    host.runtime().pointer_move(x, y);
    host.runtime().button_down(x, y, btn);
    host.turn();
    host.runtime().button_up(x, y, btn);
    idle(host);
}
fn esc(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    idle(host);
}
fn wait_loc(host: &mut Offscreen, loc: &Location) {
    assert!(host.run_until(PATIENCE, |h| {
        let b = h.app().browser();
        b.active_location().as_ref() == Some(loc)
            && b.active_depth()
                .and_then(|d| b.column_snapshot(d))
                .is_some_and(|c| !c.loading)
    }));
    idle(host);
}
fn assert_blocked(host: &mut Offscreen, at: (f32, f32), expected: &Location, ctx: &str) {
    assert!(mouse_history_blocked(host.app()), "{ctx}");
    for btn in [PointerButton::Back, PointerButton::Forward] {
        click(host, at, btn);
        assert_eq!(
            host.app().browser().active_location().as_ref(),
            Some(expected),
            "{ctx}"
        );
    }
}

#[test]
fn mouse_history_navigates_across_views_and_is_blocked_by_overlays_and_edits() {
    hosted_in(
        "shell::chrome::tests",
        "columns",
        "mouse_history_navigates_across_views_and_is_blocked_by_overlays_and_edits",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            let (ap, bp) = (dir.path().join("alpha"), dir.path().join("beta"));
            std::fs::create_dir(&ap).expect("alpha");
            std::fs::create_dir(&bp).expect("beta");
            std::fs::write(ap.join("note.txt"), b"hello\n").expect("note");
            let (root, alpha, beta) = (
                Location::local(dir.path()),
                Location::local(&ap),
                Location::local(&bp),
            );
            for loc in [&root, &alpha, &beta] {
                host.app().open(loc.clone());
                wait_loc(&mut host, loc);
            }

            for (mode, br, fr) in [
                ("columns", "body-files", "sidebar-scroll"),
                ("list", "header", "body-files"),
                ("icons", "sidebar-scroll", "header"),
            ] {
                host.runtime().update(move |a, tx| {
                    let _ = shell::show_view(a, mode, tx);
                });
                idle(&mut host);
                let at = center(&mut host, br);
                click(&mut host, at, PointerButton::Back);
                wait_loc(&mut host, &alpha);
                let at = center(&mut host, fr);
                click(&mut host, at, PointerButton::Forward);
                wait_loc(&mut host, &beta);
            }

            // Bounds are inert; overlays and active edits block mouse Back/Forward.
            let listing = center(&mut host, "body-files");
            assert!(!host.app().browser().can_go_forward());
            click(&mut host, listing, PointerButton::Forward);
            assert_eq!(host.app().browser().active_location().as_ref(), Some(&beta));

            host.runtime().update(|a, tx| {
                let _ = shell::show_view(a, "list", tx);
            });
            idle(&mut host);
            click(&mut host, listing, PointerButton::Back);
            wait_loc(&mut host, &alpha);
            assert!(host.app().browser().can_go_back() && host.app().browser().can_go_forward());

            for cmd in ["settings", "location"] {
                host.runtime().update(move |a, tx| {
                    let _ = commands::run(a, cmd, On::Focus, tx);
                });
                idle(&mut host);
                assert_blocked(&mut host, listing, &alpha, cmd);
                esc(&mut host);
            }
            let app_btn = center(&mut host, "header-appearance");
            click(&mut host, app_btn, PointerButton::Primary);
            assert_blocked(&mut host, listing, &alpha, "popover");
            esc(&mut host);

            click(&mut host, listing, PointerButton::Secondary);
            assert_blocked(&mut host, listing, &alpha, "menu");
            esc(&mut host);

            let note = Location::local(ap.join("note.txt"));
            host.runtime().update(move |a, tx| {
                a.browser
                    .select_entries_by_location_at(0, std::slice::from_ref(&note));
                shell::settle(a, tx);
                let _ = commands::run(a, "rename", On::Focus, tx);
            });
            idle(&mut host);
            assert_blocked(&mut host, listing, &alpha, "rename");
            esc(&mut host);

            assert!(!mouse_history_blocked(host.app()));
            click(&mut host, listing, PointerButton::Back);
            wait_loc(&mut host, &root);
        },
    );
}

const VIEW_ROOTS: [&str; 3] = ["columns-host", "icons-pane", "list-pane"];
const FRAME_DT: f64 = 1.0 / 60.0;

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn assert_surface_backing(host: &Offscreen, key: &str, transparent: bool, ctx: &str) {
    let surface = host
        .runtime_ref()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{ctx}: {key} mounted"));
    if transparent {
        assert_eq!(
            surface.fill,
            Color::TRANSPARENT,
            "{ctx}: {key} no double-composite"
        );
    } else {
        assert_eq!(
            surface.fill,
            host.app().look.kit.c.bg_base,
            "{ctx}: {key} bg_base"
        );
        assert_eq!(surface.fill.a, 1.0, "{ctx}: {key} opaque alpha");
    }
}

fn assert_body_files_fill(host: &Offscreen, transparent: bool, ctx: &str) {
    assert_surface_backing(host, "body-files", transparent, ctx);
}

fn assert_view_switch_frames(
    host: &mut Offscreen,
    root_key: &str,
    header_key: Option<&str>,
    transparent: bool,
    ctx: &str,
) {
    for frame in 0..8 {
        host.step_virtual(if frame == 0 { 0.0 } else { FRAME_DT });
        assert_body_files_fill(host, transparent, ctx);
        let elements = host.runtime_ref().elements();
        for key in VIEW_ROOTS {
            let exiting = elements
                .iter()
                .any(|e| e.exiting && e.key.as_deref() == Some(key));
            assert!(
                !exiting,
                "{ctx} frame {frame}: {key} must not linger exiting"
            );
        }
        let root = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(root_key))
            .unwrap_or_else(|| panic!("{ctx} frame {frame}: {root_key} mounted"));
        assert_eq!(root.opacity, 1.0, "{ctx} frame {frame}: {root_key} opacity");
        if let Some(header) = header_key {
            let bar = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(header))
                .unwrap_or_else(|| panic!("{ctx} frame {frame}: {header} mounted"));
            assert_eq!(bar.opacity, 1.0, "{ctx} frame {frame}: {header} opacity");
        }
    }
}

fn configure_look(host: &mut Offscreen, transparent: bool, reduce_motion: bool) {
    host.runtime().update(move |app, tx| {
        shell::saved(app).change(|s| s.reduce_motion = reduce_motion);
        shell::saved(app).change_transparency(|t| {
            t.enabled = transparent;
            t.background_transparency = 15;
            t.raised_surface_transparency = 10;
        });
        shell::follow_look(app);
        tx.instant();
    });
    idle(host);
}

#[test]
fn view_switches_never_crossfade_or_drop_opaque_backing() {
    let switches = [
        ('2', "icons-pane", Some("icons-header"), "Columns->Icons"),
        ('3', "list-pane", Some("list-header"), "Icons->List"),
        ('2', "icons-pane", Some("icons-header"), "List->Icons"),
        ('1', "columns-host", None, "Icons->Columns"),
        ('3', "list-pane", Some("list-header"), "Columns->List"),
        ('1', "columns-host", None, "List->Columns"),
    ];
    let cases = [
        ("opaque-animated", false, false),
        ("opaque-reduce-motion", false, true),
        ("transparent-animated", true, false),
    ];

    hosted_with(
        "shell::chrome::tests",
        "columns",
        "transparency_enabled = false\nreduce_motion = false\n".to_owned(),
        "view_switches_never_crossfade_or_drop_opaque_backing",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            let child = dir.path().join("documents");
            std::fs::create_dir(&child).expect("documents");
            std::fs::write(child.join("note.txt"), b"hello\n").expect("note");
            std::fs::write(dir.path().join("readme.md"), b"hi\n").expect("readme");
            let root = Location::local(dir.path());
            host.app().open(root.clone());
            wait_loc(&mut host, &root);

            for (label, transparent, reduce_motion) in cases {
                configure_look(&mut host, transparent, reduce_motion);
                assert_body_files_fill(&host, transparent, &format!("{label} at rest"));
                for (digit, root_key, header_key, step) in switches {
                    send_key(
                        &mut host,
                        KeyEvent {
                            key: Key::Command(digit),
                            mods: ctrl(),
                        },
                    );
                    let ctx = format!("{label} {step}");
                    assert_view_switch_frames(&mut host, root_key, header_key, transparent, &ctx);
                }
            }

            // Toggling transparency off restores opaque backing without restart, and opening
            // a child column on a later commit still animates normally.
            configure_look(&mut host, false, false);
            assert_body_files_fill(&host, false, "live toggle transparency off");
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            let child_loaded = host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_snapshot(1)
                    .is_some_and(|c| !c.loading)
            });
            assert!(child_loaded, "child column loaded after view round-trip");
            assert!(
                host.step_virtual(FRAME_DT),
                "child column entrance still animates after view switch"
            );
        },
    );
}

struct TabSwitchCheck<'a> {
    before_tab: crate::slots::TabKey,
    view_root: &'a str,
    transparent: bool,
    expect_underline_motion: bool,
    ctx: &'a str,
}

fn assert_tab_switch_frames(host: &mut Offscreen, check: &TabSwitchCheck<'_>) {
    let mut underline_moved = false;
    let mut tab_key = String::new();
    for frame in 0..8 {
        let animating = host.step_virtual(if frame == 0 { 0.0 } else { FRAME_DT });
        if frame == 0 {
            let after_tab = shell::tabs::shown_tab(host.app());
            assert_ne!(
                after_tab, check.before_tab,
                "{}: tab must switch",
                check.ctx
            );
            tab_key = format!("tab-{}", after_tab.0);
        }
        if frame == 1 {
            underline_moved = animating;
        }
        assert_surface_backing(host, "window-frame", check.transparent, check.ctx);
        assert_body_files_fill(host, check.transparent, check.ctx);
        let elements = host.runtime_ref().elements();
        let exiting_tab = elements
            .iter()
            .any(|e| e.exiting && e.key.as_deref().is_some_and(|key| key.starts_with("tab-")));
        assert!(
            !exiting_tab,
            "{} frame {frame}: tab-* must not exit-fade",
            check.ctx
        );
        for key in [
            tab_key.as_str(),
            "header",
            "sidebar",
            "body-files",
            check.view_root,
            "footer",
        ] {
            let el = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{} frame {frame}: {key} mounted", check.ctx));
            assert_eq!(
                el.opacity, 1.0,
                "{} frame {frame}: {key} opacity",
                check.ctx
            );
        }
    }
    if check.expect_underline_motion {
        assert!(
            underline_moved,
            "{}: tab-strip underline must still animate on tab switch",
            check.ctx,
        );
    }
}

fn open_tab(host: &mut Offscreen, loc: &Location, count: usize) {
    send_key(
        host,
        KeyEvent {
            key: Key::Text("t".into()),
            mods: ctrl(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| shell::tabs::tabs(h.app()).len() == count));
    host.app().open(loc.clone());
    wait_loc(host, loc);
}

fn assert_tab_switch_modes(
    host: &mut Offscreen,
    label: &str,
    transparent: bool,
    reduce_motion: bool,
) {
    const MODES: [(char, &str, &str); 3] = [
        ('1', "columns-host", "columns"),
        ('2', "icons-pane", "icons"),
        ('3', "list-pane", "list"),
    ];
    configure_look(host, transparent, reduce_motion);
    assert_surface_backing(host, "window-frame", transparent, label);
    for (digit, view_root, mode_label) in MODES {
        send_key(
            host,
            KeyEvent {
                key: Key::Command(digit),
                mods: ctrl(),
            },
        );
        idle(host);
        // First switch catches up the parked tab to the new view mode; second switches back
        // within the same view mode (where the tab-strip underline still animates).
        for (key, dir_label) in [(Key::PageDown, "next"), (Key::PageUp, "prev")] {
            let before_tab = shell::tabs::shown_tab(host.app());
            send_key(host, KeyEvent { key, mods: ctrl() });
            let ctx = format!("{label} {mode_label} {dir_label}");
            assert_tab_switch_frames(
                host,
                &TabSwitchCheck {
                    before_tab,
                    view_root,
                    transparent,
                    expect_underline_motion: !reduce_motion && dir_label == "prev",
                    ctx: &ctx,
                },
            );
        }
    }
}

#[test]
fn tab_switches_never_crossfade_or_drop_opaque_backing() {
    let cases = [
        ("opaque-animated", false, false),
        ("transparent-animated", true, false),
        ("opaque-reduce-motion", false, true),
    ];

    hosted_with(
        "shell::chrome::tests",
        "columns",
        "transparency_enabled = false\nreduce_motion = false\n".to_owned(),
        "tab_switches_never_crossfade_or_drop_opaque_backing",
        |mut host| {
            let dir = tempfile::tempdir().expect("tempdir");
            let tabs: Vec<Location> = ["alpha", "beta"]
                .into_iter()
                .map(|name| {
                    let folder = dir.path().join(name);
                    let child = folder.join("documents");
                    std::fs::create_dir_all(&child).expect("folder");
                    std::fs::write(child.join("note.txt"), b"hello\n").expect("note");
                    std::fs::write(folder.join("readme.md"), b"hi\n").expect("readme");
                    Location::local(folder)
                })
                .collect();

            host.app().open(tabs[0].clone());
            wait_loc(&mut host, &tabs[0]);
            open_tab(&mut host, &tabs[1], 2);

            for (label, transparent, reduce_motion) in cases {
                assert_tab_switch_modes(&mut host, label, transparent, reduce_motion);
            }

            // Live transparency toggle restores opaque window-frame backing; opening and closing
            // a tab stays solid; in-tab animations still run on a subsequent commit.
            configure_look(&mut host, false, false);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('1'),
                    mods: ctrl(),
                },
            );
            idle(&mut host);
            assert_surface_backing(&host, "window-frame", false, "live toggle opaque");
            for (ch, ctx) in [("t", "Ctrl+T new tab"), ("w", "Ctrl+W close tab")] {
                let before_tab = shell::tabs::shown_tab(host.app());
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.into()),
                        mods: ctrl(),
                    },
                );
                assert_tab_switch_frames(
                    &mut host,
                    &TabSwitchCheck {
                        before_tab,
                        view_root: "columns-host",
                        transparent: false,
                        expect_underline_motion: false,
                        ctx,
                    },
                );
            }
            idle(&mut host);

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            let child_loaded = host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_snapshot(1)
                    .is_some_and(|c| !c.loading)
            });
            assert!(child_loaded, "child column loaded after tab switches");
            assert!(
                host.step_virtual(FRAME_DT),
                "child column entrance still animates after tab switch"
            );
        },
    );
}
