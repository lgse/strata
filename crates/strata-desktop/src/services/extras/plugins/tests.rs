// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use serde_json::json;

use super::{
    Entry, EntryVersion, PluginInstallError, install, installed, installed_ids, remove,
    restore_previous,
};
use crate::services::extras::{ExtrasSource, download::hex_digest};

const ID: &str = "ada.wc";
const COMMIT: &str = "0123456789012345678901234567890123456789";

type Files = BTreeMap<String, Vec<u8>>;

fn release(version: &str) -> (Entry, Files) {
    let manifest = format!(
        "id = \"{ID}\"\nname = \"Word count\"\nversion = \"{version}\"\napi_version = 1\n\
         entry = \"main.luau\"\nkinds = [\"preview\"]\ncapabilities = [\"clipboard\"]\n\
         [preview]\nextensions = [\"txt\"]\n"
    );
    let files = Files::from([
        ("manifest.toml".to_owned(), manifest.into_bytes()),
        ("main.luau".to_owned(), format!("-- {version}").into_bytes()),
        ("src/count.luau".to_owned(), b"return 1".to_vec()),
    ]);
    (indexed(version, &["clipboard", "run"], &files), files)
}

fn indexed(version: &str, grants: &[&str], files: &Files) -> Entry {
    let hashes: BTreeMap<_, _> = files
        .iter()
        .map(|(path, bytes)| (path, hex_digest(bytes)))
        .collect();
    let index = json!({
        "schema_version": 1, "commit": COMMIT,
        "entries": [{
            "kind": "plugin", "id": ID, "name": "Word count", "version": version,
            "api_version": 1, "grants": grants, "files": hashes,
        }],
    });
    ExtrasSource::read_index(index.to_string().as_bytes())
        .expect("index")
        .plugin(ID)
        .expect("entry")
        .clone()
}

struct Fixture {
    root: tempfile::TempDir,
    plugins: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temporary directory");
        let plugins = root.path().join("plugins");
        Self { root, plugins }
    }

    fn install(&self, version: &str) {
        let (entry, files) = release(version);
        install(&self.plugins, &entry, COMMIT, &files).expect(version);
    }

    fn script(&self) -> String {
        fs::read_to_string(self.plugins.join(ID).join("main.luau")).expect("script")
    }

    /// Nothing half-done may stay beside the plugin directory.
    fn assert_no_stage(&self) {
        let left: Vec<_> = fs::read_dir(self.root.path())
            .expect("root")
            .map(|entry| entry.expect("entry").file_name())
            .filter(|name| name.to_string_lossy().starts_with(super::STAGE_PREFIX))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

fn version(text: &str) -> Option<EntryVersion> {
    EntryVersion::parse(text)
}

#[test]
fn an_update_keeps_the_version_it_replaces_and_can_be_undone() {
    let fixture = Fixture::new();
    fixture.install("1.0.0");
    let first = installed(&fixture.plugins, ID).expect("installed");
    assert!(!first.modified);
    assert_eq!((first.previous, first.skipped), (None, None));

    fixture.install("1.1.0");
    fixture.install("1.2.0");
    assert_eq!(fixture.script(), "-- 1.2.0");
    let updated = installed(&fixture.plugins, ID).expect("installed");
    assert_eq!(updated.previous, version("1.1.0"));
    fixture.install("1.2.0");
    let again = installed(&fixture.plugins, ID).expect("installed");
    assert_eq!(again, updated, "installing it again changes nothing");

    restore_previous(&fixture.plugins, ID).expect("restored");
    assert_eq!(fixture.script(), "-- 1.1.0");
    let restored = installed(&fixture.plugins, ID).expect("installed");
    assert_eq!(Some(restored.version), version("1.1.0"));
    assert_eq!(restored.skipped, version("1.2.0"));
    assert_eq!(restored.previous, version("1.2.0"));
    assert!(!restored.modified);
    assert_eq!(installed_ids(&fixture.plugins), [ID]);
    fixture.assert_no_stage();
}

#[test]
fn a_changed_added_or_removed_file_is_noticed() {
    type Change = fn(&Path);
    let changes: [Change; 5] = [
        |plugin| fs::write(plugin.join("main.luau"), "-- mine").expect("write"),
        |plugin| fs::write(plugin.join("src/new.luau"), "").expect("write"),
        |plugin| fs::remove_file(plugin.join("src/count.luau")).expect("remove"),
        |plugin| symlink("main.luau", plugin.join("link.luau")).expect("link"),
        |plugin| {
            let same = plugin.with_file_name("same.luau");
            fs::rename(plugin.join("main.luau"), &same).expect("move");
            symlink(same, plugin.join("main.luau")).expect("link");
        },
    ];
    for change in changes {
        let fixture = Fixture::new();
        fixture.install("1.0.0");
        change(&fixture.plugins.join(ID));
        assert!(installed(&fixture.plugins, ID).expect("installed").modified);
    }
}

#[test]
fn a_plugin_added_by_hand_is_neither_replaced_nor_removed() {
    let fixture = Fixture::new();
    let plugin = fixture.plugins.join(ID);
    fs::create_dir_all(&plugin).expect("plugin");
    fs::write(plugin.join("main.luau"), "-- mine").expect("write");
    assert_eq!(installed(&fixture.plugins, ID), None);
    let (entry, files) = release("1.0.0");
    assert!(matches!(
        install(&fixture.plugins, &entry, COMMIT, &files),
        Err(PluginInstallError::Manual)
    ));
    assert!(matches!(
        remove(&fixture.plugins, ID),
        Err(PluginInstallError::NotInstalled)
    ));
    assert_eq!(fixture.script(), "-- mine");
}

#[test]
fn a_copy_added_by_hand_under_another_name_is_not_joined_by_a_second_one() {
    let fixture = Fixture::new();
    let (entry, files) = release("1.0.0");
    let mine = fixture.plugins.join("my-word-count");
    fs::create_dir_all(&mine).expect("plugin");
    fs::write(mine.join("manifest.toml"), &files["manifest.toml"]).expect("manifest");
    assert!(matches!(
        install(&fixture.plugins, &entry, COMMIT, &files),
        Err(PluginInstallError::Manual)
    ));
    assert!(!fixture.plugins.join(ID).exists());
}

#[test]
fn the_deepest_file_an_index_may_list_is_not_taken_for_an_edit() {
    let (_, mut files) = release("1.0.0");
    files.insert("a/b/c/d/e/f/g/h/deep.luau".to_owned(), Vec::new());
    let fixture = Fixture::new();
    let entry = indexed("1.0.0", &["clipboard", "run"], &files);
    install(&fixture.plugins, &entry, COMMIT, &files).expect("installed");
    assert!(!installed(&fixture.plugins, ID).expect("installed").modified);
}

#[test]
fn a_link_to_an_installed_copy_counts_as_added_by_hand() {
    let fixture = Fixture::new();
    fixture.install("1.0.0");
    let real = fixture.root.path().join("checkout");
    fs::rename(fixture.plugins.join(ID), &real).expect("move");
    symlink(&real, fixture.plugins.join(ID)).expect("link");
    let (entry, files) = release("1.1.0");
    assert!(matches!(
        install(&fixture.plugins, &entry, COMMIT, &files),
        Err(PluginInstallError::Manual)
    ));
    assert_eq!(fixture.script(), "-- 1.0.0");
}

#[test]
fn a_linked_plugin_directory_is_written_where_it_points() {
    let fixture = Fixture::new();
    let real = fixture.root.path().join("dotfiles/plugins");
    fs::create_dir_all(&real).expect("real directory");
    symlink(&real, &fixture.plugins).expect("link");
    fixture.install("1.0.0");
    fixture.install("1.1.0");
    assert!(real.join(ID).join("main.luau").is_file());
    assert!(real.with_file_name("plugins-previous").join(ID).is_dir());
}

#[test]
fn removing_deletes_the_plugin_and_the_version_kept_for_it() {
    let fixture = Fixture::new();
    fixture.install("1.0.0");
    fixture.install("1.1.0");
    remove(&fixture.plugins, ID).expect("removed");
    assert!(!fixture.plugins.join(ID).exists());
    assert!(
        !fixture
            .root
            .path()
            .join("plugins-previous")
            .join(ID)
            .exists()
    );
    assert!(matches!(
        restore_previous(&fixture.plugins, ID),
        Err(PluginInstallError::NotInstalled)
    ));
    fixture.assert_no_stage();
}

#[test]
fn files_that_disagree_with_the_index_leave_the_installed_version_alone() {
    let (_, files) = release("1.1.0");
    let without = |path: &str| {
        let mut files = files.clone();
        files.remove(path);
        files
    };
    for (entry, files) in [
        (
            indexed("1.2.0", &["clipboard", "run"], &files),
            files.clone(),
        ),
        (indexed("1.1.0", &["run"], &files), files.clone()),
        (release("1.1.0").0, without("main.luau")),
        (release("1.1.0").0, without("manifest.toml")),
    ] {
        let fixture = Fixture::new();
        fixture.install("1.0.0");
        assert!(matches!(
            install(&fixture.plugins, &entry, COMMIT, &files),
            Err(PluginInstallError::Entry(_))
        ));
        assert_eq!(fixture.script(), "-- 1.0.0");
        assert!(!installed(&fixture.plugins, ID).expect("installed").modified);
        fixture.assert_no_stage();
    }
}
