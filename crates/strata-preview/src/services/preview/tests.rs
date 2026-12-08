// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, path::Path};

use super::*;

fn entry(name: impl Into<String>, directory: bool, size: u64) -> ArchiveFileEntry {
    ArchiveFileEntry {
        name: name.into(),
        directory,
        size,
    }
}

fn node_name(n: &ArchiveNode) -> &str {
    match n {
        ArchiveNode::Directory(d) => &d.name,
        ArchiveNode::File { name, .. } => name,
    }
}

fn find_dir<'a>(dir: &'a ArchiveDirectory, name: &str) -> &'a ArchiveDirectory {
    dir.children
        .iter()
        .find_map(|n| match n {
            ArchiveNode::Directory(d) if d.name == name => Some(d),
            _ => None,
        })
        .expect("dir")
}

fn reconcile(name: &str, bytes: &[u8]) -> (String, &'static str) {
    let mut ct = guess_content_type(Path::new(name)).0;
    let mut c = content_family(&ct);
    if matches!(c, PreviewContent::Unsupported) && gio::content_type_is_a(&ct, "text/plain") {
        c = PreviewContent::Text {
            content: String::new(),
            truncated: false,
        };
    }
    reconcile_with_sample(&mut ct, &mut c, bytes);
    let fam = match c {
        PreviewContent::Text { .. } => "text",
        PreviewContent::Image => "image",
        PreviewContent::Media => "media",
        PreviewContent::Pdf { .. } => "pdf",
        PreviewContent::Unsupported => "unsupported",
        _ => "other",
    };
    (ct, fam)
}

#[test]
fn classification_normalization_viewport_and_archive_tree() {
    assert_eq!(normalize_preview_text("a\0b"), "a\u{fffd}b");
    assert_eq!(
        MediaPreviewSize::for_viewport(520, 800, 2),
        MediaPreviewSize::new(1040, 1280)
    );
    assert_eq!(
        MediaPreviewSize::for_viewport(i32::MAX, i32::MAX, 2),
        MediaPreviewSize::new(1280, 1280)
    );
    assert_eq!(
        refine_reported_content_type("application/octet-stream", Path::new("c.hevc")),
        "video/h265"
    );
    assert_eq!(
        refine_reported_content_type("text/plain", Path::new("c.h264")),
        "text/plain"
    );
    let dot = OsStr::new(".rc");
    assert!(is_non_executable_extensionless_dotfile(dot, Some(0o100644)));
    assert!(!is_non_executable_extensionless_dotfile(
        dot,
        Some(0o100755)
    ));
    assert!(!is_extensionless_dotfile(OsStr::new(".a.toml")));
    assert!(has_plain_text_extension(OsStr::new("script.luau")));
    assert!(has_plain_text_extension(OsStr::new("CLIENT.LUAU")));
    assert!(!has_plain_text_extension(OsStr::new("archive.bin")));
    assert_eq!(
        archive_preview_format(OsStr::new("pack.tar.xz")),
        Some(ArchiveFormat::TarXz)
    );
    assert_eq!(archive_preview_format(OsStr::new("notes.xz")), None);

    let sorted = archive_preview_tree(vec![
        entry("B/f", false, 1),
        entry("a/f", false, 2),
        entry("A", true, 0),
        entry("b.txt", false, 3),
        entry("A.txt", false, 4),
    ]);
    let names: Vec<_> = sorted.root.children.iter().map(node_name).collect();
    assert_eq!(names, ["A", "a", "B", "A.txt", "b.txt"]);

    let items: Vec<_> = [
        "../../etc/passwd",
        "./n.txt",
        "a\\b",
        "x",
        "x/c",
        "dup",
        "dup",
    ]
    .into_iter()
    .map(|n| entry(n, false, 1))
    .collect();
    let tree = archive_preview_tree(items.clone());
    assert_eq!(tree.file_count, 7);
    assert!(tree.root.children.iter().any(|n| node_name(n) == "a\\b"));
    assert!(
        find_dir(&tree.root, ".")
            .children
            .iter()
            .any(|n| node_name(n) == "n.txt")
    );
    let etc = find_dir(find_dir(find_dir(&tree.root, ".."), ".."), "etc");
    assert!(etc.children.iter().any(|n| node_name(n) == "passwd"));
    find_dir(&tree.root, "x");
    let mut rev = items;
    rev.reverse();
    assert_eq!(tree, archive_preview_tree(rev));

    let depth = 100_000;
    let deep = archive_preview_tree(vec![entry("a/".repeat(depth) + "f", false, 1)]);
    let mut lvl = find_dir(&deep.root, "a");
    for _ in 1..depth {
        lvl = find_dir(lvl, "a");
    }
    assert_eq!(node_name(&lvl.children[0]), "f");
}

#[test]
fn byte_sniffing_reconciles_text_webp_and_raw_annex_b_without_false_positives() {
    let mut ts = [0u8; 188];
    ts[0] = 0x47;
    let packets = ts.repeat(6);
    for (b, ok) in [
        (b"caf\xe9\n".as_slice(), true),
        (b"\xff\xfeh\x00i\x00", true),
        (b"\x1b[32mok\x1b[0m\n", true),
        (&"héllo".as_bytes()[..2], true),
        (b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", false),
        (packets.as_slice(), false),
    ] {
        assert_eq!(looks_like_text(b), ok);
    }

    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
    let svg = format!(
        "<?xml version=\"1.0\"?>\n{}<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        " ".repeat(300)
    );
    for (name, bytes, exp) in [
        ("notes.png", b"notes\n".as_slice(), "text"),
        ("clip.h264", b"notes\n", "text"),
        ("photo.txt", png, "image"),
        ("icon.svg", svg.as_bytes(), "image"),
        ("paper.txt", b"%PDF-1.4\n1 0 obj\n", "pdf"),
        (
            "data.json",
            &[0u8, 159, 146, 150, 0, 255, 0, 1],
            "unsupported",
        ),
    ] {
        assert_eq!(reconcile(name, bytes).1, exp, "{name}");
    }
    assert_ne!(reconcile("clip.ts", &packets).1, "text");

    let dir = tempfile::tempdir().expect("dir");
    let fake = dir.path().join("c.mp4");
    std::fs::write(&fake, b"const x=1;\n").expect("w");
    assert!(!bytes_support_named_family(&fake));
    assert_eq!(read_supports_named_family(&fake).ok(), Some(false));

    let vp8x = |f: u8, sz: u32| {
        [
            b"RIFF".as_slice(),
            &22u32.to_le_bytes(),
            b"WEBP",
            b"VP8X",
            &sz.to_le_bytes(),
            &[f, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ]
        .concat()
    };
    let (anim, still) = (vp8x(0x12, 10), vp8x(0x10, 10));
    assert!(is_animated_webp_sample(&anim));
    assert!(!is_animated_webp_sample(&still) && !is_animated_webp_sample(&vp8x(0x02, 6)));
    assert_eq!(reconcile("a.txt", &anim).1, "media");
    assert_eq!(reconcile("s.webp", &still).1, "image");

    let h264: &[u8] = &[
        0, 0, 0, 1, 0x67, 0x64, 0, 0x0A, 0xAC, 0xD9, 0x44, 0, 0, 0, 1, 0x68, 0xEB, 0xE3, 0, 0, 1,
        0x65, 0x88,
    ];
    let h264_3b: &[u8] = &[
        0, 0, 1, 0x09, 0xF0, 0, 0, 1, 0x27, 0x42, 0xC0, 0x1E, 0, 0, 1, 0x28, 0xCE, 0x3C, 0, 0, 1,
        0x67,
    ];
    let hevc: &[u8] = &[
        0, 0, 0, 1, 0x40, 1, 0x0C, 1, 0xFF, 0xFF, 1, 0x60, 0, 0, 0, 1, 0x42, 1, 1, 1, 0x60, 0, 0,
        3, 0, 0, 0, 1, 0x44, 1, 0xC1, 0, 0, 0, 1, 0x26, 1,
    ];
    let hevc_3b: &[u8] = &[
        0, 0, 1, 0x46, 1, 0x50, 0, 0, 1, 0x42, 1, 1, 1, 0x60, 0x80, 0, 0, 1, 0x44, 1, 0xC1, 0x72,
        0, 0, 1, 0x26,
    ];
    for (sample, mime) in [
        (h264, "video/h264"),
        (h264_3b, "video/h264"),
        (hevc, "video/h265"),
        (hevc_3b, "video/h265"),
    ] {
        assert_eq!(raw_video_stream_sample(sample), Some(mime));
    }

    let mp4 = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isomiso2avc1mp41";
    for bad in [
        b"".as_slice(),
        &[0u8; 32],
        mp4,
        b"\x00\x00\x01\xBA\x44\x00\x04",
        b"\x00\x00\x01\x00\x01\x00\x10\x10",
        b"\x00\x00\x00\x01\x67\x64\x00\x0A\xAC",
        b"\x00\x00\x00\x01\x67\x01\x00\x0A\x00\x00\x00\x01\x68\xEB",
        b"\x00\x00\x00\x01\xE7\x64\x00\x0A\x00\x00\x00\x01\x68\xEB",
        b"\x00\x00\x00\x01\x42\x00\x01\x01\x60\x00\x00\x00\x01\x44\x01\xC1",
    ] {
        assert_eq!(raw_video_stream_sample(bad), None);
    }
    assert_eq!(reconcile("fake.mp4", h264), ("video/h264".into(), "media"));
    assert_eq!(reconcile("notes.txt", hevc), ("video/h265".into(), "media"));
    assert_eq!(reconcile("real.mp4", mp4), ("video/mp4".into(), "media"));
}
