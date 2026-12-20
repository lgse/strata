// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::Map;
use strata_luau::{PluginHostBridge, PluginLoadOptions, PluginManager};
use strata_plugin_ir::{
    PluginManifest, PluginPreviewOutput, PluginSource, PreviewCtx, PreviewFileInfo,
    SettingFieldKind, SettingFieldSchema,
};

const LOCALES: [&str; 16] = [
    "en", "pl", "fr", "hu", "de", "es", "ja", "pt-BR", "ko", "vi", "it", "tr", "ru", "sv", "zh-CN",
    "zh-TW",
];

/// Luau source text that is followed by a catalog key written as a string literal.
const KEY_NEEDLES: [&str; 4] = [
    "tr(\"",
    "tr_fallback(tr_fn, \"",
    "label_key = \"",
    "a11y_key = \"",
];

/// Catalog keys a plugin chooses at run time, which no needle finds in its source.
const RUNTIME_KEYS: [(&str, &[&str]); 2] = [
    (
        "strata.git-status",
        &["merge", "rebase", "cherry-pick", "revert"],
    ),
    ("strata.tailscale-sftp", &["Expired", "Online", "Offline"]),
];

/// Placeholders that show a literal value rather than prose, so they stay as written.
const LITERAL_PLACEHOLDERS: [&str; 3] =
    ["/", "NULL", "The quick brown fox jumps over the lazy dog"];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One language's messages as the application sees them: both catalog files merged.
fn locale_catalog(locale: &str) -> HashMap<String, String> {
    let root = repo_root().join("data/locales");
    let mut catalog = HashMap::new();
    for file in [format!("{locale}.json"), format!("messages/{locale}.json")] {
        let raw = fs::read_to_string(root.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let messages: HashMap<String, String> =
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{file}: {e}"));
        catalog.extend(messages);
    }
    catalog
}

fn setting_strings(field: &SettingFieldSchema, out: &mut BTreeSet<String>) {
    out.insert(field.label.clone());
    out.extend(field.description.clone());
    out.extend(field.section.clone());
    match &field.kind {
        SettingFieldKind::Enum { options } => {
            for option in options {
                out.insert(option.label.clone());
                out.extend(option.description.clone());
            }
        }
        SettingFieldKind::String {
            placeholder: Some(placeholder),
            ..
        } if !LITERAL_PLACEHOLDERS.contains(&placeholder.as_str()) => {
            out.insert(placeholder.clone());
        }
        SettingFieldKind::Int {
            unit: Some(unit), ..
        }
        | SettingFieldKind::Float {
            unit: Some(unit), ..
        } => {
            out.insert(unit.clone());
        }
        SettingFieldKind::ObjectList { item_fields } => {
            for item in item_fields {
                setting_strings(item, out);
            }
        }
        _ => {}
    }
}

/// Every manifest string the host passes through the catalog before showing it.
fn manifest_strings(manifest: &PluginManifest) -> BTreeSet<String> {
    let mut out = BTreeSet::from([manifest.name.clone(), manifest.description.clone()]);
    for column in manifest.annotations.iter().flat_map(|a| &a.columns) {
        out.insert(column.title.clone());
    }
    for section in manifest.sidebar.iter().flat_map(|s| &s.sections) {
        out.insert(section.title.clone());
    }
    for field in &manifest.settings_schema {
        setting_strings(field, &mut out);
    }
    out.remove("");
    out
}

fn luau_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read plugin directory") {
        let path = entry.expect("plugin directory entry").path();
        if path.is_dir() {
            luau_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "luau") {
            out.push(path);
        }
    }
}

/// The string literals that follow `needle` where it starts a name, so `tr("` finds
/// `strata.i18n.tr("…")` and a local `tr("…")` but not `str("…")`.
fn literals_after(src: &str, needle: &str, out: &mut BTreeSet<String>) {
    for (idx, _) in src.match_indices(needle) {
        let inside_name = src[..idx]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        let literal = &src[idx + needle.len()..];
        if let (false, Some(end)) = (inside_name, literal.find('"')) {
            out.insert(literal[..end].to_owned());
        }
    }
}

fn plugin_catalog_keys(dir: &Path) -> (String, BTreeSet<String>) {
    let raw = fs::read_to_string(dir.join("manifest.toml")).expect("read manifest.toml");
    let manifest = PluginManifest::from_toml_str(&raw).expect("valid manifest");
    let mut keys = manifest_strings(&manifest);
    for (_, runtime) in RUNTIME_KEYS.iter().filter(|(id, _)| *id == manifest.id) {
        keys.extend(runtime.iter().map(|key| (*key).to_owned()));
    }
    let mut sources = Vec::new();
    luau_sources(dir, &mut sources);
    for source in sources {
        let src = fs::read_to_string(&source).expect("read luau source");
        for needle in KEY_NEEDLES {
            literals_after(&src, needle, &mut keys);
        }
    }
    (manifest.id, keys)
}

#[test]
fn every_bundled_plugin_string_is_in_every_catalog() {
    let catalogs = LOCALES.map(|locale| (locale, locale_catalog(locale)));
    let mut plugin_dirs: Vec<PathBuf> = fs::read_dir(repo_root().join("data/plugins"))
        .expect("read data/plugins")
        .map(|entry| entry.expect("data/plugins entry").path())
        .filter(|path| path.join("manifest.toml").is_file())
        .collect();
    plugin_dirs.sort();
    assert!(!plugin_dirs.is_empty());

    let mut missing = Vec::new();
    for dir in &plugin_dirs {
        let (plugin_id, keys) = plugin_catalog_keys(dir);
        for (locale, catalog) in &catalogs {
            let absent: Vec<&String> = keys.iter().filter(|k| !catalog.contains_key(*k)).collect();
            if !absent.is_empty() {
                missing.push(format!("{plugin_id} [{locale}]: {absent:?}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "bundled plugin strings missing from data/locales:\n{}",
        missing.join("\n")
    );
}

/// Answers from one language's catalog, and fails a test that asks for a key it lacks.
struct CatalogHost(HashMap<String, String>);

impl PluginHostBridge for CatalogHost {
    fn i18n_tr(&self, key: &str) -> String {
        self.0
            .get(key)
            .unwrap_or_else(|| panic!("a bundled plugin asked for an unknown catalog key: {key:?}"))
            .clone()
    }
}

#[test]
fn preview_plugin_shows_the_host_language_and_fills_translated_placeholders() {
    let german = locale_catalog("de");
    let empty_file = german["Empty file"].clone();
    let page = german["Page %{page}/%{pages}"]
        .replace("%{page}", "1")
        .replace("%{pages}", "1");
    assert_ne!(empty_file, "Empty file");
    assert_ne!(page, "Page 1/1");

    let plugin_id = "strata.hex-inspector";
    let mut mgr = PluginManager::new(Arc::new(CatalogHost(german)));
    let enabled = PluginLoadOptions {
        enabled: Some(true),
        granted: None,
        override_builtin: None,
        config_overrides: Map::new(),
    };
    let errors = mgr.discover_dirs(
        &[(repo_root().join("data/plugins"), PluginSource::Bundled)],
        &BTreeMap::from([(plugin_id.to_owned(), enabled)]),
    );
    assert!(errors.is_empty(), "bundled discovery errors: {errors:?}");

    let ctx = PreviewCtx {
        file: PreviewFileInfo {
            path: "/fixtures/empty.bin".to_owned(),
            name: "empty.bin".to_owned(),
            stem: "empty".to_owned(),
            mime: "application/octet-stream".to_owned(),
            ..PreviewFileInfo::default()
        },
        ..PreviewCtx::default()
    };
    let PluginPreviewOutput::Panel(panel) = mgr
        .open_preview(plugin_id, &ctx, Arc::new(AtomicBool::new(false)))
        .expect("hex open")
    else {
        panic!("expected Panel output");
    };
    let rendered = serde_json::to_string(&panel.node).expect("serialize panel");
    assert!(rendered.contains(&empty_file), "{rendered}");
    assert!(
        panel.header_details.contains(&page),
        "{:?}",
        panel.header_details
    );
}
