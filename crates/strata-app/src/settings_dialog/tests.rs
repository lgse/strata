// SPDX-License-Identifier: MIT

use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::{
    i18n::Language,
    model::Location,
    util::{DateDisplay, modified_date_for_seconds},
};
use strata_desktop::keys::{
    Binding, Key as DesktopKey, Map,
    bindings::{ESCAPE, RENAME},
};
use strata_preview::sandbox::MediaPreviewBackend;

use super::{
    COMPACT_SEARCH_KEY, COMPACT_SEARCH_POPOVER_KEY, PageId, SettingsDialog,
    appearance_page::THEME_CATALOG_EMPTY_KEY,
};

mod focus_return;

use crate::{
    commands::Holds,
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    slots::Part,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, held, hosted, in_own_process, send_key,
        view::{self, Shape, hosted_with, idle, open},
    },
};

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};
const MODULE: &str = "settings_dialog::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

pub(crate) fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

pub(super) fn click_at(host: &mut Offscreen, x: f32, y: f32) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

pub(super) fn node_bounds(tree: &Value, key: &str) -> Option<[f32; 4]> {
    let b = &view::all(tree, &|n| n["key"] == key).first()?["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    Some([
        b[0].as_f64()? as f32,
        b[1].as_f64()? as f32,
        b[2].as_f64()? as f32,
        b[3].as_f64()? as f32,
    ])
}

fn in_viewport([_, y, w, h]: [f32; 4], pane: Option<[f32; 4]>) -> bool {
    w > 0.0 && h > 0.0 && pane.is_none_or(|[_, py, _, ph]| y >= py && y + h <= py + ph)
}

fn reveal_and_center(host: &mut Offscreen, key: &str) -> (f32, f32) {
    assert!(
        host.run_until(PATIENCE, |h| h
            .elements()
            .iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))),
        "{key} is mounted"
    );
    for _ in 0..24 {
        let tree = host.tree();
        let rect = node_bounds(&tree, key).expect("node bounds");
        let pane = node_bounds(&tree, "settings-page");
        if in_viewport(rect, pane) {
            return (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        }
        let (wx, wy, dy) = match pane {
            Some([px, py, pw, ph]) => (
                px + pw - 8.0,
                py + ph / 2.0,
                if rect[1] < py { 160.0 } else { -160.0 },
            ),
            None => (600.0, 380.0, -160.0),
        };
        host.runtime().wheel(wx, wy, dy);
        idle(host);
    }
    panic!("{key} never scrolled into settings-page viewport");
}

pub(crate) fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = reveal_and_center(host, key);
    click_at(host, x, y);
}

fn click_chrome(host: &mut Offscreen, key: &str) {
    let r = node_bounds(&host.tree(), key).expect("chrome node bounds");
    click_at(host, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
}

pub(super) fn has_state(node: &Value, state: &str) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|s| s.iter().any(|held| held == state))
}

fn is_mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn node_disabled(tree: &Value, key: &str) -> bool {
    view::all(tree, &|n| n["key"] == key)
        .first()
        .is_some_and(|n| has_state(n, "disabled"))
}

pub(super) fn element_help(host: &Offscreen, key: &str) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .and_then(|el| el.help)
}

pub(super) fn resize_window(host: &mut Offscreen, size: (f32, f32)) {
    host.runtime().set_viewport(size, 1.0);
    host.runtime().frame(0.016);
    host.runtime().frame(0.016);
    idle(host);
}

pub(super) fn type_text(host: &mut Offscreen, query: &str) {
    for ch in query.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
    host.runtime().frame(0.2);
    idle(host);
}

fn step_slider(host: &mut Offscreen, key: &str, step_key: Key) {
    let _ = reveal_and_center(host, key);
    host.runtime().update(|_, tx| tx.focus(key, true));
    idle(host);
    press(host, step_key, Mods::default());
}

fn type_number_input(host: &mut Offscreen, field_key: &str, text: &str, commit: Key) {
    let input_key = format!("{field_key}-input");
    let _ = reveal_and_center(host, &input_key);
    host.runtime().update(|_, tx| tx.focus(input_key, true));
    idle(host);
    press(host, Key::Command('a'), ctrl());
    press(host, Key::Backspace, Mods::default());
    for ch in text.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
    press(host, commit, Mods::default());
}

fn cell_text(tree: &Value, suffix: &str) -> Option<String> {
    let nodes = view::all(tree, &|n| {
        n["key"].as_str().is_some_and(|k| k.ends_with(suffix))
    });
    let value = view::text(nodes.first()?, "name").to_owned();
    (!value.is_empty() && value != "—").then_some(value)
}

fn ctrl_comma(h: &mut Offscreen) {
    press(
        h,
        Key::Text(",".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
}

#[test]
fn settings_dialog_open_dismiss_choice_menus_and_theme_switches() {
    run(
        "settings_dialog_open_dismiss_choice_menus_and_theme_switches",
        |mut host| {
            host.runtime().update(|app: &mut crate::App, _| {
                shell::saved(app).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                });
            });
            while host.turn() {}

            // Ctrl+, opens with Modal keyboard hold and focuses General nav; outside click & Escape dismiss.
            assert!(
                !host.app().settings_dialog.is_open()
                    && SettingsDialog::keyboard(host.app()).is_none()
            );
            ctrl_comma(&mut host);
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(
                SettingsDialog::keyboard(host.app()),
                Some(Holds::Modal { field: false })
            );
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-nav-general")
            );

            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-nav-theme")
            );
            click_at(&mut host, 600.0, 300.0);
            assert!(host.app().settings_dialog.is_open());
            click_at(&mut host, 5.0, 5.0);
            assert!(!host.app().settings_dialog.is_open());

            // Choice menu opens on unmodified Down (ignoring Ctrl+Down), blocks plain 'j', closes on Ctrl+[, selects ISO.
            click(&mut host, "header-settings");
            host.runtime()
                .update(|_, tx| tx.focus("settings-choice-date-format-toggle", true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl());
            assert_eq!(host.app().settings_dialog.open_choice, None);
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                (
                    host.app().settings_dialog.open_choice,
                    SettingsDialog::keyboard(host.app())
                ),
                (Some("date-format"), Some(Holds::Popover))
            );
            press(&mut host, Key::Text("j".into()), Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-choice-date-format-opt-0")
            );
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-choice-date-format-opt-1")
            );
            press(&mut host, Key::Text("[".into()), ctrl());
            assert!(
                host.app().settings_dialog.open_choice.is_none()
                    && host.app().settings_dialog.is_open()
            );

            click(&mut host, "settings-choice-date-format-toggle");
            click(&mut host, "settings-choice-date-format-opt-1");
            assert_eq!(shell::preferences(host.app()).date_format, "iso");
            assert!(modified_date_for_seconds(0, DateDisplay::Preferred).contains('-'));

            // Theme catalog empty search, font picker Down/Ctrl+Down, and thumbnail switches.
            click(&mut host, "settings-nav-theme");
            host.runtime()
                .update(|_, tx| tx.focus(super::font_picker::TOGGLE_KEY, true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl());
            assert!(!host.app().settings_dialog.font_picker.is_open());
            press(&mut host, Key::Down, Mods::default());
            assert!(
                host.app().settings_dialog.font_picker.is_open()
                    && host.app().settings_dialog.font_picker.has_focused_field()
            );
            press(&mut host, Key::Escape, Mods::default());

            click(&mut host, "settings-theme-search");
            type_text(&mut host, "zzzzzz");
            let empty = host.tree();
            assert_eq!(
                view::all(&empty, &|n| n["key"] == THEME_CATALOG_EMPTY_KEY)[0]["role"],
                "status"
            );
            click(&mut host, "settings-theme-search-clear");

            assert!(
                !shell::worn(host.app()).stl_thumbnails()
                    && shell::thumbnails(host.app()).enabled()
            );
            click(&mut host, "settings-switch-stl-thumbnails");
            click(&mut host, "settings-switch-show-thumbnails");
            assert!(
                shell::worn(host.app()).stl_thumbnails()
                    && !shell::thumbnails(host.app()).enabled()
            );
        },
    );
}

#[test]
fn date_format_updates_list_modified_cells_relative_timer_and_open_preview_header() {
    hosted_with(
        MODULE,
        "list",
        "date_format = \"iso\"\n".into(),
        "date_format_updates_list_modified_cells_relative_timer_and_open_preview_header",
        |mut host| {
            let folder = tempfile::tempdir().unwrap();
            std::fs::write(folder.path().join("note.txt"), "hello\n").unwrap();
            open(&mut host, LIST, folder.path());
            assert!(!host.app().list.is_relative_dates());
            assert!(host.run_until(PATIENCE, |h| {
                cell_text(&h.tree(), "cell-modified").is_some()
            }));

            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                cell_text(&h.tree(), "preview-detail-1").is_some()
            }));
            let iso = cell_text(&host.tree(), "cell-modified").unwrap();
            assert!(
                iso.contains('-') && cell_text(&host.tree(), "preview-detail-1").unwrap() == iso
            );

            let pick = |h: &mut Offscreen, idx: usize| {
                click(h, "header-settings");
                click(h, "settings-choice-date-format-toggle");
                click(h, &format!("settings-choice-date-format-opt-{idx}"));
                press(h, Key::Escape, Mods::default());
            };
            pick(&mut host, 2);
            let long = cell_text(&host.tree(), "cell-modified").unwrap();
            assert!(
                !host.app().list.is_relative_dates()
                    && long != iso
                    && cell_text(&host.tree(), "preview-detail-1").unwrap() == long
            );

            pick(&mut host, 0);
            let rel = cell_text(&host.tree(), "cell-modified").unwrap();
            assert!(
                host.app().list.is_relative_dates()
                    && rel != long
                    && cell_text(&host.tree(), "preview-detail-1").unwrap() == rel
            );
        },
    );
}

#[test]
fn video_preview_controls_sync_active_preview_media_backend() {
    hosted_with(
        MODULE,
        "columns",
        "hardware_accelerated_video_previews = true\nvideo_preview_backend = \"vaapi\"\n".into(),
        "video_preview_controls_sync_active_preview_media_backend",
        |mut host| {
            click(&mut host, "header-settings");
            let _ = reveal_and_center(&mut host, "settings-switch-video");
            let accel = view::all(&host.tree(), &|n| n["key"] == "settings-switch-video")
                .first()
                .is_some_and(|n| has_state(n, "checked"));
            if !accel {
                assert_eq!(
                    host.app().preview.media_backend(),
                    MediaPreviewBackend::Software
                );
                return;
            }
            assert_eq!(
                host.app().preview.media_backend(),
                MediaPreviewBackend::VaApi
            );
            click(&mut host, "settings-choice-video-backend-toggle");
            click(&mut host, "settings-choice-video-backend-opt-2");
            assert_eq!(
                host.app().preview.media_backend(),
                MediaPreviewBackend::Vulkan
            );
            click(&mut host, "settings-switch-video");
            assert_eq!(
                host.app().preview.media_backend(),
                MediaPreviewBackend::Software
            );
        },
    );
}

#[test]
fn scroll_reset_search_persistence_and_compact_rail() {
    run(
        "scroll_reset_search_persistence_and_compact_rail",
        |mut host| {
            click(&mut host, "header-settings");
            let pane = node_bounds(&host.tree(), "settings-page").unwrap();
            host.runtime()
                .wheel(pane[0] + pane[2] / 2.0, pane[1] + pane[3] / 2.0, -320.0);
            idle(&mut host);
            assert!(host.app().settings_dialog.page_bar.pos().offset[1] > 0.0);
            click(&mut host, "settings-nav-theme");
            assert_eq!(host.app().settings_dialog.page_bar.pos().offset[1], 0.0);

            // Search persists across close/reopen, focuses search on no-results, and refreshes on keymap edit.
            click(&mut host, "settings-search-field");
            type_text(&mut host, "units");
            click(&mut host, "settings-nav-general");
            press(&mut host, Key::Escape, Mods::default());
            ctrl_comma(&mut host);
            assert_eq!(host.app().settings_dialog.search.text(), "units");
            assert!(
                is_mounted(&host, "settings-units")
                    && !is_mounted(&host, "settings-switch-peeking")
            );

            click(&mut host, "settings-search-field");
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().settings_dialog.is_open()
                    && host.app().settings_dialog.search.text().is_empty()
            );

            type_text(&mut host, "F12");
            assert!(host.app().settings_dialog.search.no_results());
            click_chrome(&mut host, "settings-close");
            ctrl_comma(&mut host);
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-search-field")
            );
            click_chrome(&mut host, "settings-close");
            host.runtime().update(|a: &mut crate::App, _| {
                shell::saved(a).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        RENAME,
                        vec![Binding::plain(DesktopKey::F12)],
                    )
                });
            });
            idle(&mut host);
            ctrl_comma(&mut host);
            assert!(
                !host.app().settings_dialog.search.no_results()
                    && host.app().settings_dialog.page == PageId::Keyboard
            );
            click(&mut host, "settings-search-clear");

            // Compact rail exposes tooltips & named search popover, dismisses cleanly, and expands on widen.
            assert_eq!(element_help(&host, "settings-nav-general"), None);
            resize_window(&mut host, (640.0, 480.0));
            assert!(
                is_mounted(&host, COMPACT_SEARCH_KEY)
                    && !is_mounted(&host, "settings-search-field")
            );
            assert_eq!(
                element_help(&host, "settings-nav-general").as_deref(),
                Some("General")
            );

            click_chrome(&mut host, COMPACT_SEARCH_KEY);
            assert_eq!(
                view::all(&host.tree(), &|n| n["key"] == COMPACT_SEARCH_POPOVER_KEY)[0]["role"],
                "dialog"
            );
            assert_eq!(
                SettingsDialog::keyboard(host.app()),
                Some(Holds::Modal { field: true })
            );
            type_text(&mut host, "Folder peeking");
            assert!(
                is_mounted(&host, "settings-switch-peeking")
                    && !is_mounted(&host, "settings-switch-previews")
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().settings_dialog.search.text().is_empty()
                    && is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY)
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY)
                    && host.runtime().presented_focus_key() == Some(COMPACT_SEARCH_KEY)
            );

            click_chrome(&mut host, COMPACT_SEARCH_KEY);
            resize_window(&mut host, (1280.0, 800.0));
            assert!(
                is_mounted(&host, "settings-search-field")
                    && !is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY)
            );
        },
    );
}

#[test]
fn appearance_transparency_and_scrollbar_controls_update_look_focus_and_persist() {
    run(
        "appearance_transparency_and_scrollbar_controls_update_look_focus_and_persist",
        |mut host| {
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");

            // Master switch gates sub-controls; Wayland blur capability gates WindowBackdrop::Blur.
            let subs = [
                "settings-background-transparency",
                "settings-raised-transparency",
                "settings-switch-frosted-glass",
                "settings-unfocused-transparency",
            ];
            let _ = reveal_and_center(&mut host, "settings-switch-transparency");
            let tree = host.tree();
            for k in subs {
                assert!(node_disabled(&tree, k), "{k}");
            }
            click(&mut host, "settings-switch-transparency");
            assert!(
                host.app().look.transparency.enabled
                    && shell::requested_window_backdrop(host.app()) == rune::WindowBackdrop::None
            );

            host.runtime()
                .set_window_backdrop_supported(rune::WindowBackdrop::Blur, true);
            idle(&mut host);
            assert_eq!(
                shell::requested_window_backdrop(host.app()),
                rune::WindowBackdrop::Blur
            );
            for k in subs {
                assert!(!node_disabled(&host.tree(), k), "{k}");
            }

            // Slider, text commit/reject/Tab blur, frosted glass off, and unfocused scaling.
            step_slider(&mut host, "settings-background-transparency", Key::PageUp);
            assert_eq!(shell::transparency(host.app()).background_transparency, 25);
            type_number_input(
                &mut host,
                "settings-background-transparency-field",
                "999",
                Key::Enter,
            );
            assert_eq!(shell::transparency(host.app()).background_transparency, 25);
            type_number_input(
                &mut host,
                "settings-background-transparency-field",
                "30",
                Key::Tab,
            );
            assert_eq!(shell::transparency(host.app()).background_transparency, 30);

            click(&mut host, "settings-switch-frosted-glass");
            assert_eq!(
                shell::requested_window_backdrop(host.app()),
                rune::WindowBackdrop::None
            );

            type_number_input(
                &mut host,
                "settings-unfocused-transparency-field",
                "1.5",
                Key::Enter,
            );
            host.runtime().window_focus(false);
            idle(&mut host);
            assert!((host.app().look.kit.c.bg_base.a - 0.55).abs() < 1e-4);
            host.runtime().window_focus(true);
            idle(&mut host);
            assert!((host.app().look.kit.c.bg_base.a - 0.70).abs() < 1e-4);

            // Scrollbar hover width clamping, text input, toggle off/on, and persistence.
            step_slider(&mut host, "settings-scrollbar-hover-width", Key::End);
            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Up);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                24
            );
            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Home);
            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Down);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                6
            );

            type_number_input(
                &mut host,
                "settings-scrollbar-hover-width-field",
                "14",
                Key::Tab,
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(14.0)
            );
            click(&mut host, "settings-switch-scrollbar-expand-on-hover");
            assert!(
                strata_kit::slots::scroll::hover_width(&host.app().look).is_none()
                    && node_disabled(&host.tree(), "settings-scrollbar-hover-width")
            );

            strata_core::storage::writer::flush_at_exit();
            let persisted = strata_desktop::settings::parse_preferences(
                &std::fs::read_to_string(strata_desktop::settings::settings_path()).unwrap(),
            )
            .unwrap();
            assert!(
                !persisted.scrollbar_expand_on_hover && persisted.scrollbar_hover_width.get() == 14
            );

            click(&mut host, "settings-search-field");
            type_text(&mut host, "compositor");
            assert!(
                is_mounted(&host, "settings-switch-frosted-glass")
                    && !is_mounted(&host, "settings-switch-transparency")
            );
        },
    );
}

#[test]
fn language_restart_now_respects_sibling_close_guard_and_closes_all_windows() {
    in_own_process(
        &format!(
            "{MODULE}::language_restart_now_respects_sibling_close_guard_and_closes_all_windows"
        ),
        &[],
        || {
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for h in [&mut first, &mut second] {
                h.app().open(Location::local(folder.path()));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .with_column_entries(0, |e| e.iter().any(|x| x.display_name == "todo.txt"))
                        .unwrap_or(false)
                }));
            }

            let spawns = Arc::new(AtomicUsize::new(0));
            let hs = Arc::clone(&spawns);
            first.app_mut().settings_dialog.restart_hook = Some(Rc::new(move || {
                hs.fetch_add(1, Ordering::SeqCst);
                true
            }));

            click(&mut first, "header-settings");
            first
                .runtime()
                .update(|a, _| shell::saved(a).change(|s| s.language = Language::French));
            idle(&mut first);
            assert!(shell::language_restart_required(first.app()));

            second
                .runtime()
                .update(|a, _| held::busy(&a.browser, "todo.txt"));
            click(&mut first, "settings-language-restart");
            assert!(
                spawns.load(Ordering::SeqCst) == 0
                    && !shell::close_requested(first.app())
                    && error_dialog::shown_details(first.app()).is_some()
            );

            press(&mut first, Key::Escape, Mods::default());
            drop(second);
            let mut sibling = Offscreen::new(ui, shell::share_settings(first.app()));
            sibling.app().open(Location::local(folder.path()));
            assert!(sibling.run_until(PATIENCE, |h| h.app().sidebar.is_started()));

            click(&mut first, "settings-language-restart");
            assert_eq!(spawns.load(Ordering::SeqCst), 1);
            assert!(shell::close_requested(first.app()));
            assert!(sibling.run_until(PATIENCE, |h| shell::close_requested(h.app())));
        },
    );
}

#[test]
fn inline_confirmations_stacked_closing_shield_and_save_notice_isolation() {
    run(
        "inline_confirmations_stacked_closing_shield_and_save_notice_isolation",
        |mut host| {
            host.runtime().update(|a: &mut crate::App, _| {
                shell::saved(a).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                });
            });
            idle(&mut host);
            let has_key = |h: &Offscreen, k: &str| {
                h.runtime_ref()
                    .elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some(k))
            };

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-keyboard");
            click(&mut host, "settings-keymap-reset-all");
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-reset-all-primary")
            );
            press(&mut host, Key::Left, ctrl());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-reset-all-primary")
            );
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-reset-all-secondary")
            );
            press(&mut host, Key::Escape, ctrl());
            assert!(is_mounted(&host, "settings-keymap-reset-all-dialog"));
            press(&mut host, Key::Text("[".into()), ctrl());
            assert!(
                !is_mounted(&host, "settings-keymap-reset-all-dialog")
                    && host.app().settings_dialog.is_open()
            );

            // Stacked closing shield swallows clicks while confirmation exit fades, then unlocks clicks.
            let nav = node_bounds(&host.tree(), "settings-nav-theme").unwrap();
            let (ax, ay) = (nav[0] + nav[2] * 0.5, nav[1] + nav[3] * 0.5);
            click(&mut host, "settings-keymap-reset-all");
            for _ in 0..20 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            let step_click = |h: &mut Offscreen, x: f32, y: f32| {
                h.runtime().pointer_move(x, y);
                h.runtime().pointer_down(x, y);
                h.runtime().pointer_up(x, y);
                let _ = h.step_virtual(1.0 / 60.0);
            };
            step_click(&mut host, ax, ay);
            let _ = host.step_virtual(0.02);
            assert!(has_key(&host, super::STACKED_CLOSING_SHIELD_KEY));
            step_click(&mut host, ax, ay);
            step_click(&mut host, 10.0, 10.0);
            assert!(
                host.app().settings_dialog.is_open()
                    && host.app().settings_dialog.page == PageId::Keyboard
            );
            for _ in 0..30 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            assert!(!has_key(&host, super::STACKED_CLOSING_SHIELD_KEY));
            step_click(&mut host, ax, ay);
            idle(&mut host);
            assert_eq!(host.app().settings_dialog.page, PageId::Appearance);

            // Save notice over Settings isolates a11y and restores focus on dismiss.
            host.runtime()
                .update(|_: &mut crate::App, tx| tx.focus("settings-nav-general", true));
            idle(&mut host);
            let dismissers: [fn(&mut Offscreen); 2] = [
                |h| press(h, Key::Escape, Mods::default()),
                |h| click(h, "settings-save-notice-close"),
            ];
            for dismiss in dismissers {
                host.runtime().update(|a: &mut crate::App, tx| {
                    assert!(super::deliver_save_notice(
                        a,
                        crate::settings::PendingSaveNotice {
                            title: "Settings can't be saved".into(),
                            summary: "Temp".into(),
                            message: "denied".into()
                        },
                        |can| can,
                        tx,
                    ));
                });
                idle(&mut host);
                let t = host.tree();
                assert!(is_mounted(&host, strata_components::dialog::BACKDROP_KEY));
                assert!(
                    view::all(&t, &|n| n["key"]
                        .as_str()
                        .is_some_and(|k| k.starts_with("settings-nav-")))
                    .is_empty()
                );
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some("settings-save-notice-primary")
                );
                dismiss(&mut host);
                assert!(
                    !host.app().settings_dialog.notice.is_open()
                        && host.runtime().presented_focus_key() == Some("settings-nav-general")
                );
            }
        },
    );
}
