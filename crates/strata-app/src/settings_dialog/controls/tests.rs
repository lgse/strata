// SPDX-License-Identifier: MIT

use std::fs;

use rune::{Key, Mods};
use strata_core::{
    i18n::tr,
    model::{SortDirection, SortKey},
};
use strata_desktop::{
    services::{ManagedInstall, UpdateMethod},
    settings::sort_preferences,
};

use super::DISABLED_OPACITY;
use crate::{
    App, folder_views,
    host::offscreen::Offscreen,
    launch,
    settings_dialog::{
        responsive::ResponsiveLayout,
        tests::{click, has_state, press, type_text},
    },
    shell,
    test_support::{
        PATIENCE, hosted, hosted_after,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::controls::tests";
const SLIDER_DISABLED_OPACITY: f32 = 0.5;

fn opacity(h: &Offscreen, key: &str) -> f32 {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .layer_opacity
}

fn assert_op(actual: f32, want: f32, ctx: &str) {
    assert!(
        (actual - want).abs() < 0.01,
        "{ctx}: expected {want:.2}, got {actual:.4}"
    );
}

fn seed_omarchy() {
    let st = launch::home_directory().join(".local/state/omarchy/current");
    fs::create_dir_all(st.join("theme")).unwrap();
    fs::write(st.join("theme.name"), "qa-theme\n").unwrap();
    fs::write(
        st.join("theme/colors.toml"),
        "background = \"#112233\"\nforeground = \"#ddeeff\"\naccent = \"#445566\"\n",
    )
    .unwrap();
}

#[test]
fn disabled_rows_dim_once_and_dropdowns_expose_single_button_role() {
    hosted_after(
        MODULE,
        "disabled_rows_dim_once_and_dropdowns_expose_single_button_role",
        seed_omarchy,
        |mut host| {
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::InPlace, None);
            host.runtime().update(|a, tx| {
                shell::saved(a).change(|s| {
                    s.check_for_updates = false;
                    s.set_hardware_accelerated_video_previews(false);
                    s.mode = "theme".into();
                });
                let (_, dir, cmp) = sort_preferences(shell::preferences(a)).sort_options();
                folder_views::set_default_sort(a, (SortKey::Unsorted, dir, cmp), tx);
                shell::follow_look_tx(a, tx);
                shell::sync_live_preferences(a, tx);
            });
            idle(&mut host);

            let check_dropdown = |h: &Offscreen, id: &str, title: &str| {
                let tree = h.tree();
                let toggle = format!("settings-choice-{id}-toggle");
                assert!(
                    view::all(&tree, &|n| n["key"] == format!("settings-choice-{id}")).is_empty()
                );
                let btns = view::all(&tree, &|n| {
                    n["role"] == "button" && view::text(n, "name") == tr(title)
                });
                assert_eq!(
                    (btns.len(), btns[0]["key"].as_str()),
                    (1, Some(toggle.as_str()))
                );
                assert!(!view::text(btns[0], "description").is_empty());
                assert!(
                    view::all(btns[0], &|n| n["role"] == "button" && n["key"] != toggle).is_empty()
                );
            };

            // General: disabled row dims once; standalone sort-dir dims while sort-key stays full; single-button dropdown role.
            click(&mut host, "header-settings");
            assert_op(
                opacity(&host, "settings-choice-video-backend-toggle"),
                DISABLED_OPACITY,
                "video",
            );
            assert_op(
                opacity(&host, "settings-choice-default-sort-dir-toggle"),
                DISABLED_OPACITY,
                "sort dir",
            );
            assert_op(
                opacity(&host, "settings-choice-default-sort-key-toggle"),
                1.0,
                "sort key",
            );
            // A newly chosen default field takes its own direction: Modified is newest first.
            click(&mut host, "settings-choice-default-sort-key-toggle");
            click(&mut host, "settings-choice-default-sort-key-opt-2");
            assert!(host.run_until(PATIENCE, |h| {
                sort_preferences(shell::preferences(h.app())).sort()
                    == (SortKey::Modified, SortDirection::Descending)
            }));
            check_dropdown(&host, "date-format", "Modified date format");

            host.runtime()
                .update(|_: &mut App, tx| tx.focus("settings-choice-date-format-toggle", true));
            idle(&mut host);
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                view::all(&host.tree(), &|n| n["key"]
                    == "settings-choice-date-format-menu")
                .len(),
                1
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                view::all(&host.tree(), &|n| n["key"]
                    == "settings-choice-date-format-menu")
                .is_empty()
            );

            // Appearance: Omarchy variant, slider, and field dim once.
            click(&mut host, "settings-nav-theme");
            assert_op(
                opacity(&host, "settings-choice-omarchy-variant-toggle"),
                DISABLED_OPACITY,
                "omarchy",
            );
            assert_op(
                opacity(&host, "settings-background-transparency"),
                SLIDER_DISABLED_OPACITY,
                "bg slider",
            );
            assert_op(
                opacity(&host, "settings-background-transparency-field-input"),
                DISABLED_OPACITY,
                "bg field",
            );
            check_dropdown(&host, "interface-font", "Interface font");

            // Updates: Release channel dims once in inline, stacked compact, and package-managed modes.
            click(&mut host, "settings-nav-updates");
            assert_op(
                opacity(&host, "settings-choice-release-channel-toggle"),
                DISABLED_OPACITY,
                "inline",
            );
            check_dropdown(&host, "release-channel", "Release channel");
            host.runtime().set_system_text_scale(1.5);
            assert!(host.run_until(PATIENCE, |h| {
                ResponsiveLayout::for_app(h.app()).compact_content
            }));
            assert_op(
                opacity(&host, "settings-choice-release-channel-toggle"),
                DISABLED_OPACITY,
                "stacked",
            );
            check_dropdown(&host, "release-channel", "Release channel");

            host.runtime().set_system_text_scale(1.0);
            assert!(host.run_until(PATIENCE, |h| {
                !ResponsiveLayout::for_app(h.app()).compact_content
            }));
            click(&mut host, "settings-switch-auto-updates");
            assert_op(
                opacity(&host, "settings-choice-release-channel-toggle"),
                1.0,
                "enabled",
            );
            let managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .unwrap();
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::Omarchy, Some(managed));
            idle(&mut host);
            assert_op(
                opacity(&host, "settings-choice-release-channel-toggle"),
                DISABLED_OPACITY,
                "managed",
            );
        },
    );
}

#[test]
fn settings_search_fields_embed_clear_button_and_return_focus_on_click_or_return() {
    hosted(
        MODULE,
        "settings_search_fields_embed_clear_button_and_return_focus_on_click_or_return",
        |mut host| {
            let has_el = |h: &Offscreen, key: &str| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(key))
            };
            let field_state = |h: &Offscreen, field_key: &str| {
                let suffix = format!("{field_key}/value/input");
                let text = h
                    .elements()
                    .into_iter()
                    .find(|e| !e.exiting && e.path.ends_with(&suffix))
                    .unwrap()
                    .text
                    .unwrap_or_default();
                let tree = h.tree();
                let cont = view::all(&tree, &|n| n["key"] == field_key);
                (
                    text,
                    has_state(
                        view::all(cont[0], &|n| n["role"] == "text-input")[0],
                        "focused",
                    ),
                )
            };
            let check = |h: &mut Offscreen, field: &'static str, clear: &'static str, q: &str| {
                assert!(!has_el(h, clear));
                click(h, field);
                type_text(h, q);
                assert!(field_state(h, field).0 == q && has_el(h, clear));
                click(h, clear);
                assert!(field_state(h, field) == (String::new(), true) && !has_el(h, clear));
                type_text(h, q);
                h.runtime()
                    .update(move |_: &mut App, tx| tx.focus(clear, true));
                idle(h);
                press(h, Key::Enter, Mods::default());
                assert_eq!(field_state(h, field), (String::new(), true));
            };

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");
            check(
                &mut host,
                "settings-theme-search",
                "settings-theme-search-clear",
                "azure",
            );

            click(&mut host, "settings-choice-interface-font-toggle");
            assert!(host.run_until(PATIENCE, |h| has_el(
                h,
                "settings-choice-interface-font-search"
            )));
            check(
                &mut host,
                "settings-choice-interface-font-search",
                "settings-choice-interface-font-clear",
                "mono",
            );
        },
    );
}
