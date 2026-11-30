// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, PointerButton, Tx};
use strata_core::model::Location;

use super::mouse_history_blocked;
use crate::{
    App,
    commands::{self, On},
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, send_key, view::hosted_in},
};

const MODULE: &str = "shell::chrome::tests";

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn act<T>(host: &mut Offscreen, run: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|app, tx| out = Some(run(app, tx)));
    idle(host);
    out.expect("update ran")
}

fn center_of(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is mounted"))
        .visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click_button(host: &mut Offscreen, (x, y): (f32, f32), button: PointerButton) {
    host.runtime().pointer_move(x, y);
    host.runtime().button_down(x, y, button);
    host.turn();
    host.runtime().button_up(x, y, button);
    idle(host);
}

fn press_escape(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    idle(host);
}

fn open_and_wait(host: &mut Offscreen, location: &Location) {
    host.app().open(location.clone());
    let listed = host.run_until(PATIENCE, |host| {
        let browser = host.app().browser();
        browser.active_location().as_ref() == Some(location)
            && browser
                .active_depth()
                .and_then(|depth| browser.column_snapshot(depth))
                .is_some_and(|col| !col.loading)
    });
    assert!(listed, "opened {location:?}");
    idle(host);
}

fn wait_for_location(host: &mut Offscreen, location: &Location) {
    let arrived = host.run_until(PATIENCE, |host| {
        host.app().browser().active_location().as_ref() == Some(location)
    });
    assert!(
        arrived,
        "expected {location:?}, got {:?}",
        host.app().browser().active_location()
    );
    idle(host);
}

fn make_history_tree() -> (tempfile::TempDir, Location, Location, Location) {
    let dir = tempfile::tempdir().expect("tempdir");
    let alpha = dir.path().join("alpha");
    let beta = dir.path().join("beta");
    std::fs::create_dir(&alpha).expect("alpha dir");
    std::fs::create_dir(&beta).expect("beta dir");
    std::fs::write(alpha.join("note.txt"), b"hello\n").expect("sample file");
    let root = Location::local(dir.path());
    (dir, root, Location::local(&alpha), Location::local(&beta))
}

#[test]
fn mouse_back_and_forward_navigate_across_views_and_window_regions() {
    let name = "mouse_back_and_forward_navigate_across_views_and_window_regions";
    hosted_in(MODULE, "columns", name, |mut host| {
        let (_dir, root, alpha, beta) = make_history_tree();
        open_and_wait(&mut host, &root);
        open_and_wait(&mut host, &alpha);
        open_and_wait(&mut host, &beta);

        let cases = [
            ("columns", "body-files", "sidebar-scroll"),
            ("list", "header", "body-files"),
            ("icons", "sidebar-scroll", "header"),
        ];
        for (mode, back_region, forward_region) in cases {
            act(&mut host, |app, tx| {
                let _ = shell::show_view(app, mode, tx);
            });
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&beta),
                "mode {mode} starts at beta"
            );

            let back_at = center_of(&mut host, back_region);
            click_button(&mut host, back_at, PointerButton::Back);
            wait_for_location(&mut host, &alpha);

            let forward_at = center_of(&mut host, forward_region);
            click_button(&mut host, forward_at, PointerButton::Forward);
            wait_for_location(&mut host, &beta);
        }

        // Inert at the forward bound.
        let listing = center_of(&mut host, "body-files");
        assert!(!host.app().browser().can_go_forward());
        click_button(&mut host, listing, PointerButton::Forward);
        assert_eq!(host.app().browser().active_location().as_ref(), Some(&beta));

        // Back twice reaches root; another Back is inert at the start bound.
        click_button(&mut host, listing, PointerButton::Back);
        wait_for_location(&mut host, &alpha);
        click_button(&mut host, listing, PointerButton::Back);
        wait_for_location(&mut host, &root);
        assert!(!host.app().browser().can_go_back());
        click_button(&mut host, listing, PointerButton::Back);
        assert_eq!(host.app().browser().active_location().as_ref(), Some(&root));
    });
}

fn assert_mouse_history_blocked(
    host: &mut Offscreen,
    at: (f32, f32),
    expected: &Location,
    context: &str,
) {
    assert!(
        mouse_history_blocked(host.app()),
        "{context}: expected mouse history to be blocked"
    );
    click_button(host, at, PointerButton::Back);
    assert_eq!(
        host.app().browser().active_location().as_ref(),
        Some(expected),
        "{context}: Back must not navigate"
    );
    click_button(host, at, PointerButton::Forward);
    assert_eq!(
        host.app().browser().active_location().as_ref(),
        Some(expected),
        "{context}: Forward must not navigate"
    );
}

#[test]
fn mouse_back_and_forward_are_blocked_by_overlays_and_inline_edits() {
    let name = "mouse_back_and_forward_are_blocked_by_overlays_and_inline_edits";
    hosted_in(MODULE, "list", name, |mut host| {
        let (_dir, root, alpha, beta) = make_history_tree();
        open_and_wait(&mut host, &root);
        open_and_wait(&mut host, &alpha);
        open_and_wait(&mut host, &beta);

        let listing = center_of(&mut host, "body-files");
        click_button(&mut host, listing, PointerButton::Back);
        wait_for_location(&mut host, &alpha);
        assert!(host.app().browser().can_go_back());
        assert!(host.app().browser().can_go_forward());

        // Modal dialog (Settings).
        act(&mut host, |app, tx| {
            commands::run(app, "settings", On::Focus, tx)
        });
        assert!(shell::modal_open(host.app()), "settings modal opened");
        assert_mouse_history_blocked(&mut host, listing, &alpha, "modal dialog");
        press_escape(&mut host);
        assert!(!shell::modal_open(host.app()), "settings modal closed");

        // Non-modal scrim popover (Appearance).
        let appearance_btn = center_of(&mut host, "header-appearance");
        click_button(&mut host, appearance_btn, PointerButton::Primary);
        assert_mouse_history_blocked(&mut host, listing, &alpha, "appearance popover");
        press_escape(&mut host);

        // Context menu on the listing.
        click_button(&mut host, listing, PointerButton::Secondary);
        assert_mouse_history_blocked(&mut host, listing, &alpha, "context menu");
        press_escape(&mut host);

        // Location bar text edit.
        act(&mut host, |app, tx| {
            commands::run(app, "location", On::Focus, tx)
        });
        assert_mouse_history_blocked(&mut host, listing, &alpha, "location bar edit");
        press_escape(&mut host);

        // Inline rename on the entry in alpha.
        let note = Location::local(alpha.native_path().expect("alpha path").join("note.txt"));
        act(&mut host, |app, tx| {
            app.browser
                .select_entries_by_location_at(0, std::slice::from_ref(&note));
            shell::settle(app, tx);
            commands::run(app, "rename", On::Focus, tx)
        });
        assert_mouse_history_blocked(&mut host, listing, &alpha, "inline rename");
        press_escape(&mut host);

        // Once dismissed, Back and Forward work again.
        assert!(!mouse_history_blocked(host.app()));
        click_button(&mut host, listing, PointerButton::Back);
        wait_for_location(&mut host, &root);
        click_button(&mut host, listing, PointerButton::Forward);
        wait_for_location(&mut host, &alpha);
    });
}
