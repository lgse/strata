// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use super::*;

/// Path under `share/strata` to contents and mode, with `None` contents for a directory.
type Tree = BTreeMap<String, (Option<String>, u32)>;

struct Install {
    root: tempfile::TempDir,
}

impl Install {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("install prefix");
        fs::create_dir_all(root.path().join("bin")).expect("binary directory");
        Self { root }
    }

    fn exe_dir(&self) -> PathBuf {
        self.root.path().join("bin")
    }

    fn share(&self) -> PathBuf {
        self.root.path().join("share/strata")
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root.path().join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("parent directory");
        fs::write(&path, contents).expect("fixture file");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("fixture mode");
    }

    fn package(&self, files: &[(&str, &str)]) -> PathBuf {
        let package = self.root.path().join("package");
        fs::create_dir_all(&package).expect("package directory");
        for (relative, contents) in files {
            self.write(&format!("package/plugins/{relative}"), contents);
        }
        package
    }

    fn installed(&self) -> Tree {
        fn visit(root: &Path, directory: &Path, found: &mut Tree) {
            for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
                let path = entry.path();
                let metadata = fs::symlink_metadata(&path).expect("metadata");
                let relative = path.strip_prefix(root).expect("relative path");
                let contents = metadata
                    .is_file()
                    .then(|| fs::read_to_string(&path).expect("contents"));
                found.insert(
                    relative.display().to_string(),
                    (contents, metadata.permissions().mode() & 0o777),
                );
                if metadata.is_dir() {
                    visit(root, &path, found);
                }
            }
        }
        let mut found = BTreeMap::new();
        visit(&self.share(), &self.share(), &mut found);
        found
    }
}

fn tree(entries: &[(&str, Option<&str>)]) -> Tree {
    entries
        .iter()
        .map(|(path, contents)| {
            let mode = if contents.is_some() { 0o644 } else { 0o755 };
            ((*path).to_owned(), (contents.map(str::to_owned), mode))
        })
        .collect()
}

#[test]
fn a_release_replaces_the_plugins_beside_the_binary_only_when_committed() {
    let install = Install::new();
    install.write("share/strata/plugins/strata.git/init.luau", "old");
    install.write("share/strata/plugins/strata.git/retired.luau", "old");
    install.write("share/strata/plugins/strata.retired/manifest.toml", "old");
    install.write("share/strata/portal-install/state.toml", "kept");
    let before = install.installed();
    let package = install.package(&[
        ("strata.git/init.luau", "new"),
        ("strata.git/manifest.toml", "new"),
        ("strata.added/manifest.toml", "new"),
    ]);

    drop(stage(&package, &install.exe_dir()).expect("stage an abandoned update"));
    assert_eq!(install.installed(), before);

    stage(&package, &install.exe_dir())
        .expect("stage")
        .commit()
        .expect("commit");
    let mut expected = tree(&[
        ("plugins", None),
        ("plugins/strata.added", None),
        ("plugins/strata.added/manifest.toml", Some("new")),
        ("plugins/strata.git", None),
        ("plugins/strata.git/init.luau", Some("new")),
        ("plugins/strata.git/manifest.toml", Some("new")),
    ]);
    expected.extend(
        before
            .into_iter()
            .filter(|(path, _entry)| path.starts_with("portal-install")),
    );
    assert_eq!(install.installed(), expected);
}

#[test]
fn a_first_update_installs_plugins_and_a_release_without_them_removes_them() {
    let install = Install::new();
    let package = install.package(&[("strata.git/manifest.toml", "new")]);
    stage(&package, &install.exe_dir())
        .expect("stage")
        .commit()
        .expect("commit");
    assert_eq!(
        install.installed(),
        tree(&[
            ("plugins", None),
            ("plugins/strata.git", None),
            ("plugins/strata.git/manifest.toml", Some("new")),
        ])
    );

    fs::remove_dir_all(package.join(ARCHIVE_DIRECTORY)).expect("release without plugins");
    stage(&package, &install.exe_dir())
        .expect("stage")
        .commit()
        .expect("commit");
    assert_eq!(install.installed(), Tree::new());
}

#[test]
fn a_failed_swap_keeps_the_installed_plugins() {
    let install = Install::new();
    install.write("share/strata/plugins/strata.git/manifest.toml", "old");
    let before = install.installed();
    let package = install.package(&[("strata.git/manifest.toml", "new")]);
    let staged = stage(&package, &install.exe_dir()).expect("stage");
    fs::remove_dir_all(staged.replacement.as_ref().expect("replacement")).expect("lose the copy");

    assert!(staged.commit().is_err());
    assert_eq!(install.installed(), before);
}
