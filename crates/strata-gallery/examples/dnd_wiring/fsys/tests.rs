// SPDX-License-Identifier: MIT

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::apply;

fn fixture(name: &str) -> (PathBuf, PathBuf) {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/x2-fsys")
        .join(name);
    let _ = std::fs::remove_dir_all(&base);
    let (root, outside) = (base.join("root"), base.join("outside"));
    for d in [root.join("a"), root.join("b"), outside.clone()] {
        std::fs::create_dir_all(d).expect("ok");
    }
    std::fs::write(root.join("a/notes.txt"), "mine").expect("ok");
    std::fs::write(outside.join("secret.txt"), "secret").expect("ok");
    (root, outside)
}

fn is_link(p: &Path) -> bool {
    p.symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
}

#[test]
fn symlinks_outside_sources_and_permission_failures_stay_safe() {
    let (root, outside) = fixture("symlinks");
    let gone = outside.join("planted.txt");
    symlink(&gone, root.join("b/notes.txt")).expect("ok");
    assert!(apply(&root, &[root.join("a/notes.txt")], &root.join("b"), true).is_ok());
    assert!(
        !gone.exists()
            && is_link(&root.join("b/notes.txt"))
            && std::fs::read_to_string(root.join("b/notes.txt (1)")).expect("ok") == "mine"
    );

    let (root, outside) = fixture("links-copy");
    symlink(outside.join("secret.txt"), root.join("a/to-file")).expect("ok");
    assert!(
        apply(&root, &[root.join("a")], &root.join("b"), false).is_ok()
            && is_link(&root.join("b/a/to-file"))
    );
    assert!(
        apply(
            &root,
            &[root.join("a/notes.txt"), outside.join("secret.txt")],
            &root.join("b"),
            true
        )
        .is_err()
    );
    assert!(root.join("a/notes.txt").exists());

    let (root, _) = fixture("eacces");
    std::fs::set_permissions(root.join("a"), std::fs::Permissions::from_mode(0o555)).expect("ok");
    let probe = std::fs::write(root.join("a/probe"), "");
    let r = apply(&root, &[root.join("a/notes.txt")], &root.join("b"), true);
    let r2 = super::copy_then_remove(&root.join("a/notes.txt"), &root.join("b/notes.txt"));
    std::fs::set_permissions(root.join("a"), std::fs::Permissions::from_mode(0o755)).expect("ok");
    if probe.is_ok() {
        return;
    }
    assert!(
        r.is_err()
            && r2.is_err()
            && root.join("a/notes.txt").exists()
            && std::fs::read_dir(root.join("b"))
                .expect("ok")
                .next()
                .is_none()
    );
}
