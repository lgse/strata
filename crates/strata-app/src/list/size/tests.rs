// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::settings::{
    folder_views::{FolderViews, key_for_location},
    folder_views_path,
};

use super::{icon_points, row_height, shown};
use crate::{
    folder_views,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture,
        sizes::{
            assert_back_restores, assert_clicks_land_after_zooming, assert_notice,
            assert_zooms_scale_rows, ctrl_alt, ctrl_shift, long_folder, open_long, saved_size,
        },
        view::{Shape, hosted_with, open, press, shift, wheel_held},
    },
};

const MODULE: &str = "list::size::tests";
const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn key(host: &mut Offscreen, key: char) {
    press(host, Key::Command(key), ctrl_alt());
}

/// What `folder-views.toml` keeps for `folder`.
fn folder_saved(folder: &Path) -> Option<i32> {
    let text = std::fs::read_to_string(folder_views_path()).ok()?;
    let (views, _) = FolderViews::parse(&text).ok()?;
    views
        .view(&key_for_location(&Location::local(folder))?)
        .list_size
}

#[test]
fn list_size_is_kept_per_folder_and_follows_the_default_and_outside_changes() {
    hosted_with(
        MODULE,
        "list",
        "remember_folder_views = true\nicons_thumbnail_size = 96\n".to_owned(),
        "list_size_is_kept_per_folder_and_follows_the_default_and_outside_changes",
        |mut host| {
            let folder = fixture();
            let inner = folder.path().join("documents");
            open(&mut host, LIST, folder.path());
            let unzoomed = shown(host.app());

            key(&mut host, '=');
            key(&mut host, '=');
            assert_eq!(shown(host.app()), 24);
            assert_notice(&host, 24);
            wheel_held(&mut host, 120.0, ctrl_shift());
            assert_eq!(shown(host.app()), 28);
            assert!(host.run_until(PATIENCE, |_| folder_saved(folder.path()) == Some(28)));
            assert_eq!(saved_size("list_thumbnail_size"), None);
            assert_eq!(
                shell::preferences(host.app()).icons_thumbnail_size,
                96,
                "the Icons size stays its own"
            );

            open(&mut host, LIST, &inner);
            assert_eq!(shown(host.app()), unzoomed);
            open(&mut host, LIST, folder.path());
            assert_eq!(shown(host.app()), 28);

            key(&mut host, '0');
            assert_eq!(shown(host.app()), unzoomed);
            assert_notice(&host, unzoomed);
            assert!(host.run_until(PATIENCE, |_| folder_saved(folder.path()).is_none()));

            // Another process's save, a forgotten folder and a new default are followed live.
            let mut views = FolderViews::default();
            let root = key_for_location(&Location::local(folder.path())).expect("key");
            views.update(&root, |view| view.list_size = Some(56));
            std::fs::write(folder_views_path(), views.to_toml().expect("toml")).expect("write");
            assert!(host.run_until(PATIENCE, |h| shown(h.app()) == 56));
            host.runtime()
                .update(|app, tx: &mut Tx| folder_views::forget_all(app, tx));
            assert!(host.run_until(PATIENCE, |h| shown(h.app()) == unzoomed));
            shell::saved(host.app_mut()).change(|saved| saved.list_thumbnail_size = Some(40));
            assert!(host.run_until(PATIENCE, |h| shown(h.app()) == 40));
        },
    );
}

#[test]
fn list_size_without_folder_views_changes_and_resets_the_default() {
    hosted_with(
        MODULE,
        "list",
        "remember_folder_views = false\ntenxer_mode = true\nlist_thumbnail_size = 48\n".to_owned(),
        "list_size_without_folder_views_changes_and_resets_the_default",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            assert_eq!(shown(host.app()), 48);
            for (typed, mods, expected) in [
                ("+", shift(), 56),
                ("=", Mods::default(), 64),
                ("=", Mods::default(), 64),
                ("-", Mods::default(), 56),
            ] {
                press(&mut host, Key::Text(typed.to_owned()), mods);
                assert_eq!(shown(host.app()), expected, "{typed}");
                assert_notice(&host, expected);
            }
            assert!(host.run_until(PATIENCE, |_| saved_size("list_thumbnail_size") == Some(56)));

            key(&mut host, '0');
            assert!(host.run_until(PATIENCE, |_| saved_size("list_thumbnail_size").is_none()));
            assert_eq!(folder_saved(folder.path()), None);
        },
    );
}

#[test]
fn text_zoom_scales_a_chosen_size_and_thumbnail_zoom_leaves_the_text() {
    hosted_with(
        MODULE,
        "list",
        "remember_folder_views = false\nlist_thumbnail_size = 32\n".to_owned(),
        "text_zoom_scales_a_chosen_size_and_thumbnail_zoom_leaves_the_text",
        |mut host| {
            let folder = fixture();
            open(&mut host, LIST, folder.path());
            assert_zooms_scale_rows(&mut host, |app| {
                let chosen = app.list.size.chosen;
                (
                    icon_points(&app.look, chosen),
                    row_height(&app.look, chosen),
                    shown(app),
                )
            });
        },
    );
}

#[test]
fn zooming_the_list_keeps_a_visible_cursor_in_view() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "zooming_the_list_keeps_a_visible_cursor_in_view",
        |mut host| {
            let folder = long_folder(60);
            open_long(&mut host, folder.path());
            press(&mut host, Key::PageDown, Mods::default());
            let cursor_shown = |host: &Offscreen| {
                let pane = &host.app().list.single.pane;
                let cursor = pane.collection().selection.cursor_index(pane.source());
                cursor.is_some_and(|index| pane.collection().visible_range().contains(&index))
            };
            assert!(cursor_shown(&host));
            for _ in 0..11 {
                key(&mut host, '=');
            }
            assert_eq!(shown(host.app()), 64);
            assert!(cursor_shown(&host));
        },
    );
}

#[test]
fn a_click_after_zooming_a_long_list_selects_the_row_under_it() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "a_click_after_zooming_a_long_list_selects_the_row_under_it",
        |mut host| {
            let folder = long_folder(120);
            open_long(&mut host, folder.path());
            assert_clicks_land_after_zooming(&mut host);
        },
    );
}

#[test]
fn back_to_a_folder_of_another_list_size_restores_its_selection_and_scroll() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "back_to_a_folder_of_another_list_size_restores_its_selection_and_scroll",
        |mut host| assert_back_restores(&mut host, |app| &app.list.single.pane),
    );
}
