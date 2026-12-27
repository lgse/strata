// SPDX-License-Identifier: MIT

//! What the views' thumbnail size tests share.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use rune::{Key, Mods};
use strata_core::model::Location;

use super::{
    PATIENCE,
    view::{all, browser_holds, idle, keyed_as_entry, press, text, wheel_held},
};
use crate::{App, host::offscreen::Offscreen, pane::Pane, shell, transfer};

pub(crate) fn ctrl_alt() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        alt: true,
        ..Mods::default()
    }
}

pub(crate) fn ctrl_shift() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Mods::default()
    }
}

/// The size `settings.toml` keeps under `key`.
pub(crate) fn saved_size(key: &str) -> Option<i64> {
    let file = strata_core::storage::config_directory().join("settings.toml");
    let table: toml::Table = std::fs::read_to_string(file).ok()?.parse().ok()?;
    table.get(key)?.as_integer()
}

/// The one notice shown, and read out, says `size`.
pub(crate) fn assert_notice(host: &Offscreen, size: i32) {
    let want = format!("Thumbnail size: {size}px");
    let notices = transfer::dock_notices(host.app());
    assert!(notices.len() == 1 && notices[0].text == want && !notices[0].check);
    let tree = host.tree();
    let read_out: Vec<_> = all(&tree, &|node| {
        node["role"] == "status"
            && node["key"]
                .as_str()
                .is_some_and(|key| key.starts_with("dock-notice-"))
    })
    .into_iter()
    .map(|node| text(node, "name"))
    .collect();
    assert_eq!(read_out, [want]);
}

/// A folder of `count` files, and the folder `inner`.
pub(crate) fn long_folder(count: usize) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("folder");
    std::fs::create_dir(folder.path().join("inner")).expect("inner folder");
    for index in 0..count {
        std::fs::write(folder.path().join(format!("{index:03}.txt")), "x").expect("file");
    }
    folder
}

/// Opens `folder` and waits for its whole listing, drawn or not.
pub(crate) fn open_long(host: &mut Offscreen, folder: &Path) {
    host.app().open(Location::local(folder));
    wait_listed(host, folder);
}

fn wait_listed(host: &mut Offscreen, folder: &Path) {
    let location = Location::local(folder);
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.active_location().as_ref() == Some(&location)
            && browser
                .column_snapshot(0)
                .is_some_and(|column| !column.loading)
    }));
    idle(host);
}

/// Reads the folder being opened while the views draw nothing, so they hear it open and list at once.
fn list_without_a_frame(app: &App) {
    let start = Instant::now();
    while app
        .browser()
        .column_snapshot(0)
        .is_none_or(|column| column.loading)
    {
        assert!(start.elapsed() < PATIENCE, "the folder to list");
        if !glib::MainContext::default().iteration(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Zooms at the end of a long folder, then clicks the row drawn halfway down after each step.
pub(crate) fn assert_clicks_land_after_zooming(host: &mut Offscreen) {
    press(host, Key::End, Mods::default());
    for key in "=======----=0".chars() {
        press(host, Key::Command(key), ctrl_alt());
        let (name, (x, y)) = super::view::middle_entry(host);
        let runtime = host.runtime();
        runtime.pointer_move(x, y);
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
        idle(host);
        assert_eq!(browser_holds(host).0, [name], "after {key}");
    }
}

/// Zooms one folder, visits its `inner` folder of another size, and goes Back.
pub(crate) fn assert_back_restores(host: &mut Offscreen, pane: fn(&App) -> &Pane) {
    let folder = long_folder(120);
    open_long(host, folder.path());
    for _ in 0..4 {
        press(host, Key::Command('='), ctrl_alt());
    }
    for _ in 0..3 {
        press(host, Key::PageDown, Mods::default());
    }
    let place = |host: &Offscreen| {
        let offset = pane(host.app()).collection().scroll_offset();
        (browser_holds(host), offset)
    };
    let left = place(host);
    assert!(left.0.0.len() == 1 && left.1 > 0.0, "{left:?}");

    for lists_before_a_frame in [false, true] {
        open_long(host, &folder.path().join("inner"));
        host.app().browser().back();
        if lists_before_a_frame {
            list_without_a_frame(host.app());
        }
        wait_listed(host, folder.path());
        assert_eq!(place(host), left, "{lists_before_a_frame}");
    }
    let pane = pane(host.app());
    let selection = &pane.collection().selection;
    let cursor = selection.cursor_index(pane.source()).expect("a cursor");
    assert!(selection.len() == 1 && pane.collection().visible_range().contains(&cursor));
}

/// Over rows with 32 point icons, text zoom scales the rows too, by keys and the wheel, and
/// thumbnail zoom leaves the text. `row` reads the drawn icon, the row's height and the size said.
pub(crate) fn assert_zooms_scale_rows(host: &mut Offscreen, row: fn(&App) -> (f32, f32, i32)) {
    let text = |host: &Offscreen| shell::preferences(host.app()).text_size.root_font_px();
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let (icon, height, said) = row(host.app());
    let drawn = drawn_row_height(host);
    assert_eq!((text(host), icon, said), (13, 32.0, 32));
    for _ in 0..12 {
        press(host, Key::Command('='), ctrl);
    }
    wheel_held(host, 40.0, ctrl);
    let (large_icon, large_height, said) = row(host.app());
    assert_eq!((text(host), large_icon, said), (26, 64.0, 32));
    assert_eq!(large_height - height, 32.0);
    assert_eq!(drawn_row_height(host) - drawn, 32.0);

    press(host, Key::Command('='), ctrl_alt());
    assert_eq!((text(host), row(host.app()).0), (26, 72.0));
    assert_notice(host, 36);
    wheel_held(host, 40.0, ctrl_shift());
    assert_eq!((text(host), row(host.app()).0), (26, 80.0));
    assert_notice(host, 40);

    press(host, Key::Command('0'), ctrl);
    let (icon, _, said) = row(host.app());
    assert_eq!((text(host), icon, said), (13, 40.0, 40));
}

/// The height a row is drawn at.
fn drawn_row_height(host: &Offscreen) -> f64 {
    let tree = host.tree();
    let rows = all(&tree, &|node| {
        keyed_as_entry(node) && node["name"] == "readme.md"
    });
    rows[0]["bounds"][3].as_f64().expect("a height")
}

/// Holds the slider `key` and drags it to three quarters of its width.
pub(crate) fn hold_slider(host: &mut Offscreen, key: &str) {
    let tree = host.tree();
    let slider = all(&tree, &|node| node["key"] == key)[0];
    let at = |index: usize| slider["bounds"][index].as_f64().expect("a bound") as f32;
    let (x, y, width) = (at(0), at(1) + at(3) / 2.0, at(2));
    let runtime = host.runtime();
    for part in [0.5, 0.75] {
        runtime.pointer_move(x + width * part, y);
        if part == 0.5 {
            runtime.pointer_down(x + width * part, y);
        }
    }
    idle(host);
}
