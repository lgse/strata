// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::Location;

use super::{chosen, icon_points, row_height, shown};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture,
        sizes::{
            assert_clicks_land_after_zooming, assert_notice, assert_zooms_scale_rows, ctrl_alt,
            ctrl_shift, long_folder, saved_size,
        },
        view::{hosted_with, idle, press, shift, wheel_held},
    },
};

const MODULE: &str = "columns::size::tests";

fn open(host: &mut Offscreen, folder: &std::path::Path) {
    host.app().open(Location::local(folder));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_snapshot(0)
            .is_some_and(|column| !column.loading)
    }));
    idle(host);
}

#[test]
fn columns_share_one_saved_size_across_folders_and_windows() {
    hosted_with(
        MODULE,
        "columns",
        "remember_folder_views = true\ntenxer_mode = true\n".to_owned(),
        "columns_share_one_saved_size_across_folders_and_windows",
        |mut host| {
            let mut other = Offscreen::new(host.ui(), shell::share_settings(host.app()));
            let folder = fixture();
            open(&mut host, folder.path());
            let unzoomed = shown(host.app());

            for (key, mods, expected) in [
                (Key::Command('='), ctrl_alt(), 18),
                (Key::Command('='), ctrl_alt(), 20),
                (Key::Command('-'), ctrl_alt(), 18),
                (Key::Text("+".into()), shift(), 20),
                (Key::Text("=".into()), Mods::default(), 24),
                (Key::Text("=".into()), Mods::default(), 28),
                (Key::Text("-".into()), Mods::default(), 24),
            ] {
                press(&mut host, key, mods);
                assert_eq!(shown(host.app()), expected);
                assert_notice(&host, expected);
            }
            wheel_held(&mut host, 120.0, ctrl_shift());
            assert_eq!(shown(host.app()), 28);
            assert!(
                host.run_until(PATIENCE, |_| saved_size("columns_thumbnail_size")
                    == Some(28))
            );
            assert!(other.run_until(PATIENCE, |h| shown(h.app()) == 28));

            open(&mut host, &folder.path().join("documents"));
            assert_eq!(shown(host.app()), 28, "every folder shares the size");

            press(&mut host, Key::Command('0'), ctrl_alt());
            assert_eq!(shown(host.app()), unzoomed);
            assert_notice(&host, unzoomed);
            assert!(host.run_until(PATIENCE, |_| saved_size("columns_thumbnail_size").is_none()));
        },
    );
}

#[test]
fn text_zoom_scales_a_chosen_size_and_thumbnail_zoom_leaves_the_text() {
    hosted_with(
        MODULE,
        "columns",
        "remember_folder_views = false\ncolumns_thumbnail_size = 32\n".to_owned(),
        "text_zoom_scales_a_chosen_size_and_thumbnail_zoom_leaves_the_text",
        |mut host| {
            let folder = fixture();
            open(&mut host, folder.path());
            assert_zooms_scale_rows(&mut host, |app| {
                let chosen = chosen(app);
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
fn a_click_after_zooming_a_long_column_selects_the_row_under_it() {
    hosted_with(
        MODULE,
        "columns",
        String::new(),
        "a_click_after_zooming_a_long_column_selects_the_row_under_it",
        |mut host| {
            let folder = long_folder(120);
            open(&mut host, folder.path());
            assert_clicks_land_after_zooming(&mut host);
        },
    );
}
