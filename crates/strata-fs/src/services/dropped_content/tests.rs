// SPDX-License-Identifier: MIT

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
const JPEG: &[u8] = b"\xff\xd8\xffrest";

#[test]
fn parses_web_links_desktop_entries_and_image_payloads_safely() {
    for (text, name) in [
        ("https://www.example.com/watch?v=1#t=2", Some("example.com")),
        ("  HTTP://Example.org  ", Some("Example.org")),
        ("http://[::1]:8080/", Some("::1")),
        ("https://user:secret@example.com/", None),
        ("ftp://example.com/file", None),
        ("file:///etc/passwd", None),
        ("javascript:alert(1)", None),
        ("https://example.com/a b", None),
        ("https:///path-only", None),
    ] {
        assert_eq!(
            WebLink::parse(text).map(|l| l.name),
            name.map(str::to_owned),
            "{text:?}"
        );
    }

    let link = WebLink::parse("https://example.com/page?q=a;b").expect("ok");
    let saved = DroppedFile::link(&link);
    assert_eq!(saved.name(), "example.com.desktop");
    let entry = std::str::from_utf8(saved.bytes()).expect("ok");
    assert!(!entry.contains("Exec") && WebLink::from_desktop_entry(entry) == Some(link));
    for bad in [
        "[Desktop Entry]\nType=Application\nExec=sh -c true\nURL=https://example.com/\n",
        "[Desktop Entry]\nType=Link\nExec=sh -c true\nURL=https://example.com/\n",
        "[Desktop Entry]\nType=Link\nURL=file:///etc/passwd\n",
        "not a key file",
    ] {
        assert_eq!(WebLink::from_desktop_entry(bad), None, "{bad}");
    }

    for (name, bytes, expected) in [
        (Some("photo.png"), JPEG, Some("photo.jpg")),
        (Some("run.desktop"), PNG, Some("run.png")),
        (Some("../../.hidden.png"), PNG, Some("hidden.png")),
        (Some("..."), PNG, Some("image.png")),
        (None, PNG, Some("image.png")),
        (Some("notes.txt"), b"plain text".as_slice(), None),
    ] {
        let file = DroppedFile::image(name, "image", bytes.to_vec());
        assert_eq!(file.as_ref().map(DroppedFile::name).as_deref(), expected);
        if let Some(f) = file {
            assert_eq!(f.bytes(), bytes);
        }
    }
}

#[test]
fn saving_skips_collisions_dangling_symlinks_sets_non_exec_and_handles_concurrency() {
    type Save = fn(&Path, &str, &str, &[u8]) -> io::Result<PathBuf>;
    for save in [save_new_file as Save, write_new_file as Save] {
        let dir = tempfile::tempdir().expect("ok");
        let target = dir.path().join("missing.png");
        std::os::unix::fs::symlink(&target, dir.path().join("image.png")).expect("ok");
        std::fs::create_dir(dir.path().join("image (1).png")).expect("ok");
        std::fs::write(dir.path().join("image (2).png"), b"orig").expect("ok");

        let img = save(dir.path(), "image", "png", b"pasted").expect("ok");
        let txt = save(dir.path(), "Dropped Text", "txt", b"a\nb").expect("ok");
        assert_eq!(img, dir.path().join("image (3).png"));
        assert_eq!(txt, dir.path().join("Dropped Text.txt"));
        assert_eq!(std::fs::read(&img).expect("ok"), b"pasted");
        assert!(!target.exists());
        assert_eq!(
            std::fs::read(dir.path().join("image (2).png")).expect("ok"),
            b"orig"
        );
        assert_eq!(
            std::fs::metadata(&txt).expect("ok").permissions().mode() & 0o111,
            0
        );
        assert_eq!(std::fs::read_dir(dir.path()).expect("ok").count(), 5);
    }

    let dir = tempfile::tempdir().expect("ok");
    let err = save_new_file(&dir.path().join("missing"), "image", "png", b"x").expect_err("err");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);

    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        let hs: Vec<_> = (0u8..8)
            .map(|v| {
                let (d, b) = (dir.path(), &barrier);
                scope.spawn(move || {
                    b.wait();
                    (save_new_file(d, "image", "png", &[v]).expect("ok"), v)
                })
            })
            .collect();
        for h in hs {
            let (p, v) = h.join().expect("ok");
            assert_eq!(std::fs::read(p).expect("ok"), [v]);
        }
    });
    assert_eq!(std::fs::read_dir(dir.path()).expect("ok").count(), 8);
}
