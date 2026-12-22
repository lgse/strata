// SPDX-License-Identifier: MIT

use std::{collections::BTreeMap, fs};

use serde_json::{Value, json};
use strata_test_support::FileServer;

use super::{Check, Places, check};
use crate::services::extras::{
    ExtrasSource, IndexCache, download::hex_digest, integrations, plugins,
};

const COMMIT: &str = "0123456789012345678901234567890123456789";
const IDS: [&str; 4] = ["ada.plain", "ada.edited", "ada.undone", "ada.asks"];

type Files = BTreeMap<String, String>;

fn plugin(id: &str, version: &str, capabilities: &[&str]) -> (Value, Files) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"Demo\"\nversion = \"{version}\"\napi_version = 1\n\
         entry = \"main.luau\"\nkinds = [\"preview\"]\ncapabilities = {capabilities:?}\n\
         [preview]\nextensions = [\"txt\"]\n"
    );
    let grants: Vec<&str> = [&["run"], capabilities].concat();
    let entry = json!({
        "kind": "plugin", "id": id, "name": "Demo", "version": version,
        "api_version": 1, "grants": grants,
    });
    let files = [
        ("manifest.toml", manifest),
        ("main.luau", format!("-- {version}")),
    ];
    (
        entry,
        files.map(|(path, text)| (path.to_owned(), text)).into(),
    )
}

fn integration(script: &str) -> (Value, Files) {
    let manifest = "schema_version = 1\nid = \"demo\"\nname = \"Demo\"\ndescription = \"A demo.\"\n\
                    category = \"other\"\nmaintainer = \"ada-l\"\nruntime = \"sh\"\nentry = \"demo.sh\"\n";
    let entry = json!({
        "kind": "integration", "id": "demo", "name": "Demo", "category": "other",
        "protocol": 1, "runtime": "sh",
    });
    let files = [("catalog.toml", manifest), ("demo.sh", script)];
    let files = files.map(|(path, text)| (path.to_owned(), text.to_owned()));
    (entry, files.into())
}

struct Fixture {
    root: tempfile::TempDir,
    server: FileServer,
    source: ExtrasSource,
    cache: IndexCache,
    places: Places,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temporary directory");
        let server = FileServer::start();
        Self {
            source: ExtrasSource::new(
                format!("{}/index.json", server.url),
                format!("{}/files", server.url),
            ),
            cache: IndexCache::new(root.path().join("cache")),
            places: Places {
                plugins: root.path().join("plugins"),
                providers: Some(root.path().join("providers")),
            },
            root,
            server,
        }
    }

    fn publish(&self, entries: Vec<(Value, Files)>) {
        let mut listed = Vec::new();
        for (mut entry, files) in entries {
            let kind = entry["kind"].as_str().expect("kind").to_owned();
            let id = entry["id"].as_str().expect("id").to_owned();
            let mut hashes = BTreeMap::new();
            for (path, text) in files {
                hashes.insert(path.clone(), hex_digest(text.as_bytes()));
                let served = format!("/files/{COMMIT}/{kind}s/{id}/{path}");
                self.server.put(served, text);
            }
            entry["files"] = json!(hashes);
            listed.push(entry);
        }
        let index = json!({"schema_version": 1, "commit": COMMIT, "entries": listed});
        self.server.put("/index.json", index.to_string());
    }

    /// Installs everything the index has.
    fn install_all(&self) {
        let index = self.cache.refresh(&self.source).expect("index");
        for entry in &index.entries {
            if index.plugin(&entry.id).is_some() {
                let files = self.source.fetch_files(&index, entry).expect("files");
                plugins::install(&self.places.plugins, entry, COMMIT, &files).expect("plugin");
            } else {
                let root = self.root.path().join("providers");
                let entry = self.source.fetch_integration(&index, entry);
                integrations::install(&root, &entry.expect("files"), COMMIT).expect("integration");
            }
        }
    }

    fn check(&self, install_plugins: bool) -> Option<Check> {
        check(&self.places, (&self.source, &self.cache), install_plugins)
            .map(|result| result.expect("checked"))
    }

    fn script(&self, id: &str) -> String {
        fs::read_to_string(self.places.plugins.join(id).join("main.luau")).expect("script")
    }
}

fn ids(check: &Check) -> Vec<&str> {
    check
        .updates
        .iter()
        .map(|found| found.id.as_str())
        .collect()
}

#[test]
fn nothing_is_asked_of_the_repository_until_something_is_installed() {
    let fixture = Fixture::new();
    fixture.publish(vec![plugin(IDS[0], "1.0.0", &[])]);
    assert!(fixture.check(true).is_none());
    assert_eq!(fixture.server.requests(), [""; 0]);

    fixture.install_all();
    let current = fixture.check(false).expect("checked");
    assert!(current.updates.is_empty() && !current.installed);
}

#[test]
fn only_updates_that_need_no_decision_are_installed_unasked() {
    let fixture = Fixture::new();
    let release = |version: &str| {
        let mut entries: Vec<_> = IDS.map(|id| plugin(id, version, &[])).into();
        entries.push(integration(version));
        entries
    };
    fixture.publish(release("1.0.0"));
    fixture.install_all();
    let mut newer = release("2.0.0");
    newer[3] = plugin(IDS[3], "2.0.0", &["clipboard"]);
    fixture.publish(newer);
    let index = fixture.cache.refresh(&fixture.source).expect("index");
    let undone = index.plugin(IDS[2]).expect("entry");
    let files = fixture.source.fetch_files(&index, undone).expect("files");
    plugins::install(&fixture.places.plugins, undone, COMMIT, &files).expect("updated");
    plugins::restore_previous(&fixture.places.plugins, IDS[2]).expect("restored");
    let edited = fixture.places.plugins.join(IDS[1]).join("main.luau");
    fs::write(edited, "-- mine").expect("edit");

    let asked = fixture.check(false).expect("checked");
    assert_eq!(ids(&asked), ["ada.asks", "ada.edited", "ada.plain", "demo"]);
    assert!(!asked.installed);
    assert_eq!(fixture.script(IDS[0]), "-- 1.0.0");

    let unasked = fixture.check(true).expect("checked");
    assert_eq!(ids(&unasked), ["ada.asks", "ada.edited", "demo"]);
    assert!(unasked.installed);
    assert!(unasked.updates[0].asks_more && unasked.updates[1].modified);
    assert_eq!(
        IDS.map(|id| fixture.script(id)),
        ["-- 2.0.0", "-- mine", "-- 1.0.0", "-- 1.0.0"]
    );
}

#[test]
fn a_failed_unasked_update_is_still_offered() {
    let fixture = Fixture::new();
    fixture.publish(vec![plugin(IDS[0], "1.0.0", &[])]);
    fixture.install_all();
    fixture.publish(vec![plugin(IDS[0], "2.0.0", &[])]);
    let served = format!("/files/{COMMIT}/plugins/{}/main.luau", IDS[0]);
    fixture.server.put(served, "changed on the way");
    let found = fixture.check(true).expect("checked");
    assert_eq!(ids(&found), [IDS[0]]);
    assert!(!found.installed);
    assert_eq!(fixture.script(IDS[0]), "-- 1.0.0");
}
