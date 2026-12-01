// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::util::{DateDisplay, modified_date_for_seconds};
use strata_preview::sandbox::MediaPreviewBackend;

use super::{
    COMPACT_SEARCH_KEY, COMPACT_SEARCH_POPOVER_KEY, PageId, SettingsDialog,
    appearance_page::THEME_CATALOG_EMPTY_KEY,
};

mod focus_return;
use crate::{
    commands::Holds,
    host::offscreen::Offscreen,
    shell,
    slots::Part,
    test_support::{
        PATIENCE, hosted, send_key,
        view::{self, Shape, hosted_with, idle, open},
    },
};

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

const MODULE: &str = "settings_dialog::tests";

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
    let nodes = view::all(tree, &|n| n["key"] == key);
    let b = &nodes.first()?["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    Some([
        b[0].as_f64()? as f32,
        b[1].as_f64()? as f32,
        b[2].as_f64()? as f32,
        b[3].as_f64()? as f32,
    ])
}

fn in_viewport([_, y, w, h]: [f32; 4], pane: Option<[f32; 4]>) -> bool {
    let sized = w > 0.0 && h > 0.0;
    sized && pane.is_none_or(|[_, py, _, ph]| y >= py && y + h <= py + ph)
}

fn scroll_step(y: f32, pane: Option<[f32; 4]>) -> (f32, f32, f32) {
    match pane {
        Some([px, py, pw, ph]) => {
            let dir = if y < py { 160.0 } else { -160.0 };
            (px + pw - 8.0, py + ph / 2.0, dir)
        }
        None => (600.0, 380.0, -160.0),
    }
}

fn reveal_and_center(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let mounted = |host: &Offscreen| {
        host.elements()
            .iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))
    };
    assert!(host.run_until(PATIENCE, mounted), "{key} is mounted");
    for _ in 0..24 {
        let tree = host.tree();
        let rect = node_bounds(&tree, key).expect("node bounds");
        let pane = node_bounds(&tree, "settings-page");
        if in_viewport(rect, pane) {
            return (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        }
        let (wx, wy, dy) = scroll_step(rect[1], pane);
        host.runtime().wheel(wx, wy, dy);
        idle(host);
    }
    panic!("{key} never scrolled into settings-page viewport");
}

pub(crate) fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = reveal_and_center(host, key);
    click_at(host, x, y);
}

pub(super) fn has_state(node: &Value, state: &str) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|held| held == state))
}

#[test]
fn ctrl_comma_opens_settings_focuses_general_and_dismisses_on_escape_or_outside_click() {
    hosted(
        MODULE,
        "ctrl_comma_opens_settings_focuses_general_and_dismisses_on_escape_or_outside_click",
        |mut host| {
            assert!(!host.app().settings_dialog.is_open());
            assert_eq!(SettingsDialog::keyboard(host.app()), None);

            press(
                &mut host,
                Key::Text(",".into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(
                SettingsDialog::keyboard(host.app()),
                Some(Holds::Modal { field: false })
            );
            let tree = host.tree();
            let focused = view::all(&tree, &|node| has_state(node, "focused"));
            assert_eq!(focused.len(), 1);
            assert_eq!(focused[0]["key"], "settings-nav-general");

            // A click inside the panel keeps Settings open.
            click_at(&mut host, 600.0, 300.0);
            assert!(host.app().settings_dialog.is_open());

            // A click outside the panel dismisses Settings.
            click_at(&mut host, 5.0, 5.0);
            assert!(!host.app().settings_dialog.is_open());

            // Header button also opens Settings, and Escape closes it.
            click(&mut host, "header-settings");
            assert!(host.app().settings_dialog.is_open());
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
        },
    );
}

#[test]
fn choice_buttons_describe_value_and_picking_date_format_updates_live_format() {
    hosted(
        MODULE,
        "choice_buttons_describe_value_and_picking_date_format_updates_live_format",
        |mut host| {
            click(&mut host, "header-settings");
            let tree = host.tree();
            let date_btns = view::all(&tree, &|node| {
                node["role"] == "button" && view::text(node, "name") == "Modified date format"
            });
            assert_eq!(date_btns.len(), 1);
            assert_eq!(date_btns[0]["key"], "settings-choice-date-format-toggle");
            assert_eq!(view::text(date_btns[0], "description"), "Relative");

            click(&mut host, "settings-choice-date-format-toggle");
            let tree = host.tree();
            let rel = view::all(&tree, &|node| {
                node["role"] == "menu-item-radio" && view::text(node, "name") == "Relative"
            });
            assert_eq!(rel.len(), 1);
            assert!(has_state(rel[0], "checked"));
            let iso = view::all(&tree, &|node| {
                node["role"] == "menu-item-radio" && view::text(node, "name") == "ISO 8601"
            });
            assert_eq!(iso.len(), 1);
            assert!(!has_state(iso[0], "checked"));

            click(&mut host, "settings-choice-date-format-opt-1");
            assert!(
                modified_date_for_seconds(0, DateDisplay::Preferred).contains('-'),
                "ISO 8601 date format applied live"
            );
            assert_eq!(shell::preferences(host.app()).date_format, "iso");

            let tree = host.tree();
            let updated = view::all(&tree, &|node| {
                node["key"] == "settings-choice-date-format-toggle"
            });
            assert_eq!(view::text(updated[0], "description"), "ISO 8601");
        },
    );
}

#[test]
fn appearance_switches_update_thumbnails_stl_worn_and_theme_look() {
    hosted(
        MODULE,
        "appearance_switches_update_thumbnails_stl_worn_and_theme_look",
        |mut host| {
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");

            let before_bg = host.app().look.kit.c.bg_base;
            let (tx, ty) = reveal_and_center(&mut host, "settings-theme-catalog-scroll");
            for _ in 0..24 {
                let tree = host.tree();
                let card = node_bounds(&tree, "settings-theme-card-catppuccin-latte");
                let scroll = node_bounds(&tree, "settings-theme-catalog-scroll");
                if let Some([cx, cy, cw, ch]) = card
                    && in_viewport([cx, cy, cw, ch], scroll)
                {
                    click_at(&mut host, cx + cw / 2.0, cy + ch / 2.0);
                    break;
                }
                host.runtime().wheel(tx, ty, -120.0);
                idle(&mut host);
            }
            assert_eq!(shell::preferences(host.app()).theme, "catppuccin-latte");
            assert_ne!(host.app().look.kit.c.bg_base, before_bg);

            assert!(!shell::worn(host.app()).stl_thumbnails());
            click(&mut host, "settings-switch-stl-thumbnails");
            assert!(shell::preferences(host.app()).stl_thumbnails);
            assert!(shell::worn(host.app()).stl_thumbnails());

            assert!(shell::thumbnails(host.app()).enabled());
            click(&mut host, "settings-switch-show-thumbnails");
            assert!(!shell::thumbnails(host.app()).enabled());
        },
    );
}

fn cell_text(tree: &Value, suffix: &str) -> Option<String> {
    let nodes = view::all(tree, &|node| {
        node["key"]
            .as_str()
            .is_some_and(|key| key.ends_with(suffix))
    });
    let value = view::text(nodes.first()?, "name").to_owned();
    (!value.is_empty() && value != "—").then_some(value)
}

fn pick_date_format(host: &mut Offscreen, opt_index: usize) {
    click(host, "header-settings");
    click(host, "settings-choice-date-format-toggle");
    click(
        host,
        &format!("settings-choice-date-format-opt-{opt_index}"),
    );
    press(host, Key::Escape, Mods::default());
}

#[test]
fn date_format_updates_list_modified_cells_relative_timer_and_open_preview_header() {
    hosted_with(
        MODULE,
        "list",
        "date_format = \"iso\"\n".to_owned(),
        "date_format_updates_list_modified_cells_relative_timer_and_open_preview_header",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("note.txt"), "hello\n").expect("write");
            open(&mut host, LIST, folder.path());
            assert!(!host.app().list.is_relative_dates());
            assert!(host.run_until(PATIENCE, |h| {
                cell_text(&h.tree(), "cell-modified").is_some()
            }));

            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                cell_text(&h.tree(), "preview-detail-1").is_some()
            }));
            let tree = host.tree();
            let iso_cell = cell_text(&tree, "cell-modified").expect("iso cell");
            let iso_preview = cell_text(&tree, "preview-detail-1").expect("iso preview");
            assert!(iso_cell.contains('-'), "expected ISO cell, got {iso_cell}");
            assert_eq!(iso_preview, iso_cell);

            // Switch to Long: List cell and open Preview header update immediately.
            pick_date_format(&mut host, 2);
            assert!(!host.app().list.is_relative_dates());
            let tree = host.tree();
            let long_cell = cell_text(&tree, "cell-modified").expect("long cell");
            let long_preview = cell_text(&tree, "preview-detail-1").expect("long preview");
            assert_ne!(long_cell, iso_cell);
            assert_eq!(long_preview, long_cell);

            // Switch to Relative: enables relative timer and updates both surfaces.
            pick_date_format(&mut host, 0);
            assert!(host.app().list.is_relative_dates());
            let tree = host.tree();
            let rel_cell = cell_text(&tree, "cell-modified").expect("relative cell");
            let rel_preview = cell_text(&tree, "preview-detail-1").expect("relative preview");
            assert_ne!(rel_cell, long_cell);
            assert_eq!(rel_preview, rel_cell);
        },
    );
}

#[test]
fn video_preview_controls_sync_active_preview_media_backend() {
    hosted_with(
        MODULE,
        "columns",
        "hardware_accelerated_video_previews = true\nvideo_preview_backend = \"vaapi\"\n"
            .to_owned(),
        "video_preview_controls_sync_active_preview_media_backend",
        |mut host| {
            click(&mut host, "header-settings");
            let _ = reveal_and_center(&mut host, "settings-switch-video");
            let tree = host.tree();
            let accel_on = view::all(&tree, &|n| n["key"] == "settings-switch-video")
                .first()
                .is_some_and(|n| has_state(n, "checked"));
            if !accel_on {
                // Polaris GPU unavailable on this host: effective backend stays Software.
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
fn an_open_choice_menu_holds_the_keyboard_as_a_popover() {
    hosted(
        MODULE,
        "an_open_choice_menu_holds_the_keyboard_as_a_popover",
        |mut host| {
            click(&mut host, "header-settings");
            click(&mut host, "settings-choice-date-format-toggle");
            assert_eq!(host.app().settings_dialog.open_choice, Some("date-format"));
            let tree = host.tree();
            let iso = view::all(&tree, &|node| {
                node["role"] == "menu-item-radio" && view::text(node, "name") == "ISO 8601"
            });
            assert_eq!(iso.len(), 1, "the date format's options show");
            assert_eq!(SettingsDialog::keyboard(host.app()), Some(Holds::Popover));

            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(host.app().settings_dialog.open_choice, None);
            assert_eq!(
                SettingsDialog::keyboard(host.app()),
                Some(Holds::Modal { field: false })
            );
        },
    );
}

fn is_mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

#[test]
fn settings_scrollbars_mount_track_scroll_and_stay_idle_at_rest() {
    hosted(
        MODULE,
        "settings_scrollbars_mount_track_scroll_and_stay_idle_at_rest",
        |mut host| {
            click(&mut host, "header-settings");
            assert!(is_mounted(&host, "settings-page-scrollbar"));
            assert!(is_mounted(&host, "settings-rail-scrollbar"));
            assert!(
                host.app().settings_dialog.page_bar.overflows(),
                "General settings overflows and activates the page scrollbar"
            );

            // Wheel scrolling over the page updates the bar's tracked offset.
            let pane = node_bounds(&host.tree(), "settings-page").expect("page bounds");
            host.runtime()
                .wheel(pane[0] + pane[2] / 2.0, pane[1] + pane[3] / 2.0, -320.0);
            idle(&mut host);
            assert!(
                host.app().settings_dialog.page_bar.pos().offset[1] > 0.0,
                "page scrollbar tracks wheel scroll offset"
            );

            // Appearance mounts the theme catalog scrollbar and choice popover scrollbar.
            click(&mut host, "settings-nav-theme");
            assert!(is_mounted(&host, "settings-theme-catalog-scrollbar"));
            assert!(
                host.app().settings_dialog.theme_bar.overflows(),
                "theme catalog overflows and activates its scrollbar"
            );
            click(&mut host, "settings-choice-interface-font-toggle");
            assert!(is_mounted(
                &host,
                "settings-choice-interface-font-scrollbar"
            ));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!is_mounted(
                &host,
                "settings-choice-interface-font-scrollbar"
            ));

            // Actions editor mounts tab scrollbars, CodeEditor scrollbars, and Examples scrollbar.
            click(&mut host, "settings-nav-actions");
            click(&mut host, "settings-actions-new");
            assert!(is_mounted(&host, "settings-action-editor-tab-0-scrollbar"));
            click(&mut host, "settings-action-editor-tabs-tab-1");
            assert!(is_mounted(&host, "settings-action-script-python-bar"));
            assert!(is_mounted(&host, "settings-action-script-python-sideways"));
            click(&mut host, "settings-action-editor-library");
            assert!(is_mounted(&host, "settings-action-library-scrollbar"));
            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "settings-action-editor-tabs-tab-2");
            assert!(is_mounted(&host, "settings-action-editor-tab-2-scrollbar"));

            // Dismissing the editor and letting its close animation settle leaves Settings idle
            // with no spurious poll churn.
            press(&mut host, Key::Escape, Mods::default());
            for _ in 0..20 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            idle(&mut host);
            let mut tx = rune::Tx::default();
            assert!(
                !SettingsDialog::poll(host.app_mut(), 10.0, &mut tx),
                "idle SettingsDialog::poll reports no spurious changes"
            );
        },
    );
}

#[test]
fn page_switch_resets_scroll_without_breaking_settings_search_reveal() {
    hosted(
        MODULE,
        "page_switch_resets_scroll_without_breaking_settings_search_reveal",
        |mut host| {
            click(&mut host, "header-settings");
            let pane = node_bounds(&host.tree(), "settings-page").expect("page bounds");
            host.runtime()
                .wheel(pane[0] + pane[2] / 2.0, pane[1] + pane[3] / 2.0, -320.0);
            idle(&mut host);
            assert!(
                host.app().settings_dialog.page_bar.pos().offset[1] > 0.0,
                "General scrolled down before switching pages"
            );

            click(&mut host, "settings-nav-theme");
            assert_eq!(
                host.app().settings_dialog.page_bar.pos().offset[1],
                0.0,
                "switching pages resets settings-page scroll to the top"
            );

            let pane = node_bounds(&host.tree(), "settings-page").expect("page bounds");
            host.runtime()
                .wheel(pane[0] + pane[2] - 8.0, pane[1] + pane[3] / 2.0, -320.0);
            idle(&mut host);
            assert!(host.app().settings_dialog.page_bar.pos().offset[1] > 0.0);

            click(&mut host, "settings-search-field");
            for ch in "Folder peeking".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            host.runtime().frame(0.2);
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());

            let tree = host.tree();
            let switch = node_bounds(&tree, "settings-switch-peeking");
            let pane = node_bounds(&tree, "settings-page");
            assert!(
                switch.is_some_and(|rect| in_viewport(rect, pane)),
                "Settings search Enter reveals the matched row inside settings-page"
            );
        },
    );
}

fn node_disabled(tree: &Value, key: &str) -> bool {
    view::all(tree, &|node| node["key"] == key)
        .first()
        .is_some_and(|node| has_state(node, "disabled"))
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
    press(
        host,
        Key::Command('a'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    press(host, Key::Backspace, Mods::default());
    for ch in text.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
    press(host, commit, Mods::default());
}

#[test]
fn appearance_transparency_controls_update_look_persist_and_follow_window_focus() {
    hosted(
        MODULE,
        "appearance_transparency_controls_update_look_persist_and_follow_window_focus",
        |mut host| {
            // Default: transparency off, all surfaces opaque, no backdrop blur.
            assert!(!shell::transparency(host.app()).enabled);
            assert!(!host.app().look.transparency.enabled);
            assert_eq!(host.app().look.kit.c.bg_base.a, 1.0);
            assert_eq!(host.app().look.kit.c.bg_deep.a, 1.0);
            assert_eq!(host.app().look.transparency.backdrop_blur, 0.0);
            assert_eq!(
                shell::requested_window_backdrop(host.app()),
                rune::WindowBackdrop::None
            );

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");

            let sub_controls = [
                "settings-background-transparency",
                "settings-background-transparency-field",
                "settings-raised-transparency",
                "settings-raised-transparency-field",
                "settings-switch-frosted-glass",
                "settings-unfocused-transparency",
                "settings-unfocused-transparency-field",
            ];
            let _ = reveal_and_center(&mut host, "settings-switch-transparency");
            let tree = host.tree();
            let frosted_note = view::all(&tree, &|node| {
                view::text(node, "name")
                    == "Requires a compositor that supports backdrop blur and has it enabled."
            });
            assert_eq!(
                frosted_note.len(),
                1,
                "Frosted glass displays the compositor requirement note"
            );
            assert!(!node_disabled(&tree, "settings-switch-transparency"));
            for key in sub_controls {
                assert!(
                    node_disabled(&tree, key),
                    "{key} starts disabled while master transparency toggle is off"
                );
            }

            // Enable master transparency toggle: sub-controls activate and Look scales live.
            // Without compositor blur support, WindowBackdrop stays None so translucent windows
            // never trigger Rune's opaque fallback on compositors like Hyprland/Sway/X11.
            click(&mut host, "settings-switch-transparency");
            assert!(shell::transparency(host.app()).enabled);
            assert!(host.app().look.transparency.enabled);
            assert!(host.app().look.transparency.frosted_glass);
            assert!(host.app().look.transparency.backdrop_blur > 0.0);
            assert_eq!(
                shell::requested_window_backdrop(host.app()),
                rune::WindowBackdrop::None
            );

            // Once compositor Wayland blur support is reported, WindowBackdrop::Blur activates
            // and the unsupported compositor note hides.
            host.runtime()
                .set_window_backdrop_supported(rune::WindowBackdrop::Blur, true);
            idle(&mut host);
            assert_eq!(
                shell::requested_window_backdrop(host.app()),
                rune::WindowBackdrop::Blur
            );
            let supported_tree = host.tree();
            let note_when_supported = view::all(&supported_tree, &|node| {
                view::text(node, "name")
                    == "Requires a compositor that supports backdrop blur and has it enabled."
            });
            assert!(
                note_when_supported.is_empty(),
                "Frosted glass hides the compositor note when blur is supported"
            );
            assert!((host.app().look.kit.c.bg_base.a - 0.85).abs() < 1e-4);
            assert!((host.app().look.kit.c.bg_deep.a - 0.90).abs() < 1e-4);
            assert_eq!(host.app().look.kit.c.text_base.a, 1.0);

            let tree = host.tree();
            for key in sub_controls {
                assert!(
                    !node_disabled(&tree, key),
                    "{key} becomes enabled once master transparency toggle is on"
                );
            }

            // Step background and raised transparency independently via slider keyboard control.
            step_slider(&mut host, "settings-background-transparency", Key::PageUp);
            assert_eq!(shell::transparency(host.app()).background_transparency, 25);
            assert!((host.app().look.kit.c.bg_base.a - 0.75).abs() < 1e-4);
            assert!((host.app().look.kit.c.bg_deep.a - 0.90).abs() < 1e-4);

            // Direct text input commits on Enter and keeps the slider synced.
            type_number_input(
                &mut host,
                "settings-background-transparency-field",
                "30",
                Key::Enter,
            );
            assert_eq!(shell::transparency(host.app()).background_transparency, 30);
            assert!((host.app().look.kit.c.bg_base.a - 0.70).abs() < 1e-4);

            // Out-of-range text reverts without changing the saved value.
            type_number_input(
                &mut host,
                "settings-background-transparency-field",
                "999",
                Key::Enter,
            );
            assert_eq!(shell::transparency(host.app()).background_transparency, 30);

            // Direct text input commits on blur (Tab away).
            type_number_input(
                &mut host,
                "settings-background-transparency-field",
                "25",
                Key::Tab,
            );
            assert_eq!(shell::transparency(host.app()).background_transparency, 25);
            assert!((host.app().look.kit.c.bg_base.a - 0.75).abs() < 1e-4);

            step_slider(&mut host, "settings-raised-transparency", Key::PageUp);
            assert_eq!(
                shell::transparency(host.app()).raised_surface_transparency,
                20
            );
            assert!((host.app().look.kit.c.bg_base.a - 0.75).abs() < 1e-4);
            assert!((host.app().look.kit.c.bg_deep.a - 0.80).abs() < 1e-4);

            // Toggle frosted glass off: backdrop blur clears while transparency stays active.
            click(&mut host, "settings-switch-frosted-glass");
            assert!(!shell::transparency(host.app()).frosted_glass);
            assert!(!host.app().look.transparency.frosted_glass);
            assert_eq!(host.app().look.transparency.backdrop_blur, 0.0);
            assert_eq!(
                shell::requested_window_backdrop(host.app()),
                rune::WindowBackdrop::None
            );

            // Direct decimal input on unfocused multiplier updates slider and focus scaling.
            type_number_input(
                &mut host,
                "settings-unfocused-transparency-field",
                "1.5",
                Key::Enter,
            );
            assert!((shell::transparency(host.app()).unfocused_multiplier - 1.50).abs() < 1e-6);

            // Unfocus: 25% * 1.50 = 37.5% transparent (0.625 alpha), 20% * 1.50 = 30% (0.70 alpha).
            host.runtime().window_focus(false);
            idle(&mut host);
            assert!((host.app().look.kit.c.bg_base.a - 0.625).abs() < 1e-4);
            assert!((host.app().look.kit.c.bg_deep.a - 0.70).abs() < 1e-4);

            // Refocus: returns cleanly to focused alphas.
            host.runtime().window_focus(true);
            idle(&mut host);
            assert!((host.app().look.kit.c.bg_base.a - 0.75).abs() < 1e-4);
            assert!((host.app().look.kit.c.bg_deep.a - 0.80).abs() < 1e-4);

            // Searching "compositor" matches the Frosted glass row and filters out unrelated rows.
            click(&mut host, "settings-search-field");
            for ch in "compositor".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            host.runtime().frame(0.2);
            idle(&mut host);
            assert!(is_mounted(&host, "settings-switch-frosted-glass"));
            assert!(!is_mounted(&host, "settings-switch-transparency"));
        },
    );
}

#[test]
fn appearance_scrollbar_controls_toggle_width_slider_and_update_look_live() {
    hosted(
        MODULE,
        "appearance_scrollbar_controls_toggle_width_slider_and_update_look_live",
        |mut host| {
            assert!(shell::preferences(host.app()).scrollbar_expand_on_hover);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                8
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(8.0)
            );

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");

            let _ = reveal_and_center(&mut host, "settings-switch-scrollbar-expand-on-hover");
            let tree = host.tree();
            assert!(!node_disabled(
                &tree,
                "settings-switch-scrollbar-expand-on-hover"
            ));
            for key in [
                "settings-scrollbar-hover-width",
                "settings-scrollbar-hover-width-field",
            ] {
                assert!(
                    !node_disabled(&tree, key),
                    "{key} starts enabled when hover expansion is on by default"
                );
            }

            // Step width up, down, by page, and verify clamping at min/max via keyboard on the slider.
            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Up);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                9
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(9.0)
            );

            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Down);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                8
            );

            step_slider(&mut host, "settings-scrollbar-hover-width", Key::PageUp);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                12
            );

            step_slider(&mut host, "settings-scrollbar-hover-width", Key::End);
            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Up);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                24
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(24.0)
            );

            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Home);
            step_slider(&mut host, "settings-scrollbar-hover-width", Key::Down);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                6
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(6.0)
            );

            // Direct text input commits on Enter, reverts invalid input, and commits on blur.
            type_number_input(
                &mut host,
                "settings-scrollbar-hover-width-field",
                "18",
                Key::Enter,
            );
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                18
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(18.0)
            );

            type_number_input(
                &mut host,
                "settings-scrollbar-hover-width-field",
                "99",
                Key::Enter,
            );
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                18
            );

            type_number_input(
                &mut host,
                "settings-scrollbar-hover-width-field",
                "14",
                Key::Tab,
            );
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                14
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(14.0)
            );

            // Turning the switch off disables both controls, persists `false`, and clears the Look token while preserving the stored width.
            click(&mut host, "settings-switch-scrollbar-expand-on-hover");
            assert!(!shell::preferences(host.app()).scrollbar_expand_on_hover);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                14
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                None
            );
            let tree = host.tree();
            for key in [
                "settings-scrollbar-hover-width",
                "settings-scrollbar-hover-width-field",
            ] {
                assert!(node_disabled(&tree, key));
            }

            strata_core::storage::writer::flush_at_exit();
            let persisted_text = std::fs::read_to_string(strata_desktop::settings::settings_path())
                .expect("read persisted settings after disabling scrollbar hover expansion");
            let persisted = strata_desktop::settings::parse_preferences(&persisted_text)
                .expect("parse persisted settings");
            assert!(!persisted.scrollbar_expand_on_hover);
            assert_eq!(persisted.scrollbar_hover_width.get(), 14);

            // Turning the switch back on re-enables both controls and restores the stored width in Look.
            click(&mut host, "settings-switch-scrollbar-expand-on-hover");
            assert!(shell::preferences(host.app()).scrollbar_expand_on_hover);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                14
            );
            assert_eq!(
                strata_kit::slots::scroll::hover_width(&host.app().look),
                Some(14.0)
            );
            let tree = host.tree();
            for key in [
                "settings-scrollbar-hover-width",
                "settings-scrollbar-hover-width-field",
            ] {
                assert!(!node_disabled(&tree, key));
            }

            // Settings search finds both scrollbar rows by title and by keyword.
            click(&mut host, "settings-search-field");
            for ch in "accessibility".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            host.runtime().frame(0.2);
            idle(&mut host);
            assert!(is_mounted(
                &host,
                "settings-switch-scrollbar-expand-on-hover"
            ));
            assert!(!is_mounted(&host, "settings-scrollbar-hover-width"));

            click(&mut host, "settings-search-clear");
            for ch in "scrollbar".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            host.runtime().frame(0.2);
            idle(&mut host);
            assert!(is_mounted(
                &host,
                "settings-switch-scrollbar-expand-on-hover"
            ));
            assert!(is_mounted(&host, "settings-scrollbar-hover-width"));
            assert!(is_mounted(&host, "settings-scrollbar-hover-width-field"));
        },
    );
}

fn click_chrome(host: &mut Offscreen, key: &str) {
    let rect = node_bounds(&host.tree(), key).expect("chrome node bounds");
    click_at(host, rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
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

fn assert_wide_rail(host: &Offscreen) {
    assert_eq!(
        (
            is_mounted(host, "settings-search-field"),
            is_mounted(host, COMPACT_SEARCH_KEY),
            is_mounted(host, COMPACT_SEARCH_POPOVER_KEY),
        ),
        (true, false, false),
        "wide rail mounts inline search without compact button or popover"
    );
    assert_eq!(
        (
            element_help(host, "settings-nav-general"),
            element_help(host, "settings-nav-theme"),
        ),
        (None, None),
        "labelled wide nav buttons carry no tooltips"
    );
}

fn assert_compact_rail(host: &Offscreen) {
    assert_eq!(
        (
            is_mounted(host, COMPACT_SEARCH_KEY),
            is_mounted(host, "settings-search-field"),
            is_mounted(host, COMPACT_SEARCH_POPOVER_KEY),
        ),
        (true, false, false),
        "compact rail mounts icon-only search button without inline search or open popover"
    );
    assert_eq!(
        (
            element_help(host, COMPACT_SEARCH_KEY).as_deref(),
            element_help(host, "settings-nav-general").as_deref(),
            element_help(host, "settings-nav-theme").as_deref(),
        ),
        (Some("Search settings"), Some("General"), Some("Appearance")),
        "icon-only compact rail buttons expose tooltips"
    );
}

#[test]
fn compact_rail_collapses_on_narrow_window_and_popover_search_filters_and_dismisses() {
    hosted(
        MODULE,
        "compact_rail_collapses_on_narrow_window_and_popover_search_filters_and_dismisses",
        |mut host| {
            click(&mut host, "header-settings");
            assert_wide_rail(&host);

            resize_window(&mut host, (800.0, 720.0));
            assert_compact_rail(&host);

            click(&mut host, "settings-nav-theme");
            assert_eq!(host.app().settings_dialog.page, PageId::Appearance);

            click_chrome(&mut host, COMPACT_SEARCH_KEY);
            assert_eq!(
                (
                    is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY),
                    is_mounted(&host, "settings-search-field"),
                    SettingsDialog::keyboard(host.app()),
                ),
                (true, true, Some(Holds::Modal { field: true }))
            );

            type_text(&mut host, "Folder peeking");
            assert_eq!(
                (
                    is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY),
                    host.app().settings_dialog.page,
                    is_mounted(&host, "settings-switch-peeking"),
                    is_mounted(&host, "settings-switch-previews"),
                ),
                (true, PageId::General, true, false)
            );

            // First Escape clears the query; second Escape dismisses only the popover.
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                (
                    host.app().settings_dialog.search.text().is_empty(),
                    is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY),
                    host.app().settings_dialog.is_open(),
                ),
                (true, true, true)
            );
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                (
                    is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY),
                    host.app().settings_dialog.is_open(),
                ),
                (false, true)
            );

            // Enter jumps to the matched row and closes the popover.
            click_chrome(&mut host, COMPACT_SEARCH_KEY);
            type_text(&mut host, "Folder peeking");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                (
                    is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY),
                    host.app().settings_dialog.is_open(),
                    is_mounted(&host, "settings-switch-peeking"),
                ),
                (false, true, true)
            );

            // Widening back above the compact breakpoint dismisses the popover and clears nav tooltips.
            click_chrome(&mut host, COMPACT_SEARCH_KEY);
            assert!(is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY));
            resize_window(&mut host, (1280.0, 800.0));
            assert_wide_rail(&host);
        },
    );
}

#[test]
fn compact_search_popover_exposes_named_dialog_and_dismisses_on_escape() {
    hosted(
        MODULE,
        "compact_search_popover_exposes_named_dialog_and_dismisses_on_escape",
        |mut host| {
            click(&mut host, "header-settings");
            resize_window(&mut host, (640.0, 480.0));
            assert_compact_rail(&host);

            click_chrome(&mut host, COMPACT_SEARCH_KEY);
            let tree = host.tree();
            let dialogs = view::all(&tree, &|node| node["key"] == COMPACT_SEARCH_POPOVER_KEY);
            assert_eq!(
                dialogs.len(),
                1,
                "compact search popover should be exposed in AccessKit"
            );
            assert_eq!(dialogs[0]["role"], "dialog");
            assert_eq!(view::text(dialogs[0], "name"), "Search settings");
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-search-field"),
                "opening compact search popover focuses the search input"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !is_mounted(&host, COMPACT_SEARCH_POPOVER_KEY),
                "Escape dismisses the compact search popover"
            );
            assert!(
                host.app().settings_dialog.is_open(),
                "dismissing the compact search popover keeps Settings open"
            );
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some(COMPACT_SEARCH_KEY),
                "dismissing the compact search popover restores focus to Search settings"
            );
        },
    );
}

#[test]
fn language_restart_now_respects_sibling_close_guard_and_closes_all_windows() {
    use std::{
        rc::Rc,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use strata_core::{i18n::Language, model::Location};

    use crate::{
        error_dialog,
        startup::{self, UiThread},
        test_support::{fixture, held, in_own_process},
    };

    in_own_process(
        &format!(
            "{MODULE}::language_restart_now_respects_sibling_close_guard_and_closes_all_windows"
        ),
        &[],
        || {
            let folder = fixture();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for host in [&mut first, &mut second] {
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| {
                        h.app()
                            .browser()
                            .with_column_entries(0, |entries| {
                                entries.iter().any(|e| e.display_name == "todo.txt")
                            })
                            .unwrap_or(false)
                    }),
                    "folder listed"
                );
            }

            let spawns = Arc::new(AtomicUsize::new(0));
            let hook_spawns = Arc::clone(&spawns);
            first.app_mut().settings_dialog.restart_hook = Some(Rc::new(move || {
                hook_spawns.fetch_add(1, Ordering::SeqCst);
                true
            }));

            // Open Settings in window 1 and pick a non-startup language so "Restart now" appears.
            click(&mut first, "header-settings");
            first.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.language = Language::French);
            });
            idle(&mut first);
            assert!(shell::language_restart_required(first.app()));

            // With an active file operation in sibling window 2, clicking "Restart now" aborts cleanly.
            second.runtime().update(|app, _| {
                held::busy(&app.browser, "todo.txt");
            });
            click(&mut first, "settings-language-restart");
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                0,
                "relaunch waiter must not start when a sibling window refuses close"
            );
            assert!(!shell::close_requested(first.app()));
            assert!(!shell::close_requested(second.app()));
            assert!(
                error_dialog::shown_details(first.app()).is_some(),
                "refusal notice shown over Settings"
            );

            // Dismiss error dialog, replace the busy sibling with an idle one, and click "Restart now".
            press(&mut first, Key::Escape, Mods::default());
            assert!(error_dialog::shown_details(first.app()).is_none());
            drop(second);
            let mut sibling = Offscreen::new(ui, shell::share_settings(first.app()));
            sibling.app().open(Location::local(folder.path()));
            assert!(sibling.run_until(PATIENCE, |h| h.app().sidebar.is_started()));

            click(&mut first, "settings-language-restart");
            assert_eq!(
                spawns.load(Ordering::SeqCst),
                1,
                "relaunch waiter started once"
            );
            assert!(shell::close_requested(first.app()));
            assert!(
                sibling.run_until(PATIENCE, |h| shell::close_requested(h.app())),
                "sibling window closes when Restart now succeeds"
            );
        },
    );
}

#[test]
fn settings_dialog_choice_menu_honors_structural_escape_alias_and_ignores_typed_arrows() {
    hosted(
        MODULE,
        "settings_dialog_choice_menu_honors_structural_escape_alias_and_ignores_typed_arrows",
        |mut host| {
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ESCAPE};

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

            press(
                &mut host,
                Key::Text(",".into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            assert!(host.app().settings_dialog.is_open());
            click(&mut host, "settings-choice-date-format-toggle");
            assert!(
                host.app().settings_dialog.open_choice.is_some(),
                "choice dropdown opened"
            );
            let before = host.runtime().presented_focus_key().map(str::to_owned);

            // Plain 'j' must not move focus in Settings choice menus.
            press(&mut host, Key::Text("j".into()), Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                before.as_deref(),
                "plain 'j' must not step Settings choice menu"
            );

            // Structural Escape alias (Ctrl+[) closes the choice dropdown.
            press(
                &mut host,
                Key::Text("[".into()),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            );
            assert!(
                host.app().settings_dialog.open_choice.is_none(),
                "structural Escape alias closed choice dropdown"
            );
            assert!(
                host.app().settings_dialog.open,
                "closing dropdown kept Settings open"
            );
        },
    );
}

#[test]
fn inline_message_ignores_ctrl_escape_and_dismisses_on_plain_escape_and_alias() {
    hosted(
        MODULE,
        "inline_message_ignores_ctrl_escape_and_dismisses_on_plain_escape_and_alias",
        |mut host| {
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ESCAPE};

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

            click(&mut host, "header-settings");
            assert!(host.app().settings_dialog.is_open());
            click(&mut host, "settings-nav-keyboard");

            let open_inline = |host: &mut Offscreen| {
                click(host, "settings-keymap-reset-all");
                assert!(is_mounted(host, "settings-keymap-reset-all-dialog"));
            };

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };

            open_inline(&mut host);
            press(&mut host, Key::Escape, ctrl);
            assert!(
                is_mounted(&host, "settings-keymap-reset-all-dialog"),
                "Ctrl+Escape must not dismiss Settings inline message"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !is_mounted(&host, "settings-keymap-reset-all-dialog"),
                "plain Escape dismisses Settings inline message"
            );

            open_inline(&mut host);
            press(&mut host, Key::Text("[".into()), ctrl);
            assert!(
                !is_mounted(&host, "settings-keymap-reset-all-dialog"),
                "structural Ctrl+[ Escape alias dismisses Settings inline message"
            );
            assert!(
                host.app().settings_dialog.is_open(),
                "dismissing inline message keeps Settings open"
            );
        },
    );
}

fn deliver_test_save_notice(host: &mut Offscreen) {
    host.runtime().update(|app: &mut crate::App, tx| {
        let delivered = super::deliver_save_notice(
            app,
            crate::settings::PendingSaveNotice {
                title: "Settings can't be saved".to_owned(),
                summary: "Changes last only until Strata closes".to_owned(),
                message: "Could not write /tmp/settings.toml: permission denied".to_owned(),
            },
            |can_show| can_show,
            tx,
        );
        assert!(
            delivered,
            "save notice should deliver while window is active"
        );
    });
    idle(host);
}

fn assert_save_notice_isolated(host: &mut Offscreen) {
    let tree = host.tree();
    assert!(
        host.elements().iter().any(
            |e| !e.exiting && e.key.as_deref() == Some(strata_components::dialog::BACKDROP_KEY)
        ),
        "full-window modal backdrop must be mounted while save notice is open"
    );
    assert!(
        view::all(&tree, &|n| {
            n["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("settings-nav-"))
        })
        .is_empty(),
        "background Settings nav buttons must not leak into AccessKit while save notice is open"
    );
    assert!(
        view::all(&tree, &|n| n["key"] == "settings-save-notice-dialog").len() == 1,
        "save notice dialog must be present in AccessKit"
    );
    assert!(
        !view::all(&tree, &|n| {
            view::text(n, "name") == "Changes last only until Strata closes"
        })
        .is_empty(),
        "save notice summary must be exposed in AccessKit"
    );
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some("settings-save-notice-primary"),
        "Close primary button should start focused"
    );
}

#[test]
fn save_notice_over_settings_isolates_a11y_and_restores_focus_on_dismiss() {
    hosted(
        MODULE,
        "save_notice_over_settings_isolates_a11y_and_restores_focus_on_dismiss",
        |mut host| {
            click(&mut host, "header-settings");
            assert!(host.app().settings_dialog.is_open());
            host.runtime().update(|_: &mut crate::App, tx| {
                tx.focus("settings-nav-general", true);
            });
            idle(&mut host);

            for dismiss_action in [
                |h: &mut Offscreen| press(h, Key::Escape, Mods::default()),
                |h: &mut Offscreen| press(h, Key::Enter, Mods::default()),
                |h: &mut Offscreen| click(h, "settings-save-notice-close"),
                |h: &mut Offscreen| click_at(h, 5.0, 5.0),
            ] {
                deliver_test_save_notice(&mut host);
                assert_save_notice_isolated(&mut host);
                dismiss_action(&mut host);
                assert!(!host.app().settings_dialog.notice.is_open());
                assert!(host.app().settings_dialog.is_open());
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some("settings-nav-general"),
                    "dismissing save notice restores focus to its Settings opener"
                );
            }
        },
    );
}

#[test]
fn theme_catalog_shows_empty_state_when_search_has_no_matches() {
    fn has_theme_cards(tree: &Value) -> bool {
        !view::all(tree, &|n| {
            n["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("settings-theme-card-"))
        })
        .is_empty()
    }
    hosted(
        MODULE,
        "theme_catalog_shows_empty_state_when_search_has_no_matches",
        |mut host| {
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");

            let initial = host.tree();
            assert!(
                has_theme_cards(&initial),
                "Theme Library should list bundled theme cards initially"
            );
            assert!(
                view::all(&initial, &|n| n["key"] == THEME_CATALOG_EMPTY_KEY).is_empty(),
                "empty state must stay hidden while theme cards match"
            );

            click(&mut host, "settings-theme-search");
            type_text(&mut host, "zzzzzz");

            let empty_tree = host.tree();
            assert!(
                !has_theme_cards(&empty_tree),
                "unmatched query should hide all theme cards"
            );
            let status_nodes = view::all(&empty_tree, &|n| n["key"] == THEME_CATALOG_EMPTY_KEY);
            assert_eq!(
                status_nodes.len(),
                1,
                "unmatched query should render the Theme Library empty-state status node"
            );
            assert_eq!(status_nodes[0]["role"], "status");
            assert_eq!(view::text(status_nodes[0], "name"), "No matching themes");

            click(&mut host, "settings-theme-search-clear");

            let restored = host.tree();
            assert!(
                view::all(&restored, &|n| n["key"] == THEME_CATALOG_EMPTY_KEY).is_empty(),
                "clearing the search query should remove the empty-state message"
            );
            assert!(
                has_theme_cards(&restored),
                "clearing the search query should restore theme cards"
            );
        },
    );
}

#[test]
fn settings_dialog_opens_and_closes_instantly_without_fade_transition() {
    hosted(
        MODULE,
        "settings_dialog_opens_and_closes_instantly_without_fade_transition",
        |mut host| {
            assert!(
                host.app().look.animations,
                "test requires interface animations enabled"
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text(",".into()),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            host.runtime().frame(1.0 / 60.0);
            assert!(host.app().settings_dialog.is_open());

            for key in ["settings-layer", strata_components::dialog::BACKDROP_KEY] {
                let opacity = host
                    .elements()
                    .into_iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("expected {key} mounted on first open frame"))
                    .layer_opacity;
                assert!(
                    (opacity - 1.0).abs() < 1e-4,
                    "{key} must open at full opacity without fade, got {opacity}"
                );
            }

            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            host.runtime().frame(1.0 / 60.0);
            assert!(!host.app().settings_dialog.is_open());

            let exiting_settings = host.elements().into_iter().any(|el| {
                el.exiting
                    && matches!(
                        el.key.as_deref(),
                        Some(
                            "settings-layer"
                                | "settings-dialog"
                                | strata_components::dialog::BACKDROP_KEY
                        )
                    )
            });
            assert!(
                !exiting_settings,
                "closing Settings must unmount immediately without a fade-out exit transition"
            );
        },
    );
}

#[test]
fn settings_search_query_persists_across_close_reopen_refreshes_and_clears_explicitly() {
    hosted(
        MODULE,
        "settings_search_query_persists_across_close_reopen_refreshes_and_clears_explicitly",
        |mut host| {
            let ctrl_comma = |host: &mut Offscreen| {
                press(
                    host,
                    Key::Text(",".into()),
                    Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                );
            };

            ctrl_comma(&mut host);
            click(&mut host, "settings-search-field");
            type_text(&mut host, "units");
            assert_eq!(host.app().settings_dialog.search.text(), "units");
            assert!(is_mounted(&host, "settings-units"));
            assert!(!is_mounted(&host, "settings-switch-peeking"));

            // Closing Settings while focus is outside search preserves query and filtered rows.
            click(&mut host, "settings-nav-general");
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());

            ctrl_comma(&mut host);
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(host.app().settings_dialog.search.text(), "units");
            assert!(host.app().settings_dialog.search.searching());
            assert!(is_mounted(&host, "settings-units"));
            assert!(!is_mounted(&host, "settings-switch-peeking"));

            // Closing via Close button while search input has focus clears focus but retains query.
            click(&mut host, "settings-search-field");
            click_chrome(&mut host, "settings-close");
            assert!(!host.app().settings_dialog.is_open());
            assert!(!host.app().settings_dialog.search.edit().focused);
            ctrl_comma(&mut host);
            assert_eq!(host.app().settings_dialog.search.text(), "units");
            assert!(is_mounted(&host, "settings-units"));

            // Escape while search input is focused clears the query without closing Settings.
            click(&mut host, "settings-search-field");
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.is_open());
            assert!(host.app().settings_dialog.search.text().is_empty());
            assert!(is_mounted(&host, "settings-switch-peeking"));

            // Reopening with a no-results query preserves it and focuses the search field rather
            // than an unmounted nav button.
            type_text(&mut host, "zzzzzz");
            assert!(host.app().settings_dialog.search.no_results());
            click_chrome(&mut host, "settings-close");
            assert!(!host.app().settings_dialog.is_open());

            ctrl_comma(&mut host);
            assert_eq!(host.app().settings_dialog.search.text(), "zzzzzz");
            assert!(host.app().settings_dialog.search.no_results());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-search-field"),
                "reopening with no matching nav entries focuses the search input"
            );

            // Clear button still empties the query cleanly.
            click(&mut host, "settings-search-clear");
            assert!(host.app().settings_dialog.search.text().is_empty());
            assert!(!host.app().settings_dialog.search.no_results());

            // Changing the search index while closed (rebinding a shortcut) refreshes hits on reopen.
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::RENAME};
            click(&mut host, "settings-search-field");
            type_text(&mut host, "F12");
            assert!(host.app().settings_dialog.search.no_results());
            click_chrome(&mut host, "settings-close");

            host.runtime().update(|app: &mut crate::App, _| {
                shell::saved(app).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        RENAME,
                        vec![Binding::plain(DesktopKey::F12)],
                    );
                });
            });
            idle(&mut host);

            ctrl_comma(&mut host);
            assert_eq!(host.app().settings_dialog.search.text(), "F12");
            assert!(
                !host.app().settings_dialog.search.no_results(),
                "reopening Settings refreshes preserved search matches against updated keymap"
            );
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
        },
    );
}

#[test]
fn stacked_animated_dialog_closing_over_instant_settings_shields_underlying_settings_controls() {
    hosted(
        MODULE,
        "stacked_animated_dialog_closing_over_instant_settings_shields_underlying_settings_controls",
        |mut host| {
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::RENAME};
            assert!(
                host.app().look.animations,
                "test requires interface animations enabled"
            );
            host.runtime().update(|app: &mut crate::App, _| {
                shell::saved(app).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        RENAME,
                        vec![Binding::plain(DesktopKey::F12)],
                    );
                });
            });
            idle(&mut host);

            let has_key = |host: &Offscreen, key: &str| {
                host.runtime_ref()
                    .elements()
                    .iter()
                    .any(|el| el.key.as_deref() == Some(key))
            };

            click(&mut host, "header-settings");
            assert!(host.app().settings_dialog.is_open());
            click(&mut host, "settings-nav-keyboard");
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);
            assert!(
                !has_key(&host, strata_components::dialog::CLOSING_SHIELD_KEY)
                    && !has_key(&host, super::STACKED_CLOSING_SHIELD_KEY),
                "instant Settings alone must mount neither outer nor stacked closing shield"
            );

            let appearance_nav = node_bounds(&host.tree(), "settings-nav-theme")
                .expect("Appearance nav button bounds");
            let ax = appearance_nav[0] + appearance_nav[2] * 0.5;
            let ay = appearance_nav[1] + appearance_nav[3] * 0.5;

            click(&mut host, "settings-keymap-reset-all");
            assert!(is_mounted(&host, "settings-keymap-reset-all-dialog"));
            for _ in 0..20 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            assert!(
                has_key(&host, super::STACKED_CLOSING_SHIELD_KEY),
                "stacked closing shield arms while animated sub-dialog is open over Settings"
            );
            assert!(
                !has_key(&host, strata_components::dialog::CLOSING_SHIELD_KEY),
                "outer closing shield stays disarmed while instant Settings is open"
            );

            let step_click = |host: &mut Offscreen, x: f32, y: f32| {
                host.runtime().pointer_move(x, y);
                host.runtime().pointer_down(x, y);
                host.runtime().pointer_up(x, y);
                let _ = host.step_virtual(1.0 / 60.0);
            };

            // First click over Appearance nav dismisses the stacked confirmation and starts exit.
            step_click(&mut host, ax, ay);
            assert!(!is_mounted(&host, "settings-keymap-reset-all-dialog"));
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(host.app().settings_dialog.page, PageId::Keyboard);

            // Second click 20 ms later must be swallowed by the stacked closing shield.
            let _ = host.step_virtual(0.02);
            assert!(
                has_key(&host, super::STACKED_CLOSING_SHIELD_KEY),
                "stacked closing shield remains mounted while sub-dialog exit animation fades"
            );
            step_click(&mut host, ax, ay);
            step_click(&mut host, 10.0, 10.0);
            assert!(
                host.app().settings_dialog.is_open(),
                "rapid click inside or outside Settings during sub-dialog close must not dismiss Settings"
            );
            assert_eq!(
                host.app().settings_dialog.page,
                PageId::Keyboard,
                "rapid click during sub-dialog close must not leak through to Appearance nav"
            );

            // Once the exit animation finishes, the stacked shield unmounts and Appearance works.
            for _ in 0..30 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            assert!(
                !has_key(&host, super::STACKED_CLOSING_SHIELD_KEY),
                "stacked closing shield must unmount once sub-dialog exit settles"
            );
            step_click(&mut host, ax, ay);
            idle(&mut host);
            assert_eq!(
                host.app().settings_dialog.page,
                PageId::Appearance,
                "Appearance nav must respond once stacked sub-dialog close animation finishes"
            );
        },
    );
}

#[test]
fn reset_all_confirmation_routes_unmodified_left_right_across_footer_buttons() {
    hosted(
        MODULE,
        "reset_all_confirmation_routes_unmodified_left_right_across_footer_buttons",
        |mut host| {
            use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ESCAPE};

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
            idle(&mut host);

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-keyboard");
            click(&mut host, "settings-keymap-reset-all");
            assert!(is_mounted(&host, "settings-keymap-reset-all-dialog"));
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-reset-all-primary"),
                "Reset all dialog starts focused on Reset"
            );

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            press(&mut host, Key::Left, ctrl);
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-reset-all-primary"),
                "Ctrl+Left must not move footer focus"
            );

            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-reset-all-secondary"),
                "Left moves focus from Reset to Cancel"
            );

            press(&mut host, Key::Right, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-reset-all-primary"),
                "Right moves focus back from Cancel to Reset"
            );
        },
    );
}

#[test]
fn dialog_dropdowns_open_on_unmodified_down_and_ignore_modified_down() {
    hosted(
        MODULE,
        "dialog_dropdowns_open_on_unmodified_down_and_ignore_modified_down",
        |mut host| {
            click(&mut host, "header-settings");

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };

            // Settings choice_menu trigger opens on unmodified Down.
            host.runtime()
                .update(|_, tx| tx.focus("settings-choice-date-format-toggle", true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl);
            assert_eq!(
                host.app().settings_dialog.open_choice,
                None,
                "Ctrl+Down must not open choice menu"
            );
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                host.app().settings_dialog.open_choice,
                Some("date-format"),
                "unmodified Down opens focused choice menu"
            );
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-choice-date-format-opt-0"),
                "opening choice menu via Down focuses its first option"
            );
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                host.app().settings_dialog.open_choice,
                Some("date-format"),
                "Down inside an open choice menu navigates options rather than closing"
            );
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-choice-date-format-opt-1")
            );
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(host.app().settings_dialog.open_choice, None);

            // Settings font_picker trigger opens on unmodified Down.
            click(&mut host, "settings-nav-theme");
            host.runtime()
                .update(|_, tx| tx.focus(super::font_picker::TOGGLE_KEY, true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl);
            assert!(
                !host.app().settings_dialog.font_picker.is_open(),
                "Ctrl+Down must not open font picker"
            );
            press(&mut host, Key::Down, Mods::default());
            assert!(
                host.app().settings_dialog.font_picker.is_open(),
                "unmodified Down opens focused font picker"
            );
            assert!(
                host.app().settings_dialog.font_picker.has_focused_field(),
                "opening font picker via Down focuses its search field"
            );
        },
    );
}

#[test]
fn settings_nav_rail_and_segmented_controls_support_arrow_navigation() {
    hosted(
        MODULE,
        "settings_nav_rail_and_segmented_controls_support_arrow_navigation",
        |mut host| {
            click(&mut host, "header-settings");
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-nav-general")
            );

            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-nav-theme"),
                "Down moves focus along the Settings nav rail"
            );
            press(&mut host, Key::End, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-nav-about"),
                "End jumps to the last Settings nav item"
            );
            press(&mut host, Key::Home, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-nav-general"),
                "Home jumps back to the first Settings nav item"
            );

            // Tab still traverses controls normally.
            press(&mut host, Key::Tab, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-nav-theme"),
                "Tab continues to move normally across Settings controls"
            );

            // Segmented controls support Left/Right/Home/End without altering Tab order.
            click(&mut host, "settings-nav-keyboard");
            host.runtime()
                .update(|_, tx| tx.focus("settings-keymap-maps-0", true));
            idle(&mut host);
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-maps-1"),
                "Right moves focus across segmented toggle buttons"
            );
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-keymap-maps-0"),
                "Left moves focus back across segmented toggle buttons"
            );
        },
    );
}

fn nav_icon_atlas_uv(
    host: &mut Offscreen,
    glyph: &'static rune::Icon,
    size: f32,
) -> ([f32; 2], f32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "icon sizes are small positive point values"
    )]
    let canvas = (size - 1.0 / 64.0).ceil().max(1.0) as u32;
    let quad = host
        .runtime()
        .text
        .icon_quad_sized(
            glyph,
            (canvas, size),
            [0.0, 0.0],
            rune::text::Facing::Upright,
        )
        .expect("nav icon rasterizes into glyph atlas");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "atlas UV y coordinate is non-negative"
    )]
    let page = (quad.uv[1] as u32) / rune::text::ATLAS_SIZE;
    #[expect(
        clippy::cast_precision_loss,
        reason = "atlas page offset fits exactly in f32"
    )]
    let uv = [
        quad.uv[0],
        quad.uv[1] - (page * rune::text::ATLAS_SIZE) as f32,
    ];
    #[expect(clippy::cast_precision_loss, reason = "atlas page index fits in f32")]
    (uv, page as f32)
}

fn assert_nav_rail_paints_expected_icons(host: &mut Offscreen, mode: &str) {
    let mut painted_slots = std::collections::BTreeSet::new();
    for entry in super::NAVIGATION.iter().filter(|e| super::entry_shown(e)) {
        let nav_key = entry.id.nav_key();
        let segment = format!("{nav_key}/");
        let icon_el = host
            .elements()
            .into_iter()
            .find(|el| !el.exiting && el.role == "icon" && el.path.contains(&segment))
            .unwrap_or_else(|| panic!("{mode}: missing icon inside {nav_key}"));
        let size = icon_el.rect[2].min(icon_el.rect[3]);
        let glyph = host.app().look.icon(entry.icon);
        let want = nav_icon_atlas_uv(host, glyph, size);
        let slot_key = (
            want.0[0].round() as i32,
            want.0[1].round() as i32,
            want.1.round() as i32,
        );
        assert!(
            painted_slots.insert(slot_key),
            "{mode}: {nav_key} ({}) shares a glyph atlas slot with another nav item",
            glyph.name
        );
        let matched = host.runtime().instances.iter().any(|inst| {
            (inst.rect[0] - icon_el.rect[0]).abs() <= 1.5
                && (inst.rect[1] - icon_el.rect[1]).abs() <= 1.5
                && (inst.uv[0] - want.0[0]).abs() < 0.5
                && (inst.uv[1] - want.0[1]).abs() < 0.5
                && (inst.params[0] - want.1).abs() < 0.5
        });
        assert!(
            matched,
            "{mode}: {nav_key} should paint expected icon {}",
            glyph.name
        );
    }
}

#[test]
fn settings_nav_rail_renders_distinct_main_parity_icons_in_wide_and_compact_modes() {
    use strata_kit::icons::IconName;

    let expected = [
        (PageId::General, IconName::Sliders),
        (PageId::Appearance, IconName::Palette),
        (PageId::Actions, IconName::Play),
        (PageId::Keyboard, IconName::Keyboard),
        (PageId::Integrations, IconName::Blocks),
        (PageId::Updates, IconName::Downloads),
        (PageId::Diagnostics, IconName::Stethoscope),
        (PageId::About, IconName::Info),
    ];
    let actual: Vec<_> = super::NAVIGATION
        .iter()
        .map(|entry| (entry.id, entry.icon))
        .collect();
    assert_eq!(actual, expected);

    hosted(
        MODULE,
        "settings_nav_rail_renders_distinct_main_parity_icons_in_wide_and_compact_modes",
        |mut host| {
            click(&mut host, "header-settings");
            assert_nav_rail_paints_expected_icons(&mut host, "wide");

            resize_window(&mut host, (640.0, 480.0));
            assert_compact_rail(&host);
            assert_nav_rail_paints_expected_icons(&mut host, "compact");
        },
    );
}
