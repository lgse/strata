// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::Location;
use strata_desktop::keys::{
    Binding, Command, Key as DK, Map,
    bindings::{DOWN, ENTER, ESCAPE, FOCUS_NEXT, FOCUS_PREVIOUS, LEFT, RIGHT, UP},
};

use super::{act, listed, mods, press};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, hosted},
};

const MODULE: &str = "commands::tests::structural_aliases";

fn idle(h: &mut Offscreen) {
    while h.turn() {
        h.runtime().settle_all();
    }
}
fn focused(h: &Offscreen) -> Option<String> {
    h.runtime_ref().presented_focus_key().map(str::to_owned)
}
fn is_mounted(h: &Offscreen, key: &str) -> bool {
    h.runtime_ref()
        .elements()
        .into_iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key))
}
fn find_label(h: &Offscreen, label: &str) -> String {
    h.runtime_ref()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.label.as_deref() == Some(label))
        .and_then(|e| e.key)
        .unwrap()
}
fn focus_k(h: &mut Offscreen, key: impl Into<String>) {
    let k = key.into();
    act(h, |_, tx| tx.focus(k, true));
    idle(h);
}
fn focus_view(h: &mut Offscreen) -> String {
    let v = shell::view_focus(h.app()).unwrap().to_owned();
    focus_k(h, v.clone());
    v
}
fn key(h: &mut Offscreen, k: Key) {
    press(h, k, Mods::default());
}

#[test]
fn structural_aliases_work_across_files_chrome_modals_menus_popovers_f1_and_settings() {
    hosted(
        MODULE,
        "structural_aliases_work_across_files_chrome_modals_menus_popovers_f1_and_settings",
        |mut h| {
            let folder = listed(&mut h);
            let sub = folder.path().join("sub_dir");
            std::fs::create_dir(&sub).unwrap();
            let n0 = h.app().browser().column_entry_counts(0).unwrap().total;
            act(&mut h, |a, _| a.browser().refresh_all());
            assert!(h.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == n0 + 1)
            }));
            let (ctrl, shift) = (mods(true, false, false), mods(false, true, false));

            // 1. Live-added aliases apply inside already-open Settings dialog.
            press(&mut h, Key::Text(",".into()), ctrl);
            assert!(h.app().settings_dialog.is_open());
            act(&mut h, |a, _| {
                shell::saved(a).change(|s| {
                    let pairs: [(Command, &[Binding]); 8] = [
                        (ESCAPE, &[Binding::ctrl(DK::bracketleft)]),
                        (FOCUS_NEXT, &[Binding::plain(DK::F7)]),
                        (FOCUS_PREVIOUS, &[Binding::shift(DK::F7)]),
                        (ENTER, &[Binding::plain(DK::F8), Binding::plain(DK::o)]),
                        (DOWN, &[Binding::ctrl(DK::j)]),
                        (UP, &[Binding::ctrl(DK::k)]),
                        (LEFT, &[Binding::ctrl(DK::h)]),
                        (RIGHT, &[Binding::ctrl(DK::l)]),
                    ];
                    for (cmd, added) in pairs {
                        for map in [Map::Default, Map::Tenxer] {
                            let mut bs = cmd.defaults(map).to_vec();
                            bs.extend_from_slice(added);
                            s.keymap.set_bindings(map, cmd, bs);
                        }
                    }
                });
            });
            let f0 = focused(&h);
            key(&mut h, Key::Function(7));
            assert_ne!(focused(&h), f0);
            press(&mut h, Key::Command('['), ctrl);
            assert!(!h.app().settings_dialog.is_open());

            // 2. Aliased arrow in file list (Default & 10xer).
            for tenxer in [false, true] {
                act(&mut h, |a, _| {
                    shell::saved(a).change(|s| s.tenxer_mode = tenxer)
                });
                let view = focus_view(&mut h);
                key(&mut h, Key::Home);
                let first = h.app().browser().focused_entry().unwrap().display_name;
                press(&mut h, Key::Command('j'), ctrl);
                assert_ne!(
                    h.app().browser().focused_entry().unwrap().display_name,
                    first
                );
                assert_eq!(focused(&h).as_deref(), Some(view.as_str()));
            }
            act(&mut h, |a, _| {
                shell::saved(a).change(|s| s.tenxer_mode = false)
            });

            // 3. F1 shortcut reference: plain 'j'/'o' stay typed, F7/Ctrl+J navigate, Ctrl+[ closes.
            focus_view(&mut h);
            key(&mut h, Key::Function(1));
            key(&mut h, Key::Text("j".into()));
            key(&mut h, Key::Text("o".into()));
            assert_eq!(h.app().shortcuts.reference.search.text, "jo");
            key(&mut h, Key::Function(7));
            let cat0 = focused(&h).unwrap();
            assert!(cat0.starts_with("shortcuts-category-"));
            press(&mut h, Key::Command('j'), ctrl);
            assert_ne!(focused(&h).as_deref(), Some(cat0.as_str()));
            press(&mut h, Key::Command('['), ctrl);
            assert!(!h.app().shortcuts.reference.is_open());

            // 4. Context menu & submenu: Ctrl+J/K/F7 step, Ctrl+L opens submenu, Ctrl+H closes, Ctrl+[ dismisses.
            focus_view(&mut h);
            key(&mut h, Key::Home);
            key(&mut h, Key::ContextMenu);
            assert!(h.run_until(PATIENCE, |h| h.app().menu.state.is_open()));
            press(&mut h, Key::Command('j'), ctrl);
            let r1 = focused(&h).unwrap();
            press(&mut h, Key::Command('j'), ctrl);
            let r2 = focused(&h).unwrap();
            assert_ne!(r1, r2);
            press(&mut h, Key::Command('k'), ctrl);
            assert_eq!(focused(&h).as_deref(), Some(r1.as_str()));
            key(&mut h, Key::Function(7));
            assert_eq!(focused(&h).as_deref(), Some(r2.as_str()));

            let sub_row = find_label(&h, "Open in…");
            focus_k(&mut h, sub_row.clone());
            press(&mut h, Key::Command('l'), ctrl);
            idle(&mut h);
            let sub_key = format!("{sub_row}-sub-menu");
            assert!(is_mounted(&h, &sub_key));
            press(&mut h, Key::Command('j'), ctrl);
            assert!(focused(&h).unwrap().starts_with(&format!("{sub_row}-sub")));
            press(&mut h, Key::Command('h'), ctrl);
            idle(&mut h);
            assert!(!is_mounted(&h, &sub_key));
            press(&mut h, Key::Command('['), ctrl);
            assert!(h.run_until(PATIENCE, |h| !h.app().menu.state.is_open()));

            // 5. Modal dialog: F7, Ctrl+L/H navigate buttons, Ctrl+[ dismisses.
            focus_view(&mut h);
            key(&mut h, Key::End);
            press(&mut h, Key::Delete, shift);
            assert!(h.run_until(PATIENCE, |h| is_mounted(h, "delete-confirm-1-dialog")));
            let b1 = focused(&h).unwrap();
            key(&mut h, Key::Function(7));
            assert_ne!(focused(&h).as_deref(), Some(b1.as_str()));
            let cancel_k = find_label(&h, "Cancel");
            focus_k(&mut h, cancel_k.clone());
            press(&mut h, Key::Command('l'), ctrl);
            assert_ne!(focused(&h).as_deref(), Some(cancel_k.as_str()));
            press(&mut h, Key::Command('h'), ctrl);
            assert_eq!(focused(&h).as_deref(), Some(cancel_k.as_str()));
            press(&mut h, Key::Command('['), ctrl);
            assert!(h.run_until(PATIENCE, |h| !is_mounted(h, "delete-confirm-1-dialog")));

            // 6. Appearance popover, sidebar Tab/F7/Shift+F7, header F8 toggle, and List folder activation via F8.
            focus_k(&mut h, "header-appearance");
            key(&mut h, Key::Enter);
            assert!(h.run_until(PATIENCE, |h| is_mounted(h, "appearance-columns")));
            let b0 = focused(&h);
            key(&mut h, Key::Text("j".into()));
            assert_eq!(focused(&h), b0);
            key(&mut h, Key::Function(7));
            let af7 = focused(&h);
            assert_ne!(af7, b0);
            press(&mut h, Key::Command('j'), ctrl);
            assert_ne!(focused(&h), af7);
            focus_k(&mut h, "appearance-list");
            key(&mut h, Key::Function(8));
            assert!(shell::shown_view(h.app()).is_some_and(|v| (v.shows)("list")));
            press(&mut h, Key::Command('['), ctrl);
            assert!(h.run_until(PATIENCE, |h| !is_mounted(h, "appearance-columns")));

            press(&mut h, Key::Command('b'), mods(true, true, false));
            let sb = focused(&h).unwrap();
            assert!(sb.starts_with("sidebar"));
            key(&mut h, Key::Tab);
            let atab = focused(&h);
            focus_k(&mut h, sb);
            key(&mut h, Key::Function(7));
            assert_eq!(focused(&h), atab);
            press(&mut h, Key::Function(7), shift);
            assert_ne!(focused(&h), atab);

            let tip = crate::sidebar::toggle_face(h.app()).tooltip;
            focus_k(&mut h, "header-sidebar-toggle");
            key(&mut h, Key::Function(8));
            assert_ne!(crate::sidebar::toggle_face(h.app()).tooltip, tip);

            focus_view(&mut h);
            key(&mut h, Key::Home);
            for _ in 0..10 {
                if h.app()
                    .browser()
                    .selected_entries()
                    .iter()
                    .map(|e| e.display_name.as_str())
                    .eq(["sub_dir"])
                {
                    break;
                }
                key(&mut h, Key::Down);
            }
            key(&mut h, Key::Function(8));
            let sub_loc = Location::local(&sub);
            assert!(h.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .active_depth()
                    .and_then(|d| h.app().browser().location_at(d))
                    == Some(sub_loc.clone())
            }));
        },
    );
}
