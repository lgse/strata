// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::contract::Rect;
use strata_core::model::Location;
use strata_desktop::{
    keys::{Map, Modifiers, SHORTCUT_MODIFIERS},
    settings::{KeymapOverrides, Preferences},
};

use super::{On, Outcome, Reads, Stage, bound, has, run};
use crate::{
    App,
    host::offscreen::Offscreen,
    menus::{self, Request},
    shell,
    test_support::{PATIENCE, fixture, hosted, hosted_after, send_key},
};

const MODULE: &str = "commands::tests";

mod chord_cancellation;
mod menu_key;
mod nav_jumps;
mod navigate_up;
mod places;
mod refresh_anchor;
mod refresh_scope;
mod routing;
mod structural_aliases;
mod views;
mod wake;

fn mods(ctrl: bool, shift: bool, alt: bool) -> Mods {
    let mut m = Mods::default();
    (m.ctrl, m.cmd, m.shift, m.alt) = (ctrl, ctrl, shift, alt);
    m
}
fn listed(h: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    h.app().open(Location::local(folder.path()));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    folder
}
fn press(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    while h.turn() {}
}
fn act<T>(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut said = None;
    h.runtime().update(|a, tx| said = Some(f(a, tx)));
    while h.turn() {}
    said.expect("update ran")
}
fn wait_location(h: &mut Offscreen, target: &Location, why: &str) {
    assert!(
        h.run_until(PATIENCE, |h| h.app().browser().active_location()
            == Some(target.clone())),
        "{why}"
    );
    while h.turn() {}
}
fn focus_listing(h: &mut Offscreen) {
    act(h, |a, tx| {
        tx.focus(shell::view_focus(a).expect("shown view"), true)
    });
}

#[test]
fn command_dispatch_wiring_menu_blocking_and_arrow_scope_guards() {
    hosted(
        MODULE,
        "command_dispatch_wiring_menu_blocking_and_arrow_scope_guards",
        |mut h| {
            let _folder = listed(&mut h);

            assert!(shell::header_commands().all(|c| has(h.app(), c)));
            let mut refresh = Vec::new();
            for key in bound(h.app()) {
                if let Reads::Commands(ms) = key.reads {
                    for m in *ms {
                        assert_eq!(Some(m.command()), key.command, "{}", key.id);
                    }
                    if key.id == "refresh" {
                        refresh.push((key.stage, ms[0].map(), ms[0].ignored()));
                    }
                }
            }
            assert_eq!(
                refresh,
                [
                    (Stage::FileCommands, None, SHORTCUT_MODIFIERS),
                    (Stage::AfterYield, None, Modifiers::empty())
                ]
            );

            let copied = h.app().rows_copied();
            press(&mut h, Key::Function(5), mods(true, true, false));
            assert!(h.run_until(PATIENCE, |h| h.app().rows_copied() > copied));

            let shown = |h: &Offscreen| h.app().browser().preferences().show_hidden;
            let b0 = shown(&h);
            assert_eq!(
                act(&mut h, |a, tx| run(a, "hidden", On::Column(0), tx)),
                Outcome::Ran
            );
            assert_eq!(shown(&h), !b0);
            press(&mut h, Key::Command('h'), mods(true, false, false));
            assert_eq!(shown(&h), b0);
            assert_eq!(
                act(&mut h, |a, tx| run(a, "no-such", On::Focus, tx)),
                Outcome::Declined
            );

            act(&mut h, |a, tx| {
                menus::open(
                    a,
                    Request {
                        depth: 0,
                        entry: None,
                        anchor: Rect::new(40.0, 80.0, 0.0, 0.0),
                    },
                    tx,
                )
            });
            press(&mut h, Key::Command('h'), mods(true, false, false));
            assert_eq!(shown(&h), b0);
            let copied = h.app().rows_copied();
            press(&mut h, Key::Function(5), Mods::default());
            assert!(h.run_until(PATIENCE, |h| h.app().rows_copied() > copied));
            press(&mut h, Key::Escape, Mods::default());

            focus_listing(&mut h);
            let ctrl_only = Mods {
                ctrl: true,
                ..Default::default()
            };
            let scope_k = Key::Text("\\".into());
            press(&mut h, scope_k.clone(), ctrl_only);
            assert!(shell::preferences(h.app()).arrow_navigation_scoped);

            press(&mut h, Key::Down, Mods::default());
            press(&mut h, Key::Function(2), Mods::default());
            press(&mut h, scope_k.clone(), ctrl_only);
            assert!(
                h.app().rename.state.is_open()
                    && shell::preferences(h.app()).arrow_navigation_scoped
            );
            press(&mut h, Key::Escape, Mods::default());

            press(&mut h, Key::Delete, mods(false, true, false));
            let modal = |h: &mut Offscreen| {
                act(h, |a, tx| {
                    matches!(
                        super::Situation::of(a, tx).holds(),
                        Some(super::Holds::Modal { .. })
                    )
                })
            };
            assert!(modal(&mut h));
            press(&mut h, scope_k.clone(), ctrl_only);
            assert!(modal(&mut h) && shell::preferences(h.app()).arrow_navigation_scoped);
            press(&mut h, Key::Escape, Mods::default());

            act(&mut h, |a, _| {
                shell::saved(a).change(|s| s.tenxer_mode = true);
                shell::live_keys(a).follow(shell::preferences(a));
            });
            press(&mut h, scope_k, ctrl_only);
            assert!(shell::preferences(h.app()).arrow_navigation_scoped);
        },
    );
}

#[test]
fn saved_keymap_rebinds_and_default_table_overrides_isolate_tenxer_mode() {
    hosted_after(
        MODULE,
        "saved_keymap_rebinds_and_default_table_overrides_isolate_tenxer_mode",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "tenxer_mode = true\n[keymap.default]\ntoggle_hidden_files = [\"<Control>j\", \"F9\"]\nhistory_back = [\"<Alt>Left\", \"F7\"]\nhistory_forward = [\"<Alt>Right\", \"F8\"]\n").unwrap();
        },
        |mut h| {
            let folder = listed(&mut h);
            let (root, sub) = (
                Location::local(folder.path()),
                Location::local(folder.path().join("documents")),
            );
            h.app().browser().navigate(sub.clone());
            wait_location(&mut h, &sub, "sub");
            focus_listing(&mut h);

            assert_eq!(Map::active(), Map::Tenxer);
            drop(super::Live::registered(&Preferences::default(), None));
            let hidden = |h: &Offscreen| h.app().browser().preferences().show_hidden;
            let (ctrl, shift, alt) = (
                mods(true, false, false),
                mods(false, true, false),
                mods(false, false, true),
            );

            // In 10xer: default overrides F9/F7/F8 inert; 10xer keys work in listing & header.
            press(&mut h, Key::Function(9), Mods::default());
            assert!(!hidden(&h));
            press(&mut h, Key::Text(".".into()), Mods::default());
            assert!(hidden(&h));
            press(&mut h, Key::Command('h'), ctrl);
            assert!(!hidden(&h));
            press(&mut h, Key::Function(7), Mods::default());
            assert_eq!(h.app().browser().active_location(), Some(sub.clone()));
            press(&mut h, Key::Text("H".into()), shift);
            wait_location(&mut h, &root, "H back");
            press(&mut h, Key::Function(8), Mods::default());
            assert_eq!(h.app().browser().active_location(), Some(root.clone()));
            press(&mut h, Key::Text("L".into()), shift);
            wait_location(&mut h, &sub, "L fwd");

            act(&mut h, |_, tx| tx.focus("header-sidebar-toggle", true));
            press(&mut h, Key::Function(9), Mods::default());
            assert!(!hidden(&h));
            press(&mut h, Key::Command('h'), ctrl);
            assert!(hidden(&h));
            press(&mut h, Key::Left, alt);
            wait_location(&mut h, &root, "Alt+Left");
            press(&mut h, Key::Command('h'), ctrl);

            // Default mode activates saved overrides; clearing restores shipped Ctrl+H.
            act(&mut h, |a, _| {
                shell::saved(a).change(|s| s.tenxer_mode = false)
            });
            h.app().browser().navigate(sub.clone());
            wait_location(&mut h, &sub, "sub");
            focus_listing(&mut h);
            press(&mut h, Key::Command('h'), ctrl);
            assert!(!hidden(&h) && Map::active() == Map::Default);
            press(&mut h, Key::Command('j'), ctrl);
            assert!(hidden(&h));
            press(&mut h, Key::Function(9), Mods::default());
            assert!(!hidden(&h));
            press(&mut h, Key::Function(7), Mods::default());
            wait_location(&mut h, &root, "F7");
            press(&mut h, Key::Function(8), Mods::default());
            wait_location(&mut h, &sub, "F8");

            act(&mut h, |a, _| {
                shell::saved(a).change(|s| s.keymap = KeymapOverrides::default())
            });
            press(&mut h, Key::Command('j'), ctrl);
            assert!(!hidden(&h));
            press(&mut h, Key::Command('h'), ctrl);
            assert!(hidden(&h));
        },
    );
}
