// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};
use strata_kit::look::{Look, LookParams};

use super::{LIST, MODULE, ctrl, focus, settings_file};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, send_key,
        view::{all, field, hosted_with, idle, open, open_menu, press, right_click, text},
    },
    transfer,
};

fn assert_text_size_notice(host: &Offscreen, expected_px: u16, context: &str) {
    let expected = format!("Text size: {expected_px}px");
    let notices = transfer::dock_notices(host.app());
    assert_eq!(notices.len(), 1, "{context}: single notice");
    assert_eq!(notices[0].text, expected, "{context}");
    assert!(!notices[0].check, "{context}");
    assert!((notices[0].shown_for - 1.2).abs() < 1e-6, "{context}");
    let tree = host.tree();
    let texts: Vec<_> = all(&tree, &|node| {
        node["role"] == "status"
            && node["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("dock-notice-"))
    })
    .into_iter()
    .map(|node| text(node, "name"))
    .collect();
    assert_eq!(texts, vec![expected], "{context}");
}

fn saved_size() -> Option<i64> {
    std::fs::read_to_string(settings_file())
        .ok()?
        .parse::<toml::Table>()
        .ok()?
        .get("text_size")?
        .as_integer()
}

fn drawn_at(size: u16) -> f32 {
    let params = LookParams {
        text_size: size,
        ..LookParams::default()
    };
    Look::fallback(true).with_params(&params).kit.ty.ui.size
}

fn step_and_verify_saved(host: &mut Offscreen, key: char, size: u16) {
    press(host, Key::Command(key), ctrl());
    assert!(
        host.run_until(PATIENCE, |_| saved_size() == Some(i64::from(size))),
        "Ctrl+{key} to save {size}: {:?}",
        saved_size()
    );
    assert_eq!(host.app().look.kit.ty.ui.size, drawn_at(size), "Ctrl+{key}");
}

#[test]
fn text_size_shortcuts_step_save_clamp_notice_and_settings_stays_silent() {
    let name = "text_size::text_size_shortcuts_step_save_clamp_notice_and_settings_stays_silent";
    hosted_with(
        MODULE,
        "columns",
        "text_size = 47\n".to_owned(),
        name,
        |mut host| {
            assert_eq!(host.app().look.kit.ty.ui.size, drawn_at(47));
            host.step_virtual(0.0);
            assert!(transfer::dock_notices(host.app()).is_empty());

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
                assert_eq!(host.app().look.kit.ty.ui.size, drawn_at(expected));
                assert!(host.run_until(PATIENCE, |_| saved_size() == Some(i64::from(expected))));
            }

            // Clamping at min still shows a single notice that expires after 1.2s.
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
            assert_text_size_notice(&host, 8, "clamped min");
            host.step_virtual(1.1);
            assert_eq!(transfer::dock_notices(host.app()).len(), 1);
            host.step_virtual(0.2);
            assert!(transfer::dock_notices(host.app()).is_empty());

            // Changing text size via Settings dialog emits no dock notice.
            crate::settings_dialog::tests::click(&mut host, "header-settings");
            crate::settings_dialog::tests::click(&mut host, "settings-nav-theme");
            focus(&mut host, "settings-text-size-input");
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(shell::preferences(host.app()).text_size.root_font_px(), 9);
            assert!(transfer::dock_notices(host.app()).is_empty());
        },
    );
}

#[test]
fn text_size_shortcuts_work_during_rename_menu_and_distinct_from_tile_zoom() {
    let name = "text_size::text_size_shortcuts_work_during_rename_menu_and_distinct_from_tile_zoom";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        open(&mut host, LIST, folder.path());

        // Works while inline rename is active without closing the editor.
        press(&mut host, Key::End, Mods::default());
        press(&mut host, Key::Function(2), Mods::default());
        assert!(host.run_until(PATIENCE, |h| field(h).is_some()));
        let editing = field(&host);
        step_and_verify_saved(&mut host, '=', 14);
        assert_eq!(field(&host), editing);
        press(&mut host, Key::Escape, Mods::default());

        // Works while a context menu is open without closing the menu.
        let menu = right_click(&mut host, LIST, "readme.md");
        assert_eq!(menu.as_deref(), Some("readme.md"));
        step_and_verify_saved(&mut host, '=', 15);
        assert_eq!(open_menu(&host), menu);
        press(&mut host, Key::Escape, Mods::default());

        // In Icons view, Ctrl+Alt+= changes only tiles while Ctrl+= changes only text.
        press(&mut host, Key::Command('2'), ctrl());
        idle(&mut host);
        let tiles = crate::icons::size::shown(host.app());
        let text = shell::preferences(host.app()).text_size;
        let ctrl_alt = Mods {
            alt: true,
            ..ctrl()
        };
        press(&mut host, Key::Command('='), ctrl_alt);
        assert!(crate::icons::size::shown(host.app()) > tiles);
        assert_eq!(shell::preferences(host.app()).text_size, text);

        let tiles = crate::icons::size::shown(host.app());
        press(&mut host, Key::Command('='), ctrl());
        assert_eq!(crate::icons::size::shown(host.app()), tiles);
        assert_eq!(shell::preferences(host.app()).text_size, text.stepped(1));
    });
}
