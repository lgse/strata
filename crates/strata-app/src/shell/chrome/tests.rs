// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, PointerButton};
use strata_core::model::Location;

use super::mouse_history_blocked;
use crate::{
    commands::{self, On},
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, send_key,
        view::{hosted_in, idle},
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
