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
        tests::{click, has_state, press, resize_window, type_text},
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

fn mounted_element(host: &Offscreen, key: &str) -> ElementInfo {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing mounted element {key:?}"))
}

fn has_mounted_element(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .into_iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

struct EmbeddedSearchSpec {
    field_key: &'static str,
    clear_key: &'static str,
    query: &'static str,
}

fn search_editor_state(host: &Offscreen, field_key: &str) -> (String, bool) {
    let input_suffix = format!("{field_key}/value/input");
    let text = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.path.ends_with(&input_suffix))
        .unwrap_or_else(|| panic!("missing inner editor {input_suffix:?}"))
        .text
        .unwrap_or_default();
    let tree = host.tree();
    let container = view::all(&tree, &|node| node["key"] == field_key);
    assert_eq!(
        container.len(),
        1,
        "expected one mounted search field {field_key:?}"
    );
    let editors = view::all(container[0], &|node| node["role"] == "text-input");
    assert_eq!(
        editors.len(),
        1,
        "expected one text editor inside {field_key:?}"
    );
    (text, has_state(editors[0], "focused"))
}

fn assert_clear_inside_search_frame(
    host: &Offscreen,
    spec: &EmbeddedSearchSpec,
    before: [f32; 4],
    context: &str,
) {
    let after = mounted_element(host, spec.field_key).rect;
    assert!(
        (after[0] - before[0]).abs() < 0.5 && (after[2] - before[2]).abs() < 0.5,
        "{context}: typing into {} must preserve outer bounds (before={before:?}, after={after:?})",
        spec.field_key
    );

    let clear = mounted_element(host, spec.clear_key);
    assert_eq!(clear.role, "button");
    assert!(
        clear.path.contains(&format!("{}/", spec.field_key)),
        "{context}: {} must be mounted inside {} (path={:?})",
        spec.clear_key,
        spec.field_key,
        clear.path
    );
    let container_right = after[0] + after[2];
    let container_bottom = after[1] + after[3];
    let clear_right = clear.rect[0] + clear.rect[2];
    let clear_bottom = clear.rect[1] + clear.rect[3];
    assert!(
        clear.rect[0] >= after[0]
            && clear_right <= container_right
            && clear.rect[1] >= after[1]
            && clear_bottom <= container_bottom,
        "{context}: {} ({:?}) must sit strictly inside {} ({after:?})",
        spec.clear_key,
        clear.rect,
        spec.field_key
    );

    let input_suffix = format!("{}/value/input", spec.field_key);
    let input = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.path.ends_with(&input_suffix))
        .unwrap_or_else(|| panic!("{context}: missing inner editor {input_suffix:?}"));
    let input_right = input.rect[0] + input.rect[2];
    assert!(
        input_right <= clear.rect[0],
        "{context}: inner editor right edge ({input_right}) must not overlap clear button ({})",
        clear.rect[0]
    );
}

fn assert_embedded_search_behavior(host: &mut Offscreen, spec: &EmbeddedSearchSpec, context: &str) {
    assert!(
        !has_mounted_element(host, spec.clear_key),
        "{context}: {} must stay hidden while empty",
        spec.clear_key
    );
    let before = mounted_element(host, spec.field_key).rect;
    assert!(before[2] > 0.0, "{context}: search field must have width");

    click(host, spec.field_key);
    type_text(host, spec.query);
    let (typed, _) = search_editor_state(host, spec.field_key);
    assert_eq!(typed, spec.query);
    assert_clear_inside_search_frame(host, spec, before, context);

    // Clicking the embedded Clear button empties the query and returns focus to the field.
    click(host, spec.clear_key);
    let (cleared_text, focused_after_click) = search_editor_state(host, spec.field_key);
    assert!(
        cleared_text.is_empty(),
        "{context}: clicking {} must clear the query",
        spec.clear_key
    );
    assert!(
        !has_mounted_element(host, spec.clear_key),
        "{context}: {} must disappear after clearing",
        spec.clear_key
    );
    assert!(
        focused_after_click,
        "{context}: clicking {} must keep focus in the search field",
        spec.clear_key
    );
    let after_clear = mounted_element(host, spec.field_key).rect;
    assert!(
        (after_clear[0] - before[0]).abs() < 0.5 && (after_clear[2] - before[2]).abs() < 0.5,
        "{context}: clearing must preserve outer bounds (before={before:?}, after={after_clear:?})"
    );

    // Keyboard activation (Return on the focused Clear button) also clears and refocuses the field.
    type_text(host, spec.query);
    assert!(has_mounted_element(host, spec.clear_key));
    let clear_key = spec.clear_key;
    host.runtime()
        .update(move |_: &mut App, tx| tx.focus(clear_key, true));
    idle(host);
    press(host, Key::Enter, Mods::default());
    let (cleared_text, focused_after_return) = search_editor_state(host, spec.field_key);
    assert!(
        cleared_text.is_empty(),
        "{context}: pressing Return on {} must clear the query",
        spec.clear_key
    );
    assert!(
        focused_after_return,
        "{context}: Return on {} must return focus to the search field",
        spec.clear_key
    );
}

#[test]
fn settings_search_fields_embed_clear_button_inside_constant_width_frame() {
    hosted(
        MODULE,
        "settings_search_fields_embed_clear_button_inside_constant_width_frame",
        |mut host| {
            click(&mut host, "header-settings");

            // 1. Appearance -> Search themes (fixed desktop width + compact full-width).
            click(&mut host, "settings-nav-theme");
            let theme_spec = EmbeddedSearchSpec {
                field_key: "settings-theme-search",
                clear_key: "settings-theme-search-clear",
                query: "azure",
            };
            assert_embedded_search_behavior(&mut host, &theme_spec, "Search themes desktop");

            // Appearance -> Interface font picker -> Search fonts.
            click(&mut host, "settings-choice-interface-font-toggle");
            assert!(host.run_until(PATIENCE, |h| {
                has_mounted_element(h, "settings-choice-interface-font-search")
            }));
            let font_spec = EmbeddedSearchSpec {
                field_key: "settings-choice-interface-font-search",
                clear_key: "settings-choice-interface-font-clear",
                query: "mono",
            };
            assert_embedded_search_behavior(&mut host, &font_spec, "Search fonts");
            press(&mut host, Key::Escape, Mods::default());

            // 2. Keyboard -> Search keybinds stays full-width and aligned with Reset all.
            click(&mut host, "settings-nav-keyboard");
            let reset_rect = mounted_element(&host, "settings-keymap-reset-all").rect;
            let keybind_spec = EmbeddedSearchSpec {
                field_key: "settings-keymap-search",
                clear_key: "settings-keymap-search-clear",
                query: "rename",
            };
            let keybind_empty = mounted_element(&host, keybind_spec.field_key).rect;
            assert!(
                ((keybind_empty[0] + keybind_empty[2]) - (reset_rect[0] + reset_rect[2])).abs()
                    < 1.0,
                "Search keybinds right edge must align with Reset all when empty"
            );
            assert_embedded_search_behavior(&mut host, &keybind_spec, "Search keybinds");

            // 3. Actions editor -> Library -> Search templates.
            click(&mut host, "settings-nav-actions");
            click(&mut host, "settings-actions-new");
            click(&mut host, "settings-action-editor-tabs-tab-1");
            click(&mut host, "settings-action-editor-library");
            assert!(host.run_until(PATIENCE, |h| {
                has_mounted_element(h, "settings-action-library-search")
            }));
            let templates_spec = EmbeddedSearchSpec {
                field_key: "settings-action-library-search",
                clear_key: "settings-action-library-clear",
                query: "webp",
            };
            assert_embedded_search_behavior(&mut host, &templates_spec, "Search templates");
            press(&mut host, Key::Escape, Mods::default());
            press(&mut host, Key::Escape, Mods::default());

            // 4. Compact layout: Search themes switches to full-width and still embeds Clear.
            click(&mut host, "settings-nav-theme");
            host.runtime().set_system_text_scale(1.5);
            assert!(host.run_until(PATIENCE, |h| {
                ResponsiveLayout::for_app(h.app()).compact_content
            }));
            assert_embedded_search_behavior(&mut host, &theme_spec, "Search themes compact");
        },
    );
}

fn row_title_element(host: &Offscreen, row_id: &str, title: &str) -> ElementInfo {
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
}

fn assert_row_layout(
    host: &mut Offscreen,
    row_id: &str,
    title: &str,
    control_key: &str,
    expect_stacked: bool,
    context: &str,
) {
    scroll_row_into_view(host, row_id);
    let title_el = row_title_element(host, row_id, title);
    let control_el = mounted_element(host, control_key);
    let stacked = control_el.rect[1] >= title_el.rect[1] + title_el.rect[3] - 0.5;
    let inline = control_el.rect[0] >= title_el.rect[0] + title_el.rect[2] - 0.5
        && control_el.rect[1] < title_el.rect[1] + title_el.rect[3];
    if expect_stacked {
        assert!(
            stacked,
            "{context}: expected {row_id} ({control_key}) stacked below title (title={:?}, control={:?})",
            title_el.rect, control_el.rect
        );
    } else {
        assert!(
            inline,
            "{context}: expected {row_id} ({control_key}) inline beside title (title={:?}, control={:?})",
            title_el.rect, control_el.rect
        );
    }
}

#[test]
fn numeric_stepper_rows_stay_inline_at_800px_and_stack_only_below_narrow_controls() {
    hosted(
        MODULE,
        "numeric_stepper_rows_stay_inline_at_800px_and_stack_only_below_narrow_controls",
        |mut host| {
            click(&mut host, "header-settings");

            let general_steppers = [
                (
                    "preview-video-start",
                    "Video preview start",
                    "settings-video-start",
                ),
                (
                    "thumbnail-workers",
                    "Thumbnail workers",
                    "settings-thumbnail-workers",
                ),
            ];
            let appearance_steppers = [
                ("text", "Text size", "settings-text-size"),
                ("roundness", "Corner roundness", "settings-corner-roundness"),
            ];

            // 800 px window (752 px dialog): compact_content is true, narrow_controls is false.
            resize_window(&mut host, (800.0, 760.0));
            let at_800 = ResponsiveLayout::for_app(host.app());
            assert!(at_800.compact_content && !at_800.narrow_controls);

            for (row_id, title, key) in general_steppers {
                assert_row_layout(&mut host, row_id, title, key, false, "800px General");
            }
            click(&mut host, "settings-nav-theme");
            for (row_id, title, key) in appearance_steppers {
                assert_row_layout(&mut host, row_id, title, key, false, "800px Appearance");
            }

            // 600 px window (552 px dialog): narrow_controls is true -> all four steppers stack.
            resize_window(&mut host, (600.0, 760.0));
            let at_600 = ResponsiveLayout::for_app(host.app());
            assert!(at_600.narrow_controls);

            for (row_id, title, key) in appearance_steppers {
                assert_row_layout(&mut host, row_id, title, key, true, "600px Appearance");
            }
            click(&mut host, "settings-nav-general");
            for (row_id, title, key) in general_steppers {
                assert_row_layout(&mut host, row_id, title, key, true, "600px General");
            }
        },
    );
}

#[test]
fn wide_option_rows_stack_below_1250px_breakpoint_in_deutsch_and_magyar() {
    hosted(
        MODULE,
        "wide_option_rows_stack_below_1250px_breakpoint_in_deutsch_and_magyar",
        |mut host| {
            click(&mut host, "header-settings");

            for locale in ["de", "hu"] {
                rust_i18n::set_locale(locale);
                idle(&mut host);

                // 1100 px window (1052 px dialog < 1250 px): wide controls stack below copy.
                resize_window(&mut host, (1100.0, 760.0));
                let compact = ResponsiveLayout::for_app(host.app());
                assert!(
                    compact.compact_content && !compact.compact_nav && !compact.narrow_controls,
                    "{locale} at 1100px should be compact_content only: {compact:?}"
                );
                assert_row_layout(
                    &mut host,
                    "units",
                    "Units",
                    "settings-units",
                    true,
                    &format!("{locale} 1100px"),
                );

                // 1300 px window (1250 px dialog == 1250 px): wide controls stay inline.
                resize_window(&mut host, (1300.0, 760.0));
                let wide = ResponsiveLayout::for_app(host.app());
                assert!(
                    !wide.compact_content,
                    "{locale} at 1300px should be inline: {wide:?}"
                );
                assert_row_layout(
                    &mut host,
                    "units",
                    "Units",
                    "settings-units",
                    false,
                    &format!("{locale} 1300px"),
                );
            }
            rust_i18n::set_locale("en");
        },
    );
}
