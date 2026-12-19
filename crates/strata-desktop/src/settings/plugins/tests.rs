// SPDX-License-Identifier: MIT

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    future::Future,
    io,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    pin::pin,
    task::{Context, Poll, Waker},
};

use serde_json::json;

use super::*;
use crate::settings::{Preferences, parse_preferences};

const BUNDLED_OFF: PluginOrigin<'static> = PluginOrigin::Bundled {
    default_enabled: false,
};
const BUNDLED_ON: PluginOrigin<'static> = PluginOrigin::Bundled {
    default_enabled: true,
};

fn permissions(entries: &[&str]) -> BTreeSet<String> {
    entries.iter().map(|entry| (*entry).to_owned()).collect()
}

fn settled<T>(pending: impl Future<Output = T>) -> T {
    writer::settle();
    match pin!(pending)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(ready) => ready,
        Poll::Pending => panic!("writer settled without completing save"),
    }
}

#[test]
fn roundtrips_all_setting_types_and_missing_file_defaults() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("strata/plugins.toml");

    let missing = load_plugins_config(&path).expect("missing file yields default");
    assert_eq!(missing, PluginsConfig::default());

    let mut config = PluginsConfig::default();
    config.set_enabled("strata.font-preview", true, BTreeSet::new());
    config.set_enabled(
        "acme.exif",
        true,
        permissions(&["process", "process:exiftool"]),
    );
    config.set_override_builtin("strata.font-preview", false);
    config.set_setting("strata.font-preview", "show_metrics".into(), json!(true));
    config.set_setting("strata.font-preview", "font_size".into(), json!(28));
    config.set_setting("strata.font-preview", "line_height".into(), json!(1.45));
    config.set_setting(
        "strata.font-preview",
        "sample_text".into(),
        json!("Sphinx of black quartz, judge my vow"),
    );
    config.set_setting(
        "strata.font-preview",
        "fallback_fonts".into(),
        json!(["JetBrains Mono", "Noto Sans", "DejaVu Sans"]),
    );
    config.set_setting(
        "strata.font-preview",
        "presets".into(),
        json!([
            { "name": "Compact", "size": 14, "scale": 0.9, "bold": false },
            { "name": "Poster", "size": 48, "scale": 1.5, "bold": true }
        ]),
    );
    config.set_setting("strata.font-preview", "ignored_null".into(), json!(null));

    save_plugins_config(&path, &config).expect("save plugins.toml");
    let loaded = load_plugins_config(&path).expect("load plugins.toml");

    let mut expected = config.clone();
    expected
        .plugins
        .get_mut("strata.font-preview")
        .expect("plugin entry")
        .settings
        .remove("ignored_null");
    assert_eq!(loaded, expected);
}

#[test]
fn preserves_unknown_top_level_keys_salvages_bad_entries_and_protects_corrupt_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("plugins.toml");

    fs::write(
        &path,
        concat!(
            "from_future_strata = \"kept\"\n",
            "schema_version = 2\n",
            "\n",
            "[plugins.\"acme.valid\"]\n",
            "enabled = true\n",
            "override_builtin = true\n",
            "\n",
            "[plugins.\"acme.valid\".settings]\n",
            "max_rows = 200\n",
            "\n",
            "[plugins.\"acme.partial\"]\n",
            "enabled = \"not-a-bool\"\n",
            "override_builtin = false\n",
            "\n",
            "[plugins.\"acme.partial\".settings]\n",
            "label = \"ok\"\n",
            "\n",
            "[plugins]\n",
            "not_a_table = 42\n",
        ),
    )
    .expect("write fixture");

    let mut loaded = load_plugins_config(&path).expect("salvage valid entries");
    assert_eq!(loaded.plugins.len(), 2);
    assert_eq!(
        loaded.plugins.get("acme.valid").and_then(|e| e.enabled),
        Some(true)
    );
    assert_eq!(
        loaded
            .plugins
            .get("acme.partial")
            .and_then(|e| e.override_builtin),
        Some(false)
    );
    assert_eq!(
        loaded.plugins.get("acme.partial").and_then(|e| e.enabled),
        None
    );
    assert_eq!(
        loaded
            .plugins
            .get("acme.partial")
            .and_then(|e| e.settings.get("label")),
        Some(&json!("ok"))
    );

    loaded.set_setting("acme.valid", "max_rows".into(), json!(500));
    save_plugins_config(&path, &loaded).expect("save over existing file");

    let raw: toml::Table = fs::read_to_string(&path)
        .expect("read saved")
        .parse()
        .expect("parse saved toml");
    assert_eq!(
        raw.get("from_future_strata").and_then(toml::Value::as_str),
        Some("kept")
    );
    assert_eq!(
        raw.get("schema_version").and_then(toml::Value::as_integer),
        Some(2)
    );
    assert_eq!(
        load_plugins_config(&path)
            .expect("reload")
            .plugins
            .get("acme.valid")
            .and_then(|e| e.settings.get("max_rows")),
        Some(&json!(500))
    );

    let broken = "[plugins\nbroken = [1, 2\n";
    fs::write(&path, broken).expect("write broken");
    assert_eq!(
        load_plugins_config(&path).expect_err("broken toml").kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        save_plugins_config(&path, &loaded)
            .expect_err("refuse overwrite")
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read_to_string(&path).expect("still intact"), broken);
}

#[test]
fn symlink_safe_atomic_and_queued_saves() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target_dir = dir.path().join("dotfiles");
    let config_dir = dir.path().join("config/strata");
    fs::create_dir_all(&target_dir).expect("target dir");
    fs::create_dir_all(&config_dir).expect("config dir");

    let real_file = target_dir.join("plugins.toml");
    fs::write(&real_file, "preserved = true\n").expect("seed target");
    fs::set_permissions(&real_file, fs::Permissions::from_mode(0o640)).expect("chmod");

    let link_path = config_dir.join("plugins.toml");
    symlink(&real_file, &link_path).expect("symlink");

    let mut config = PluginsConfig::default();
    config.set_enabled("strata.cert-preview", true, BTreeSet::new());
    save_plugins_config(&link_path, &config).expect("save through user symlink");

    assert!(
        fs::symlink_metadata(&link_path)
            .expect("lstat")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::metadata(&real_file).expect("stat").mode() & 0o777,
        0o640
    );
    let target_raw = fs::read_to_string(&real_file).expect("read target");
    assert!(target_raw.contains("preserved = true"));
    assert!(
        load_plugins_config(&link_path)
            .expect("reload through link")
            .effective_enabled("strata.cert-preview", BUNDLED_OFF)
    );

    let missing_target = target_dir.join("missing.toml");
    let dangling = config_dir.join("dangling.toml");
    symlink(&missing_target, &dangling).expect("dangling link");
    assert_eq!(
        save_plugins_config(&dangling, &config)
            .expect_err("dangling refused")
            .kind(),
        io::ErrorKind::NotFound
    );
    assert!(!missing_target.exists());

    let queued_path = config_dir.join("queued-plugins.toml");
    config.set_setting("strata.cert-preview", "fingerprint".into(), json!("sha256"));
    settled(queue_save_plugins_config(
        queued_path.clone(),
        config.clone(),
    ))
    .expect("queued save succeeded");
    assert_eq!(
        load_plugins_config(&queued_path).expect("load queued"),
        config
    );
}

#[test]
fn effective_defaults_overrides_merged_settings_and_reset() {
    let mut config = PluginsConfig::default();

    assert!(!config.effective_enabled("strata.hex-inspector", BUNDLED_OFF));
    assert!(config.effective_enabled("strata.git-status", BUNDLED_ON));

    config.set_enabled("strata.hex-inspector", true, BTreeSet::new());
    config.set_enabled("strata.git-status", false, BTreeSet::new());
    assert!(config.effective_enabled("strata.hex-inspector", BUNDLED_OFF));
    assert!(!config.effective_enabled("strata.git-status", BUNDLED_ON));

    assert!(!config.effective_override_builtin("strata.hex-inspector", false));
    assert!(config.effective_override_builtin("strata.hex-inspector", true));
    config.set_override_builtin("strata.hex-inspector", true);
    assert!(config.effective_override_builtin("strata.hex-inspector", false));

    let defaults = BTreeMap::from([
        ("bytes_per_row".into(), json!(16)),
        ("uppercase_hex".into(), json!(true)),
    ]);
    config.set_setting("strata.hex-inspector", "bytes_per_row".into(), json!(32));
    let merged = config.merged_settings("strata.hex-inspector", &defaults);
    assert_eq!(merged.get("bytes_per_row"), Some(&json!(32)));
    assert_eq!(merged.get("uppercase_hex"), Some(&json!(true)));

    config.reset_plugin_settings("strata.hex-inspector");
    assert!(config.effective_enabled("strata.hex-inspector", BUNDLED_OFF));
    assert!(config.effective_override_builtin("strata.hex-inspector", false));
    assert_eq!(
        config.merged_settings("strata.hex-inspector", &defaults),
        defaults
    );

    config.set_setting("user.only-settings", "k".into(), json!("v"));
    assert!(config.plugins.contains_key("user.only-settings"));
    config.reset_plugin_settings("user.only-settings");
    assert!(!config.plugins.contains_key("user.only-settings"));
}

#[test]
fn a_user_plugin_runs_only_with_what_the_user_allowed() {
    let shown = permissions(&["process", "process:exiftool"]);
    let asks_more = permissions(&["process", "process:exiftool", "process:curl"]);
    let asks_less = permissions(&["process"]);
    let asks_nothing = BTreeSet::new();
    let user = |permissions| PluginOrigin::User { permissions };
    let mut config = PluginsConfig::default();

    assert!(
        !config.effective_enabled("acme.exif", user(&asks_nothing)),
        "a plugin that asks for nothing still waits to be turned on"
    );
    assert!(!config.awaits_consent("acme.exif", &shown));

    config.set_enabled("acme.exif", true, shown.clone());
    assert!(config.effective_enabled("acme.exif", user(&shown)));
    assert!(config.effective_enabled("acme.exif", user(&asks_less)));
    assert!(!config.effective_enabled("acme.exif", user(&asks_more)));
    assert!(config.awaits_consent("acme.exif", &asks_more));
    assert!(!config.awaits_consent("acme.exif", &shown));

    config.set_enabled("acme.exif", false, shown.clone());
    assert!(!config.effective_enabled("acme.exif", user(&shown)));
    assert!(!config.awaits_consent("acme.exif", &asks_more));
    config.set_enabled("acme.exif", true, BTreeSet::new());
    assert!(
        !config.effective_enabled("acme.exif", user(&shown)),
        "turning a plugin off forgets what it was allowed"
    );

    let hand_edited = parse_plugins_config(
        r#"
        [plugins."acme.exif"]
        enabled = true
        granted = "process"

        [plugins."acme.mixed"]
        enabled = true
        granted = ["process", 7]
        "#,
    )
    .expect("parse");
    assert!(!hand_edited.effective_enabled("acme.exif", user(&asks_less)));
    assert!(hand_edited.effective_enabled("acme.mixed", user(&asks_less)));
    assert!(!hand_edited.effective_enabled("acme.mixed", user(&shown)));
}

#[test]
fn column_overrides_roundtrip_salvage_and_survive_reset_plugin_settings() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("plugins.toml");

    let mut config = PluginsConfig::default();
    config.set_setting("strata.git-status", "chip_style".into(), json!("dots"));
    config.set_column_override(
        "strata.git-status",
        "status",
        PluginColumnOverride {
            visible: Some(true),
            width: Some(140),
            after: Some("name".into()),
        },
    );
    config.set_column_override(
        "strata.git-status",
        "branch",
        PluginColumnOverride {
            visible: Some(false),
            width: None,
            after: Some(String::new()),
        },
    );

    config.reset_plugin_settings("strata.git-status");
    assert!(config.plugins.contains_key("strata.git-status"));
    assert!(
        config.plugins["strata.git-status"].settings.is_empty(),
        "settings cleared"
    );
    assert_eq!(
        config.column_override("strata.git-status", "status"),
        Some(&PluginColumnOverride {
            visible: Some(true),
            width: Some(140),
            after: Some("name".into()),
        })
    );

    save_plugins_config(&path, &config).expect("save column overrides");
    let loaded = load_plugins_config(&path).expect("reload column overrides");
    assert_eq!(loaded, config);

    let mut pruned = loaded;
    pruned.set_column_override(
        "strata.git-status",
        "status",
        PluginColumnOverride::default(),
    );
    assert_eq!(pruned.column_override("strata.git-status", "status"), None);
    pruned.clear_column_overrides("strata.git-status");
    assert!(!pruned.plugins.contains_key("strata.git-status"));

    let partial = parse_plugins_config(
        r#"
        [plugins."acme.ann".columns.status]
        visible = "yes"
        width = 135
        after = 42

        [plugins."acme.ann".columns.bad]
        width = -10
        "#,
    )
    .expect("salvage partial column override");
    assert_eq!(
        partial.column_override("acme.ann", "status"),
        Some(&PluginColumnOverride {
            visible: None,
            width: Some(135),
            after: None,
        })
    );
    assert_eq!(partial.column_override("acme.ann", "bad"), None);
}

#[test]
fn sidebar_sections_roundtrip_fallback_and_salvage_malformed_fields() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("plugins.toml");

    let mut config = PluginsConfig::default();
    assert!(!config.sidebar_section_collapsed("strata.tailscale-sftp", "tailscale", false));
    assert!(config.sidebar_section_collapsed("strata.tailscale-sftp", "tailscale", true));

    config.set_setting("strata.tailscale-sftp", "default_port".into(), json!(2222));
    config.set_sidebar_section_collapsed("strata.tailscale-sftp", "tailscale".into(), true);
    config.set_sidebar_section_collapsed("strata.tailscale-sftp", "exit_nodes".into(), false);

    assert!(config.sidebar_section_collapsed("strata.tailscale-sftp", "tailscale", false));
    assert!(!config.sidebar_section_collapsed("strata.tailscale-sftp", "exit_nodes", true));

    config.reset_plugin_settings("strata.tailscale-sftp");
    assert!(config.plugins.contains_key("strata.tailscale-sftp"));
    assert!(config.plugins["strata.tailscale-sftp"].settings.is_empty());
    assert!(config.sidebar_section_collapsed("strata.tailscale-sftp", "tailscale", false));

    save_plugins_config(&path, &config).expect("save sidebar_sections");
    let loaded = load_plugins_config(&path).expect("reload sidebar_sections");
    assert_eq!(loaded, config);
    assert!(loaded.sidebar_section_collapsed("strata.tailscale-sftp", "tailscale", false));
    assert!(!loaded.sidebar_section_collapsed("strata.tailscale-sftp", "exit_nodes", true));

    let salvaged = parse_plugins_config(
        r#"
        [plugins."acme.good"]
        enabled = true

        [plugins."acme.good".sidebar_sections]
        tailscale = true
        broken_val = "yes"
        other = false

        [plugins."acme.bad_table"]
        enabled = false
        sidebar_sections = "not-a-table"
        "#,
    )
    .expect("salvage malformed sidebar_sections");

    assert!(salvaged.sidebar_section_collapsed("acme.good", "tailscale", false));
    assert!(!salvaged.sidebar_section_collapsed("acme.good", "other", true));
    assert_eq!(
        salvaged.plugins["acme.good"]
            .sidebar_sections
            .get("broken_val"),
        None
    );
    assert_eq!(salvaged.plugins["acme.bad_table"].enabled, Some(false));
    assert!(
        salvaged.plugins["acme.bad_table"]
            .sidebar_sections
            .is_empty()
    );
}

#[test]
fn paths_and_bundled_discovery_order() {
    let settings_parent = settings_path()
        .parent()
        .expect("settings parent")
        .to_path_buf();
    assert_eq!(plugins_dir(), settings_parent.join("plugins"));
    assert_eq!(plugins_config_path(), settings_parent.join("plugins.toml"));

    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_plugins = temp.path().join("repo/data/plugins");
    let fake_exe_dir = temp.path().join("repo/target/debug");
    let env_override = temp.path().join("override-plugins");
    let xdg_a = temp.path().join("xdg-a");
    let xdg_b = temp.path().join("xdg-b");
    fs::create_dir_all(&workspace_plugins).expect("workspace plugins");
    fs::create_dir_all(&fake_exe_dir).expect("fake exe dir");

    let search = |source_checkout| BundledSearch {
        env_override: Some(OsString::from(format!(
            "{}:relative/override",
            env_override.display()
        ))),
        exe_path: Some(fake_exe_dir.join("strata")),
        xdg_data_dirs: Some(OsString::from(format!(
            "{}:relative/share:{}",
            xdg_a.display(),
            xdg_b.display()
        ))),
        source_checkout,
    };
    let workspace_plugins = workspace_plugins
        .canonicalize()
        .expect("canonical workspace plugins");
    assert_eq!(
        bundled_plugins_dirs_from(search(true)),
        vec![
            env_override.clone(),
            workspace_plugins,
            xdg_a.join("strata/plugins"),
            xdg_b.join("strata/plugins"),
        ]
    );
    assert_eq!(
        bundled_plugins_dirs_from(search(false)),
        vec![
            env_override,
            xdg_a.join("strata/plugins"),
            xdg_b.join("strata/plugins"),
        ],
        "an installed binary trusts no data/plugins above it"
    );

    let installed_exe_dir = temp.path().join("prefix/bin");
    let installed_plugins = temp.path().join("prefix/share/strata/plugins");
    fs::create_dir_all(&installed_exe_dir).expect("installed exe dir");
    fs::create_dir_all(&installed_plugins).expect("installed plugins");
    assert_eq!(
        bundled_plugins_dirs_from(BundledSearch {
            env_override: None,
            exe_path: Some(installed_exe_dir.join("strata")),
            xdg_data_dirs: None,
            source_checkout: false,
        }),
        vec![
            installed_plugins
                .canonicalize()
                .expect("canonical installed plugins"),
            PathBuf::from("/usr/local/share/strata/plugins"),
            PathBuf::from("/usr/share/strata/plugins"),
        ],
        "an installed binary reads the plugins installed beside its prefix"
    );

    let fallback = bundled_plugins_dirs_from(BundledSearch {
        env_override: None,
        exe_path: None,
        xdg_data_dirs: None,
        source_checkout: false,
    });
    assert_eq!(
        fallback,
        vec![
            PathBuf::from("/usr/local/share/strata/plugins"),
            PathBuf::from("/usr/share/strata/plugins"),
        ]
    );
}

#[test]
fn preferences_plugins_enabled_defaults_roundtrips_and_salvages() {
    assert!(Preferences::default().plugins_enabled);

    let omitted =
        parse_preferences("mode = \"theme\"\ntheme = \"tokyo-night\"\n").expect("parse omitted");
    assert!(omitted.plugins_enabled);

    let disabled =
        parse_preferences("mode = \"theme\"\ntheme = \"tokyo-night\"\nplugins_enabled = false\n")
            .expect("parse disabled");
    assert!(!disabled.plugins_enabled);

    let encoded = toml::to_string(&disabled).expect("encode prefs");
    let roundtripped = parse_preferences(&encoded).expect("roundtrip prefs");
    assert!(!roundtripped.plugins_enabled);

    let salvaged =
        parse_preferences("mode = \"theme\"\ntheme = \"nord\"\nplugins_enabled = \"yes\"\n")
            .expect("salvage invalid plugins_enabled");
    assert!(salvaged.plugins_enabled);
    assert_eq!(salvaged.theme, "nord");
}
