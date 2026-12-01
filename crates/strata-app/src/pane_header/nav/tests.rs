// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    pane_header::tests::wait_key,
    shell,
    test_support::{
        PATIENCE, fixture,
        view::{self, hosted_in, idle, press, shift},
    },
};

const MODULE: &str = "pane_header::nav::tests";

fn fkey(host: &mut Offscreen) -> Option<String> {
    let mut k = None;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| k = tx.focused().map(str::to_owned));
    idle(host);
    k
}
fn tap(host: &mut Offscreen, key: Key) {
    press(host, key, Mods::default());
}
fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}
fn open_dir(host: &mut Offscreen, path: &std::path::Path, expect: Option<&str>) {
    let loc = Location::local(path);
    host.app().open(loc.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&loc)
            && match expect {
                Some(n) => view::drawn(h).iter().any(|d| d == n),
                None => h
                    .app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 0),
            }
    }));
    idle(host);
}
fn switch(host: &mut Offscreen, mode: &'static str) {
    host.runtime().update(move |a: &mut App, tx: &mut Tx| {
        let _ = crate::appearance::views::switch(a, mode, tx);
        tx.focus(mode, false);
    });
    idle(host);
}
fn sel(host: &Offscreen) -> Vec<String> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|e| e.display_name)
        .collect()
}

#[test]
fn header_arrow_tab_filter_and_empty_folder_navigation_across_views() {
    hosted_in(
        MODULE,
        "icons",
        "header_arrow_tab_filter_and_empty_folder_navigation_across_views",
        |mut host| {
            let folder = fixture();
            let (sub, empty) = (
                folder.path().join("documents"),
                tempfile::tempdir().unwrap(),
            );
            wait_key(&mut host, "sidebar-place-home");

            // Icons header traversal, sidebar entry, filter Shift+Tab/Down, and back button.
            let controls = [
                "icons-up",
                "icons-refresh",
                "icons-thumbnail-size",
                "icons-sort-direction",
                "icons-sort",
                "icons-filter",
            ];
            open_dir(&mut host, &sub, Some("notes.txt"));
            host.app().browser().select(0, 0);
            idle(&mut host);
            switch(&mut host, "icons");
            let before = sel(&host);

            tap(&mut host, Key::Up);
            assert_eq!(fkey(&mut host).as_deref(), Some(controls[0]));
            for k in &controls[1..] {
                tap(&mut host, Key::Right);
                assert_eq!(fkey(&mut host).as_deref(), Some(*k));
            }
            tap(&mut host, Key::Right);
            assert_eq!(fkey(&mut host).as_deref(), Some("icons-filter"));
            tap(&mut host, Key::Down);
            assert_eq!(
                (fkey(&mut host).as_deref(), sel(&host)),
                (Some("icons"), before)
            );

            tap(&mut host, Key::Up);
            tap(&mut host, Key::Left);
            assert!(
                fkey(&mut host)
                    .as_deref()
                    .is_some_and(|k| k.starts_with("sidebar-"))
            );

            switch(&mut host, "icons");
            press(&mut host, Key::Command('f'), ctrl());
            let field = fkey(&mut host).unwrap();
            press(&mut host, Key::Tab, shift());
            assert_eq!(fkey(&mut host).as_deref(), Some("icons-filter"));
            tap(&mut host, Key::Down);
            assert_eq!(fkey(&mut host).as_deref(), Some(field.as_str()));
            tap(&mut host, Key::Escape);

            // Columns multi-column header arrows, cross-column Left/Right, Tab/Shift+Tab, and filter blur-close.
            switch(&mut host, "columns");
            open_dir(&mut host, folder.path(), Some("documents"));
            host.app().browser().select(0, 1);
            idle(&mut host);
            switch(&mut host, "columns");
            tap(&mut host, Key::Right);
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_depth() == Some(1)
                    && view::drawn(h).iter().any(|n| n == "notes.txt"))
            );
            idle(&mut host);
            let close1 =
                strata_components::columns::keys::close(&host.app().columns.column_key(1).unwrap());

            tap(&mut host, Key::Up);
            assert_eq!(fkey(&mut host).as_deref(), Some("columns-refresh-1"));
            for k in [
                "columns-sort-direction-1",
                "columns-sort-1",
                "columns-filter-1",
                close1.as_str(),
            ] {
                tap(&mut host, Key::Right);
                assert_eq!(fkey(&mut host).as_deref(), Some(k));
            }
            tap(&mut host, Key::Down);
            tap(&mut host, Key::Up);
            for k in [
                "columns-filter-0",
                "columns-sort-0",
                "columns-sort-direction-0",
                "columns-refresh-0",
            ] {
                tap(&mut host, Key::Left);
                assert_eq!(fkey(&mut host).as_deref(), Some(k));
            }
            tap(&mut host, Key::Left);
            assert!(
                fkey(&mut host)
                    .as_deref()
                    .is_some_and(|k| k.starts_with("sidebar-"))
            );
            for k in [Key::Right, Key::Up, Key::Left, Key::Down] {
                tap(&mut host, k);
            }
            assert_eq!(
                (host.app().browser().active_depth(), sel(&host)),
                (Some(0), vec!["documents".into()])
            );

            tap(&mut host, Key::Right);
            assert!(host.run_until(PATIENCE, |h| h.app().browser().active_depth() == Some(1)));
            idle(&mut host);
            press(&mut host, Key::Command('f'), ctrl());
            let field = fkey(&mut host).unwrap();
            tap(&mut host, Key::Tab);
            assert_eq!(fkey(&mut host).as_deref(), Some("columns"));
            press(&mut host, Key::Tab, shift());
            assert_eq!(fkey(&mut host).as_deref(), Some(field.as_str()));
            press(&mut host, Key::Tab, shift());
            assert!(
                fkey(&mut host).as_deref() == Some(close1.as_str())
                    && crate::filter::is_open(host.app())
            );
            for _ in 0..6 {
                press(&mut host, Key::Tab, shift());
            }
            assert!(host.run_until(PATIENCE, |h| !crate::filter::is_open(h.app())));

            // Empty folder Up/Down reaches header across all three modes.
            open_dir(&mut host, empty.path(), None);
            for (mode, exp) in [
                ("columns", "columns-refresh-0"),
                ("icons", "icons-back"),
                ("list", "list-back"),
            ] {
                switch(&mut host, mode);
                tap(&mut host, Key::Up);
                assert_eq!(fkey(&mut host).as_deref(), Some(exp));
                tap(&mut host, Key::Down);
                assert_eq!(fkey(&mut host).as_deref(), Some(mode));
            }
        },
    );
}

#[test]
fn header_nav_respects_scoped_arrows_hjkl_and_tenxer_mode() {
    hosted_in(
        MODULE,
        "columns",
        "header_nav_respects_scoped_arrows_hjkl_and_tenxer_mode",
        |mut host| {
            let folder = fixture();
            let sub = folder.path().join("documents");
            let ch = |h: &mut Offscreen, c: &str| tap(h, Key::Text(c.into()));

            host.runtime().update(|a: &mut App, _| {
                shell::saved(a).change(|s| s.arrow_navigation_scoped = true)
            });
            idle(&mut host);
            open_dir(&mut host, folder.path(), Some("readme.md"));
            for mode in ["columns", "icons", "list"] {
                switch(&mut host, mode);
                host.app().browser().select(0, 0);
                idle(&mut host);
                switch(&mut host, mode);
                tap(&mut host, Key::Up);
                assert_eq!(fkey(&mut host).as_deref(), Some(mode));
                if mode == "columns" {
                    press(&mut host, Key::Tab, shift());
                    assert_eq!(fkey(&mut host).as_deref(), Some("columns-filter-0"));
                }
            }

            host.runtime().update(|a: &mut App, _| {
                shell::saved(a).change(|s| {
                    s.arrow_navigation_scoped = false;
                    s.type_to_search = false;
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            idle(&mut host);
            open_dir(&mut host, &sub, Some("notes.txt"));
            for (mode, f1, f2) in [
                ("columns", "columns-refresh-0", "columns-sort-direction-0"),
                ("icons", "icons-back", "icons-up"),
                ("list", "list-back", "list-up"),
            ] {
                switch(&mut host, mode);
                host.app().browser().select(0, 0);
                idle(&mut host);
                switch(&mut host, mode);
                let before = sel(&host);
                ch(&mut host, "k");
                assert_eq!(fkey(&mut host).as_deref(), Some(f1));
                ch(&mut host, "l");
                assert_eq!(fkey(&mut host).as_deref(), Some(f2));
                ch(&mut host, "h");
                assert_eq!(fkey(&mut host).as_deref(), Some(f1));
                ch(&mut host, "j");
                assert_eq!(
                    (fkey(&mut host).as_deref(), sel(&host)),
                    (Some(mode), before)
                );
            }

            host.runtime().update(|a: &mut App, _| {
                shell::saved(a).change(|s| s.tenxer_mode = true);
                shell::live_keys(a).follow(shell::preferences(a));
            });
            idle(&mut host);
            for mode in ["columns", "icons", "list"] {
                switch(&mut host, mode);
                tap(&mut host, Key::Up);
                ch(&mut host, "k");
                assert_eq!(fkey(&mut host).as_deref(), Some(mode));
                host.runtime()
                    .update(|_: &mut App, tx: &mut Tx| tx.focus("header-sidebar-toggle", true));
                idle(&mut host);
                ch(&mut host, "j");
                assert_eq!(fkey(&mut host).as_deref(), Some(mode));
            }
        },
    );
}
