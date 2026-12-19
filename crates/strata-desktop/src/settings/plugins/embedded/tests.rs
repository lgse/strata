// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use super::*;

/// Every file below `root` by its relative path, so a nested or missing file shows up.
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("read directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let relative = path.strip_prefix(root).expect("below root").to_path_buf();
                files.insert(relative, fs::read(&path).expect("read file"));
            }
        }
    }
    files
}

fn prefix() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let prefix = tempfile::tempdir().expect("install prefix");
    let executable = prefix.path().join("bin/strata");
    let plugins = prefix.path().join("share/strata/plugins");
    (prefix, executable, plugins)
}

#[test]
fn a_binary_without_plugins_beside_it_writes_the_ones_it_was_built_with() {
    let (prefix, executable, plugins) = prefix();
    let searched = [prefix.path().join("elsewhere/strata/plugins")];

    restore_beside(&executable, &searched);

    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/plugins");
    assert_eq!(tree(&plugins), tree(&source));
    let leftovers: Vec<_> = fs::read_dir(plugins.parent().expect("share directory"))
        .expect("read share directory")
        .map(|entry| entry.expect("entry").file_name())
        .filter(|name| name != "plugins")
        .collect();
    assert_eq!(leftovers, Vec::<std::ffi::OsString>::new());
}

#[test]
fn plugins_found_anywhere_are_left_as_they_are() {
    let (prefix, executable, plugins) = prefix();
    let packaged = prefix.path().join("usr/share/strata/plugins");
    fs::create_dir_all(&packaged).expect("packaged plugins");

    restore_beside(&executable, std::slice::from_ref(&packaged));
    assert!(!plugins.exists(), "a packaged copy already serves");

    fs::create_dir_all(plugins.join("strata.git-status")).expect("installed plugin");
    fs::write(plugins.join("strata.git-status/init.luau"), "-- installed").expect("installed file");
    restore_beside(&executable, &[]);
    assert_eq!(
        tree(&plugins),
        BTreeMap::from([(
            PathBuf::from("strata.git-status/init.luau"),
            b"-- installed".to_vec()
        )]),
        "a copy written since the search is never overwritten"
    );
}
