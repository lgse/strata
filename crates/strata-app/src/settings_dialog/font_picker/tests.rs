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
use strata_core::{i18n::tr, storage::writer};
use strata_desktop::settings::settings_path;
use strata_kit::{fonts::FAMILY, typography::font_choices};

use super::*;
use crate::{
    commands::Holds,
    host::offscreen::Offscreen,
    settings_dialog::{
        SettingsDialog,
        tests::{click, has_state, press, type_text},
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
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn open_appearance(host: &mut Offscreen) {
    click(host, "header-settings");
    click(host, "settings-nav-theme");
}

fn open_font_picker(host: &mut Offscreen) {
    click(host, TOGGLE_KEY);
    assert!(
        host.run_until(PATIENCE, |h| h
            .app()
            .settings_dialog
            .font_picker
            .is_loaded()),
        "installed font families finish loading off the UI thread"
    );
    idle(host);
}

fn option_names(tree: &Value) -> Vec<String> {
    view::all(tree, &|node| {
        node["role"] == "list-box-option"
            && node["key"]
                .as_str()
                .is_some_and(|key| key.starts_with("settings-choice-interface-font-opt-"))
    })
    .into_iter()
    .map(|node| view::text(node, "name").to_owned())
    .collect()
}

fn focused_keys(tree: &Value) -> Vec<String> {
    view::all(tree, &|node| has_state(node, "focused"))
        .into_iter()
        .filter_map(|node| node["key"].as_str().map(str::to_owned))
        .collect()
}

fn two_window_setup(run: impl FnOnce(Offscreen, Offscreen)) {
    let path = settings_path();
    fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
    fs::write(&path, "mode = \"theme\"\ntheme = \"azure-glow\"\n").expect("write settings");
    let settings = startup::load_settings();
    let ui = UiThread::claim().expect("the UI thread");
    let first = Offscreen::new(ui, settings);
    let second = Offscreen::new(ui, shell::share_settings(first.app()));
    run(first, second);
}

#[test]
fn build_options_keeps_default_first_sorts_case_insensitively_and_preserves_uninstalled_custom_font()
 {
    let installed = font_choices([
        "Noto Sans".to_owned(),
        "DejaVu Serif".to_owned(),
        "dejavu serif".to_owned(),
        "Fira Sans".to_owned(),
        "Cantarell".to_owned(),
        "IBM Plex Sans".to_owned(),
    ]);
    let with_missing = build_options(&installed, Some("Legacy Custom Font"));
    assert_eq!(
        with_missing,
        vec![
            None,
            Some("Cantarell".to_owned()),
            Some("DejaVu Serif".to_owned()),
            Some("Fira Sans".to_owned()),
            Some("IBM Plex Sans".to_owned()),
            Some("Legacy Custom Font".to_owned()),
            Some("Noto Sans".to_owned()),
        ]
    );

    // A saved font that already exists with different case must not be duplicated.
    let with_existing_case = build_options(&installed, Some("fira sans"));
    assert_eq!(with_existing_case.len(), installed.len() + 1);
    assert_eq!(with_existing_case[0], None);

    let sans_only = filter_options(&with_missing, "  SANS ", "Default");
    assert_eq!(
        sans_only,
        vec![
            Some("Fira Sans".to_owned()),
            Some("IBM Plex Sans".to_owned()),
            Some("Noto Sans".to_owned()),
        ]
    );
    assert_eq!(filter_options(&with_missing, "def", "Default"), vec![None]);
    assert!(filter_options(&with_missing, "zzznomatch", "Default").is_empty());
}

#[test]
fn opening_picker_loads_installed_fonts_off_thread_caches_and_focuses_search() {
    hosted(
        MODULE,
        "opening_picker_loads_installed_fonts_off_thread_caches_and_focuses_search",
        |mut host| {
            let calls = Arc::new(AtomicUsize::new(0));
            let counter = Arc::clone(&calls);
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.interface_font = Some("Legacy Custom Font".into()));
                shell::follow_look_tx(app, tx);
                app.settings_dialog
                    .font_picker
                    .set_loader(Arc::new(move || {
                        counter.fetch_add(1, Ordering::SeqCst);
                        vec![
                            "Noto Sans CJK".to_owned(),
                            "DejaVu Serif".to_owned(),
                            "dejavu serif".to_owned(),
                            "Fira Sans".to_owned(),
                            "IBM Plex Sans".to_owned(),
                            "Cantarell".to_owned(),
                        ]
                    }));
            });
            idle(&mut host);

            open_appearance(&mut host);
            open_font_picker(&mut host);

            assert_eq!(calls.load(Ordering::SeqCst), 1, "loaded once off UI thread");
            assert!(
                host.app().settings_dialog.font_picker.has_focused_field(),
                "Search fonts input receives focus on open"
            );
            assert!(
                host.app().settings_dialog.font_picker.query.text.is_empty(),
                "Search fonts input starts empty"
            );

            let tree = host.tree();
            let search_nodes = view::all(&tree, &|node| {
                node["role"] == "text-input" && view::text(node, "name") == tr("Search fonts")
            });
            assert_eq!(search_nodes.len(), 1, "Search fonts textbox is exposed");
            assert!(has_state(search_nodes[0], "focused"));

            let names = option_names(&tree);
            assert_eq!(
                names,
                vec![
                    tr("Default"),
                    "Cantarell".to_owned(),
                    "DejaVu Serif".to_owned(),
                    "Fira Sans".to_owned(),
                    "IBM Plex Sans".to_owned(),
                    "Legacy Custom Font".to_owned(),
                    "Noto Sans CJK".to_owned(),
                ]
            );

            // Case-insensitive substring filtering narrows the visible options.
            type_text(&mut host, "SERIF");
            let filtered_names = option_names(&host.tree());
            assert_eq!(filtered_names, vec!["DejaVu Serif".to_owned()]);
            assert!(!is_mounted(&host, EMPTY_KEY));

            // Unmatched query displays "No fonts match" and hides the font list.
            type_text(&mut host, "zzz");
            let tree = host.tree();
            assert!(is_mounted(&host, EMPTY_KEY));
            assert!(!is_mounted(&host, SCROLL_KEY));
            let empty_nodes = view::all(&tree, &|node| node["key"] == EMPTY_KEY);
            assert_eq!(view::text(empty_nodes[0], "name"), tr("No fonts match"));

            // Closing and reopening clears the search query, refocuses search, and reuses cache.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.font_picker.is_open());
            click(&mut host, TOGGLE_KEY);
            idle(&mut host);

            assert_eq!(
                calls.load(Ordering::SeqCst),
                1,
                "reopening reuses cached installed families"
            );
            assert!(
                host.app().settings_dialog.font_picker.query.text.is_empty(),
                "reopening clears the previous search query"
            );
            assert!(
                host.app().settings_dialog.font_picker.has_focused_field(),
                "reopening refocuses Search fonts"
            );
            assert!(!is_mounted(&host, EMPTY_KEY));
            assert_eq!(option_names(&host.tree()).len(), 7);
        },
    );
}

#[test]
fn keyboard_navigation_selects_font_preserves_monospace_removes_default_from_toml_and_syncs_windows()
 {
    in_own_process(
        &format!(
            "{MODULE}::keyboard_navigation_selects_font_preserves_monospace_removes_default_from_toml_and_syncs_windows"
        ),
        &[],
        || {
            two_window_setup(|mut first, mut second| {
                first.runtime().update(|app, _| {
                    app.settings_dialog.font_picker.set_loader(Arc::new(|| {
                        vec![
                            "Cantarell".to_owned(),
                            "DejaVu Serif".to_owned(),
                            "Fira Sans".to_owned(),
                            "IBM Plex Sans".to_owned(),
                            "Noto Sans".to_owned(),
                        ]
                    }));
                });
                idle(&mut first);

                open_appearance(&mut first);
                open_font_picker(&mut first);

                // Filter to the three "*Sans" families: Fira Sans (0), IBM Plex Sans (1), Noto Sans (2).
                type_text(&mut first, "sans");
                assert_eq!(
                    option_names(&first.tree()),
                    vec!["Fira Sans", "IBM Plex Sans", "Noto Sans"]
                );

                // Down -> IBM Plex Sans (1), Tab -> Noto Sans (2), Shift+Tab -> IBM Plex Sans (1), Up -> Fira Sans (0), Down -> IBM Plex Sans (1).
                press(&mut first, Key::Down, Mods::default());
                assert_eq!(first.app().settings_dialog.font_picker.active, Some(1));
                press(&mut first, Key::Tab, Mods::default());
                assert_eq!(first.app().settings_dialog.font_picker.active, Some(2));
                press(
                    &mut first,
                    Key::Tab,
                    Mods {
                        shift: true,
                        ..Mods::default()
                    },
                );
                assert_eq!(first.app().settings_dialog.font_picker.active, Some(1));
                press(&mut first, Key::Up, Mods::default());
                assert_eq!(first.app().settings_dialog.font_picker.active, Some(0));
                press(&mut first, Key::Down, Mods::default());
                assert_eq!(first.app().settings_dialog.font_picker.active, Some(1));

                // Enter selects IBM Plex Sans, closes the picker, and updates both windows live.
                press(&mut first, Key::Enter, Mods::default());
                assert!(!first.app().settings_dialog.font_picker.is_open());
                assert_eq!(
                    shell::preferences(first.app()).interface_font.as_deref(),
                    Some("IBM Plex Sans")
                );
                let first_font = first.app().look.font.as_ref().expect("custom UI font set");
                assert!(
                    first_font.ui.contains("IBM Plex Sans"),
                    "UI font leads with selected family: {}",
                    first_font.ui
                );
                assert_eq!(
                    first_font.mono, FAMILY,
                    "file previews keep the monospace family"
                );
                let tree = first.tree();
                let toggle = view::all(&tree, &|n| n["key"] == TOGGLE_KEY);
                assert_eq!(view::text(toggle[0], "description"), "IBM Plex Sans");

                assert!(
                    second.run_until(PATIENCE, |h| {
                        shell::preferences(h.app()).interface_font.as_deref()
                            == Some("IBM Plex Sans")
                            && h.app()
                                .look
                                .font
                                .as_ref()
                                .is_some_and(|f| f.ui.contains("IBM Plex Sans") && f.mono == FAMILY)
                    }),
                    "sibling window syncs interface font live while keeping monospace"
                );

                writer::settle();
                let saved_toml = fs::read_to_string(settings_path()).expect("read settings.toml");
                assert!(
                    saved_toml.contains("interface_font = \"IBM Plex Sans\""),
                    "settings.toml stores selected font: {saved_toml}"
                );

                // Reopen picker and choose Default -> clears preference and removes interface_font from settings.toml.
                click(&mut first, TOGGLE_KEY);
                idle(&mut first);
                type_text(&mut first, "default");
                assert_eq!(option_names(&first.tree()), vec![tr("Default")]);
                press(&mut first, Key::Enter, Mods::default());

                assert_eq!(shell::preferences(first.app()).interface_font, None);
                assert_eq!(first.app().look.font, None);
                let tree = first.tree();
                let toggle = view::all(&tree, &|n| n["key"] == TOGGLE_KEY);
                assert_eq!(view::text(toggle[0], "description"), tr("Default"));

                assert!(
                    second.run_until(PATIENCE, |h| {
                        shell::preferences(h.app()).interface_font.is_none()
                            && h.app().look.font.is_none()
                    }),
                    "sibling window resets to Default font live"
                );

                writer::settle();
                let cleared_toml =
                    fs::read_to_string(settings_path()).expect("read cleared settings.toml");
                assert!(
                    !cleared_toml.contains("interface_font"),
                    "selecting Default removes interface_font from settings.toml: {cleared_toml}"
                );
            });
        },
    );
}

#[test]
fn escape_closes_only_font_picker_and_returns_focus_to_trigger_button_respecting_ime() {
    hosted(
        MODULE,
        "escape_closes_only_font_picker_and_returns_focus_to_trigger_button_respecting_ime",
        |mut host| {
            host.runtime().update(|app, _| {
                app.settings_dialog.font_picker.set_loader(Arc::new(|| {
                    vec!["DejaVu Serif".to_owned(), "Fira Sans".to_owned()]
                }));
            });
            idle(&mut host);

            open_appearance(&mut host);
            open_font_picker(&mut host);
            assert_eq!(SettingsDialog::keyboard(host.app()), Some(Holds::Popover));

            // While IME preedit is active in Search fonts, Escape and Enter must not close or pick.
            host.runtime()
                .ime(rune::Ime::Preedit("ふ".into(), Some((0, 3)), Vec::new()));
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().settings_dialog.font_picker.is_open(),
                "IME preedit blocks picker dismissal"
            );
            assert_eq!(shell::preferences(host.app()).interface_font, None);

            host.runtime()
                .ime(rune::Ime::Preedit(String::new(), None, Vec::new()));
            idle(&mut host);

            // Escape closes only the font picker popover, leaves Settings open, and refocuses trigger.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.font_picker.is_open());
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(
                SettingsDialog::keyboard(host.app()),
                Some(Holds::Modal { field: false })
            );
            assert_eq!(focused_keys(&host.tree()), vec![TOGGLE_KEY.to_owned()]);
        },
    );
}

#[test]
fn default_loader_enumerates_system_fonts_off_thread_without_hardcoded_list() {
    hosted(
        MODULE,
        "default_loader_enumerates_system_fonts_off_thread_without_hardcoded_list",
        |mut host| {
            open_appearance(&mut host);
            open_font_picker(&mut host);

            let expected = font_choices(
                rune::text::installed_families()
                    .iter()
                    .map(|family| family.name().to_owned()),
            );
            assert_eq!(host.app().settings_dialog.font_picker.installed, expected);

            let names = option_names(&host.tree());
            assert_eq!(
                names.first().map(String::as_str),
                Some(tr("Default").as_str())
            );
            assert!(
                !names.is_empty(),
                "Default is always present even if system has no extra fonts"
            );
        },
    );
}

#[test]
fn large_font_list_scrolls_on_wrap_and_pointer_click_or_outside_click_works() {
    hosted(
        MODULE,
        "large_font_list_scrolls_on_wrap_and_pointer_click_or_outside_click_works",
        |mut host| {
            host.runtime().update(|app, _| {
                app.settings_dialog.font_picker.set_loader(Arc::new(|| {
                    (0..120).map(|i| format!("Family {i:03}")).collect()
                }));
            });
            idle(&mut host);

            open_appearance(&mut host);
            open_font_picker(&mut host);

            assert!(
                host.app().settings_dialog.font_picker.bar.overflows(),
                "120 installed fonts overflow and activate the picker scrollbar"
            );

            // Pressing Up from Default (0) wraps to the last family (120) and scrolls to reveal it.
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(host.app().settings_dialog.font_picker.active, Some(120));
            assert!(
                host.app().settings_dialog.font_picker.bar.pos().offset[1] > 0.0,
                "wrapping to the last virtualized font scrolls the viewport"
            );
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                shell::preferences(host.app()).interface_font.as_deref(),
                Some("Family 119")
            );

            // Clicking an option directly selects it and closes the popover.
            click(&mut host, TOGGLE_KEY);
            idle(&mut host);
            type_text(&mut host, "Family 002");
            click(&mut host, &option_key(0));
            assert!(!host.app().settings_dialog.font_picker.is_open());
            assert_eq!(
                shell::preferences(host.app()).interface_font.as_deref(),
                Some("Family 002")
            );

            // Clicking outside dismisses only the font picker popover, keeping Settings open.
            click(&mut host, TOGGLE_KEY);
            idle(&mut host);
            assert!(host.app().settings_dialog.font_picker.is_open());
            crate::settings_dialog::tests::click_at(&mut host, 200.0, 200.0);
            assert!(!host.app().settings_dialog.font_picker.is_open());
            assert!(host.app().settings_dialog.is_open());
        },
    );
}
