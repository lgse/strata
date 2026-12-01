// SPDX-License-Identifier: MIT

use super::{
    ArchiveDirectory, ArchiveFileEntry, ArchiveNode, MediaPreviewSize, PreviewContent,
    archive_preview_format, archive_preview_tree, bytes_support_named_family, content_family,
    guess_content_type, has_plain_text_extension, is_animated_webp_sample,
    is_extensionless_dotfile, is_image_path, is_media_path,
    is_non_executable_extensionless_dotfile, is_raw_video_stream, looks_like_text,
    normalize_preview_text, raw_video_stream_sample, read_supports_named_family,
    reconcile_with_sample, refine_reported_content_type,
};

#[test]
fn preview_text_normalizes_nul_before_any_gtk_view() {
    assert_eq!(normalize_preview_text("before\0after"), "before�after");
    assert!(matches!(
        normalize_preview_text("ordinary text"),
        std::borrow::Cow::Borrowed(_)
    ));
}

#[test]
fn media_viewport_sizes_follow_display_scale_without_exceeding_the_pixel_budget() {
    assert_eq!(
        MediaPreviewSize::for_viewport(520, 800, 1),
        MediaPreviewSize::new(520, 800)
    );
    assert_eq!(
        MediaPreviewSize::for_viewport(520, 800, 2),
        MediaPreviewSize::new(1040, 1280)
    );
    assert_eq!(
        MediaPreviewSize::for_viewport(i32::MAX, i32::MAX, 2),
        MediaPreviewSize::new(1280, 1280)
    );
}

#[test]
fn recognizes_image_paths_for_metadata_probes() {
    assert!(is_image_path(std::path::Path::new("photo.PNG")));
    assert!(!is_image_path(std::path::Path::new("notes.txt")));
    assert!(is_media_path(std::path::Path::new("movie.mp4")));
    assert!(is_media_path(std::path::Path::new("song.flac")));
    for (name, expected) in [
        ("stream.h264", "video/h264"),
        ("STREAM.H264", "video/h264"),
        ("stream.264", "video/h264"),
        ("stream.h265", "video/h265"),
        ("stream.265", "video/h265"),
        ("stream.HEVC", "video/h265"),
    ] {
        assert!(is_media_path(std::path::Path::new(name)), "{name}");
        assert_eq!(guess_content_type(std::path::Path::new(name)).0, expected);
        assert!(is_raw_video_stream(expected), "{expected}");
    }
    for content_type in ["video/mp4", "image/gif", "video/x-matroska"] {
        assert!(!is_raw_video_stream(content_type), "{content_type}");
    }
    for name in ["photo.png", "stream.h264.txt", "stream.hevc.backup"] {
        assert!(!is_media_path(std::path::Path::new(name)), "{name}");
    }
}

#[test]
fn binary_sniffs_defer_to_the_name_and_byte_backed_types_win() {
    for (reported, name, expected) in [
        ("application/octet-stream", "clip.hevc", "video/h265"),
        ("application/octet-stream", "clip.264", "video/h264"),
        (
            "application/octet-stream",
            "blob.bin",
            "application/octet-stream",
        ),
        ("text/plain", "notes.h264", "text/plain"),
        ("video/mp4", "clip.h264", "video/mp4"),
    ] {
        assert_eq!(
            refine_reported_content_type(reported, std::path::Path::new(name)),
            expected,
            "{reported} {name}"
        );
    }
}

#[test]
fn recognizes_configuration_files_as_plain_text() {
    assert!(has_plain_text_extension(std::ffi::OsStr::new(
        "settings.conf"
    )));
    assert!(has_plain_text_extension(std::ffi::OsStr::new(
        "SETTINGS.INI"
    )));
    assert!(!has_plain_text_extension(std::ffi::OsStr::new(
        "archive.zip"
    )));
}

#[test]
fn recognizes_extensionless_dotfiles() {
    assert!(is_extensionless_dotfile(std::ffi::OsStr::new(".steampath")));
    assert!(!is_extensionless_dotfile(std::ffi::OsStr::new("steampath")));
    assert!(!is_extensionless_dotfile(std::ffi::OsStr::new(
        ".settings.toml"
    )));
}

#[test]
fn recognizes_non_executable_extensionless_dotfiles() {
    let name = std::ffi::OsStr::new(".steamid");

    assert!(is_non_executable_extensionless_dotfile(
        name,
        Some(0o100644)
    ));
    assert!(!is_non_executable_extensionless_dotfile(
        name,
        Some(0o100755)
    ));
    assert!(!is_non_executable_extensionless_dotfile(name, None));
}

#[test]
fn classifies_common_preview_content_types() {
    assert_eq!(content_family("image/png"), PreviewContent::Image);
    assert_eq!(content_family("image/gif"), PreviewContent::Media);
    assert_eq!(content_family("video/mp4"), PreviewContent::Media);
    assert!(matches!(
        content_family("application/pdf"),
        PreviewContent::Pdf { .. }
    ));
    assert!(matches!(
        content_family("text/x-rust"),
        PreviewContent::Text { .. }
    ));
    for content_type in [
        "application/toml",
        "application/yaml",
        "application/x-yaml",
        "application/problem+json",
    ] {
        assert!(
            matches!(content_family(content_type), PreviewContent::Text { .. }),
            "{content_type} should preview as text"
        );
    }
    assert_eq!(
        content_family("application/octet-stream"),
        PreviewContent::Unsupported
    );
}

#[test]
fn archive_preview_format_detects_previewable_archives() {
    use crate::model::ArchiveFormat;
    use std::ffi::OsStr;

    assert_eq!(
        archive_preview_format(OsStr::new("a.zip")),
        Some(ArchiveFormat::Zip)
    );
    assert_eq!(
        archive_preview_format(OsStr::new("a.7z")),
        Some(ArchiveFormat::SevenZ)
    );
    assert_eq!(
        archive_preview_format(OsStr::new("a.tar.gz")),
        Some(ArchiveFormat::TarGz)
    );
    assert_eq!(
        archive_preview_format(OsStr::new("a.tgz")),
        Some(ArchiveFormat::TarGz)
    );
    assert_eq!(
        archive_preview_format(OsStr::new("a.tar")),
        Some(ArchiveFormat::Tar)
    );
    assert_eq!(archive_preview_format(OsStr::new("a.rar")), None);
    assert_eq!(archive_preview_format(OsStr::new("a.gz")), None);
    assert_eq!(archive_preview_format(OsStr::new("a.txt")), None);
}

#[test]
fn archive_preview_tree_builds_directories_and_files() {
    let tree = archive_preview_tree(vec![
        ArchiveFileEntry {
            name: "dir/file.txt".to_owned(),
            directory: false,
            size: 10,
        },
        ArchiveFileEntry {
            name: "dir".to_owned(),
            directory: true,
            size: 0,
        },
        ArchiveFileEntry {
            name: "readme.md".to_owned(),
            directory: false,
            size: 20,
        },
    ]);
    assert_eq!(tree.root.name, "");
    let (files, dirs) = dir_stats(&tree.root);
    assert_eq!(files, 1);
    assert_eq!(dirs, 1);
    assert_eq!(tree.file_count, 2);
}

fn dir_stats(directory: &ArchiveDirectory) -> (usize, usize) {
    directory
        .children
        .iter()
        .fold((0, 0), |(files, folders), node| match node {
            ArchiveNode::Directory(_) => (files, folders + 1),
            ArchiveNode::File { .. } => (files + 1, folders),
        })
}

#[test]
fn archive_preview_tree_preserves_literal_segments() {
    let tree = archive_preview_tree(vec![
        ArchiveFileEntry {
            name: "assets//images/icon.png".to_owned(),
            directory: false,
            size: 5,
        },
        ArchiveFileEntry {
            name: "./dir/../leaf.txt".to_owned(),
            directory: false,
            size: 6,
        },
    ]);
    let mut names: Vec<_> = tree.root.children.iter().map(node_name).collect();
    names.sort();
    assert_eq!(names, vec![".", "assets"]);
    let dot = tree
        .root
        .children
        .iter()
        .find_map(|node| match node {
            ArchiveNode::Directory(d) if d.name == "." => Some(d),
            _ => None,
        })
        .expect("root contains a literal '.' directory");
    let dir = dot
        .children
        .iter()
        .find_map(|node| match node {
            ArchiveNode::Directory(d) if d.name == "dir" => Some(d),
            _ => None,
        })
        .expect("'.' contains 'dir'");
    let dotdot = dir
        .children
        .iter()
        .find_map(|node| match node {
            ArchiveNode::Directory(d) if d.name == ".." => Some(d),
            _ => None,
        })
        .expect("'dir' contains a literal '..' directory");
    assert_eq!(dotdot.children.len(), 1);
    assert_eq!(node_name(&dotdot.children[0]), "leaf.txt");
    assert_eq!(tree.file_count, 2);
}

#[test]
fn archive_preview_tree_keeps_colliding_file_and_directory() {
    let tree = archive_preview_tree(vec![
        ArchiveFileEntry {
            name: "x".to_owned(),
            directory: true,
            size: 0,
        },
        ArchiveFileEntry {
            name: "x".to_owned(),
            directory: false,
            size: 100,
        },
    ]);
    assert_eq!(tree.root.children.len(), 2);
    assert!(matches!(&tree.root.children[0], ArchiveNode::Directory(_)));
    assert!(matches!(
        &tree.root.children[1],
        ArchiveNode::File { name, size: 100 } if name == "x"
    ));
    assert_eq!(tree.file_count, 1);
}

#[test]
fn archive_preview_tree_orders_children_directories_first_then_alphabetically() {
    let tree = archive_preview_tree(vec![
        ArchiveFileEntry {
            name: "B/file.txt".to_owned(),
            directory: false,
            size: 1,
        },
        ArchiveFileEntry {
            name: "a/file.txt".to_owned(),
            directory: false,
            size: 2,
        },
        ArchiveFileEntry {
            name: "A".to_owned(),
            directory: true,
            size: 0,
        },
        ArchiveFileEntry {
            name: "B".to_owned(),
            directory: true,
            size: 0,
        },
        ArchiveFileEntry {
            name: "b.txt".to_owned(),
            directory: false,
            size: 3,
        },
        ArchiveFileEntry {
            name: "A.txt".to_owned(),
            directory: false,
            size: 4,
        },
    ]);
    let names: Vec<_> = tree.root.children.iter().map(node_name).collect();
    assert_eq!(names, vec!["A", "a", "B", "A.txt", "b.txt"]);
}

fn node_name(node: &ArchiveNode) -> &str {
    match node {
        ArchiveNode::Directory(dir) => &dir.name,
        ArchiveNode::File { name, .. } => name,
    }
}

#[test]
fn archive_preview_tree_handles_moderately_deep_paths() {
    let depth = 1_000;
    let name = (0..depth).map(|_| "a/").collect::<String>() + "file.txt";
    let tree = archive_preview_tree(vec![ArchiveFileEntry {
        name,
        directory: false,
        size: 7,
    }]);
    assert_eq!(tree.file_count, 1);
    let mut level = &tree.root;
    for _ in 0..depth {
        assert_eq!(level.children.len(), 1);
        let ArchiveNode::Directory(next) = &level.children[0] else {
            panic!("expected a single directory level");
        };
        assert_eq!(next.name, "a");
        level = next;
    }
    assert_eq!(level.children.len(), 1);
    assert!(matches!(
        &level.children[0],
        ArchiveNode::File { name, size: 7 } if name == "file.txt"
    ));
}

#[test]
fn archive_preview_tree_survives_hostile_nesting_depths() {
    let depth = 100_000;
    let entries = vec![
        ArchiveFileEntry {
            name: (0..depth).map(|_| "a/").collect::<String>() + "file.txt",
            directory: false,
            size: 1,
        },
        ArchiveFileEntry {
            name: (0..depth).map(|_| "b/").collect::<String>() + "other.txt",
            directory: false,
            size: 2,
        },
        ArchiveFileEntry {
            name: "shallow.txt".to_owned(),
            directory: false,
            size: 3,
        },
    ];
    let tree = archive_preview_tree(entries);
    assert_eq!(tree.file_count, 3);
    assert_eq!(tree.root.children.len(), 3);
    assert_eq!(node_name(&tree.root.children[0]), "a");
    assert_eq!(node_name(&tree.root.children[1]), "b");
    assert_eq!(node_name(&tree.root.children[2]), "shallow.txt");
    for (root, leaf) in [("a", "file.txt"), ("b", "other.txt")] {
        let mut level = tree
            .root
            .children
            .iter()
            .find(|node| node_name(node) == root)
            .and_then(|node| match node {
                ArchiveNode::Directory(directory) => Some(directory),
                ArchiveNode::File { .. } => None,
            })
            .expect("deep chain root");
        for _ in 1..depth {
            let ArchiveNode::Directory(next) = level
                .children
                .iter()
                .find(|node| node_name(node) == root)
                .expect("deep chain level")
            else {
                panic!("expected a directory level");
            };
            level = next;
        }
        assert_eq!(level.children.len(), 1);
        assert_eq!(node_name(&level.children[0]), leaf);
    }
}

#[test]
fn archive_preview_tree_keeps_literal_separators_and_collisions_at_depth() {
    let deep = (0..500).map(|_| "nest/").collect::<String>();
    let tree = archive_preview_tree(vec![
        ArchiveFileEntry {
            name: format!("{deep}mixed\\seps/./down/../leaf.txt"),
            directory: false,
            size: 1,
        },
        ArchiveFileEntry {
            name: format!("{deep}mixed\\seps/./down/../leaf.txt"),
            directory: false,
            size: 1,
        },
        ArchiveFileEntry {
            name: format!("{deep}collision"),
            directory: false,
            size: 2,
        },
        ArchiveFileEntry {
            name: format!("{deep}collision/inner.txt"),
            directory: false,
            size: 3,
        },
        ArchiveFileEntry {
            name: format!("{deep}{}long-component", "x".repeat(500)),
            directory: false,
            size: 4,
        },
    ]);
    assert_eq!(tree.file_count, 5);
    let mut level = &tree.root;
    for _ in 0..500 {
        let ArchiveNode::Directory(next) = level
            .children
            .iter()
            .find(|node| node_name(node) == "nest")
            .expect("nest level")
        else {
            panic!("expected a nest directory");
        };
        level = next;
    }
    let mut names: Vec<_> = level.children.iter().map(node_name).collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "collision",
            "collision",
            "mixed\\seps",
            &("x".repeat(500) + "long-component")
        ]
    );
    let mut level = level
        .children
        .iter()
        .find_map(|node| match node {
            ArchiveNode::Directory(d) if d.name == "mixed\\seps" => Some(d),
            _ => None,
        })
        .expect("literal backslash directory");
    for segment in [".", "down", ".."] {
        level = level
            .children
            .iter()
            .find_map(|node| match node {
                ArchiveNode::Directory(d) if d.name == *segment => Some(d),
                _ => None,
            })
            .unwrap_or_else(|| panic!("literal {segment} directory"));
    }
    assert_eq!(level.children.len(), 2);
    assert!(
        level
            .children
            .iter()
            .all(|node| matches!(node, ArchiveNode::File { name, .. } if name == "leaf.txt"))
    );
}

#[test]
fn archive_preview_tree_indexes_wide_sibling_lists() {
    let mut entries = Vec::new();
    for index in 0..5000 {
        entries.push(ArchiveFileEntry {
            name: format!("file-{index:05}.txt"),
            directory: false,
            size: index as u64,
        });
    }
    entries.push(ArchiveFileEntry {
        name: "shared".to_owned(),
        directory: false,
        size: 1,
    });
    entries.push(ArchiveFileEntry {
        name: "shared".to_owned(),
        directory: true,
        size: 0,
    });
    entries.push(ArchiveFileEntry {
        name: "shared".to_owned(),
        directory: false,
        size: 1,
    });
    entries.push(ArchiveFileEntry {
        name: "nested/deep.txt".to_owned(),
        directory: false,
        size: 2,
    });
    let tree = archive_preview_tree(entries);
    assert_eq!(tree.file_count, 5003);
    let names: Vec<_> = tree
        .root
        .children
        .iter()
        .map(|node| match node {
            ArchiveNode::Directory(directory) => (true, directory.name.clone()),
            ArchiveNode::File { name, .. } => (false, name.clone()),
        })
        .collect();
    assert_eq!(names.len(), 5004);
    assert_eq!(
        &names[..2],
        &[(true, "nested".to_owned()), (true, "shared".to_owned()),]
    );
    assert_eq!(names[2], (false, "file-00000.txt".to_owned()));
    assert_eq!(names[5001], (false, "file-04999.txt".to_owned()));
    assert_eq!(
        &names[5002..],
        &[(false, "shared".to_owned()), (false, "shared".to_owned()),]
    );
    let files: Vec<_> = names[2..].to_vec();
    let mut sorted = files.clone();
    sorted.sort_by(|left, right| {
        left.1
            .to_ascii_lowercase()
            .cmp(&right.1.to_ascii_lowercase())
            .then_with(|| left.1.cmp(&right.1))
    });
    assert_eq!(files, sorted);
    let nested = tree
        .root
        .children
        .iter()
        .find_map(|node| match node {
            ArchiveNode::Directory(directory) if directory.name == "nested" => Some(directory),
            _ => None,
        })
        .expect("nested directory");
    assert_eq!(nested.children.len(), 1);
}

fn identity_entries() -> Vec<ArchiveFileEntry> {
    [
        "../../etc/passwd",
        "./normal.txt",
        "dir/../hidden.txt",
        "a\\b.txt",
        "x",
        "x/child.txt",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, name)| ArchiveFileEntry {
        name: name.to_owned(),
        directory: false,
        size: index as u64,
    })
    .collect()
}

fn find_dir<'a>(directory: &'a ArchiveDirectory, name: &str) -> &'a ArchiveDirectory {
    directory
        .children
        .iter()
        .find_map(|node| match node {
            ArchiveNode::Directory(child) if child.name == name => Some(child),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected directory {name:?}"))
}

#[test]
fn archive_preview_tree_preserves_literal_member_identities() {
    let tree = archive_preview_tree(identity_entries());
    assert_eq!(tree.file_count, 6);
    assert!(
        tree.root
            .children
            .iter()
            .any(|node| matches!(node, ArchiveNode::File { name, .. } if name == "a\\b.txt"))
    );
    let dot = find_dir(&tree.root, ".");
    assert!(
        dot.children
            .iter()
            .any(|node| matches!(node, ArchiveNode::File { name, .. } if name == "normal.txt"))
    );
    let parent = find_dir(find_dir(&tree.root, "dir"), "..");
    assert!(
        parent
            .children
            .iter()
            .any(|node| matches!(node, ArchiveNode::File { name, .. } if name == "hidden.txt"))
    );
    let grandparent = find_dir(find_dir(&tree.root, ".."), "..");
    let etc = find_dir(grandparent, "etc");
    assert!(
        etc.children
            .iter()
            .any(|node| matches!(node, ArchiveNode::File { name, .. } if name == "passwd"))
    );
    let files: Vec<_> = tree
        .root
        .children
        .iter()
        .filter(|node| matches!(node, ArchiveNode::File { name, .. } if name == "x"))
        .collect();
    assert_eq!(files.len(), 1);
    find_dir(&tree.root, "x");
}

#[test]
fn archive_preview_tree_is_independent_of_member_order() {
    let forward = identity_entries();
    let mut backward = identity_entries();
    backward.reverse();
    assert_eq!(
        archive_preview_tree(forward),
        archive_preview_tree(backward)
    );
    let dupe = || ArchiveFileEntry {
        name: "duplicate.txt".to_owned(),
        directory: false,
        size: 1,
    };
    let tree = archive_preview_tree(vec![dupe(), dupe()]);
    assert_eq!(tree.file_count, 2);
    assert_eq!(tree.root.children.len(), 2);
}

fn password_request(password: Option<&str>) -> super::PreviewRequest {
    use crate::model::{EntryKind, FileEntry, Location, MetadataValue};

    super::PreviewRequest {
        id: super::PreviewRequestId(1),
        entry: FileEntry {
            location: Location::local(std::path::Path::new("/tmp/secret.zip")),
            thumbnail_path: None,
            native_name: "secret.zip".into(),
            display_name: "secret.zip".into(),
            kind: EntryKind::File,
            size: MetadataValue::Unknown,
            modified_unix_seconds: MetadataValue::Unknown,
            created_unix_seconds: MetadataValue::Unknown,
            mode: MetadataValue::Unknown,
            recent_unix_seconds: MetadataValue::Unknown,
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Unknown,
            is_hidden: false,
            recent_uri: None,
        },
        text_byte_limit: 1024,
        render_document: false,
        pdf_page: 0,
        media_size: MediaPreviewSize::new(640, 800),
        model_palette: crate::services::ModelPalette::default(),
        model_view: Default::default(),
        archive_password: password.map(|password| super::SecretString::new(password.to_owned())),
    }
}

#[test]
fn preview_request_debug_redacts_the_archive_password() {
    let rendered = format!(
        "{:?}",
        password_request(Some("strata-security-repro-password"))
    );
    assert!(
        !rendered.contains("strata-security-repro-password"),
        "Debug must never expose the password, got {rendered:?}"
    );
    assert!(
        rendered.contains("Some([REDACTED])"),
        "a present password must render redacted-but-present, got {rendered:?}"
    );
    let rendered = format!("{:?}", password_request(None));
    assert!(
        rendered.contains("archive_password: None"),
        "an absent password must stay distinguishable, got {rendered:?}"
    );
}

#[test]
fn secret_string_exposes_its_value_explicitly() {
    let secret = super::SecretString::new("s3cret".to_owned());
    assert_eq!(secret.expose(), "s3cret");
    assert_eq!(format!("{secret:?}"), "[REDACTED]");
}

fn mpeg_ts_packets() -> Vec<u8> {
    let mut packet = [0u8; 188];
    packet[0] = 0x47;
    packet.repeat(6)
}

#[test]
fn text_detection_follows_bytes_not_names() {
    let packets = mpeg_ts_packets();
    for (label, bytes, text) in [
        (
            "utf-8 source",
            &b"const x: number = 42;\nexport default x;\n"[..],
            true,
        ),
        ("latin-1", &b"caf\xe9 au lait\n"[..], true),
        ("utf-16 with bom", &b"\xff\xfeh\x00i\x00"[..], true),
        ("terminal escapes", &b"\x1b[32mok\x1b[0m done\n"[..], true),
        (
            "a few control bytes",
            &b"line\x01\x02\x03 one\nline two\n"[..],
            true,
        ),
        ("utf-8 cut mid-sequence", &"héllo".as_bytes()[..2], true),
        ("empty", &b""[..], true),
        ("png", &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], false),
        ("mpeg transport stream", packets.as_slice(), false),
        (
            "non-utf-8 control soup",
            &[0x01u8, 0xFF, 0x02, 0xFE].repeat(16)[..],
            false,
        ),
    ] {
        assert_eq!(looks_like_text(bytes), text, "{label}");
    }
}

fn named_family(name: &str) -> (String, PreviewContent) {
    let content_type = super::guess_content_type(std::path::Path::new(name)).0;
    let mut content = content_family(&content_type);
    if matches!(content, PreviewContent::Unsupported)
        && gio::content_type_is_a(&content_type, "text/plain")
    {
        content = PreviewContent::Text {
            content: String::new(),
            truncated: false,
        };
    }
    (content_type, content)
}

fn family(content: &PreviewContent) -> &'static str {
    match content {
        PreviewContent::Text { .. } => "text",
        PreviewContent::Image => "image",
        PreviewContent::Media => "media",
        PreviewContent::Pdf { .. } => "pdf",
        PreviewContent::Unsupported => "unsupported",
        _ => "other",
    }
}

#[test]
fn preview_family_follows_bytes_when_names_disagree() {
    let packets = mpeg_ts_packets();
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
    let svg = format!(
        "<?xml version=\"1.0\"?>\n{}<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        " ".repeat(300)
    );
    for (name, bytes, expected) in [
        ("notes.png", &b"just some notes\n"[..], "text"),
        ("clip.mp4", &b"not a movie\n"[..], "text"),
        ("clip.h264", &b"not a movie\n"[..], "text"),
        ("EMPTY.H264", &b""[..], "text"),
        ("backup.zip", &b"not an archive\n"[..], "text"),
        ("app.ts", &b"const x: number = 42;\n"[..], "text"),
        ("App.tsx", &b"export const C = () => <div />;\n"[..], "text"),
        ("module.mts", &b"export {};\n"[..], "text"),
        ("photo.txt", &png[..], "image"),
        (
            "paper.txt",
            &b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\n"[..],
            "pdf",
        ),
        ("icon.svg", svg.as_bytes(), "image"),
        (
            "data.json",
            &[0u8, 159, 146, 150, 0, 255, 0, 1][..],
            "unsupported",
        ),
    ] {
        let (mut content_type, mut content) = named_family(name);
        reconcile_with_sample(&mut content_type, &mut content, bytes);
        assert_eq!(family(&content), expected, "{name}");
        if expected == "text" {
            assert!(
                !matches!(
                    content_family(&content_type),
                    PreviewContent::Image | PreviewContent::Media | PreviewContent::Pdf { .. }
                ),
                "{name} kept visual type {content_type}"
            );
        }
    }

    let (mut content_type, mut content) = named_family("clip.ts");
    reconcile_with_sample(&mut content_type, &mut content, &packets);
    assert_ne!(
        family(&content),
        "text",
        "transport stream named like source"
    );
}

#[test]
fn text_families_keep_the_named_type_for_highlighting() {
    for name in ["notes.md", "page.html", "config.yaml", "query.sql"] {
        let (named_type, mut content) = named_family(name);
        let mut content_type = named_type.clone();
        reconcile_with_sample(&mut content_type, &mut content, b"plain text body\n");
        assert_eq!(content_type, named_type, "{name}");
        assert_eq!(family(&content), "text", "{name}");
    }
}

#[test]
fn metadata_probes_skip_text_that_merely_shares_a_media_name() {
    let directory = tempfile::tempdir().expect("fixture directory");
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
    for (name, bytes, supported) in [
        ("clip.mp4", &b"export const x = 1;\n"[..], false),
        ("clip.ts", &b"export const x = 1;\n"[..], false),
        ("clip.h264", &b"export const x = 1;\n"[..], false),
        ("photo.png", &b"not pixels\n"[..], false),
        ("photo.png", &png[..], true),
        (
            "icon.svg",
            &b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"[..],
            true,
        ),
        ("missing.mp4", &b""[..], true),
    ] {
        let path = directory.path().join(name);
        if name == "missing.mp4" {
            let _ = std::fs::remove_file(&path);
        } else {
            std::fs::write(&path, bytes).expect("fixture");
        }
        assert_eq!(bytes_support_named_family(&path), supported, "{name}");
        assert_eq!(
            read_supports_named_family(&path).ok(),
            (name != "missing.mp4").then_some(supported),
            "{name}: a failed read is no answer"
        );
    }
}

fn vp8x_header(flags: u8, chunk_size: u32) -> [u8; 30] {
    let mut bytes = [0u8; 30];
    bytes[0..4].copy_from_slice(b"RIFF");
    bytes[4..8].copy_from_slice(&22u32.to_le_bytes());
    bytes[8..12].copy_from_slice(b"WEBP");
    bytes[12..16].copy_from_slice(b"VP8X");
    bytes[16..20].copy_from_slice(&chunk_size.to_le_bytes());
    bytes[20] = flags;
    bytes
}

#[test]
fn detects_animated_webp_headers_and_keeps_static_webp_as_image() {
    let animated = vp8x_header(0x02, 10);
    let animated_alpha = vp8x_header(0x12, 10);
    let static_vp8x = vp8x_header(0x10, 10);
    let short_chunk = vp8x_header(0x02, 6);
    let mut static_vp8l = [0u8; 30];
    static_vp8l[0..4].copy_from_slice(b"RIFF");
    static_vp8l[8..12].copy_from_slice(b"WEBP");
    static_vp8l[12..16].copy_from_slice(b"VP8L");

    assert!(is_animated_webp_sample(&animated));
    assert!(is_animated_webp_sample(&animated_alpha));
    assert!(!is_animated_webp_sample(&static_vp8x));
    assert!(!is_animated_webp_sample(&static_vp8l));
    assert!(!is_animated_webp_sample(&short_chunk));
    assert!(!is_animated_webp_sample(&animated[..20]));
    assert!(!is_animated_webp_sample(b"not a webp"));

    for (name, sample, expected_type, expected_family) in [
        ("anim.webp", &animated[..], "image/webp", "media"),
        ("anim.png", &animated_alpha[..], "image/webp", "media"),
        ("anim.txt", &animated[..], "image/webp", "media"),
        ("still.webp", &static_vp8x[..], "image/webp", "image"),
        ("still.webp", &static_vp8l[..], "image/webp", "image"),
        ("notes.webp", &b"plain text\n"[..], "text/plain", "text"),
    ] {
        let (mut content_type, mut content) = named_family(name);
        reconcile_with_sample(&mut content_type, &mut content, sample);
        assert_eq!(
            (content_type.as_str(), family(&content)),
            (expected_type, expected_family),
            "{name}"
        );
    }
}

fn annex_b_h264_sample() -> Vec<u8> {
    let mut bytes = Vec::new();
    // 4-byte start code + SPS (High profile 100, constraints 0x00, level 10)
    bytes.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x64, 0x00, 0x0A, 0xAC, 0xD9, 0x44]);
    // 4-byte start code + PPS
    bytes.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0]);
    // 3-byte start code + SEI + IDR
    bytes.extend_from_slice(&[0, 0, 1, 0x06, 0x05, 0xFF, 0xFF]);
    bytes.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21]);
    bytes
}

fn annex_b_hevc_sample() -> Vec<u8> {
    let mut bytes = Vec::new();
    // VPS (type 32, temporal_id_plus1 = 1)
    bytes.extend_from_slice(&[0, 0, 0, 1, 0x40, 0x01, 0x0C, 0x01, 0xFF, 0xFF, 0x01, 0x60]);
    // SPS (type 33, temporal_id_plus1 = 1)
    bytes.extend_from_slice(&[0, 0, 0, 1, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03]);
    // PPS (type 34, temporal_id_plus1 = 1)
    bytes.extend_from_slice(&[0, 0, 0, 1, 0x44, 0x01, 0xC1, 0x72, 0xB4, 0x62, 0x40]);
    // IDR_W_RADL (type 19, temporal_id_plus1 = 1)
    bytes.extend_from_slice(&[0, 0, 0, 1, 0x26, 0x01, 0xAF, 0x08]);
    bytes
}

#[test]
fn detects_raw_annex_b_h264_and_hevc_samples_without_container_false_positives() {
    let h264 = annex_b_h264_sample();
    let hevc = annex_b_hevc_sample();
    // 3-byte start codes and AUD-prefixed streams.
    let h264_3byte = [
        0, 0, 1, 0x09, 0xF0, // AUD
        0, 0, 1, 0x27, 0x42, 0xC0, 0x1E, 0x8D, // SPS (Baseline 66, ref_idc = 1)
        0, 0, 1, 0x28, 0xCE, 0x3C, 0x80, // PPS (ref_idc = 1)
        0, 0, 1, 0x67, // truncated trailing NAL at sample boundary
    ];
    let hevc_no_vps = [
        0, 0, 1, 0x46, 0x01, 0x50, // AUD
        0, 0, 1, 0x42, 0x01, 0x01, 0x01, 0x60, 0x80, // SPS
        0, 0, 1, 0x44, 0x01, 0xC1, 0x72, // PPS
        0, 0, 1, 0x26, // truncated 1-byte trailing NAL at sample boundary
    ];

    assert_eq!(raw_video_stream_sample(&h264), Some("video/h264"));
    assert_eq!(raw_video_stream_sample(&h264_3byte), Some("video/h264"));
    assert_eq!(raw_video_stream_sample(&hevc), Some("video/h265"));
    assert_eq!(raw_video_stream_sample(&hevc_no_vps), Some("video/h265"));

    let mp4_ftyp = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isomiso2avc1mp41";
    let mp4_64bit_ftyp = b"\x00\x00\x00\x01ftyp\x00\x00\x00\x00\x00\x00\x00\x20isomiso2";
    let mkv_ebml = b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01\x42\xF7\x81\x01";
    let ogg = b"OggS\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00";
    let flv = b"FLV\x01\x05\x00\x00\x00\x09\x00\x00\x00\x00";
    let mpeg_ps = b"\x00\x00\x01\xBA\x44\x00\x04\x00\x04\x01\x01\x89\xC3\xF8";
    let mpeg_video = b"\x00\x00\x01\xB3\x14\x00\xF0\x13\xFF\xFF\xE0\x18";
    let ico = b"\x00\x00\x01\x00\x01\x00\x10\x10\x00\x00\x01\x00\x20\x00";
    let h264_sps_only = b"\x00\x00\x00\x01\x67\x64\x00\x0A\xAC\xD9";
    let h264_bad_profile = b"\x00\x00\x00\x01\x67\x01\x00\x0A\x00\x00\x00\x01\x68\xEB\xE3";
    let h264_bad_reserved = b"\x00\x00\x00\x01\x67\x64\x01\x0A\x00\x00\x00\x01\x68\xEB\xE3";
    let h264_forbidden_bit = b"\x00\x00\x00\x01\xE7\x64\x00\x0A\x00\x00\x00\x01\x68\xEB\xE3";
    let hevc_zero_temporal = b"\x00\x00\x00\x01\x42\x00\x01\x01\x60\x00\x00\x00\x01\x44\x01\xC1";
    let hevc_sps_only = b"\x00\x00\x00\x01\x42\x01\x01\x01\x60\x00";
    let consecutive_start_codes = b"\x00\x00\x01\x00\x00\x01\x67\x64\x00\x0A\x00\x00\x01\x68\xEB";

    for (label, sample) in [
        ("empty", &b""[..]),
        ("all zeros", &[0u8; 32][..]),
        ("plain text", &b"hello world\n"[..]),
        ("mp4 ftyp", &mp4_ftyp[..]),
        ("mp4 64-bit ftyp", &mp4_64bit_ftyp[..]),
        ("mkv ebml", &mkv_ebml[..]),
        ("ogg", &ogg[..]),
        ("flv", &flv[..]),
        ("mpeg-ps", &mpeg_ps[..]),
        ("mpeg-video", &mpeg_video[..]),
        ("ico", &ico[..]),
        ("h264 sps only", &h264_sps_only[..]),
        ("h264 bad profile", &h264_bad_profile[..]),
        ("h264 bad reserved", &h264_bad_reserved[..]),
        ("h264 forbidden bit", &h264_forbidden_bit[..]),
        ("hevc zero temporal", &hevc_zero_temporal[..]),
        ("hevc sps only", &hevc_sps_only[..]),
        ("consecutive start codes", &consecutive_start_codes[..]),
    ] {
        assert_eq!(raw_video_stream_sample(sample), None, "{label}");
    }

    for (name, sample, expected_type, expected_family) in [
        ("renamed-stream", &h264[..], "video/h264", "media"),
        ("renamed-hevc", &hevc[..], "video/h265", "media"),
        ("disguised.mp4", &h264[..], "video/h264", "media"),
        ("disguised.mkv", &hevc[..], "video/h265", "media"),
        ("blob.bin", &h264[..], "video/h264", "media"),
        ("notes.txt", &hevc[..], "video/h265", "media"),
        ("real.mp4", &mp4_ftyp[..], "video/mp4", "media"),
        ("real64.mp4", &mp4_64bit_ftyp[..], "video/mp4", "media"),
    ] {
        let (mut content_type, mut content) = named_family(name);
        reconcile_with_sample(&mut content_type, &mut content, sample);
        assert_eq!(
            (content_type.as_str(), family(&content)),
            (expected_type, expected_family),
            "{name}"
        );
    }
}
