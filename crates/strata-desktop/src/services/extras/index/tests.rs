// SPDX-License-Identifier: MIT

use serde_json::{Value, json};

use strata_plugin_ir::PluginCategory;

use super::{EntryVersion, Index, Kind, PluginInfo, Removed};
use crate::services::extras::moved;

fn plugin() -> Value {
    json!({
        "kind": "plugin", "id": "ada.wc", "name": "Word count", "description": "Counts words.",
        "path": "plugins/ada.wc", "version": "1.2.0", "api_version": 1, "kinds": ["column"],
        "grants": ["clipboard", "run"], "status": "active", "maintainer": "ada-l",
        "translations": {"fr": {"name": "Nombre de mots"}},
        "files": {"manifest.toml": "a".repeat(64), "locales/fr.json": "b".repeat(64)},
    })
}

fn integration() -> Value {
    json!({
        "kind": "integration", "id": "nextcloud", "name": "Nextcloud", "category": "cloud",
        "protocol": 1, "runtime": "python3", "files": {"catalog.toml": "c".repeat(64)},
    })
}

fn with(mut entry: Value, key: &str, value: Value) -> Value {
    entry[key] = value;
    entry
}

fn parse(entries: Vec<Value>) -> Index {
    let json = json!({
        "schema_version": 1, "commit": "0".repeat(40), "entries": entries, "extra": true,
        "removed": [{"kind": "plugin", "id": "ada.old"}],
    });
    Index::parse(json.to_string().as_bytes()).expect("index")
}

#[test]
fn an_index_lists_plugins_integrations_and_removed_entries() {
    let index = parse(vec![
        plugin(),
        with(integration(), "status", json!("unmaintained")),
    ]);
    let plugin = index.plugin("ada.wc").expect("plugin");
    assert_eq!(plugin.version, EntryVersion::parse("1.2.0"));
    assert_eq!(plugin.maintainer.as_deref(), Some("ada-l"));
    assert!(plugin.supported && !plugin.unmaintained);
    assert!(matches!(&plugin.kind, Kind::Plugin(info) if info.permissions.contains("clipboard")));
    let integration = index.integration("nextcloud").expect("integration");
    assert!(integration.supported && integration.unmaintained);
    assert_eq!(integration.version, None);
    assert!(index.plugin("nextcloud").is_none() && index.integration("ada.wc").is_none());
    assert_eq!(
        index.removed,
        [Removed {
            plugin: true,
            id: "ada.old".to_owned()
        }]
    );
}

#[test]
fn a_plugin_is_filed_under_its_category_and_the_topics_this_strata_can_show() {
    let filed = |entry: Value| {
        let index = parse(vec![entry]);
        match &index.plugin("ada.wc").expect("listed").kind {
            Kind::Plugin(PluginInfo {
                category, topics, ..
            }) => (*category, topics.clone()),
            Kind::Integration(_) => unreachable!(),
        }
    };
    assert_eq!(filed(plugin()), (PluginCategory::Other, Vec::new()));
    let listed = with(plugin(), "category", json!("documents"));
    let listed = with(listed, "topics", json!(["text", "Not One", "words"]));
    let topics = vec!["text".to_owned(), "words".to_owned()];
    assert_eq!(filed(listed), (PluginCategory::Documents, topics));
    let newer = with(plugin(), "category", json!("astronomy"));
    assert_eq!(filed(newer).0, PluginCategory::Other);
}

#[test]
fn an_entry_that_needs_a_newer_strata_is_listed_as_unsupported() {
    for entry in [
        with(plugin(), "api_version", json!(99)),
        with(integration(), "protocol", json!(99)),
    ] {
        let index = parse(vec![entry.clone()]);
        assert!(!index.entries.first().expect("listed").supported, "{entry}");
    }
}

#[test]
fn entries_that_break_a_rule_are_left_out_and_the_others_kept() {
    let hash = || json!("a".repeat(64));
    let files = |path: &str| with(plugin(), "files", json!({path: hash()}));
    for broken in [
        with(plugin(), "kind", json!("theme")),
        with(plugin(), "id", json!("strata.git-status")),
        with(plugin(), "id", json!("../ada.wc")),
        with(plugin(), "id", json!("ada")),
        with(integration(), "id", json!("../nextcloud")),
        with(plugin(), "name", json!("two\nlines")),
        with(plugin(), "version", json!("1.2")),
        with(plugin(), "version", Value::Null),
        with(plugin(), "min_strata", json!("soon")),
        with(plugin(), "files", json!({})),
        with(plugin(), "files", json!({"manifest.toml": "ABC"})),
        files("../manifest.toml"),
        files("/etc/passwd"),
        files("src//main.luau"),
        files("a b.luau"),
        files("a?b"),
        files(".strata-install.json"),
        files("src/.hidden"),
        files("a/b/c/d/e/f/g/h/i/too-deep.luau"),
        files("locales/README.md"),
    ] {
        let index = parse(vec![broken.clone(), integration()]);
        let ids: Vec<_> = index.entries.iter().map(|entry| &entry.id).collect();
        assert_eq!(ids, ["nextcloud"], "{broken}");
    }
}

#[test]
fn a_plugin_that_moved_out_of_strata_keeps_its_id() {
    let ids = moved::PLUGINS.map(|(id, _)| id);
    let index = parse(ids.map(|id| with(plugin(), "id", json!(id))).to_vec());
    let listed: Vec<_> = index
        .entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(listed, ids);
}

#[test]
fn a_repeated_id_keeps_the_first_entry() {
    let second = with(plugin(), "version", json!("9.0.0"));
    let index = parse(vec![plugin(), second]);
    assert_eq!(index.entries.len(), 1);
    assert_eq!(index.entries[0].version, EntryVersion::parse("1.2.0"));
}

#[test]
fn an_index_of_another_schema_or_without_a_full_commit_is_refused() {
    for (schema, commit) in [(2, "0".repeat(40)), (1, "main".to_owned())] {
        let json = json!({"schema_version": schema, "commit": commit, "entries": []});
        assert!(Index::parse(json.to_string().as_bytes()).is_err());
    }
}
