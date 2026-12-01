// SPDX-License-Identifier: MIT

use std::fs;

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_desktop::keys::{
    self as key_catalog, Binding, Key as XkbKey, Map,
    bindings::{GO, PIN_NUMBERS},
};
use strata_fs::adapters::bookmarks;

use crate::{
    host::offscreen::Offscreen,
    shell,
    sidebar::PinState,
    tenxer::tests::{char_key, flash, focus_listing, k, key},
    test_support::{
        PATIENCE, hosted, send_key,
        view::{all, text},
    },
};

const MODULE: &str = "tenxer::go::tests";

fn focus_entry(h: &mut Offscreen, name: &str) {
    assert!(
        h.app()
            .browser()
            .select_entries_by_name_at(0, &[name.to_owned()])
    );
    focus_listing(h);
}

#[test]
fn go_pin_and_unpin_defer_flash_on_error_and_follow_go_binding() {
    hosted(
        MODULE,
        "go_pin_and_unpin_defer_flash_on_error_and_follow_go_binding",
        |mut h| {
            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.tenxer_mode = true;
                    s.single_click_previews = false;
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            while h.turn() {}
            let root = tempfile::tempdir().unwrap();
            let (alpha, beta) = (root.path().join("alpha"), root.path().join("beta"));
            fs::create_dir(&alpha).unwrap();
            fs::create_dir(&beta).unwrap();
            h.app().open(Location::local(root.path()));
            assert!(h.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 2)
            }));
            while h.turn() {}
            focus_entry(&mut h, "alpha");
            let (alpha_loc, beta_loc) = (Location::local(&alpha), Location::local(&beta));

            // 1. Default bound GO pins and formats label.
            k(&mut h, "g");
            k(&mut h, "+");
            assert!(
                h.run_until(PATIENCE, |h| h.app().sidebar.pin_state(&alpha_loc)
                    == PinState::Pinned
                    && flash(h).as_deref() == Some("Pinned “alpha” as g 1"))
            );
            while h.turn() {}
            assert_eq!(
                super::pinned_feedback(h.app(), &alpha_loc, "alpha"),
                "Pinned “alpha” as g 1"
            );

            // 2. Failed unpin (EISDIR) shows error dialog, never flashes, keeps pinned; restoring lets Ok flash.
            let bp = bookmarks::pinned_places_path();
            let saved = fs::read(&bp).unwrap();
            fs::remove_file(&bp).unwrap();
            fs::create_dir(&bp).unwrap();
            h.runtime().update(|a, _| a.tenxer.flash.clear());
            while h.turn() {}
            k(&mut h, "g");
            send_key(
                &mut h,
                KeyEvent {
                    key: char_key("-"),
                    mods: Mods::default(),
                },
            );
            assert_eq!(h.app().tenxer.flash.text(), None);
            assert!(h.run_until(PATIENCE, |h| {
                !all(&h.tree(), &|n| {
                    text(n, "name") == "Unable to update pinned folders"
                })
                .is_empty()
            }));
            while h.turn() {}
            assert!(
                flash(&h).is_none() && h.app().sidebar.pin_state(&alpha_loc) == PinState::Pinned
            );

            key(&mut h, Key::Escape);
            fs::remove_dir(&bp).unwrap();
            fs::write(&bp, saved).unwrap();
            focus_entry(&mut h, "alpha");
            k(&mut h, "g");
            send_key(
                &mut h,
                KeyEvent {
                    key: char_key("-"),
                    mods: Mods::default(),
                },
            );
            assert_eq!(h.app().tenxer.flash.text(), None);
            assert!(h.run_until(PATIENCE, |h| {
                h.app().sidebar.pin_state(&alpha_loc) == PinState::Available
                    && flash(h).as_deref() == Some("Unpinned “alpha”")
            }));

            // 3. Rebinding GO updates label; unbinding omits " as " hint.
            k(&mut h, "g");
            k(&mut h, "+");
            assert!(
                h.run_until(PATIENCE, |h| h.app().sidebar.pin_state(&alpha_loc)
                    == PinState::Pinned)
            );
            while h.turn() {}
            let rebind = |h: &mut Offscreen, bs: Vec<Binding>| {
                h.runtime().update(move |a, _| {
                    shell::saved(a).change(|s| s.keymap.set_bindings(Map::Tenxer, GO, bs));
                    shell::live_keys(a).follow(shell::preferences(a));
                    a.tenxer.flash.clear();
                });
                while h.turn() {}
            };
            rebind(&mut h, vec![Binding::alt(XkbKey::g)]);
            let rebound = key_catalog::digit_label(PIN_NUMBERS, 1);
            assert!(!rebound.is_empty());
            assert_eq!(
                super::pinned_feedback(h.app(), &alpha_loc, "alpha"),
                format!("Pinned “alpha” as {rebound}")
            );

            rebind(&mut h, vec![]);
            assert!(key_catalog::digit_label(PIN_NUMBERS, 1).is_empty());
            assert_eq!(
                super::pinned_feedback(h.app(), &alpha_loc, "alpha"),
                "Pinned “alpha”"
            );
            focus_entry(&mut h, "beta");
            h.runtime().update(|a, tx| super::change_pin(a, true, tx));
            assert!(h.run_until(PATIENCE, |h| {
                h.app().sidebar.pin_state(&beta_loc) == PinState::Pinned
                    && flash(h).as_deref() == Some("Pinned “beta”")
            }));
        },
    );
}
