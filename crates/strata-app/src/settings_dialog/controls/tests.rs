// SPDX-License-Identifier: MIT

use std::fs;

use strata_core::{i18n::tr, model::SortKey};
use strata_desktop::{
    services::{ManagedInstall, UpdateMethod},
    settings::sort_preferences,
};

use super::DISABLED_OPACITY;
use crate::{
    folder_views,
    host::offscreen::Offscreen,
    launch,
    settings_dialog::{responsive::ResponsiveLayout, tests::click},
    shell,
    test_support::{PATIENCE, hosted, hosted_after, view::idle},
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
