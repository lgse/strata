// SPDX-License-Identifier: MIT

use std::{collections::BTreeMap, fs, os::unix::fs::symlink, path::PathBuf};

use super::{install, installed, remove, restore_previous};
use crate::services::{
    extras::{download::hex_digest, index::fingerprint},
    integration_catalog::{self, Entry, Status},
};

const COMMIT: &str = "0123456789012345678901234567890123456789";

fn release(script: &str) -> Entry {
    let manifest = "schema_version = 1\nid = \"demo\"\nname = \"Demo\"\ndescription = \"A demo.\"\n\
                    category = \"other\"\nmaintainer = \"ada-l\"\nruntime = \"sh\"\nentry = \"demo.sh\"\n";
    let mut files = BTreeMap::from([
        ("catalog.toml".to_owned(), manifest.as_bytes().to_vec()),
        ("demo.sh".to_owned(), script.as_bytes().to_vec()),
    ]);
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
fn removing_deletes_the_version_kept_for_it_too() {
    let (home, root) = fixture();
    install(&root, &release("one"), COMMIT).expect("installed");
    install(&root, &release("two"), COMMIT).expect("updated");
    remove(&root, "demo").expect("removed");
    assert!(installed(&root).is_empty());
    assert!(!home.path().join("providers-previous/demo").exists());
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
