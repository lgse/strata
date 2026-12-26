// SPDX-License-Identifier: MIT

use std::{collections::BTreeMap, fs, os::unix::fs::symlink, path::PathBuf};

use super::{install, installed, remove, restore_previous};
use crate::services::{
    extras::{download::hex_digest, index::fingerprint},
    integration_catalog::{self, Entry, Status},
};

const COMMIT: &str = "0123456789012345678901234567890123456789";

fn release(script: &str) -> Entry {
    release_with(script, "sh", None)
}

fn release_with(script: &str, runtime: &str, added: Option<&str>) -> Entry {
    let manifest = format!(
        "schema_version = 1\nid = \"demo\"\nname = \"Demo\"\ndescription = \"A demo.\"\n\
         category = \"other\"\nmaintainer = \"ada-l\"\nruntime = \"{runtime}\"\nentry = \"demo.sh\"\n"
    );
    let mut files = BTreeMap::from([
        ("catalog.toml".to_owned(), manifest.into_bytes()),
        ("demo.sh".to_owned(), script.as_bytes().to_vec()),
    ]);
    files.extend(added.map(|name| (name.to_owned(), Vec::new())));
    if script == "one" {
        files.insert(
            "locales/fr.json".to_owned(),
            r#"{"Demo": "Démo"}"#.as_bytes().to_vec(),
        );
    }
    integration_catalog::parse("demo", files).expect("entry")
}

fn fingerprint_of(entry: &Entry) -> String {
    let hashes = entry
        .files
        .iter()
        .map(|(name, bytes)| (name.clone(), hex_digest(bytes)))
        .collect();
    fingerprint(&hashes)
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().expect("temporary directory");
    let root = home.path().join("providers");
    (home, root)
}

#[test]
fn an_update_keeps_the_version_it_replaces_and_can_be_undone() {
    let (_home, root) = fixture();
    install(&root, &release("one"), COMMIT).expect("installed");
    let first = installed(&root).remove(0);
    assert_eq!(first.fingerprint, fingerprint_of(&release("one")));
    assert!(!first.modified && !first.has_previous);

    integration_catalog::set_enabled(&root, "demo", false).expect("disabled");
    install(&root, &release("two"), COMMIT).expect("updated");
    assert!(installed(&root)[0].has_previous);
    install(&root, &release("two"), COMMIT).expect("installing it again changes nothing");
    restore_previous(&root, "demo").expect("restored");

    let restored = installed(&root).remove(0);
    assert_eq!(restored.entry, release("one"));
    assert_eq!(restored.skipped, Some(fingerprint_of(&release("two"))));
    assert!(restored.has_previous && !restored.modified);
    assert!(!integration_catalog::enabled(&root, "demo"));
}

#[test]
fn a_changed_copy_is_noticed_and_is_not_kept_as_the_previous_version() {
    let (_home, root) = fixture();
    install(&root, &release("one"), COMMIT).expect("installed");
    fs::write(root.join("demo/demo.sh"), "mine").expect("write");
    assert!(installed(&root)[0].modified);
    install(&root, &release("two"), COMMIT).expect("updated");
    let updated = installed(&root).remove(0);
    assert!(!updated.modified && !updated.has_previous);
    assert!(restore_previous(&root, "demo").is_err());
}

#[test]
fn a_bundled_or_manual_copy_is_not_an_extra_and_is_not_replaced() {
    let (_home, root) = fixture();
    integration_catalog::install(&release("one"), &root).expect("installed");
    assert!(installed(&root).is_empty());
    assert!(install(&root, &release("two"), COMMIT).is_err());
    assert_eq!(
        integration_catalog::status(&release("one"), &root),
        Status::Installed {
            update: false,
            modified: false
        }
    );
}

#[test]
fn a_copy_of_an_integration_that_moved_out_of_strata_gets_updates() {
    let (_home, root) = fixture();
    let moved = |script: &str| {
        let mut files = release(script).files;
        let manifest = String::from_utf8(files["catalog.toml"].clone()).expect("text");
        let manifest = manifest.replace("\"demo\"", "\"localsend\"");
        files.insert("catalog.toml".to_owned(), manifest.into_bytes());
        integration_catalog::parse("localsend", files).expect("entry")
    };
    integration_catalog::install(&moved("one"), &root).expect("installed by Strata 1.5");
    let found = installed(&root).remove(0);
    assert_eq!(found.fingerprint, fingerprint_of(&moved("one")));
    assert!(!found.modified && found.skipped.is_none());

    install(&root, &moved("two"), COMMIT).expect("updated");
    restore_previous(&root, "localsend").expect("restored");
    let restored = installed(&root).remove(0);
    assert_eq!(restored.entry, moved("one"));
    assert_eq!(restored.skipped, Some(fingerprint_of(&moved("two"))));
}

#[test]
fn removing_deletes_the_version_kept_for_it_too() {
    let (home, root) = fixture();
    install(&root, &release("one"), COMMIT).expect("installed");
    install(&root, &release("two"), COMMIT).expect("updated");
    remove(&root, "demo").expect("removed");
    assert!(installed(&root).is_empty());
    assert!(!home.path().join("providers-previous/demo").exists());
}

#[test]
fn an_update_that_is_refused_changes_neither_version() {
    for edited in [false, true] {
        let (_home, root) = fixture();
        install(&root, &release("one"), COMMIT).expect("installed");
        install(&root, &release("two"), COMMIT).expect("updated");
        if edited {
            fs::write(root.join("demo/demo.sh"), "mine").expect("write");
        }
        let unusable = release_with("three", "strata-test-no-such-runtime", None);
        assert!(install(&root, &unusable, COMMIT).is_err());
        restore_previous(&root, "demo").expect("restored");
        assert_eq!(
            installed(&root)[0].entry,
            release("one"),
            "edited: {edited}"
        );
    }
}

#[test]
fn an_update_that_fails_half_way_can_be_undone_even_after_it_failed_again() {
    let (_home, root) = fixture();
    install(&root, &release("one"), COMMIT).expect("installed");
    let in_the_way = root.join("demo/later.sh");
    fs::create_dir(&in_the_way).expect("directory");
    let update = release_with("two", "sh", Some("later.sh"));
    for _attempt in 0..2 {
        assert!(install(&root, &update, COMMIT).is_err());
        let half = installed(&root).remove(0);
        assert!(half.modified && half.has_previous);
    }
    restore_previous(&root, "demo").expect("restored");
    let restored = installed(&root).remove(0);
    assert_eq!(restored.entry, release("one"));
    assert!(!restored.modified);
}

#[test]
fn a_file_replaced_by_a_link_is_not_read() {
    let (home, root) = fixture();
    install(&root, &release("one"), COMMIT).expect("installed");
    let same = home.path().join("same.sh");
    fs::rename(root.join("demo/demo.sh"), &same).expect("move");
    symlink(same, root.join("demo/demo.sh")).expect("link");
    assert_eq!(
        integration_catalog::status(&release("one"), &root),
        Status::Installed {
            update: false,
            modified: true
        }
    );
    assert!(installed(&root).is_empty());
}

#[test]
fn a_name_in_a_damaged_record_is_not_followed_out_of_the_kept_version() {
    let (home, root) = fixture();
    install(&root, &release("one"), COMMIT).expect("installed");
    fs::write(root.join("outside"), "x").expect("write");
    let path = root.join("demo").join(integration_catalog::RECORD_FILE);
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("record")).expect("json");
    record["files"]["../outside"] = hex_digest(b"x").into();
    fs::write(&path, record.to_string()).expect("write");
    install(&root, &release("two"), COMMIT).expect("updated");
    assert!(!home.path().join("providers-previous/outside").exists());
}
