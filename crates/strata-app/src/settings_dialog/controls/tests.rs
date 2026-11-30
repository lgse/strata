// SPDX-License-Identifier: MIT

use std::fs;

use rune::{ElementInfo, Icon, Key, Mods, text::Facing};
use serde_json::Value;
use strata_core::{i18n::tr, model::SortKey};
use strata_desktop::{
    services::{ManagedInstall, UpdateMethod},
    settings::sort_preferences,
};
use strata_kit::icons::IconName;

use super::{DISABLED_OPACITY, PAGE_SCROLL};
use crate::{
    App, folder_views,
    host::offscreen::Offscreen,
    launch,
    settings_dialog::{
        responsive::ResponsiveLayout,
        tests::{click, has_state, press},
    },
    shell,
    test_support::{
        PATIENCE, hosted, hosted_after,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::controls::tests";
const SLIDER_DISABLED_OPACITY: f32 = 0.5;

fn element_layer_opacity(host: &Offscreen, key: &str) -> f32 {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing mounted element {key:?}"))
        .layer_opacity
}

fn row_title_layer_opacity(host: &Offscreen, row_id: &str, title: &str) -> f32 {
    let row_segment = format!("settings-search-row-{row_id}/");
    let want = tr(title);
    host.elements()
        .into_iter()
        .find(|el| {
            !el.exiting
                && el.path.contains(&row_segment)
                && el.text.as_deref() == Some(want.as_str())
        })
        .unwrap_or_else(|| panic!("missing row title {want:?} inside {row_segment:?}"))
        .layer_opacity
}

fn assert_opacity(actual: f32, expected: f32, context: &str) {
    assert!(
        (actual - expected).abs() < 0.01,
        "{context}: expected effective layer opacity {expected:.2}, got {actual:.4}"
    );
}

fn seed_omarchy_theme() {
    let state = launch::home_directory().join(".local/state/omarchy/current");
    let theme_dir = state.join("theme");
    fs::create_dir_all(&theme_dir).expect("create omarchy theme dir");
    fs::write(state.join("theme.name"), "qa-theme\n").expect("write omarchy theme name");
    fs::write(
        theme_dir.join("colors.toml"),
        "background = \"#112233\"\nforeground = \"#ddeeff\"\naccent = \"#445566\"\n",
    )
    .expect("write omarchy colors.toml");
}

fn assert_channel_row_opacity(host: &Offscreen, expected: f32, context: &str) {
    assert_opacity(
        element_layer_opacity(host, "settings-choice-release-channel-toggle"),
        expected,
        &format!("{context} toggle"),
    );
    assert_opacity(
        row_title_layer_opacity(host, "channel", "Release channel"),
        expected,
        &format!("{context} title"),
    );
}

#[test]
fn disabled_release_channel_row_dims_once_across_layouts_and_managed_installs() {
    hosted(
        MODULE,
        "disabled_release_channel_row_dims_once_across_layouts_and_managed_installs",
        |mut host| {
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::InPlace, None);
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.check_for_updates = false);
            });
            idle(&mut host);

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");

            assert!(!ResponsiveLayout::for_app(host.app()).compact_content);
            assert_channel_row_opacity(&host, DISABLED_OPACITY, "inline disabled Release channel");

            // Switch to compact/stacked layout (stacked_option_row) and verify single dim.
            host.runtime().set_system_text_scale(1.5);
            assert!(host.run_until(PATIENCE, |h| {
                ResponsiveLayout::for_app(h.app()).compact_content
            }));
            assert_channel_row_opacity(&host, DISABLED_OPACITY, "stacked disabled Release channel");

            // Return to inline layout and enable auto-updates: row and toggle must be undimmed.
            host.runtime().set_system_text_scale(1.0);
            assert!(host.run_until(PATIENCE, |h| {
                !ResponsiveLayout::for_app(h.app()).compact_content
            }));
            click(&mut host, "settings-switch-auto-updates");
            assert_channel_row_opacity(&host, 1.0, "enabled Release channel");

            // Package-managed install forces channel_row's managed branch: still single-dimmed.
            let managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .expect("managed install");
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::Omarchy, Some(managed));
            idle(&mut host);

            assert_channel_row_opacity(&host, DISABLED_OPACITY, "inline managed Release channel");

            host.runtime().set_system_text_scale(1.5);
            assert!(host.run_until(PATIENCE, |h| {
                ResponsiveLayout::for_app(h.app()).compact_content
            }));
            assert_channel_row_opacity(&host, DISABLED_OPACITY, "stacked managed Release channel");
        },
    );
}

#[test]
fn disabled_decoding_backend_and_standalone_sort_direction_dim_once() {
    hosted(
        MODULE,
        "disabled_decoding_backend_and_standalone_sort_direction_dim_once",
        |mut host| {
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| {
                    s.set_hardware_accelerated_video_previews(false);
                });
                let (_, dir, cmp) = sort_preferences(shell::preferences(app)).sort_options();
                folder_views::set_default_sort(app, (SortKey::Unsorted, dir, cmp), tx);
                shell::sync_live_preferences(app, tx);
            });
            idle(&mut host);

            click(&mut host, "header-settings");

            assert_opacity(
                element_layer_opacity(&host, "settings-choice-video-backend-toggle"),
                DISABLED_OPACITY,
                "disabled Decoding backend toggle",
            );
            assert_opacity(
                row_title_layer_opacity(&host, "video-backend-row", "Decoding backend"),
                DISABLED_OPACITY,
                "disabled Decoding backend title",
            );

            // Under Unsorted, Default sort direction is disabled standalone inside an enabled row.
            assert_opacity(
                element_layer_opacity(&host, "settings-choice-default-sort-dir-toggle"),
                DISABLED_OPACITY,
                "standalone disabled Default sort direction toggle",
            );
            assert_opacity(
                element_layer_opacity(&host, "settings-choice-default-sort-key-toggle"),
                1.0,
                "enabled Default sort key toggle",
            );
            assert_opacity(
                row_title_layer_opacity(&host, "default-sort", "Default sort"),
                1.0,
                "enabled Default sort row title",
            );
        },
    );
}

#[test]
fn disabled_omarchy_variant_and_transparency_rows_dim_once() {
    hosted_after(
        MODULE,
        "disabled_omarchy_variant_and_transparency_rows_dim_once",
        seed_omarchy_theme,
        |mut host| {
            assert!(
                shell::themes(host.app()).omarchy_available(),
                "seeded Omarchy theme should be detected"
            );
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.mode = "theme".to_owned());
                shell::follow_look_tx(app, tx);
            });
            idle(&mut host);

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");

            assert_opacity(
                element_layer_opacity(&host, "settings-choice-omarchy-variant-toggle"),
                DISABLED_OPACITY,
                "disabled Omarchy variant toggle",
            );
            assert_opacity(
                row_title_layer_opacity(&host, "omarchy-variant", "Omarchy variant"),
                DISABLED_OPACITY,
                "disabled Omarchy variant title",
            );

            // Transparency sub-rows: Switch and SliderField controls also dim once, never twice.
            assert_opacity(
                element_layer_opacity(&host, "settings-switch-frosted-glass"),
                DISABLED_OPACITY,
                "disabled Frosted glass switch",
            );
            assert_opacity(
                row_title_layer_opacity(&host, "frosted-glass", "Frosted glass"),
                DISABLED_OPACITY,
                "disabled Frosted glass title",
            );

            assert_opacity(
                element_layer_opacity(&host, "settings-background-transparency"),
                SLIDER_DISABLED_OPACITY,
                "disabled Background transparency slider",
            );
            assert_opacity(
                element_layer_opacity(&host, "settings-background-transparency-field-input"),
                DISABLED_OPACITY,
                "disabled Background transparency number field",
            );
            assert_opacity(
                row_title_layer_opacity(
                    &host,
                    "background-transparency",
                    "Background transparency",
                ),
                DISABLED_OPACITY,
                "disabled Background transparency title",
            );
        },
    );
}

fn assert_single_dropdown_button(tree: &Value, id: &str, title: &str) {
    let want_title = tr(title);
    let wrapper_key = format!("settings-choice-{id}");
    let toggle_key = format!("settings-choice-{id}-toggle");
    let wrapper_nodes = view::all(tree, &|node| node["key"] == wrapper_key);
    assert!(
        wrapper_nodes.is_empty(),
        "dropdown {id} must not expose a duplicate wrapper node {wrapper_key:?}"
    );
    let buttons = view::all(tree, &|node| {
        node["role"] == "button" && view::text(node, "name") == want_title
    });
    assert_eq!(
        buttons.len(),
        1,
        "dropdown {id} ({want_title}) must expose exactly one button node, found {}",
        buttons.len()
    );
    let button = buttons[0];
    assert_eq!(button["key"], toggle_key);
    assert!(
        !view::text(button, "description").is_empty(),
        "dropdown {id} must expose its current value as description"
    );
    assert!(
        has_state(button, "checked") || has_state(button, "unchecked"),
        "dropdown {id} must expose toggle button checked/unchecked state"
    );
    let nested_buttons = view::all(button, &|node| {
        node["role"] == "button" && node["key"] != toggle_key
    });
    assert!(
        nested_buttons.is_empty(),
        "dropdown {id} must not nest another button role inside {toggle_key}"
    );
}

fn assert_dropdowns(host: &Offscreen, dropdowns: &[(&str, &str)]) {
    let tree = host.tree();
    for &(id, title) in dropdowns {
        assert_single_dropdown_button(&tree, id, title);
    }
}

fn exercise_date_format_keyboard_and_pointer(host: &mut Offscreen) {
    let toggle_key = "settings-choice-date-format-toggle";
    let menu_key = "settings-choice-date-format-menu";
    host.runtime()
        .update(move |_: &mut App, tx| tx.focus(toggle_key, true));
    idle(host);

    press(host, Key::Enter, Mods::default());
    let tree = host.tree();
    assert_eq!(view::all(&tree, &|n| n["key"] == menu_key).len(), 1);
    assert_single_dropdown_button(&tree, "date-format", "Modified date format");
    let toggle = view::all(&tree, &|n| n["key"] == toggle_key)[0];
    assert!(has_state(toggle, "checked"));

    press(host, Key::Escape, Mods::default());
    let tree = host.tree();
    assert!(view::all(&tree, &|n| n["key"] == menu_key).is_empty());
    let toggle = view::all(&tree, &|n| n["key"] == toggle_key)[0];
    assert!(has_state(toggle, "unchecked"));
    assert!(has_state(toggle, "focused"));

    click(host, toggle_key);
    click(host, "settings-choice-date-format-opt-1");
    let tree = host.tree();
    assert!(view::all(&tree, &|n| n["key"] == menu_key).is_empty());
    let toggle = view::all(&tree, &|n| n["key"] == toggle_key)[0];
    assert_eq!(view::text(toggle, "description"), tr("ISO 8601"));
}

#[test]
fn settings_dropdowns_expose_single_button_role_and_preserve_interaction() {
    hosted_after(
        MODULE,
        "settings_dropdowns_expose_single_button_role_and_preserve_interaction",
        seed_omarchy_theme,
        |mut host| {
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::InPlace, None);
            idle(&mut host);

            click(&mut host, "header-settings");
            assert_dropdowns(
                &host,
                &[
                    ("language", "Language"),
                    ("default-sort-key", "Default sort"),
                    ("default-sort-dir", "Default sort direction"),
                    ("search-time-limit", "Search time limit"),
                    ("search-entry-limit", "Search entry limit"),
                    ("cross-volume-drop", "Drag & drop to another device"),
                    ("date-format", "Modified date format"),
                    ("video-backend", "Video preview hardware backend"),
                ],
            );
            exercise_date_format_keyboard_and_pointer(&mut host);

            click(&mut host, "settings-nav-theme");
            assert_dropdowns(
                &host,
                &[
                    ("interface-font", "Interface font"),
                    ("file-icon-colors", "File icon colors"),
                    ("omarchy-variant", "Omarchy variant"),
                ],
            );

            click(&mut host, "settings-nav-updates");
            let updates_dropdowns = [
                ("release-channel", "Release channel"),
                ("release-picker", "Install a specific release"),
            ];
            assert_dropdowns(&host, &updates_dropdowns);

            // Compact/stacked layout must also emit a single button role per dropdown.
            host.runtime().set_system_text_scale(1.5);
            assert!(host.run_until(PATIENCE, |h| {
                ResponsiveLayout::for_app(h.app()).compact_content
            }));
            assert_dropdowns(&host, &updates_dropdowns);
        },
    );
}

fn title_line_icons(host: &Offscreen, row_id: &str, title: &str) -> Vec<ElementInfo> {
    let row_segment = format!("settings-search-row-{row_id}/");
    let want = tr(title);
    let elements = host.elements();
    let title_el = elements
        .iter()
        .find(|el| {
            !el.exiting
                && el.path.contains(&row_segment)
                && el.text.as_deref() == Some(want.as_str())
        })
        .unwrap_or_else(|| panic!("missing row title {want:?} inside {row_segment:?}"));
    let title_parent = title_el
        .parent
        .expect("row title sits inside title_line row");
    elements
        .into_iter()
        .filter(|el| !el.exiting && el.role == "icon" && el.parent == Some(title_parent))
        .collect()
}

fn icon_atlas_uv(host: &mut Offscreen, glyph: &'static Icon, size: f32) -> ([f32; 2], f32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "icon sizes are small positive point values"
    )]
    let canvas = (size - 1.0 / 64.0).ceil().max(1.0) as u32;
    let quad = host
        .runtime()
        .text
        .icon_quad_sized(glyph, (canvas, size), [0.0, 0.0], Facing::Upright)
        .expect("icon rasterizes into glyph atlas");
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

fn scroll_row_into_view(host: &mut Offscreen, row_id: &str) {
    let key = format!("settings-search-row-{row_id}");
    host.runtime()
        .update(move |_, tx| tx.scroll_to_instant(PAGE_SCROLL, 0.0, 0.0));
    idle(host);
    let target_y = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .map(|el| (el.rect[1] - 200.0).max(0.0))
        .unwrap_or(0.0);
    if target_y > 0.0 {
        host.runtime()
            .update(move |_, tx| tx.scroll_to_instant(PAGE_SCROLL, 0.0, target_y));
        idle(host);
    }
}

fn assert_indented_row_uses_corner_down_right(
    host: &mut Offscreen,
    row_id: &str,
    title: &str,
    context: &str,
) {
    scroll_row_into_view(host, row_id);
    let icons = title_line_icons(host, row_id, title);
    assert_eq!(
        icons.len(),
        1,
        "{context}: indented row {row_id:?} should render one leading icon"
    );
    let icon_rect = icons[0].rect;
    let size = icon_rect[2].min(icon_rect[3]);
    let right_icon = host.app().look.icon(IconName::CornerDownRight);
    let enter_icon = host.app().look.icon(IconName::Enter);
    let (right_uv, right_page) = icon_atlas_uv(host, right_icon, size);
    let (enter_uv, enter_page) = icon_atlas_uv(host, enter_icon, size);
    assert_ne!(
        (right_uv, right_page),
        (enter_uv, enter_page),
        "CornerDownRight and Enter occupy distinct glyph atlas slots"
    );

    let matches_uv = |uv: [f32; 4], page: f32, want: ([f32; 2], f32)| -> bool {
        (uv[0] - want.0[0]).abs() < 0.5
            && (uv[1] - want.0[1]).abs() < 0.5
            && (page - want.1).abs() < 0.5
    };
    let in_icon_box = |rect: [f32; 4]| -> bool {
        (rect[0] - icon_rect[0]).abs() <= 1.5 && (rect[1] - icon_rect[1]).abs() <= 1.5
    };

    let instances = &host.runtime().instances;
    let painted_right = instances.iter().any(|inst| {
        in_icon_box(inst.rect) && matches_uv(inst.uv, inst.params[0], (right_uv, right_page))
    });
    let painted_enter = instances.iter().any(|inst| {
        in_icon_box(inst.rect) && matches_uv(inst.uv, inst.params[0], (enter_uv, enter_page))
    });
    assert!(
        painted_right && !painted_enter,
        "{context}: indented row {row_id:?} must paint CornerDownRight, not Enter (right={painted_right}, enter={painted_enter})"
    );
}

#[test]
fn indented_dependent_rows_paint_corner_down_right_instead_of_enter() {
    hosted_after(
        MODULE,
        "indented_dependent_rows_paint_corner_down_right_instead_of_enter",
        seed_omarchy_theme,
        |mut host| {
            click(&mut host, "header-settings");

            assert!(
                title_line_icons(&host, "default-sort", "Default sort").is_empty(),
                "non-indented rows must not draw a sub-row arrow"
            );
            assert_indented_row_uses_corner_down_right(
                &mut host,
                "subfolders",
                "Include subfolders",
                "General inline",
            );
            assert_indented_row_uses_corner_down_right(
                &mut host,
                "video-backend-row",
                "Decoding backend",
                "General inline",
            );

            click(&mut host, "settings-nav-theme");
            assert_indented_row_uses_corner_down_right(
                &mut host,
                "omarchy-variant",
                "Omarchy variant",
                "Appearance inline",
            );
            assert_indented_row_uses_corner_down_right(
                &mut host,
                "scrollbar-hover-width",
                "Expanded scrollbar width",
                "Appearance inline",
            );
            assert_indented_row_uses_corner_down_right(
                &mut host,
                "background-transparency",
                "Background transparency",
                "Appearance inline",
            );

            // Compact/stacked layout shares build_row_copy and must also use CornerDownRight.
            host.runtime().set_system_text_scale(1.5);
            assert!(host.run_until(PATIENCE, |h| {
                ResponsiveLayout::for_app(h.app()).compact_content
            }));
            assert_indented_row_uses_corner_down_right(
                &mut host,
                "omarchy-variant",
                "Omarchy variant",
                "Appearance compact",
            );
        },
    );
}
