// SPDX-License-Identifier: MIT

use super::*;
use std::{fs, os::unix::fs::symlink};

#[test]
fn document_media_confines_local_images_rejects_special_files_and_honors_limits_and_cancel() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().join("document");
    fs::create_dir(&root).expect("r");
    fs::write(root.join("image with spaces.png"), b"image").expect("i");
    fs::write(dir.path().join("outside.png"), b"private").expect("o");
    symlink("../outside.png", root.join("escape.png")).expect("e");
    symlink("image with spaces.png", root.join("inside.png")).expect("in");
    fs::create_dir(root.join("folder.png")).expect("f");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        root.join("pipe.png"),
        rustix::fs::FileType::Fifo,
        Mode::RUSR | Mode::WUSR,
        0,
    )
    .expect("fifo");
    File::create(root.join("large.png"))
        .expect("l")
        .set_len(IMAGE_INPUT_LIMIT + 1)
        .expect("len");

    for ok in [
        "image%20with%20spaces.png",
        "inside.png",
        "image%20with%20spaces.png#frag",
    ] {
        assert_eq!(read_image(&root, ok).expect("ok").0, b"image", "{ok}");
    }
    for bad in [
        "../outside.png",
        "%2e%2e/outside.png",
        "escape.png",
        "/outside.png",
        "%2foutside.png",
        "https://example.test/i.png",
        "//example.test/i.png",
        "file:///outside.png",
        "data:image/png;base64,AA==",
        "missing.png",
        "image%00.png",
        "image.txt",
        "folder.png",
        "pipe.png",
        "large.png",
    ] {
        assert!(read_image(&root, bad).is_err(), "{bad}");
    }

    let c = Cancellation::default();
    assert!(
        render(&DocumentMedia::Image("i.png".into()), None, &c)
            .expect_err("r")
            .contains("remote documents")
    );
    assert!(
        render(
            &DocumentMedia::Mermaid("x".repeat(DIAGRAM_INPUT_LIMIT + 1)),
            None,
            &c
        )
        .expect_err("l")
        .contains("limit")
    );
    c.cancel();
    assert_eq!(
        render(
            &DocumentMedia::Mermaid("flowchart LR\nA-->B".into()),
            None,
            &c
        )
        .expect_err("c"),
        "Preview cancelled"
    );
}
