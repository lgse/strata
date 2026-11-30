// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};
use strata_kit::look::{Look, LookParams};

use super::{ICONS, MODULE, ctrl, settings_file};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, send_key,
        view::{all, field, hosted_with, idle, open, open_menu, press, right_click, text},
    },
    transfer,
};

fn status_notice_texts(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    all(&tree, &|node| {
        node["role"] == "status"
            && node["key"]
                .as_str()
                .is_some_and(|key| key.starts_with("dock-notice-"))
    })
    .into_iter()
    .map(|node| text(node, "name").to_owned())
    .collect()
}

fn assert_text_size_notice(host: &Offscreen, expected_px: u16, context: &str) {
    let expected = format!("Text size: {expected_px}px");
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

/// The size `settings.toml` holds, once the window has written it.
fn saved_size() -> Option<i64> {
    let saved = std::fs::read_to_string(settings_file()).ok()?;
    saved
        .parse::<toml::Table>()
        .ok()?
        .get("text_size")?
        .as_integer()
}

/// The interface's type size the look draws at `size` px.
fn drawn_at(size: u16) -> f32 {
    let params = LookParams {
        text_size: size,
        ..LookParams::default()
    };
    Look::fallback(true).with_params(&params).kit.ty.ui.size
}

/// Presses `key` with Ctrl, and waits for `size` to be saved and drawn.
fn step(host: &mut Offscreen, key: char, size: u16) {
    press(host, Key::Command(key), ctrl());
    let saved = host.run_until(PATIENCE, |_| saved_size() == Some(i64::from(size)));
    assert!(saved, "Ctrl+{key} to save {size}: {:?}", saved_size());
    assert_eq!(host.app().look.kit.ty.ui.size, drawn_at(size), "Ctrl+{key}");
}

#[test]
fn the_text_size_keys_step_the_saved_size_and_the_look_follows() {
    hosted_with(
        MODULE,
        "columns",
        "text_size = 47\n".to_owned(),
        "text_size::the_text_size_keys_step_the_saved_size_and_the_look_follows",
        |mut host| {
            assert_eq!(host.app().look.kit.ty.ui.size, drawn_at(47));
            assert_ne!(drawn_at(47), drawn_at(13));

            for (key, size) in [('=', 48), ('+', 48), ('-', 47), ('0', 13)] {
                step(&mut host, key, size);
            }
        },
    );
}

#[test]
fn text_size_shortcuts_show_replacing_status_notice_including_clamp_while_settings_stays_silent() {
    hosted_with(
        MODULE,
        "columns",
        "text_size = 47\n".to_owned(),
        "text_size::text_size_shortcuts_show_replacing_status_notice_including_clamp_while_settings_stays_silent",
        |mut host| {
            host.step_virtual(0.0);
            assert!(transfer::dock_notices(host.app()).is_empty());

            // Step to max, clamp at max, step down, and reset: each emits a single status notice.
            for (key, expected) in [('=', 48), ('+', 48), ('-', 47), ('0', 13)] {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Command(key),
                        mods: ctrl(),
                    },
                );
                host.step_virtual(0.0);
                assert_text_size_notice(&host, expected, &format!("Ctrl+{key}"));
            }

            // Rapid repeat replaces rather than stacking, and clamping at min still shows notice.
            host.runtime().update(|app, _| {
                shell::saved(app)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(8));
                shell::follow_look(app);
            });
            host.step_virtual(0.0);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('-'),
                    mods: ctrl(),
                },
            );
            host.step_virtual(0.0);
            assert_text_size_notice(&host, 8, "clamped at min Ctrl+-");

            // Notice stays alive before 1.2 s and expires once 1.2 s elapses.
            host.step_virtual(1.1);
            assert_eq!(transfer::dock_notices(host.app()).len(), 1);
            host.step_virtual(0.2);
            assert!(
                transfer::dock_notices(host.app()).is_empty(),
                "status notice should expire after 1.2 s"
            );

            // Changing text size via the Settings dialog stays silent (no dock notice).
            crate::settings_dialog::tests::click(&mut host, "header-settings");
            crate::settings_dialog::tests::click(&mut host, "settings-nav-theme");
            host.runtime()
                .update(|_, tx| tx.focus("settings-text-size-input", true));
            idle(&mut host);
            press(&mut host, Key::Up, Mods::default());
            idle(&mut host);
            assert_eq!(shell::preferences(host.app()).text_size.root_font_px(), 9);
            assert!(
                transfer::dock_notices(host.app()).is_empty(),
                "Settings text size change must not emit a dock notice"
            );
        },
    );
}

#[test]
fn ctrl_equal_and_ctrl_alt_equal_each_change_only_their_own_size() {
    hosted_with(
        MODULE,
        "icons",
        String::new(),
        "text_size::ctrl_equal_and_ctrl_alt_equal_each_change_only_their_own_size",
        |mut host| {
            let folder = fixture();
            open(&mut host, ICONS, folder.path());
            let tiles = crate::icons::size::shown(host.app());
            let text = shell::preferences(host.app()).text_size;

            let ctrl_alt = Mods {
                alt: true,
                ..ctrl()
            };
            press(&mut host, Key::Command('='), ctrl_alt);
            assert!(crate::icons::size::shown(host.app()) > tiles, "Ctrl+Alt+=");
            assert_eq!(shell::preferences(host.app()).text_size, text, "Ctrl+Alt+=");

            let tiles = crate::icons::size::shown(host.app());
            press(&mut host, Key::Command('='), ctrl());
            assert_eq!(crate::icons::size::shown(host.app()), tiles, "Ctrl+=");
            assert_eq!(
                shell::preferences(host.app()).text_size,
                text.stepped(1),
                "Ctrl+="
            );
        },
    );
}

#[test]
fn the_text_size_keys_work_while_a_rename_is_open() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "text_size::the_text_size_keys_work_while_a_rename_is_open",
        |mut host| {
            let folder = fixture();
            open(&mut host, super::LIST, folder.path());
            press(&mut host, Key::End, Mods::default());
            press(&mut host, Key::Function(2), Mods::default());
            let opened = host.run_until(PATIENCE, |host| field(host).is_some());
            assert!(opened, "the rename editor");
            let editing = field(&host);

            step(&mut host, '=', 14);
            assert_eq!(field(&host), editing, "the editor after Ctrl+=");
        },
    );
}

#[test]
fn the_text_size_keys_work_while_a_menu_is_open() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "text_size::the_text_size_keys_work_while_a_menu_is_open",
        |mut host| {
            let folder = fixture();
            open(&mut host, super::LIST, folder.path());
            let menu = right_click(&mut host, super::LIST, "readme.md");
            assert_eq!(menu.as_deref(), Some("readme.md"), "the context menu");

            step(&mut host, '=', 14);
            assert_eq!(open_menu(&host), menu, "the menu after Ctrl+=");
        },
    );
}
