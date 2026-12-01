// SPDX-License-Identifier: MIT

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use super::{paste, paste_image};
use crate::adapter::{After, Board};

fn fixture(name: &str) -> (PathBuf, PathBuf) {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/x3-fsys")
        .join(name);
    let _ = std::fs::remove_dir_all(&base);
    let (root, outside) = (base.join("root"), base.join("outside"));
    for d in [root.join("a/sub"), root.join("b"), outside.clone()] {
        std::fs::create_dir_all(d).expect("ok");
    }
    std::fs::write(root.join("a/todo.txt"), "todo").expect("ok");
    std::fs::write(outside.join("secret.txt"), "secret").expect("ok");
    (root.canonicalize().expect("ok"), outside)
}

#[test]
fn paste_numbering_safety_symlinks_and_partial_cut() {
    let (root, outside) = fixture("all");
    let (a, b) = (root.join("a"), root.join("b"));
    assert_eq!(
        paste(&root, &[a.join("todo.txt")], &a, false)
            .expect("ok")
            .written,
        ["todo (1).txt"]
    );
    let largest = format!("name ({}).ext", u64::MAX);
    std::fs::write(a.join(&largest), "x").expect("ok");
    assert_eq!(
        paste(&root, &[a.join(&largest)], &a, false)
            .expect("ok")
            .written,
        [format!("name ({}) (1).ext", u64::MAX)]
    );

    std::fs::write(b.join("todo.txt"), "theirs").expect("ok");
    let done = paste(&root, &[a.join("todo.txt")], &b, true).expect("ok");
    assert!(
        done.written == ["todo (1).txt"]
            && !a.join("todo.txt").exists()
            && std::fs::read_to_string(b.join("todo.txt")).expect("ok") == "theirs"
    );
    assert_eq!(
        (
            paste_image(&root, &b, b"1").expect("ok"),
            paste_image(&root, &b, b"2").expect("ok")
        ),
        ("image.png".into(), "image (1).png".into())
    );

    // Into-self skip (including symlink alias), outside-root refusal, symlink preservation.
    assert!(
        paste(&root, &[a.join("todo (1).txt")], &a, true)
            .expect("ok")
            .written
            .is_empty()
    );
    symlink(a.join("sub"), root.join("alias")).expect("ok");
    assert_eq!(
        paste(&root, std::slice::from_ref(&a), &root.join("alias"), true)
            .expect("ok")
            .skipped
            .len(),
        1
    );
    assert!(
        paste(
            &root,
            &[a.join("todo (1).txt"), outside.join("secret.txt")],
            &b,
            false
        )
        .is_err()
    );
    assert!(paste_image(&root, &outside, b"png").is_err());
    symlink(&outside, root.join("out")).expect("ok");
    assert!(paste(&root, &[a.join("todo (1).txt")], &root.join("out"), false).is_err());

    symlink(outside.join("secret.txt"), a.join("sub/link")).expect("ok");
    paste(&root, &[a.join("sub")], &b, false).expect("ok");
    assert!(
        b.join("sub/link")
            .symlink_metadata()
            .expect("ok")
            .file_type()
            .is_symlink()
    );

    // Partial cut retains remaining item in Board.
    let locked = a.join("locked");
    std::fs::create_dir(&locked).expect("ok");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).expect("ok");
    let cut = vec![a.join("todo (1).txt"), locked.clone()];
    let mut board = Board::<u32>::default();
    board.copied(1, cut.clone(), true);
    let done = paste(&root, &cut, &b, true);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).expect("ok");
    let done = done.expect("ok");
    assert_eq!(
        board.moved(&done.moved),
        After::Recut(1, vec![locked.clone()])
    );
    assert_eq!(paste(&root, &[locked], &b, true).expect("ok").failed, None);
}
