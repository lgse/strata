// SPDX-License-Identifier: MIT

use std::os::unix::fs::PermissionsExt;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    listing::Load,
    pane_header::tests::{click_key, keyed},
    test_support::{PATIENCE, folder_of, send_key, view},
};

const MODULE: &str = "pane_header::refresh::tests";

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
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

#[test]
fn refresh_rereads_folder_across_views_and_only_target_column_in_columns() {
    view::hosted_in(
        MODULE,
        "icons",
        "refresh_rereads_folder_across_views_and_only_target_column_in_columns",
        |mut host| {
            let folder = folder_of(&["b.txt", "c.txt"]);
            let inner = folder.path().join("a-inner");
            std::fs::create_dir(&inner).unwrap();
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);

            for (mode, key, use_click) in [
                ("icons", "icons-refresh", false),
                ("list", "list-refresh", false),
                ("columns", "columns-refresh-0", true),
            ] {
                host.runtime().update(move |a: &mut App, tx: &mut Tx| {
                    let _ = crate::appearance::views::switch(a, mode, tx);
                });
                idle(&mut host);
                press(&mut host, Key::Down);
                assert!(host.run_until(PATIENCE, |h| {
                    keyed(&h.tree(), key).is_some_and(|n| view::text(n, "name") == "Refresh (F5)")
                }));
                while host.turn() {}
                let copied = host.app().rows_copied();
                if use_click {
                    click_key(&mut host, key, false);
                } else {
                    host.runtime()
                        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
                    idle(&mut host);
                    press(&mut host, Key::Enter);
                }
                assert!(host.run_until(PATIENCE, |h| h.app().rows_copied() > copied));
                idle(&mut host);
            }

            // Columns depth-1 refresh reads only column 1 without reloading column 0.
            assert!(host.run_until(PATIENCE, |h| h.app().columns.load(0) == Some(&Load::Listed)));
            host.runtime()
                .update(|_: &mut App, tx: &mut Tx| tx.focus("columns", true));
            idle(&mut host);
            press(&mut host, Key::Home);
            press(&mut host, Key::Right);
            assert!(
                host.run_until(PATIENCE, |h| h.app().columns.load(1) == Some(&Load::Listed)
                    && keyed(&h.tree(), "columns-refresh-1").is_some())
            );
            std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o000)).unwrap();
            idle(&mut host);
            let col0_req = host.app().browser().column_request_id(0);
            click_key(&mut host, "columns-refresh-1", false);
            let failed = host.run_until(PATIENCE, |h| {
                matches!(h.app().columns.load(1), Some(Load::Failed(_)))
            });
            std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(failed);
            assert_eq!(host.app().browser().column_request_id(0), col0_req);
        },
    );
}
