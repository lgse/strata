// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;

use crate::{
    App,
    host::offscreen::Offscreen,
    pane_header::tests::{click_key, keyed, open_local},
    test_support::{
        PATIENCE, fixture, send_key,
        view::{self, hosted_in},
    },
    trash::empty::use_test_root,
};

const MODULE: &str = "pane_header::empty_trash::tests";

fn greyed(n: &Value) -> bool {
    n["states"]
        .as_array()
        .is_some_and(|s| s.iter().any(|st| st == "disabled"))
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn dialog(host: &Offscreen) -> Option<String> {
    view::all(&host.tree(), &|n| n["role"] == "dialog")
        .first()
        .map(|d| view::text(d, "name"))
}

#[test]
fn empty_trash_button_visibility_sensitivity_and_confirmation_across_views() {
    hosted_in(
        MODULE,
        "icons",
        "empty_trash_button_visibility_sensitivity_and_confirmation_across_views",
        |mut host| {
            let trash =
                std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("own-trash");
            let sub = trash.join("a-folder");
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(trash.join("item.txt"), "hello").unwrap();
            use_test_root(&trash);

            // Icons over non-empty Trash: enabled button opens confirmation dialog; normal folder omits it.
            open_local(&mut host, &trash);
            let btn = keyed(&host.tree(), "icons-empty-trash").unwrap().clone();
            assert!(!greyed(&btn) && view::text(&btn, "name") == "Empty Trash");
            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus("icons-empty-trash", true));
            while host.turn() {
                host.runtime().settle_all();
            }
            press(&mut host, Key::Enter);
            assert!(host.run_until(PATIENCE, |h| dialog(h).as_deref() == Some("Empty Trash?")));
            press(&mut host, Key::Escape);
            assert!(host.run_until(PATIENCE, |h| dialog(h).is_none()));

            let normal = fixture();
            open_local(&mut host, normal.path());
            assert!(
                keyed(&host.tree(), "icons-up").is_some()
                    && keyed(&host.tree(), "icons-empty-trash").is_none()
            );

            // Columns: enabled on targeted Trash column, hidden on untargeted parent column, disabled when empty.
            host.runtime().update(|a: &mut App, tx: &mut Tx| {
                let _ = crate::appearance::views::switch(a, "columns", tx);
            });
            while host.turn() {
                host.runtime().settle_all();
            }
            open_local(&mut host, &trash);
            press(&mut host, Key::Down);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "columns-empty-trash-0").is_some_and(|n| !greyed(n))
            }));
            click_key(&mut host, "columns-empty-trash-0", false);
            assert!(host.run_until(PATIENCE, |h| dialog(h).as_deref() == Some("Empty Trash?")));
            press(&mut host, Key::Escape);
            press(&mut host, Key::Home);
            press(&mut host, Key::Right);
            assert!(host.run_until(
                PATIENCE,
                |h| h.app().browser().column_entry_counts(1).is_some()
                    && keyed(&h.tree(), "columns-empty-trash-0").is_none()
            ));

            std::fs::remove_dir_all(&sub).unwrap();
            std::fs::remove_file(trash.join("item.txt")).unwrap();
            open_local(&mut host, &trash);
            press(&mut host, Key::Down);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "columns-empty-trash-0").is_some_and(greyed)
            }));

            host.runtime().update(|a: &mut App, tx: &mut Tx| {
                let _ = crate::appearance::views::switch(a, "list", tx);
            });
            while host.turn() {
                host.runtime().settle_all();
            }
            assert!(greyed(keyed(&host.tree(), "list-empty-trash").unwrap()));
        },
    );
}
