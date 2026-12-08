// SPDX-License-Identifier: MIT

use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::storage::writer;
use strata_desktop::settings::settings_path;
use strata_kit::{fonts::FAMILY, typography::font_choices};

use super::*;
use crate::{
    commands::Holds,
    host::offscreen::Offscreen,
    interface_font,
    settings_dialog::{
        SettingsDialog,
        tests::{click, click_at, has_state, press, type_text},
    },
    shell,
    slots::Part,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, hosted, in_own_process,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::font_picker::tests";

fn is_mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn open_font_picker(host: &mut Offscreen) {
    click(host, TOGGLE_KEY);
    assert!(host.run_until(PATIENCE, |h| {
        h.app().settings_dialog.font_picker.is_loaded()
    }));
    idle(host);
}

fn option_names(tree: &Value) -> Vec<String> {
    view::all(tree, &|n| {
        n["role"] == "list-box-option"
            && n["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("settings-choice-interface-font-opt-"))
    })
    .into_iter()
    .map(|n| view::text(n, "name").to_owned())
    .collect()
}

#[test]
fn build_and_filter_options_sorts_dedups_and_keeps_uninstalled_custom_font() {
    let installed = font_choices(
        [
            "Noto Sans",
            "DejaVu Serif",
            "dejavu serif",
            "Fira Sans",
            "Cantarell",
            "IBM Plex Sans",
        ]
        .map(str::to_owned),
    );
    let with_missing = build_options(&installed, Some("Legacy Custom Font"));
    assert_eq!(
        with_missing,
        vec![
            None,
            Some("Cantarell".into()),
            Some("DejaVu Serif".into()),
            Some("Fira Sans".into()),
            Some("IBM Plex Sans".into()),
            Some("Legacy Custom Font".into()),
            Some("Noto Sans".into()),
        ]
    );
    assert_eq!(
        build_options(&installed, Some("fira sans")).len(),
        installed.len() + 1
    );
    assert_eq!(
        filter_options(&with_missing, "  SANS ", "Default"),
        vec![
            Some("Fira Sans".into()),
            Some("IBM Plex Sans".into()),
            Some("Noto Sans".into())
        ]
    );
    assert_eq!(filter_options(&with_missing, "def", "Default"), vec![None]);
    assert!(filter_options(&with_missing, "zzznomatch", "Default").is_empty());
}

#[test]
fn font_picker_caches_filters_handles_ime_escape_scroll_wrap_and_outside_click() {
    hosted(
        MODULE,
        "font_picker_caches_filters_handles_ime_escape_scroll_wrap_and_outside_click",
        |mut host| {
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");
            let calls = Arc::new(AtomicUsize::new(0));
            let counter = Arc::clone(&calls);
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.interface_font = Some("Legacy Custom Font".into()));
                shell::follow_look_tx(app, tx);
                app.settings_dialog
                    .font_picker
                    .set_loader(Arc::new(move || {
                        counter.fetch_add(1, Ordering::SeqCst);
                        (0..120).map(|i| format!("Family {i:03}")).collect()
                    }));
            });
            idle(&mut host);

            open_font_picker(&mut host);
            assert!(
                calls.load(Ordering::SeqCst) == 1
                    && SettingsDialog::keyboard(host.app()) == Some(Holds::Popover)
                    && host.app().settings_dialog.font_picker.has_focused_field()
                    && host.app().settings_dialog.font_picker.bar.overflows()
            );

            // IME preedit blocks Enter and Escape.
            host.runtime()
                .ime(rune::Ime::Preedit("ふ".into(), Some((0, 3)), Vec::new()));
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.font_picker.is_open());
            host.runtime()
                .ime(rune::Ime::Preedit(String::new(), None, Vec::new()));
            idle(&mut host);

            // Filter empty state; Escape closes only popover and refocuses trigger.
            type_text(&mut host, "zzz");
            assert!(is_mounted(&host, EMPTY_KEY) && !is_mounted(&host, SCROLL_KEY));
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !host.app().settings_dialog.font_picker.is_open()
                    && host.app().settings_dialog.is_open()
                    && SettingsDialog::keyboard(host.app()) == Some(Holds::Modal { field: false })
                    && view::all(&host.tree(), &|n| n["key"] == TOGGLE_KEY
                        && has_state(n, "focused"))
                    .len()
                        == 1
            );

            // Reopen reuses cache & clears query; Up wraps to last item & scrolls; Enter selects.
            click(&mut host, TOGGLE_KEY);
            idle(&mut host);
            assert!(
                calls.load(Ordering::SeqCst) == 1
                    && host.app().settings_dialog.font_picker.query.text.is_empty()
            );
            press(&mut host, Key::Up, Mods::default());
            assert!(host.app().settings_dialog.font_picker.bar.pos().offset[1] > 0.0);
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                shell::preferences(host.app()).interface_font.as_deref(),
                Some("Family 119")
            );

            // Pointer click selects option; outside click dismisses popover keeping Settings open.
            click(&mut host, TOGGLE_KEY);
            idle(&mut host);
            type_text(&mut host, "Family 002");
            click(&mut host, &option_key(0));
            assert_eq!(
                shell::preferences(host.app()).interface_font.as_deref(),
                Some("Family 002")
            );

            click(&mut host, TOGGLE_KEY);
            idle(&mut host);
            click_at(&mut host, 200.0, 200.0);
            assert!(
                !host.app().settings_dialog.font_picker.is_open()
                    && host.app().settings_dialog.is_open()
            );
        },
    );
}

#[test]
fn keyboard_selection_preserves_monospace_removes_default_from_toml_and_syncs_windows() {
    in_own_process(
        &format!(
            "{MODULE}::keyboard_selection_preserves_monospace_removes_default_from_toml_and_syncs_windows"
        ),
        &[],
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"azure-glow\"\ninterface_font = \"Glyphs Only\"\n",
            )
            .unwrap();
            interface_font::set_usable("Glyphs Only", false);
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            // A saved family that cannot draw text stays saved but never replaces the bundled font.
            for host in [&first, &second] {
                assert_eq!(
                    (
                        shell::preferences(host.app()).interface_font.as_deref(),
                        host.app().look.font.as_ref()
                    ),
                    (Some("Glyphs Only"), None)
                );
            }
            first.runtime().update(|app, _| {
                app.settings_dialog.font_picker.set_loader(Arc::new(|| {
                    [
                        "Cantarell",
                        "DejaVu Serif",
                        "Fira Sans",
                        "IBM Plex Sans",
                        "Noto Sans",
                    ]
                    .map(str::to_owned)
                    .to_vec()
                }));
            });
            idle(&mut first);

            click(&mut first, "header-settings");
            click(&mut first, "settings-nav-theme");
            open_font_picker(&mut first);
            type_text(&mut first, "sans");
            assert_eq!(
                option_names(&first.tree()),
                vec!["Fira Sans", "IBM Plex Sans", "Noto Sans"]
            );

            press(&mut first, Key::Down, Mods::default());
            press(&mut first, Key::Tab, Mods::default());
            press(
                &mut first,
                Key::Tab,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            assert_eq!(first.app().settings_dialog.font_picker.active, Some(1));
            press(&mut first, Key::Enter, Mods::default());

            let font = first.app().look.font.as_ref().unwrap();
            assert!(
                shell::preferences(first.app()).interface_font.as_deref() == Some("IBM Plex Sans")
                    && font.ui.contains("IBM Plex Sans")
                    && font.mono == FAMILY
            );
            assert!(second.run_until(PATIENCE, |h| {
                shell::preferences(h.app()).interface_font.as_deref() == Some("IBM Plex Sans")
                    && h.app()
                        .look
                        .font
                        .as_ref()
                        .is_some_and(|f| f.ui.contains("IBM Plex Sans") && f.mono == FAMILY)
            }));
            writer::settle();
            assert!(
                fs::read_to_string(settings_path())
                    .unwrap()
                    .contains("interface_font = \"IBM Plex Sans\"")
            );

            // Choosing Default clears preference across windows and removes interface_font from settings.toml.
            click(&mut first, TOGGLE_KEY);
            idle(&mut first);
            type_text(&mut first, "default");
            press(&mut first, Key::Enter, Mods::default());
            assert_eq!(
                (
                    shell::preferences(first.app()).interface_font.as_deref(),
                    first.app().look.font.as_ref()
                ),
                (None, None)
            );
            assert!(second.run_until(PATIENCE, |h| {
                shell::preferences(h.app()).interface_font.is_none() && h.app().look.font.is_none()
            }));
            writer::settle();
            assert!(
                !fs::read_to_string(settings_path())
                    .unwrap()
                    .contains("interface_font")
            );
        },
    );
}
