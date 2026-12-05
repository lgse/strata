// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_components::sidebar::Step;

use super::TOGGLE;
use crate::{
    App,
    host::offscreen::Offscreen,
    sidebar::tests::{click_key, focused, open_local, wait_key},
    test_support::{
        PATIENCE, fixture, hosted,
        view::{idle, press},
    },
};

const MODULE: &str = "sidebar::keys::tests";

fn focus_sidebar(host: &mut Offscreen) {
    press(
        host,
        Key::Text("B".into()),
        Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        },
    );
}

fn focus_key(host: &mut Offscreen, key: &'static str) {
    host.runtime().update(move |_, tx| tx.focus(key, true));
    idle(host);
    host.turn();
    idle(host);
}

#[test]
fn sidebar_focus_restore_clear_reveal_grace_and_tenxer_leave() {
    hosted(
        MODULE,
        "sidebar_focus_restore_clear_reveal_grace_and_tenxer_leave",
        |mut host| {
            let folder = fixture();
            open_local(&mut host, folder.path());
            wait_key(&mut host, "sidebar-place-home");
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };

            // 1. Ctrl+Shift+B restores location-bar controls; ends location editing & falls back to view.
            for control in ["location-crumb-0", "location-copy"] {
                wait_key(&mut host, control);
                focus_key(&mut host, control);
                focus_sidebar(&mut host);
                assert_eq!(focused(&host.tree()).as_deref(), Some("sidebar-place-home"));
                focus_sidebar(&mut host);
                assert_eq!(focused(&host.tree()).as_deref(), Some(control));
            }
            press(&mut host, Key::Text("l".into()), ctrl);
            focus_sidebar(&mut host);
            assert!(!host.app().location.is_editing());
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));

            // 2. Leaving via Up or outside click clears previous_focus.
            wait_key(&mut host, "header-search");
            focus_key(&mut host, "header-search");
            focus_sidebar(&mut host);
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(TOGGLE));
            assert!(host.app().sidebar.previous_focus.is_none());
            press(&mut host, Key::Down, Mods::default());
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));

            focus_key(&mut host, "header-search");
            focus_sidebar(&mut host);
            click_key(&mut host, crate::columns::VIEW, false);
            host.turn();
            assert!(host.app().sidebar.previous_focus.is_none());

            // 3. Revealing hidden sidebar preserves previous_focus; grace clears on move or expiry.
            while host.app().sidebar.state.width.shown() != Step::Hidden {
                press(&mut host, Key::Text("b".into()), ctrl);
            }
            focus_key(&mut host, "header-search");
            focus_sidebar(&mut host);
            assert!(host.run_until(PATIENCE, |h| focused(&h.tree()).as_deref()
                == Some("sidebar-place-home")));
            focus_sidebar(&mut host);
            assert_eq!(focused(&host.tree()).as_deref(), Some("header-search"));

            let arm_grace = |h: &mut Offscreen| {
                focus_key(h, "header-search");
                h.runtime().update(|a: &mut App, tx| {
                    a.sidebar.previous_focus = Some("header-search".into());
                    a.sidebar.awaiting_reveal_until =
                        Some(tx.clock() + super::super::REVEAL_FOCUS_GRACE_SECONDS);
                });
            };
            arm_grace(&mut host);
            host.turn();
            assert_eq!(
                host.app().sidebar.previous_focus.as_deref(),
                Some("header-search")
            );
            focus_key(&mut host, crate::columns::VIEW);
            assert!(
                host.app().sidebar.previous_focus.is_none()
                    && host.app().sidebar.awaiting_reveal_until.is_none()
            );

            arm_grace(&mut host);
            host.runtime()
                .frame(super::super::REVEAL_FOCUS_GRACE_SECONDS + 0.1);
            assert!(
                host.app().sidebar.previous_focus.is_none()
                    && host.app().sidebar.awaiting_reveal_until.is_none()
            );

            // 4. 10xer mode: Left restores previous_focus or returns to files; Ctrl+Shift+B keeps hidden sidebar hidden.
            host.runtime().update(|a: &mut App, _| {
                crate::shell::saved(a).change(|s| s.tenxer_mode = true);
                crate::shell::live_keys(a).follow(crate::shell::preferences(a));
            });
            idle(&mut host);
            focus_key(&mut host, "location-copy");
            focus_sidebar(&mut host);
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some("location-copy"));

            focus_key(&mut host, crate::columns::VIEW);
            focus_sidebar(&mut host);
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(focused(&host.tree()).as_deref(), Some(crate::columns::VIEW));

            host.runtime()
                .update(|a: &mut App, _| a.sidebar.state.width.choose(Step::Hidden));
            idle(&mut host);
            focus_sidebar(&mut host);
            assert_eq!(host.app().sidebar.state.width.shown(), Step::Hidden);
        },
    );
}
