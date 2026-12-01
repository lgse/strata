// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::Location;

use super::{MODULE, act, focus_listing, listed, mods, press, wait_location};
use crate::{shell, test_support::hosted};

#[test]
fn navigation_jumps_shift_tolerance_applies_only_to_shipped_defaults() {
    hosted(
        MODULE,
        "nav_jumps::navigation_jumps_shift_tolerance_applies_only_to_shipped_defaults",
        |mut h| {
            let folder = listed(&mut h);
            let root = Location::local(folder.path());
            let sub = Location::local(folder.path().join("documents"));
            let home = Location::local(crate::launch::home_directory());
            let (ctrl, cs, alt, alt_s) = (
                mods(true, false, false),
                mods(true, true, false),
                mods(false, false, true),
                mods(false, true, true),
            );
            let go_sub = |h: &mut crate::host::offscreen::Offscreen| {
                h.app().browser().navigate(sub.clone());
                wait_location(h, &sub, "into sub");
                focus_listing(h);
            };
            go_sub(&mut h);

            // 1. Shipped default jumps tolerate Shift (including from header chrome).
            press(&mut h, Key::Left, alt_s);
            wait_location(&mut h, &root, "Alt+Shift+Left back");
            press(&mut h, Key::Right, alt_s);
            wait_location(&mut h, &sub, "Alt+Shift+Right forward");
            press(&mut h, Key::Up, alt);
            wait_location(&mut h, &root, "Alt+Up parent");
            go_sub(&mut h);
            act(&mut h, |_, tx| tx.focus("header-sidebar-toggle", true));
            press(&mut h, Key::Up, alt_s);
            wait_location(&mut h, &root, "Alt+Shift+Up from chrome");
            focus_listing(&mut h);
            press(&mut h, Key::Home, alt_s);
            wait_location(&mut h, &home, "Alt+Shift+Home");

            // 2. Custom chord alongside default: custom requires exact mods; shipped default keeps Shift tolerance.
            go_sub(&mut h);
            act(&mut h, |a, _| {
                shell::saved(a).change(|s| {
                    s.keymap.default.insert(
                        "parent_folder".into(),
                        vec!["<Alt>Up".to_string(), "<Control>e".to_string()].into(),
                    );
                    s.keymap.default.insert(
                        "history_back".into(),
                        vec!["<Alt>Left".to_string(), "<Control>g".to_string()].into(),
                    );
                    s.keymap.default.insert(
                        "settings".into(),
                        vec!["<Control><Shift>e".to_string()].into(),
                    );
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            press(&mut h, Key::Command('e'), cs);
            assert!(
                h.app().settings_dialog.is_open()
                    && h.app().browser().active_location() == Some(sub.clone())
            );
            press(&mut h, Key::Escape, Mods::default());
            press(&mut h, Key::Command('e'), ctrl);
            wait_location(&mut h, &root, "custom Ctrl+E parent");

            go_sub(&mut h);
            press(&mut h, Key::Command('g'), cs);
            assert_eq!(h.app().browser().active_location(), Some(sub.clone()));
            press(&mut h, Key::Left, alt_s);
            wait_location(&mut h, &root, "shipped Alt+Shift+Left still works");

            // 3. Rebound-only chords all require exact modifiers (Ctrl+Shift ignored).
            go_sub(&mut h);
            act(&mut h, |a, _| {
                shell::saved(a).change(|s| {
                    for (k, v) in [
                        ("parent_folder", "<Control>e"),
                        ("history_back", "<Control>g"),
                        ("history_forward", "<Control>j"),
                        ("home_folder", "<Control>o"),
                    ] {
                        s.keymap
                            .default
                            .insert(k.into(), vec![v.to_string()].into());
                    }
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            for (ch, stay, target) in [
                ('g', &sub, &root),
                ('j', &root, &sub),
                ('e', &sub, &root),
                ('o', &root, &home),
            ] {
                press(&mut h, Key::Command(ch), cs);
                assert_eq!(h.app().browser().active_location(), Some(stay.clone()));
                if h.app().settings_dialog.is_open() {
                    press(&mut h, Key::Escape, Mods::default());
                }
                press(&mut h, Key::Command(ch), ctrl);
                wait_location(&mut h, target, "rebound nav jump");
            }
        },
    );
}
