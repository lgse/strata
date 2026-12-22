// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn usable_files_are_read_and_the_rest_left_out() {
    let plugin = tempfile::tempdir().expect("plugin directory");
    assert_eq!(read(plugin.path()), ExtraMessages::default());

    let locales = plugin.path().join(LOCALES_DIR);
    fs::create_dir_all(locales.join("sv.json")).expect("create locales");
    for (name, contents) in [
        ("de.json", r#"{"Status": "Zustand"}"#),
        ("fr.json", "{"),
        ("notes.txt", "Status"),
    ] {
        fs::write(locales.join(name), contents).expect("write file");
    }

    let messages = read(plugin.path());
    assert_eq!(messages.locales().collect::<Vec<_>>(), ["de"]);
    assert_eq!(messages.get("de", "Status"), Some("Zustand"));
}
