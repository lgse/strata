// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::settings::{
    folder_views::{FolderViews, key_for_location},
    folder_views_path,
};

use crate::{
    App, folder_views,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, hosted_after, send_key,
        view::{Shape, all, hosted_with, idle, open, press, shift, text, wheel_held},
    },
    transfer,
};

const MODULE: &str = "icons::size::tests";

const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};

fn ctrl_alt() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        alt: true,
        ..Mods::default()
    }
}

/// Ctrl+Alt with `key`, as Rune's window host sends a chord with Ctrl held.
fn chord(host: &mut Offscreen, key: char) {
    press(host, Key::Command(key), ctrl_alt());
}

/// One notch of Ctrl+Shift+wheel over the grid: up is larger.
fn size_wheel(host: &mut Offscreen, up: bool) {
    let held = Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Mods::default()
    };
    wheel_held(host, if up { 120.0 } else { -120.0 }, held);
}

fn size(host: &Offscreen) -> f32 {
    host.app().icons.size
}

/// The default as this process holds it, saved or not.
fn default_in_memory(host: &mut Offscreen) -> i32 {
    shell::saved(&mut host.runtime().state)
        .preferences()
        .icons_thumbnail_size
}

fn saved_size() -> Option<i64> {
    let file = strata_core::storage::config_directory().join("settings.toml");
    let text = std::fs::read_to_string(file).ok()?;
    let table: toml::Table = text.parse().ok()?;
    table.get("icons_thumbnail_size")?.as_integer()
}

fn wait_saved(host: &mut Offscreen, size: i64) {
    let saved = host.run_until(PATIENCE, |_| saved_size() == Some(size));
    assert!(saved, "settings.toml holds {:?}, not {size}", saved_size());
}

fn opened(host: &mut Offscreen, folder: &Path) {
    open(host, ICONS, folder);
}

#[test]
fn the_window_keys_step_and_reset_the_saved_size() {
    let name = "the_window_keys_step_and_reset_the_saved_size";
    let saved = "remember_folder_views = false\nicons_thumbnail_size = 96\n".to_owned();
    hosted_with(MODULE, "icons", saved, name, |mut host| {
        let folder = fixture();
        opened(&mut host, folder.path());
        assert_eq!(size(&host), 96.0, "the saved size");

        chord(&mut host, '=');
        assert_eq!(size(&host), 112.0, "a step larger");
        chord(&mut host, '-');
        chord(&mut host, '-');
        assert_eq!(size(&host), 80.0, "two steps smaller");
        wait_saved(&mut host, 80);

        chord(&mut host, '0');
        assert_eq!(size(&host), 64.0, "reset");
        wait_saved(&mut host, 64);
    });
}

/// Ctrl+Shift+wheel over the grid steps the size as the keys do.
#[test]
fn ctrl_shift_wheel_steps_the_size() {
    let name = "ctrl_shift_wheel_steps_the_size";
    let saved = "remember_folder_views = false\nicons_thumbnail_size = 64\n".to_owned();
    hosted_with(MODULE, "icons", saved, name, |mut host| {
        let folder = fixture();
        opened(&mut host, folder.path());

        size_wheel(&mut host, true);
        assert_eq!(size(&host), 72.0, "a notch up");
        size_wheel(&mut host, false);
        size_wheel(&mut host, false);
        assert_eq!(size(&host), 56.0, "two notches down");
        wait_saved(&mut host, 56);
    });
}

#[test]
fn a_remembered_folder_keeps_its_own_size() {
    let name = "a_remembered_folder_keeps_its_own_size";
    let saved = "remember_folder_views = true\nicons_thumbnail_size = 96\n".to_owned();
    hosted_with(MODULE, "icons", saved, name, |mut host| {
        let folder = fixture();
        opened(&mut host, folder.path());

        chord(&mut host, '=');
        chord(&mut host, '=');
        assert_eq!(size(&host), 128.0, "two steps larger");
        assert_eq!(
            default_in_memory(&mut host),
            96,
            "the default after the steps"
        );
        wait_folder_saved(&mut host, folder.path(), Some(128));
        chord(&mut host, '0');
        assert_eq!(size(&host), 96.0, "reset to the default");
        wait_folder_saved(&mut host, folder.path(), None);

        chord(&mut host, '=');
        opened(&mut host, &folder.path().join("documents"));
        assert_eq!(size(&host), 96.0, "another folder");
        opened(&mut host, folder.path());
        assert_eq!(size(&host), 112.0, "the folder's own size again");
        wait_folder_saved(&mut host, folder.path(), Some(112));
        assert_eq!(default_in_memory(&mut host), 96, "the default");
        assert_eq!(saved_size(), Some(96), "the default saved");
    });
}

#[test]
fn a_saved_folder_size_is_shown_from_start_and_followed() {
    let name = "a_saved_folder_size_is_shown_from_start_and_followed";
    hosted_after(
        MODULE,
        name,
        || {
            seed_settings("remember_folder_views = true\nicons_thumbnail_size = 64\n");
            std::fs::create_dir_all(shown().join("inner")).expect("folder");
            seed_folder_size(&shown(), 160);
        },
        |mut host| {
            opened(&mut host, &shown());
            assert_eq!(size(&host), 160.0, "the size saved before start-up");

            seed_folder_size(&shown(), 200);
            let followed = host.run_until(PATIENCE, |host| size(host) == 200.0);
            assert!(followed, "another process's size at {}", size(&host));
        },
    );
}

fn shown() -> PathBuf {
    strata_core::storage::config_directory().join("shown")
}

fn seed_settings(more: &str) {
    let file = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
    let saved =
        format!("mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"icons\"\n{more}");
    std::fs::write(file, saved).expect("settings");
}

/// Writes `folder-views.toml` as another Strata process saves it.
fn seed_folder_size(folder: &Path, size: i32) {
    let key = key_for_location(&Location::local(folder)).expect("a key");
    let mut views = FolderViews::default();
    views.update(&key, |view| view.icons_size = Some(size));
    let path = folder_views_path();
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("config folder");
    std::fs::write(path, views.to_toml().expect("toml")).expect("folder views");
}

/// The size `folder-views.toml` holds for `folder`.
fn folder_saved(folder: &Path) -> Option<Option<i32>> {
    let text = std::fs::read_to_string(folder_views_path()).ok()?;
    let (views, _) = FolderViews::parse(&text).ok()?;
    let key = key_for_location(&Location::local(folder))?;
    Some(views.view(&key).icons_size)
}

fn wait_folder_saved(host: &mut Offscreen, folder: &Path, size: Option<i32>) {
    let saved = host.run_until(PATIENCE, |_| folder_saved(folder) == Some(size));
    assert!(saved, "folder-views.toml holds {:?}", folder_saved(folder));
}

#[test]
fn follow_folder_size_change_requests_repaint_on_next_poll() {
    let name = "follow_folder_size_change_requests_repaint_on_next_poll";
    let saved = "remember_folder_views = true\nicons_thumbnail_size = 64\n".to_owned();
    hosted_with(MODULE, "icons", saved, name, |mut host| {
        let folder = fixture();
        opened(&mut host, folder.path());

        chord(&mut host, '=');
        assert_eq!(size(&host), 72.0);
        while host.turn() {
            host.runtime().settle_all();
        }

        let mut tx = Tx::default();
        folder_views::forget_all(host.app_mut(), &mut tx);
        let clock = host.runtime().clock;
        assert!(
            shell::poll(host.app_mut(), clock, &mut tx),
            "clearing folder views must request a view rebuild on the next poll"
        );
        assert_eq!(size(&host), 64.0, "size followed the cleared folder views");

        shell::saved(host.app_mut()).change(|settings| settings.icons_thumbnail_size = 96);
        assert!(
            shell::poll(host.app_mut(), clock, &mut tx),
            "changing the default size must request a view rebuild on the next poll"
        );
        assert_eq!(size(&host), 96.0, "size followed the updated default");
    });
}

fn status_notice_texts(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    all(&tree, &|node| {
        node["role"] == "status"
            && node["key"]
                .as_str()
                .is_some_and(|key| key.starts_with("dock-notice-"))
    })
    .into_iter()
    .map(|node| text(node, "name"))
    .collect()
}

fn assert_thumbnail_size_notice(host: &Offscreen, expected_px: i32, context: &str) {
    let expected = format!("Thumbnail size: {expected_px}px");
    let notices = transfer::dock_notices(host.app());
    assert_eq!(notices.len(), 1, "{context}: expected single notice");
    let notice = &notices[0];
    assert_eq!(notice.text, expected, "{context}");
    assert!(!notice.check, "{context}: status notice has no check icon");
    assert!(
        (notice.shown_for - 1.2).abs() < 1e-6,
        "{context}: shown_for {}",
        notice.shown_for
    );
    assert_eq!(status_notice_texts(host), vec![expected], "{context}");
}

fn send_chord(host: &mut Offscreen, key: char) {
    send_key(
        host,
        KeyEvent {
            key: Key::Command(key),
            mods: ctrl_alt(),
        },
    );
    host.step_virtual(0.0);
}

#[test]
fn thumbnail_size_shortcuts_and_wheel_show_replacing_status_notice_including_clamp() {
    let name = "thumbnail_size_shortcuts_and_wheel_show_replacing_status_notice_including_clamp";
    let saved = "remember_folder_views = false\nicons_thumbnail_size = 224\n".to_owned();
    hosted_with(MODULE, "icons", saved, name, |mut host| {
        let folder = fixture();
        opened(&mut host, folder.path());
        host.step_virtual(0.0);
        assert!(transfer::dock_notices(host.app()).is_empty());

        // Step to max, clamp at max, step down, and reset: each emits one replacing status notice.
        for (key, expected) in [('=', 256), ('=', 256), ('-', 224), ('0', 64)] {
            send_chord(&mut host, key);
            assert_eq!(size(&host), expected as f32, "Ctrl+Alt+{key}");
            assert_thumbnail_size_notice(&host, expected, &format!("Ctrl+Alt+{key}"));
        }

        // Ctrl+Shift+wheel steps and replaces the notice on rapid repeat.
        size_wheel(&mut host, true);
        host.step_virtual(0.0);
        assert_eq!(size(&host), 72.0);
        assert_thumbnail_size_notice(&host, 72, "Ctrl+Shift+wheel up");

        size_wheel(&mut host, false);
        size_wheel(&mut host, false);
        host.step_virtual(0.0);
        assert_eq!(size(&host), 56.0);
        assert_thumbnail_size_notice(&host, 56, "Ctrl+Shift+wheel down twice");

        // Expire the wheel notice, change preference silently to min (32 px), then clamp at min.
        host.step_virtual(1.3);
        assert!(
            transfer::dock_notices(host.app()).is_empty(),
            "wheel notice should expire after 1.2 s"
        );

        host.runtime().update(|app, _| {
            shell::saved(app).change(|settings| settings.icons_thumbnail_size = 32);
        });
        host.step_virtual(0.0);
        assert_eq!(size(&host), 32.0, "settings update followed to 32 px");
        assert!(
            transfer::dock_notices(host.app()).is_empty(),
            "settings change must not emit a dock notice"
        );

        send_chord(&mut host, '-');
        assert_eq!(size(&host), 32.0, "clamped at min");
        assert_thumbnail_size_notice(&host, 32, "clamped at min Ctrl+Alt+-");

        // Notice stays alive before 1.2 s and expires once 1.2 s elapses.
        host.step_virtual(1.1);
        assert_eq!(transfer::dock_notices(host.app()).len(), 1);
        host.step_virtual(0.2);
        assert!(
            transfer::dock_notices(host.app()).is_empty(),
            "status notice should expire after 1.2 s"
        );
    });
}

#[test]
fn tenxer_thumbnail_size_keys_show_replacing_status_notice() {
    let name = "tenxer_thumbnail_size_keys_show_replacing_status_notice";
    let saved =
        "tenxer_mode = true\nremember_folder_views = false\nicons_thumbnail_size = 64\n".to_owned();
    hosted_with(MODULE, "icons", saved, name, |mut host| {
        let folder = fixture();
        opened(&mut host, folder.path());
        host.step_virtual(0.0);
        assert!(transfer::dock_notices(host.app()).is_empty());

        for (key, mods, expected, label) in [
            (Key::Text("+".into()), shift(), 72, "10xer +"),
            (Key::Text("=".into()), Mods::default(), 80, "10xer ="),
            (Key::Text("-".into()), Mods::default(), 72, "10xer -"),
            (Key::Command('0'), ctrl_alt(), 64, "10xer Ctrl+Alt+0"),
        ] {
            send_key(&mut host, KeyEvent { key, mods });
            host.step_virtual(0.0);
            assert_eq!(size(&host), expected as f32, "{label}");
            assert_thumbnail_size_notice(&host, expected, label);
        }
    });
}

#[test]
fn popover_slider_drag_and_actions_stay_silent() {
    let name = "popover_slider_drag_and_actions_stay_silent";
    let saved = "remember_folder_views = true\nicons_thumbnail_size = 64\n".to_owned();
    hosted_with(MODULE, "icons", saved, name, |mut host| {
        let folder = fixture();
        opened(&mut host, folder.path());
        host.step_virtual(0.0);
        assert!(transfer::dock_notices(host.app()).is_empty());

        host.runtime()
            .update(|_: &mut App, tx: &mut Tx| tx.focus("icons-thumbnail-size", true));
        idle(&mut host);
        press(&mut host, Key::Enter, Mods::default());
        let opened_popover = host.run_until(PATIENCE, |host| {
            let tree = host.tree();
            !all(&tree, &|node| node["key"] == "icons-thumbnail-slider").is_empty()
        });
        assert!(opened_popover, "Thumbnail size popover should open");

        // Drag the slider thumb rightward across the track.
        let bounds = {
            let tree = host.tree();
            let slider = all(&tree, &|node| node["key"] == "icons-thumbnail-slider");
            let b = &slider.first().expect("thumbnail slider")["bounds"];
            (
                b[0].as_f64().expect("x") as f32,
                b[1].as_f64().expect("y") as f32,
                b[2].as_f64().expect("w") as f32,
                b[3].as_f64().expect("h") as f32,
            )
        };
        let cy = bounds.1 + bounds.3 / 2.0;
        let start_x = bounds.0 + bounds.2 * 0.2;
        let end_x = bounds.0 + bounds.2 * 0.75;
        host.runtime().pointer_move(start_x, cy);
        host.runtime().pointer_down(start_x, cy);
        host.runtime().pointer_move(end_x, cy);
        host.runtime().pointer_up(end_x, cy);
        idle(&mut host);

        assert!(
            size(&host) > 64.0,
            "dragging popover slider should resize tiles (got {})",
            size(&host)
        );
        assert!(
            transfer::dock_notices(host.app()).is_empty(),
            "popover slider drag must not emit a dock notice"
        );

        // Resetting to default via the popover action also stays silent.
        host.runtime()
            .update(|_: &mut App, tx: &mut Tx| tx.focus("icons-thumbnail-reset", true));
        idle(&mut host);
        press(&mut host, Key::Enter, Mods::default());
        assert_eq!(size(&host), 64.0, "popover Reset to default size");
        assert!(
            transfer::dock_notices(host.app()).is_empty(),
            "popover Reset action must not emit a dock notice"
        );
    });
}
