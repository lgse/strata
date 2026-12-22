// SPDX-License-Identifier: MIT

use std::os::unix::fs::symlink;

use super::*;

#[test]
fn usable_files_are_read_and_the_rest_left_out() {
    let plugin = tempfile::tempdir().expect("plugin directory");
    assert_eq!(read(plugin.path()), ExtraMessages::default());

    let outside = tempfile::tempdir().expect("outside directory");
    let secret = outside.path().join("secret.json");
    fs::write(&secret, r#"{"token": "hunter2"}"#).expect("write secret");

    let locales = plugin.path().join(LOCALES_DIR);
    fs::create_dir_all(locales.join("sv.json")).expect("create locales");
    for (name, contents) in [
        ("de.json", r#"{"Status": "Zustand"}"#),
        ("fr.json", "{"),
        ("notes.txt", "Status"),
    ] {
        fs::write(locales.join(name), contents).expect("write file");
    }
    symlink(&secret, locales.join("es.json")).expect("link file");

    let messages = read(plugin.path());
    assert_eq!(messages.locales().collect::<Vec<_>>(), ["de"]);
    assert_eq!(messages.get("de", "Status"), Some("Zustand"));

    let linked = tempfile::tempdir().expect("plugin directory");
    symlink(&locales, linked.path().join(LOCALES_DIR)).expect("link directory");
    assert_eq!(read(linked.path()), ExtraMessages::default());
}

#[test]
fn only_translation_files_count_towards_the_limit() {
    let plugin = tempfile::tempdir().expect("plugin directory");
    let locales = plugin.path().join(LOCALES_DIR);
    fs::create_dir(&locales).expect("create locales");
    for index in 0..MAX_LOCALE_FILES {
        fs::write(locales.join(format!("notes{index}.txt")), "").expect("write file");
    }
    for index in 0..=MAX_LOCALE_FILES {
        fs::write(locales.join(format!("x{index}.json")), "{}").expect("write file");
    }

    assert_eq!(read(plugin.path()).locales().count(), MAX_LOCALE_FILES);
}
