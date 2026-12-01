// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::settings::folder_views::key_for_location;

use super::{BUTTON, MAKE_DEFAULT, RESET, SLIDER};
use crate::{
    App, folder_views,
    host::offscreen::Offscreen,
    icons::size,
    pane_header::tests::keyed,
    shell,
    test_support::{
        PATIENCE, fixture, send_key,
        view::{self, Shape, hosted_in, open},
    },
};

const MODULE: &str = "pane_header::thumbnail_size::tests";
const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}
fn drawn(host: &Offscreen, key: &str) -> bool {
    keyed(&host.tree(), key).is_some()
}
fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    idle(host);
}
fn return_on(host: &mut Offscreen, key: &'static str) {
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    idle(host);
    press(host, Key::Enter);
}
fn open_popover(host: &mut Offscreen) {
    return_on(host, BUTTON);
    assert!(host.run_until(PATIENCE, |h| drawn(h, SLIDER)));
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| tx.focus(SLIDER, true));
    idle(host);
}
fn own_size(host: &Offscreen, folder: &Path) -> Option<i32> {
    folder_views::views(host.app())
        .view(&key_for_location(&Location::local(folder)).unwrap())
        .icons_size
}

#[test]
fn thumbnail_size_popover_lifecycle_reset_isolation_clamping_and_list_omission() {
    hosted_in(
        MODULE,
        "icons",
        "thumbnail_size_popover_lifecycle_reset_isolation_clamping_and_list_omission",
        |mut host| {
            let folder = fixture();
            let docs = folder.path().join("documents");
            open(&mut host, ICONS, &docs);

            // Slider role, Delete safety, per-folder resize, and Escape focus return.
            press(&mut host, Key::End);
            let chosen = docs.join(&view::browser_holds(&host).0[0]);
            open_popover(&mut host);
            assert!(!drawn(&host, MAKE_DEFAULT));
            press(&mut host, Key::Delete);
            for _ in 0..8 {
                host.turn();
            }
            assert!(chosen.exists() && drawn(&host, SLIDER));

            press(&mut host, Key::Right);
            assert!(host.run_until(PATIENCE, |h| size::shown(h.app()) == 80));
            assert_eq!(
                (
                    shell::preferences(host.app()).icons_thumbnail_size,
                    own_size(&host, &docs)
                ),
                (64, Some(80))
            );
            assert!(drawn(&host, MAKE_DEFAULT) && drawn(&host, RESET));
            press(&mut host, Key::Escape);
            let mut focused = None;
            host.runtime()
                .update(|_, tx| focused = tx.focused().map(str::to_owned));
            assert!(!drawn(&host, SLIDER) && focused.as_deref() == Some(BUTTON));

            // Make default prunes per-folder override; Reset resizes & syncs immediately on press frame.
            open_popover(&mut host);
            return_on(&mut host, MAKE_DEFAULT);
            assert!(host.run_until(PATIENCE, |h| !drawn(h, SLIDER)));
            assert_eq!(
                (
                    shell::preferences(host.app()).icons_thumbnail_size,
                    own_size(&host, &docs)
                ),
                (80, None)
            );
            let default_step = host.app().icons.synced_step();

            open_popover(&mut host);
            for _ in 0..5 {
                press(&mut host, Key::Right);
            }
            assert!(host.run_until(PATIENCE, |h| size::shown(h.app()) == 160 && drawn(h, RESET)));
            assert_ne!(host.app().icons.synced_step(), default_step);

            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus(RESET, true));
            idle(&mut host);
            let poll = host.runtime().poll.take();
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            host.runtime().frame(1.0 / 60.0);
            host.runtime().settle_all();
            host.runtime().poll = poll;
            assert!(
                !drawn(&host, SLIDER)
                    && size::shown(host.app()) == 80
                    && host.app().icons.synced_step() == default_step
            );

            // Navigating to another folder closes popover.
            open_popover(&mut host);
            let root = Location::local(folder.path());
            host.app().open(root.clone());
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                    == Some(&root)
                    && !drawn(h, SLIDER))
            );

            // Large text + narrow viewport keeps popover & text clamped inside viewport.
            host.runtime().update(|a: &mut App, _| {
                shell::saved(a)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(48));
                shell::follow_look(a);
            });
            host.runtime().set_viewport((420.0, 320.0), 1.0);
            idle(&mut host);
            open_popover(&mut host);
            press(&mut host, Key::Right);
            assert!(host.run_until(PATIENCE, |h| drawn(h, MAKE_DEFAULT)));
            let s = host
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("icons-thumbnail-popover"))
                .unwrap()
                .visible;
            assert!(s[0] >= 0.0 && s[1] >= 0.0 && s[0] + s[2] <= 420.5 && s[1] + s[3] <= 320.5);
            for el in host.elements().into_iter().filter(|e| {
                !e.exiting
                    && e.opacity > 0.0
                    && e.text.is_some()
                    && e.path.contains("/icons-thumbnail-popover/")
            }) {
                assert!(el.rect[0] >= s[0] - 0.5 && el.rect[0] + el.rect[2] <= s[0] + s[2] + 0.5);
            }
            press(&mut host, Key::Escape);

            // List view omits Thumbnail size button.
            host.runtime().update(|a: &mut App, tx: &mut Tx| {
                let _ = crate::appearance::views::switch(a, "list", tx);
            });
            idle(&mut host);
            assert!(drawn(&host, "list-back") && !drawn(&host, BUTTON));
        },
    );
}
