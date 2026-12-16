// SPDX-License-Identifier: MIT

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};
use strata_core::model::Location;
use strata_desktop::settings::plugins::load_plugins_config;
use strata_plugin_ir::{SettingFieldKind, SettingFieldSchema};

use super::super::{
    PageId,
    tests::{click, click_at, element_help, has_state, node_bounds, press, type_text},
};
use super::fields::{
    NumericControlKind, default_object_for_fields, float_range, int_range, numeric_control_kind,
};
use super::list::{EMPTY_OPEN_FOLDER_KEY, OPEN_FOLDER_KEY};
use super::schema_form::{COPY_TRACEBACK_KEY, ERROR_CARD_KEY, group_fields_by_section};
use crate::{
    host::offscreen::Offscreen,
    plugins::{PluginService, TestServiceGuard, install_test_service},
    shell,
    test_support::{
        PATIENCE, hosted, send_key,
        view::{self, Shape, hosted_with, idle, open},
    },
};

const PLUGIN_SETTINGS_BTN_KEY: &str = "preview-plugin-settings";

const MODULE: &str = "settings_dialog::plugins::tests";
const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn write_plugin(root: &Path, folder: &str, manifest: &str, script: &str) {
    let dir = root.join(folder);
    fs::create_dir_all(&dir).expect("create plugin dir");
    fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(dir.join("init.luau"), script).expect("write script");
}

struct TestPluginsEnv {
    _root: tempfile::TempDir,
    cfg_path: PathBuf,
    service: Rc<PluginService>,
    _guard: TestServiceGuard,
}

fn mount_plugins(host: &mut Offscreen, setup: impl FnOnce(&Path, &Path)) -> TestPluginsEnv {
    let root = tempfile::tempdir().expect("temp plugin root");
    let user_dir = root.path().join("user-plugins");
    let bundled_dir = root.path().join("bundled-plugins");
    let cfg_path = root.path().join("plugins.toml");
    fs::create_dir_all(&user_dir).expect("mkdir user");
    fs::create_dir_all(&bundled_dir).expect("mkdir bundled");
    setup(&bundled_dir, &user_dir);
    let service = PluginService::new_for_test(user_dir, vec![bundled_dir], cfg_path.clone(), false);
    let guard = install_test_service(Rc::clone(&service));
    let svc_for_app = Rc::clone(&service);
    host.runtime().update(move |app, _| {
        app.plugins.swap_service_for_test(svc_for_app);
    });
    idle(host);
    TestPluginsEnv {
        _root: root,
        cfg_path,
        service,
        _guard: guard,
    }
}

fn is_mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn click_element(host: &mut Offscreen, key: &str) {
    assert!(host.run_until(PATIENCE, |h| is_mounted(h, key)), "{key}");
    for _ in 0..24 {
        let r = host
            .elements()
            .into_iter()
            .find(|el| !el.exiting && el.key.as_deref() == Some(key))
            .expect("mounted element")
            .rect;
        let pane = node_bounds(&host.tree(), "settings-page");
        let visible = pane.is_none_or(|[_, py, _, ph]| r[1] >= py && r[1] + r[3] <= py + ph);
        if r[2] > 0.0 && r[3] > 0.0 && visible {
            click_at(host, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
            return;
        }
        let (wx, wy, dy) = pane.map_or((600.0, 380.0, -160.0), |[px, py, pw, ph]| {
            (
                px + pw - 8.0,
                py + ph / 2.0,
                if r[1] < py { 160.0 } else { -160.0 },
            )
        });
        host.runtime().wheel(wx, wy, dy);
        idle(host);
    }
    panic!("{key} never scrolled into settings-page viewport");
}

fn open_drawer(host: &mut Offscreen, id: &str) {
    click(host, "header-settings");
    click(host, "settings-nav-plugins");
    click(host, &format!("settings-plugin-select-{id}"));
}

fn select_file(host: &mut Offscreen, loc: &Location) {
    let loc = loc.clone();
    host.runtime().update(move |a, tx| {
        (shell::shown_view(a).unwrap().rows.select_only)(a, (0, shell::id_of(a, &loc)), tx);
    });
    idle(host);
    host.runtime().update(|a, tx| {
        if let Some(key) = shell::view_focus(a).map(str::to_owned) {
            tx.focus(key, true);
        }
    });
    idle(host);
}

fn focus_key(host: &mut Offscreen, key: &str) {
    let owned = key.to_owned();
    host.runtime().update(move |_, tx| tx.focus(owned, true));
    idle(host);
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn set_input_text(host: &mut Offscreen, key: &str, text: &str) {
    click(host, key);
    focus_key(host, key);
    press(host, Key::Command('a'), ctrl());
    press(host, Key::Backspace, Mods::default());
    type_text(host, text);
}

fn set_number_text(host: &mut Offscreen, field_key: &str, text: &str) {
    let input_key = format!("{field_key}-input");
    click(host, &input_key);
    focus_key(host, &input_key);
    press(host, Key::Command('a'), ctrl());
    press(host, Key::Backspace, Mods::default());
    type_text(host, text);
    press(host, Key::Enter, Mods::default());
}

fn descriptor_setting(service: &PluginService, plugin_id: &str, key: &str) -> Option<Value> {
    service
        .descriptors()
        .iter()
        .find(|d| d.manifest.id == plugin_id)
        .and_then(|d| d.settings.get(key).cloned())
}

fn all_schema_manifest() -> &'static str {
    r#"
api_version = 1
id = "strata.specimen"
name = "Font Specimen"
version = "1.2.0"
description = "Interactive specimen viewer with every schema field type"
entry = "init.luau"
kinds = ["preview"]
capabilities = ["clipboard", "process"]

[preview]
extensions = ["fspec"]
priority = 10
override_builtin = false

[defaults]
show_metrics = false
font_size = 24
max_glyphs = 5000
opacity = 0.5
gamma = 2.2
layout = "specimen"
theme_mode = "auto"
sample_text = "Hello"
api_token = "s3cr3t"
tags = ["latin"]
rules = [{ name = "Primary", weight = 400, active = true }]

[[settings_schema]]
key = "show_metrics"
label = "Show metrics"
description = "Display glyph metrics"
section = "Display"
type = "bool"

[[settings_schema]]
key = "font_size"
label = "Specimen size"
section = "Display"
type = "int"
min = 12
max = 72
step = 2
unit = "pt"

[[settings_schema]]
key = "max_glyphs"
label = "Max glyphs"
section = "Display"
type = "int"
min = 100
max = 50000
step = 100

[[settings_schema]]
key = "opacity"
label = "Overlay opacity"
section = "Display"
type = "float"
min = 0.0
max = 1.0
step = 0.1

[[settings_schema]]
key = "gamma"
label = "Gamma"
section = "Display"
type = "float"
step = 0.1

[[settings_schema]]
key = "layout"
label = "Preview layout"
section = "Display"
type = "enum"
options = [
  { value = "specimen", label = "Specimen" },
  { value = "waterfall", label = "Waterfall" },
  { value = "glyphs", label = "Glyph grid" },
]

[[settings_schema]]
key = "theme_mode"
label = "Color palette"
section = "Display"
type = "enum"
options = [
  { value = "auto", label = "Automatic" },
  { value = "light", label = "Light" },
  { value = "dark", label = "Dark" },
  { value = "contrast", label = "High contrast" },
]

[[settings_schema]]
key = "sample_text"
label = "Sample text"
section = "Content"
type = "string"
placeholder = "Type sample text..."

[[settings_schema]]
key = "api_token"
label = "API token"
section = "Content"
type = "string"
secret = true

[[settings_schema]]
key = "tags"
label = "Filter tags"
section = "Content"
type = "string_list"

[[settings_schema]]
key = "rules"
label = "Formatting rules"
section = "Advanced"
type = "object_list"
item_fields = [
  { key = "name", label = "Rule name", type = "string" },
  { key = "weight", label = "Weight", type = "int", min = 100, max = 900, step = 100 },
  { key = "active", label = "Enabled", type = "bool" },
]
"#
}

fn live_panel_script() -> &'static str {
    r#"
local M = {}
function M.open(ctx)
    return { text = tostring(ctx.config.sample_text or ""), size = tonumber(ctx.config.font_size or 24) }
end
function M.on_config_change(state, config)
    state.text = tostring(config.sample_text or "")
    state.size = tonumber(config.font_size or 24)
end
function M.render(state, _panel_ctx)
    return {
        node = ui.text(state.text .. ":" .. tostring(state.size), { key = "live-preview-text" }),
    }
end
return M
"#
}

#[test]
fn plugins_page_lists_discovered_plugins_global_toggle_and_open_folder() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "plugins_page_lists_discovered_plugins_global_toggle_and_open_folder",
        |mut host| {
            // 1. Empty state + Open plugins folder creates dir and closes Settings.
            let root = tempfile::tempdir().expect("temp empty root");
            let missing_dir = root.path().join("nested").join("plugins");
            let cfg_path = root.path().join("plugins.toml");
            let empty_svc =
                PluginService::new_for_test(missing_dir.clone(), Vec::new(), cfg_path, false);
            let _guard = install_test_service(Rc::clone(&empty_svc));
            let svc_clone = Rc::clone(&empty_svc);
            host.runtime().update(move |app, _| {
                app.plugins.swap_service_for_test(svc_clone);
            });
            idle(&mut host);

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-plugins");
            assert_eq!(host.app().settings_dialog.page, PageId::Plugins);
            assert!(is_mounted(&host, "settings-plugins-empty"));
            assert!(is_mounted(&host, EMPTY_OPEN_FOLDER_KEY));
            // Tooltip policy: labelled buttons carry no tooltip.
            assert_eq!(element_help(&host, OPEN_FOLDER_KEY), None);

            click(&mut host, EMPTY_OPEN_FOLDER_KEY);
            assert!(
                missing_dir.is_dir(),
                "Open plugins folder must create missing dir"
            );
            assert!(!host.app().settings_dialog.is_open());

            // 2. Discovered Bundled + User plugins and live global plugins_enabled toggle.
            let env = mount_plugins(&mut host, |bundled, user| {
                write_plugin(
                    bundled,
                    "strata.specimen",
                    all_schema_manifest(),
                    live_panel_script(),
                );
                write_plugin(
                    user,
                    "user.custom",
                    r#"
api_version = 1
id = "user.custom"
name = "User Custom"
version = "0.5.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["ucust"]
"#,
                    r#"
local M = {}
function M.preview(_ctx)
    return ui.simple_preview({ info = { { label = "KIND", value = "user" } } })
end
return M
"#,
                );
            });

            // Open a matching `.ucust` file preview first so we verify live disable/enable.
            let files = tempfile::tempdir().expect("files dir");
            let file_path = files.path().join("demo.ucust");
            fs::write(&file_path, b"\x00\x01\x02\x03\x04\xff").expect("write demo.ucust");
            open(&mut host, LIST, files.path());
            let loc = Location::local(&file_path);
            select_file(&mut host, &loc);
            send_key(&mut host, KeyEvent::from(Key::Text(" ".into())));
            assert!(host.run_until(PATIENCE, |h| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("preview-plugin-simple"))
            }));

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-plugins");
            assert!(is_mounted(&host, "settings-plugin-row-strata.specimen"));
            assert!(is_mounted(&host, "settings-plugin-row-user.custom"));
            // Icon-only reload button carries a tooltip.
            assert!(element_help(&host, "settings-plugin-reload-user.custom").is_some());

            // Bundled plugin defaults to disabled; User plugin defaults to enabled.
            let tree = host.tree();
            let bundled_sw = view::all(&tree, &|n| {
                n["key"] == "settings-plugin-enabled-strata.specimen"
            });
            let user_sw = view::all(&tree, &|n| {
                n["key"] == "settings-plugin-enabled-user.custom"
            });
            assert!(!has_state(bundled_sw[0], "checked"));
            assert!(has_state(user_sw[0], "checked"));

            // Toggling global Enable plugins off disables previews live!
            click(&mut host, "settings-switch-plugins-enabled");
            assert!(!shell::preferences(host.app()).plugins_enabled);
            assert!(!env.service.globally_enabled());
            assert!(host.run_until(PATIENCE, |h| {
                !h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("preview-plugin-simple"))
            }));

            // Toggling it back on restores plugin preview live!
            click(&mut host, "settings-switch-plugins-enabled");
            assert!(shell::preferences(host.app()).plugins_enabled);
            assert!(env.service.globally_enabled());
            assert!(host.run_until(PATIENCE, |h| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("preview-plugin-simple"))
            }));
        },
    );
}

#[test]
fn plugins_page_edits_all_seven_schema_kinds_persists_resets_and_updates_preview_live() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "plugins_page_edits_all_seven_schema_kinds_persists_resets_and_updates_preview_live",
        |mut host| {
            let env = mount_plugins(&mut host, |bundled, _| {
                write_plugin(
                    bundled,
                    "strata.specimen",
                    all_schema_manifest(),
                    live_panel_script(),
                );
            });

            // Open Settings -> Plugins and enable the bundled plugin + toggle override_builtin.
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-plugins");
            click(&mut host, "settings-plugin-enabled-strata.specimen");
            assert!(host.run_until(PATIENCE, |_| {
                env.service
                    .descriptors()
                    .iter()
                    .any(|d| d.manifest.id == "strata.specimen" && d.enabled)
            }));

            // Open a `.fspec` preview while plugin is enabled so we observe live `on_config_change`.
            press(&mut host, Key::Escape, Mods::default());
            let files = tempfile::tempdir().expect("files dir");
            let fspec = files.path().join("sample.fspec");
            fs::write(&fspec, b"\x00\x01\x02\x03\x04\xff").expect("write fspec");
            open(&mut host, LIST, files.path());
            let loc = Location::local(&fspec);
            select_file(&mut host, &loc);
            send_key(&mut host, KeyEvent::from(Key::Text(" ".into())));
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                view::all(&tree, &|n| n["key"] == "live-preview-text")
                    .first()
                    .is_some_and(|n| view::text(n, "name") == "Hello:24")
            }));

            // Re-open Settings -> Plugins and exercise override_builtin + all 7 schema field kinds!
            open_drawer(&mut host, "strata.specimen");
            click(&mut host, "settings-plugin-override-strata.specimen");
            assert!(host.run_until(PATIENCE, |_| {
                env.service
                    .descriptors()
                    .iter()
                    .any(|d| d.manifest.id == "strata.specimen" && d.override_builtin)
            }));

            // 1. Bool -> Switch
            click(
                &mut host,
                "settings-plugin-field-strata.specimen-show_metrics",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "show_metrics")
                    == Some(Value::Bool(true))
            }));

            // 2a. Int slider (paired field)
            set_number_text(
                &mut host,
                "settings-plugin-field-strata.specimen-font_size-field",
                "36",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "font_size") == Some(json!(36))
            }));

            // 2b. Int stepper (NumberField)
            set_number_text(
                &mut host,
                "settings-plugin-field-strata.specimen-max_glyphs",
                "8000",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "max_glyphs")
                    == Some(json!(8000))
            }));

            // 3a. Float slider
            set_number_text(
                &mut host,
                "settings-plugin-field-strata.specimen-opacity-field",
                "0.8",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "opacity")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|v| (v - 0.8).abs() < 1e-6)
            }));

            // 3b. Float stepper
            set_number_text(
                &mut host,
                "settings-plugin-field-strata.specimen-gamma",
                "1.8",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "gamma")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|v| (v - 1.8).abs() < 1e-6)
            }));

            // 4a. Enum segmented (<= 3 options)
            click(&mut host, "settings-plugin-field-strata.specimen-layout-1");
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "layout")
                    == Some(json!("waterfall"))
            }));

            // 4b. Enum dropdown (> 3 options) rendered in menu_layer
            click(
                &mut host,
                "settings-plugin-choice-strata.specimen:theme_mode-toggle",
            );
            assert!(host.app().settings_dialog.plugins.popover_open());
            click(
                &mut host,
                "settings-plugin-choice-strata.specimen:theme_mode-opt-2",
            );
            assert!(!host.app().settings_dialog.plugins.popover_open());
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "theme_mode")
                    == Some(json!("dark"))
            }));

            // 5a. String text input -> live-updates open preview!
            set_input_text(
                &mut host,
                "settings-plugin-field-strata.specimen-sample_text",
                "Sphinx",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "sample_text")
                    == Some(json!("Sphinx"))
            }));

            // 5b. Secret String + reveal icon button (with tooltip)
            assert!(
                element_help(
                    &host,
                    "settings-plugin-field-strata.specimen-api_token-reveal"
                )
                .is_some()
            );
            click(
                &mut host,
                "settings-plugin-field-strata.specimen-api_token-reveal",
            );
            assert!(
                host.app()
                    .settings_dialog
                    .plugins
                    .revealed_secrets
                    .contains("strata.specimen:api_token")
            );
            set_input_text(
                &mut host,
                "settings-plugin-field-strata.specimen-api_token",
                "tok_999",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "api_token")
                    == Some(json!("tok_999"))
            }));

            // 6. StringList (add item, then remove original item)
            set_input_text(
                &mut host,
                "settings-plugin-field-strata.specimen-tags-draft",
                "cyrillic",
            );
            click(&mut host, "settings-plugin-field-strata.specimen-tags-add");
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "tags")
                    == Some(json!(["latin", "cyrillic"]))
            }));
            click(
                &mut host,
                "settings-plugin-field-strata.specimen-tags-remove-0",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "tags")
                    == Some(json!(["cyrillic"]))
            }));

            // 7. ObjectList (add default entry, edit sub-field, remove first entry)
            click(&mut host, "settings-plugin-field-strata.specimen-rules-add");
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "rules")
                    .and_then(|v| v.as_array().map(Vec::len))
                    == Some(2)
            }));
            set_input_text(
                &mut host,
                "settings-plugin-field-strata.specimen-rules-item-1-name",
                "Secondary",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "rules")
                    .and_then(|v| v.get(1)?.get("name")?.as_str().map(str::to_owned))
                    .as_deref()
                    == Some("Secondary")
            }));
            click(
                &mut host,
                "settings-plugin-field-strata.specimen-rules-remove-0",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "rules")
                    .and_then(|v| v.as_array().map(Vec::len))
                    == Some(1)
            }));

            // Verify plugins.toml persisted all edits!
            strata_core::storage::writer::settle();
            let saved = load_plugins_config(&env.cfg_path).expect("load plugins.toml");
            let entry = saved.plugins.get("strata.specimen").expect("saved entry");
            assert_eq!(entry.enabled, Some(true));
            assert_eq!(entry.override_builtin, Some(true));
            assert_eq!(entry.settings.get("show_metrics"), Some(&json!(true)));
            assert_eq!(entry.settings.get("font_size"), Some(&json!(36)));
            assert_eq!(entry.settings.get("sample_text"), Some(&json!("Sphinx")));
            assert_eq!(entry.settings.get("layout"), Some(&json!("waterfall")));
            assert_eq!(entry.settings.get("theme_mode"), Some(&json!("dark")));

            // Close Settings briefly to observe live-updated preview drawer text ("Sphinx:36").
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                view::all(&tree, &|n| n["key"] == "live-preview-text")
                    .first()
                    .is_some_and(|n| view::text(n, "name") == "Sphinx:36")
            }));

            // Re-open Settings -> Plugins and Reset to defaults -> live preview returns to "Hello:24"!
            open_drawer(&mut host, "strata.specimen");
            click(&mut host, "settings-plugin-reset-strata.specimen");
            assert!(host.run_until(PATIENCE, |_| {
                !env.service.has_setting_overrides("strata.specimen")
                    && descriptor_setting(&env.service, "strata.specimen", "sample_text")
                        == Some(json!("Hello"))
                    && descriptor_setting(&env.service, "strata.specimen", "font_size")
                        == Some(json!(24))
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                view::all(&tree, &|n| n["key"] == "live-preview-text")
                    .first()
                    .is_some_and(|n| view::text(n, "name") == "Hello:24")
            }));
        },
    );
}

#[test]
fn plugins_page_error_diagnostics_copy_traceback_and_preview_open_settings_button() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "plugins_page_error_diagnostics_copy_traceback_and_preview_open_settings_button",
        |mut host| {
            let _env = mount_plugins(&mut host, |_, user| {
                write_plugin(
                    user,
                    "broken.crash",
                    r#"
api_version = 1
id = "broken.crash"
name = "Broken Crash"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["boom"]
"#,
                    r#"
local M = {}
function M.preview(_ctx)
    error("kaboom from luau")
end
return M
"#,
                );
            });

            // A previous search must not filter the target out of the preview's deep link.
            click(&mut host, "header-settings");
            focus_key(&mut host, "settings-search-field");
            type_text(&mut host, "hidden files");
            focus_key(&mut host, "settings-close");
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.app().settings_dialog.search.searching());

            // Trigger runtime error in preview drawer -> click "Open Settings" on error card!
            let files = tempfile::tempdir().expect("files dir");
            let boom = files.path().join("crash.boom");
            fs::write(&boom, b"\x00\x01\x02\x03\x04\xff").expect("write crash.boom");
            open(&mut host, LIST, files.path());
            let loc = Location::local(&boom);
            select_file(&mut host, &loc);
            send_key(&mut host, KeyEvent::from(Key::Text(" ".into())));
            assert!(host.run_until(PATIENCE, |h| is_mounted(h, PLUGIN_SETTINGS_BTN_KEY)));
            // Let the preview drawer slide animation settle before pointer-clicking the button.
            for _ in 0..30 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            idle(&mut host);

            click(&mut host, PLUGIN_SETTINGS_BTN_KEY);
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(host.app().settings_dialog.page, PageId::Plugins);
            assert_eq!(
                host.app().settings_dialog.plugins.selected_id.as_deref(),
                Some("broken.crash")
            );
            assert!(is_mounted(&host, ERROR_CARD_KEY));
            assert!(is_mounted(&host, COPY_TRACEBACK_KEY));

            // Copy traceback writes to clipboard!
            click(&mut host, COPY_TRACEBACK_KEY);
            let copied = crate::clipboard::fallback_text(host.app()).unwrap_or_default();
            assert!(
                copied.contains("kaboom from luau"),
                "expected traceback in clipboard, got {copied:?}"
            );
        },
    );
}

fn mount_drawer_plugins(host: &mut Offscreen) -> TestPluginsEnv {
    mount_plugins(host, |bundled, user| {
        write_plugin(
            user,
            "alpha.first",
            r#"
api_version = 1
id = "alpha.first"
name = "Alpha Inspector"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["alp"]
[defaults]
alpha_note = "alpha-default"
[[settings_schema]]
key = "alpha_note"
label = "Alpha note"
type = "string"
"#,
            "return {}",
        );
        write_plugin(
            bundled,
            "strata.specimen",
            all_schema_manifest(),
            live_panel_script(),
        );
    })
}

#[test]
fn settings_search_finds_plugin_by_name_and_schema_field_and_selects_plugin() {
    hosted(
        MODULE,
        "settings_search_finds_plugin_by_name_and_schema_field_and_selects_plugin",
        |mut host| {
            let _env = mount_drawer_plugins(&mut host);
            click(&mut host, "header-settings");
            assert_eq!(host.app().settings_dialog.page, PageId::General);

            // 1. Search by schema field label ("Specimen size") -> navigates to Plugins & selects strata.specimen!
            focus_key(&mut host, "settings-search-field");
            type_text(&mut host, "Specimen size");
            let field = "settings-plugin-field-strata.specimen-font_size";
            assert!(is_mounted(&host, field));
            click(&mut host, "settings-plugin-select-strata.specimen");
            assert!(!is_mounted(&host, field));
            focus_key(&mut host, "settings-search-field");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(host.app().settings_dialog.page, PageId::Plugins);
            assert_eq!(
                host.app().settings_dialog.plugins.selected_id.as_deref(),
                Some("strata.specimen")
            );
            assert!(is_mounted(&host, field));

            // 2. Search by plugin name ("Alpha Inspector") -> selects alpha.first!
            click(&mut host, "settings-search-clear");
            focus_key(&mut host, "settings-search-field");
            type_text(&mut host, "Alpha Inspector");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(host.app().settings_dialog.page, PageId::Plugins);
            assert_eq!(
                host.app().settings_dialog.plugins.selected_id.as_deref(),
                Some("alpha.first")
            );
            assert!(is_mounted(&host, "settings-plugin-drawer-alpha.first"));
        },
    );
}

#[test]
fn numeric_ranges_handle_extreme_equal_nonfinite_and_one_sided_bounds() {
    let int_cases = [
        (Some(5), Some(5), None),
        (Some(10), Some(5), Some(2)),
        (Some(i64::MIN), Some(i64::MAX), None),
        (Some(i64::MAX), None, None),
        (None, Some(i64::MIN), None),
        (Some(i64::MAX), Some(i64::MAX), Some(i64::MAX)),
        (Some(2_000_000), None, None),
        (None, Some(-2_000_000), None),
    ];
    for (min, max, step) in int_cases {
        let r = int_range(min, max, step);
        assert!(r.min().is_finite() && r.max().is_finite());
        assert!(r.min() < r.max(), "int_range({min:?}, {max:?}, {step:?})");
        assert!((r.max() - r.min()).is_finite());
    }
    assert_eq!(int_range(Some(2_000_000), None, None).min(), 2_000_000.0);
    assert_eq!(int_range(None, Some(-2_000_000), None).max(), -2_000_000.0);

    let float_cases = [
        (Some(0.5), Some(0.5), Some(0.1)),
        (Some(-f64::MAX), Some(f64::MAX), Some(f64::MAX)),
        (Some(f64::MAX), Some(f64::MAX), Some(1e-6)),
        (Some(f64::NAN), Some(f64::INFINITY), Some(f64::NAN)),
        (Some(f64::NEG_INFINITY), None, Some(0.0)),
        (Some(2_000_000.0), None, None),
        (None, Some(-2_000_000.0), None),
    ];
    for (min, max, step) in float_cases {
        let r = float_range(min, max, step);
        assert!(r.min().is_finite() && r.max().is_finite());
        assert!(r.min() < r.max(), "float_range({min:?}, {max:?}, {step:?})");
        assert!((r.max() - r.min()).is_finite());
    }
    assert_eq!(
        float_range(Some(2_000_000.0), None, None).min(),
        2_000_000.0
    );
    assert_eq!(
        float_range(None, Some(-2_000_000.0), None).max(),
        -2_000_000.0
    );

    assert_eq!(
        numeric_control_kind(&SettingFieldKind::Int {
            min: Some(i64::MAX - 10),
            max: Some(i64::MAX),
            step: Some(1),
            unit: None,
        }),
        NumericControlKind::Stepper
    );
    assert_eq!(
        numeric_control_kind(&SettingFieldKind::Float {
            min: Some(f64::NAN),
            max: Some(1.0),
            step: None,
            unit: None,
        }),
        NumericControlKind::Stepper
    );

    let defaults = default_object_for_fields(&[
        SettingFieldSchema {
            key: "nan_f".into(),
            label: "NaN".into(),
            description: None,
            section: None,
            kind: SettingFieldKind::Float {
                min: Some(f64::NAN),
                max: None,
                step: None,
                unit: None,
            },
        },
        SettingFieldSchema {
            key: "inf_f".into(),
            label: "Inf".into(),
            description: None,
            section: None,
            kind: SettingFieldKind::Float {
                min: Some(f64::INFINITY),
                max: None,
                step: None,
                unit: None,
            },
        },
        SettingFieldSchema {
            key: "ok_f".into(),
            label: "Ok".into(),
            description: None,
            section: None,
            kind: SettingFieldKind::Float {
                min: Some(2.5),
                max: None,
                step: None,
                unit: None,
            },
        },
    ]);
    assert_eq!(defaults.get("nan_f"), Some(&json!(0.0)));
    assert_eq!(defaults.get("inf_f"), Some(&json!(0.0)));
    assert_eq!(defaults.get("ok_f"), Some(&json!(2.5)));
}

fn focused_expansion(host: &Offscreen, trigger: &str) -> Option<bool> {
    host.elements()
        .iter()
        .find(|e| e.focused && e.key.as_deref() == Some(trigger))?
        .expanded
}

#[test]
fn plugin_drawer_keeps_focus_and_tabs_into_settings_before_the_next_plugin() {
    hosted(
        MODULE,
        "plugin_drawer_keeps_focus_and_tabs_into_settings_before_the_next_plugin",
        |mut host| {
            let _env = mount_drawer_plugins(&mut host);
            let alpha = "settings-plugin-select-alpha.first";
            let specimen = "settings-plugin-select-strata.specimen";
            let alpha_field = "settings-plugin-field-alpha.first-alpha_note";
            let sample_field = "settings-plugin-field-strata.specimen-sample_text";
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-plugins");
            assert!(!is_mounted(&host, alpha_field));

            focus_key(&mut host, alpha);
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(focused_expansion(&host, alpha), Some(true));
            assert!(is_mounted(&host, alpha_field));
            focus_key(&mut host, "settings-plugin-reload-alpha.first");
            press(&mut host, Key::Tab, Mods::default());
            assert!(
                host.elements().iter().any(|e| e.focused
                    && e.key.as_deref() == Some("settings-plugin-override-alpha.first"))
            );

            click(&mut host, specimen);
            assert!(!is_mounted(&host, alpha_field));
            assert!(is_mounted(&host, sample_field));
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert_eq!(focused_expansion(&host, specimen), Some(false));
            assert!(!is_mounted(&host, sample_field));
        },
    );
}

#[test]
fn live_search_syncs_newly_matched_plugin_controls_without_enter() {
    hosted(
        MODULE,
        "live_search_syncs_newly_matched_plugin_controls_without_enter",
        |mut host| {
            let env = mount_drawer_plugins(&mut host);
            open_drawer(&mut host, "alpha.first");
            let edits = &host.app().settings_dialog.plugins.text_edits;
            assert_eq!(edits["alpha.first:alpha_note"].text, "alpha-default");

            // Filter via live search without pressing Enter; the specimen plugin becomes active and synced.
            focus_key(&mut host, "settings-search-field");
            type_text(&mut host, "Sample text");
            assert!(host.run_until(PATIENCE, |h| {
                let edits = &h.app().settings_dialog.plugins.text_edits;
                edits
                    .get("strata.specimen:sample_text")
                    .is_some_and(|e| e.text == "Hello")
                    && !edits.contains_key("alpha.first:alpha_note")
            }));

            set_input_text(
                &mut host,
                "settings-plugin-field-strata.specimen-sample_text",
                "edited-via-search",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.specimen", "sample_text")
                    == Some(json!("edited-via-search"))
            }));
        },
    );
}

#[test]
fn nested_object_list_edits_update_root_setting_at_depth_two() {
    hosted(
        MODULE,
        "nested_object_list_edits_update_root_setting_at_depth_two",
        |mut host| {
            let env = mount_plugins(&mut host, |_, user| {
                write_plugin(
                    user,
                    "nested.demo",
                    r#"
api_version = 1
id = "nested.demo"
name = "Nested Demo"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["nst"]
[[settings_schema]]
key = "groups"
label = "Rule groups"
type = "object_list"
item_fields = [
  { key = "title", label = "Title", type = "string" },
  { key = "rules", label = "Rules", type = "object_list", item_fields = [
    { key = "pattern", label = "Pattern", type = "string" },
    { key = "weight", label = "Weight", type = "int", min = 1, max = 100, step = 1 },
  ] },
]
"#,
                    "return {}",
                );
            });

            open_drawer(&mut host, "nested.demo");
            click(&mut host, "settings-plugin-field-nested.demo-groups-add");
            set_input_text(
                &mut host,
                "settings-plugin-field-nested.demo-groups-item-0-title",
                "Sources",
            );
            click(
                &mut host,
                "settings-plugin-field-nested.demo-groups-item-0-rules-add",
            );
            set_input_text(
                &mut host,
                "settings-plugin-field-nested.demo-groups-item-0-rules-item-0-pattern",
                "*.rs",
            );
            set_number_text(
                &mut host,
                "settings-plugin-field-nested.demo-groups-item-0-rules-item-0-weight-field",
                "42",
            );

            let expected = json!([{
                "title": "Sources",
                "rules": [{ "pattern": "*.rs", "weight": 42 }]
            }]);
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "nested.demo", "groups") == Some(expected.clone())
            }));
            strata_core::storage::writer::settle();
            let saved = load_plugins_config(&env.cfg_path).expect("load plugins.toml");
            let entry = saved.plugins.get("nested.demo").expect("nested.demo entry");
            assert_eq!(entry.settings.get("groups"), Some(&expected));
            assert!(!entry.settings.contains_key("rules"));
        },
    );
}

#[test]
fn rapid_stepper_clicks_and_back_to_back_object_edits_do_not_clobber() {
    hosted(
        MODULE,
        "rapid_stepper_clicks_and_back_to_back_object_edits_do_not_clobber",
        |mut host| {
            let env = mount_plugins(&mut host, |_, user| {
                write_plugin(
                    user,
                    "rapid.demo",
                    r#"
api_version = 1
id = "rapid.demo"
name = "Rapid Demo"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["rpd"]
[defaults]
counter = 100
pairs = [{ left = "a", right = "b" }]
[[settings_schema]]
key = "counter"
label = "Counter"
type = "int"
min = 0
max = 5000
step = 10
[[settings_schema]]
key = "pairs"
label = "Pairs"
type = "object_list"
item_fields = [
  { key = "left", label = "Left", type = "string" },
  { key = "right", label = "Right", type = "string" },
]
"#,
                    "return {}",
                );
            });

            open_drawer(&mut host, "rapid.demo");
            for _ in 0..4 {
                click_element(
                    &mut host,
                    "settings-plugin-field-rapid.demo-counter-increase",
                );
            }
            let effective_counter = env
                .service
                .effective_descriptors()
                .into_iter()
                .find(|d| d.manifest.id == "rapid.demo")
                .and_then(|d| d.settings.get("counter").cloned());
            assert_eq!(effective_counter, Some(json!(140)));

            set_input_text(
                &mut host,
                "settings-plugin-field-rapid.demo-pairs-item-0-left",
                "first",
            );
            set_input_text(
                &mut host,
                "settings-plugin-field-rapid.demo-pairs-item-0-right",
                "second",
            );

            let expected_pairs = json!([{ "left": "first", "right": "second" }]);
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "rapid.demo", "counter") == Some(json!(140))
                    && descriptor_setting(&env.service, "rapid.demo", "pairs")
                        == Some(expected_pairs.clone())
            }));
        },
    );
}

#[test]
fn open_choice_popover_prunes_when_dropdown_field_disappears() {
    hosted(
        MODULE,
        "open_choice_popover_prunes_when_dropdown_field_disappears",
        |mut host| {
            let mut plugin_dir = PathBuf::new();
            let env = mount_plugins(&mut host, |_, user| {
                plugin_dir = user.join("dropdown.demo");
                write_plugin(
                    user,
                    "dropdown.demo",
                    r#"
api_version = 1
id = "dropdown.demo"
name = "Dropdown Demo"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["drp"]
[defaults]
palette = "a"
[[settings_schema]]
key = "palette"
label = "Palette"
type = "enum"
options = [
  { value = "a", label = "One" },
  { value = "b", label = "Two" },
  { value = "c", label = "Three" },
  { value = "d", label = "Four" },
]
"#,
                    "return {}",
                );
            });

            open_drawer(&mut host, "dropdown.demo");
            click(
                &mut host,
                "settings-plugin-choice-dropdown.demo:palette-toggle",
            );
            assert!(host.app().settings_dialog.plugins.popover_open());

            // Hot-reload manifest without the 4-option dropdown -> open popover must close.
            fs::write(
                plugin_dir.join("manifest.toml"),
                r#"
api_version = 1
id = "dropdown.demo"
name = "Dropdown Demo"
version = "1.0.1"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["drp"]
"#,
            )
            .expect("rewrite manifest");
            env.service.reload_plugin("dropdown.demo");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.plugins.popover_open()
                    && is_mounted(h, "settings-plugin-no-schema")
            }));
        },
    );
}

#[test]
fn default_schema_section_uses_uppercase_heading_and_never_collides_with_literal_settings() {
    hosted(
        MODULE,
        "default_schema_section_uses_uppercase_heading_and_never_collides_with_literal_settings",
        |mut host| {
            let env = mount_plugins(&mut host, |_, user| {
                write_plugin(
                    user,
                    "sections.demo",
                    r#"
api_version = 1
id = "sections.demo"
name = "Sections Demo"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["sec"]
[[settings_schema]]
key = "unsectioned"
label = "Default option"
type = "bool"
[[settings_schema]]
key = "explicit"
label = "Explicit option"
section = "Settings"
type = "bool"
"#,
                    "return {}",
                );
            });

            let descs = env.service.effective_descriptors();
            let desc = descs
                .iter()
                .find(|d| d.manifest.id == "sections.demo")
                .expect("sections.demo descriptor");
            let groups = group_fields_by_section(&desc.manifest.settings_schema);
            assert_eq!(groups.len(), 2);
            assert_eq!(groups[0].0, None);
            assert_eq!(groups[1].0, Some("Settings"));

            open_drawer(&mut host, "sections.demo");
            let tree = host.tree();
            assert!(!view::all(&tree, &|n| view::text(n, "name") == "SETTINGS").is_empty());
            assert!(
                !view::all(&tree, &|n| {
                    n["role"] == "label" && view::text(n, "name") == "Settings"
                })
                .is_empty()
            );
        },
    );
}

const GIT_STATUS_MANIFEST: &str =
    include_str!("../../../../../data/plugins/strata.git-status/manifest.toml");

fn has_label(tree: &serde_json::Value, expected: &str) -> bool {
    !view::all(tree, &|n| view::text(n, "name") == expected).is_empty()
}

#[test]
fn annotations_only_bundled_plugin_metadata_controls_and_reset_preserving_columns() {
    hosted(
        MODULE,
        "annotations_only_bundled_plugin_metadata_controls_and_reset_preserving_columns",
        |mut host| {
            let env = mount_plugins(&mut host, |bundled, user| {
                write_plugin(
                    bundled,
                    "strata.git-status",
                    GIT_STATUS_MANIFEST,
                    "local M = {}\nfunction M.annotate_directory(_ctx) return nil end\nreturn M\n",
                );
                // Pre-seed a saved List column override to verify Reset to defaults preserves it.
                let cfg = user.parent().expect("temp root").join("plugins.toml");
                fs::write(
                    cfg,
                    r#"[plugins."strata.git-status".columns.status]
visible = false
width = 140
after = "size"
"#,
                )
                .expect("write initial plugins.toml");
            });

            open_drawer(&mut host, "strata.git-status");

            let tree = host.tree();
            assert!(has_label(
                &tree,
                "Run custom Luau plugins for file previews and folder annotations.",
            ));
            assert!(is_mounted(&host, "settings-plugin-row-strata.git-status"));
            assert!(has_label(&tree, "Annotations"));
            assert!(!has_label(&tree, "Preview"));
            assert!(has_label(&tree, "Git status"));
            assert!(has_label(&tree, "process (sandboxed)"));
            assert!(has_label(&tree, "git"));
            assert!(has_label(&tree, "ancestor_root"));
            let enabled_sw = view::all(&tree, &|n| {
                n["key"] == "settings-plugin-enabled-strata.git-status"
            });
            assert!(has_state(enabled_sw[0], "checked"));

            // Annotations-only plugin must not render the preview override toggle.
            assert!(!is_mounted(
                &host,
                "settings-plugin-override-strata.git-status"
            ));

            // All strata.git-status settings controls (including native color pickers) mount cleanly.
            for key in [
                "settings-plugin-field-strata.git-status-chip_style-0",
                "settings-plugin-field-strata.git-status-chip_style-1",
                "settings-plugin-field-strata.git-status-show_ignored",
                "settings-plugin-field-strata.git-status-show_branch_pill",
                "settings-plugin-field-strata.git-status-show_clean_repo_badges",
                "settings-plugin-field-strata.git-status-conflict_color-button",
                "settings-plugin-field-strata.git-status-modified_color-button",
                "settings-plugin-field-strata.git-status-staged_color-button",
                "settings-plugin-field-strata.git-status-new_color-button",
                "settings-plugin-field-strata.git-status-renamed_color-button",
                "settings-plugin-field-strata.git-status-clean_repo_color-button",
                "settings-plugin-field-strata.git-status-exclude_paths-draft",
                "settings-plugin-field-strata.git-status-exclude_paths-add",
                "settings-plugin-field-strata.git-status-timeout_ms",
                "settings-plugin-field-strata.git-status-timeout_ms-increase",
            ] {
                assert!(is_mounted(&host, key), "expected control mounted: {key}");
            }

            // Exercise native color picker: open popover, type custom hex + Enter, verify saved,
            // then reset back to theme default ("") via per-field reset button.
            click_element(
                &mut host,
                "settings-plugin-field-strata.git-status-modified_color-button",
            );
            assert!(host.app().settings_dialog.plugins.popover_open());
            assert!(is_mounted(
                &host,
                "settings-plugin-field-strata.git-status-modified_color-hex"
            ));
            set_input_text(
                &mut host,
                "settings-plugin-field-strata.git-status-modified_color-hex",
                "#ff5500",
            );
            press(&mut host, Key::Enter, Mods::default());
            assert!(!host.app().settings_dialog.plugins.popover_open());
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.git-status", "modified_color")
                    == Some(json!("#ff5500"))
            }));
            assert!(is_mounted(
                &host,
                "settings-plugin-field-strata.git-status-modified_color-reset"
            ));
            click_element(
                &mut host,
                "settings-plugin-field-strata.git-status-modified_color-reset",
            );
            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.git-status", "modified_color")
                    == Some(json!(""))
            }));
            assert!(!is_mounted(
                &host,
                "settings-plugin-field-strata.git-status-modified_color-reset"
            ));

            // Exercise segmented enum, switch, string_list, and numeric stepper controls.
            click_element(
                &mut host,
                "settings-plugin-field-strata.git-status-chip_style-1",
            );
            click_element(
                &mut host,
                "settings-plugin-field-strata.git-status-show_ignored",
            );
            set_input_text(
                &mut host,
                "settings-plugin-field-strata.git-status-exclude_paths-draft",
                "~/scratch",
            );
            click_element(
                &mut host,
                "settings-plugin-field-strata.git-status-exclude_paths-add",
            );
            click_element(
                &mut host,
                "settings-plugin-field-strata.git-status-timeout_ms-increase",
            );

            assert!(host.run_until(PATIENCE, |_| {
                descriptor_setting(&env.service, "strata.git-status", "chip_style")
                    == Some(json!("dots"))
                    && descriptor_setting(&env.service, "strata.git-status", "show_ignored")
                        == Some(Value::Bool(false))
                    && descriptor_setting(&env.service, "strata.git-status", "exclude_paths")
                        == Some(json!(["~/scratch"]))
                    && descriptor_setting(&env.service, "strata.git-status", "timeout_ms")
                        == Some(json!(4500))
            }));

            // Reset to defaults restores all settings while preserving saved column overrides.
            click_element(&mut host, "settings-plugin-reset-strata.git-status");
            assert!(host.run_until(PATIENCE, |_| {
                !env.service.has_setting_overrides("strata.git-status")
                    && descriptor_setting(&env.service, "strata.git-status", "chip_style")
                        == Some(json!("icons"))
                    && descriptor_setting(&env.service, "strata.git-status", "show_ignored")
                        == Some(Value::Bool(true))
                    && descriptor_setting(&env.service, "strata.git-status", "exclude_paths")
                        == Some(json!([]))
                    && descriptor_setting(&env.service, "strata.git-status", "timeout_ms")
                        == Some(json!(4000))
            }));

            strata_core::storage::writer::settle();
            let saved = load_plugins_config(&env.cfg_path).expect("load plugins.toml");
            let entry = saved
                .plugins
                .get("strata.git-status")
                .expect("entry preserved for column overrides");
            assert!(entry.settings.is_empty());
            let col = entry
                .columns
                .get("status")
                .expect("status column override preserved");
            assert_eq!(col.visible, Some(false));
            assert_eq!(col.width, Some(140));
            assert_eq!(col.after.as_deref(), Some("size"));
        },
    );
}
