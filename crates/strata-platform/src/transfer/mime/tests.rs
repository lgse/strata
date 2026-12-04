// SPDX-License-Identifier: MIT

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::*;

fn path(bytes: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(bytes))
}

#[test]
fn file_uri_lists_gnome_kde_aliases_meta_and_mime_matching() {
    for (p, uri) in [
        (&b"/tmp/a b.txt"[..], "file:///tmp/a%20b.txt"),
        (b"/tmp/100%#?.txt", "file:///tmp/100%25%23%3F.txt"),
        (b"/tmp/caf\xc3\xa9/\xff\xfe", "file:///tmp/caf%C3%A9/%FF%FE"),
        (b"/tmp/!$&'()*+,;=:@~-._", "file:///tmp/!$&'()*+,%3B=:@~-._"),
        (b"/tmp/[x]{y}\t\n", "file:///tmp/%5Bx%5D%7By%7D%09%0A"),
    ] {
        assert_eq!(file_uri(path(p)), uri);
    }
    for p in [&b"/tmp/\xff\xfe-raw"[..], b"/tmp/100%25 ok", b"/"] {
        assert_eq!(
            file_path(&file_uri(path(p))),
            Ok(FileUri::Local(path(p).to_owned()))
        );
    }

    let loc = |p: &str| Ok(FileUri::Local(PathBuf::from(p)));
    let rem = Ok(FileUri::Remote {
        host: "h".into(),
        path: PathBuf::from("/a"),
    });
    for (uri, want) in [
        ("file:///tmp/a", loc("/tmp/a")),
        ("file://localhost/tmp/a", loc("/tmp/a")),
        ("FILE:/tmp/a", loc("/tmp/a")),
        ("file:///tmp/a;b[1]#frag", loc("/tmp/a;b[1]")),
        ("file://h/a", rem),
        ("smb://h/s/a", Ok(FileUri::Other("smb://h/s/a".into()))),
        ("file:///tmp/%zz", Err(UriError::BadEscape)),
        ("file:///tmp/a%2", Err(UriError::BadEscape)),
        ("sftp://h/%zz", Err(UriError::BadEscape)),
        ("file:///tmp/%2F", Err(UriError::EscapedSeparator)),
        ("file:///tmp/%00", Err(UriError::EscapedSeparator)),
    ] {
        assert_eq!(file_path(uri), want, "{uri}");
    }
    for bad in [
        "file:", "file://", "file:rel", "/plain", "://x", "sftp://", r"C:\x",
    ] {
        assert_eq!(file_path(bad), Err(UriError::NotAUri), "{bad}");
    }

    let a = "file:///a";
    let b = "file:///b";
    assert_eq!(encode_uri_list(&[a, b]), b"file:///a\r\nfile:///b\r\n");
    assert_eq!(encode_uri_list::<&str>(&[]), b"");
    let list = b"# c\r\n/plain\r\nfile:///tmp/%zz\r\nfile:///a\r\n\r\nfile:///b\nsftp://h/p\ntrash:///n\nmtp://[usb:001,002]/D\n\0";
    assert_eq!(
        decode_uri_list(list),
        [a, b, "sftp://h/p", "trash:///n", "mtp://[usb:001,002]/D"]
    );
    assert!(decode_uri_list(b"# c\r\nbad\r\nfile:\r\n").is_empty());

    assert_eq!(
        encode_gnome_copied_files(false, &[a, b]),
        b"copy\nfile:///a\nfile:///b"
    );
    assert_eq!(encode_gnome_copied_files(true, &[a]), b"cut\nfile:///a");
    let want = Some((true, vec![a.into(), b.into()]));
    for p in [
        &b"cut\nfile:///a\nfile:///b"[..],
        b"cut\r\nfile:///a\r\nfile:///b\r\n\0",
    ] {
        assert_eq!(decode_gnome_copied_files(p), want);
    }
    for bad in [
        &b"move\nfile:///a"[..],
        b"copy",
        b"",
        b"copy\nnot a uri",
        b"cut\nfile:///tmp/%zz",
    ] {
        assert_eq!(decode_gnome_copied_files(bad), None);
    }
    let mixed = b"cut\nbad\nfile:///a%20b\nsftp://h/v\nsmb://h/s/d\n://x";
    let want_m = ["file:///a%20b", "sftp://h/v", "smb://h/s/d"]
        .map(String::from)
        .to_vec();
    assert_eq!(decode_gnome_copied_files(mixed), Some((true, want_m)));

    assert!(encode_kde_cut(true) == b"1" && encode_kde_cut(false) == b"0");
    assert!(decode_kde_cut(b"1") && decode_kde_cut(b"1\n") && decode_kde_cut(b"1\0"));
    assert!(!decode_kde_cut(b"0"));
    assert_eq!(x11_aliases("text/plain; charset=UTF-8"), ["UTF8_STRING"]);
    assert_eq!(x11_aliases("text/plain"), ["STRING", "TEXT"]);
    assert!(x11_aliases(URI_LIST).is_empty());
    assert!(
        ["PIXMAP", "targets", "SAVE_TARGETS "]
            .iter()
            .all(|n| !super::is_x11_meta(n))
    );
    let (o, u, p) = (
        "application/octet-stream",
        "text/plain;charset=utf-8",
        "text/plain",
    );
    for (x, y, ok) in [
        (o, "application/octet-stream;name=\"a.jpg\"", true),
        (p, u, true),
        (u, p, false),
        (u, "text/plain;charset=latin1", false),
        (p, "text/plainer", false),
    ] {
        assert_eq!(names(x, y), ok);
    }
}

#[test]
fn file_uris_accept_raw_spaces_and_reject_controls_or_junk() {
    for (uri, want) in [
        (
            "file:///tmp/my file.txt",
            Ok(FileUri::Local(PathBuf::from("/tmp/my file.txt"))),
        ),
        (
            "file://localhost/tmp/a b/c d.png",
            Ok(FileUri::Local(PathBuf::from("/tmp/a b/c d.png"))),
        ),
        (
            "FILE:/tmp/raw space",
            Ok(FileUri::Local(PathBuf::from("/tmp/raw space"))),
        ),
        (
            "file://fileserver/share/my doc.pdf",
            Ok(FileUri::Remote {
                host: "fileserver".into(),
                path: PathBuf::from("/share/my doc.pdf"),
            }),
        ),
    ] {
        assert_eq!(file_path(uri), want, "{uri}");
    }

    for bad in [
        "file://bad host/tmp/a",
        "file:///tmp/a\tb",
        "file:///tmp/a\rb",
        "file:///tmp/a\nb",
        "file:///tmp/a\x00b",
        "file:///tmp/a\x1fb",
        "file:///tmp/a\x7fb",
        "http://example.com/a b",
        "note: hello world",
    ] {
        assert_eq!(file_path(bad), Err(UriError::NotAUri), "{bad:?}");
    }

    let uri_list = b"file:///tmp/my file.txt\r\n\
        file:///tmp/already%20encoded.txt\r\n\
        file:///tmp/has\ttab.txt\r\n\
        file:///tmp/has\rcr.txt\n\
        file:///tmp/has\x01ctrl.txt\r\n\
        file://bad host/tmp/x.txt\r\n\
        note: hello world\r\n\
        https://example.com/a b\r\n";
    let decoded = decode_uri_list(uri_list);
    assert_eq!(
        decoded,
        [
            "file:///tmp/my%20file.txt",
            "file:///tmp/already%20encoded.txt",
        ]
    );
    assert_eq!(
        file_path(&decoded[0]),
        Ok(FileUri::Local(PathBuf::from("/tmp/my file.txt")))
    );

    let gnome = b"copy\nfile:///tmp/my file.txt\nfile:///tmp/bad\ttab\nfile://bad host/a\nnote: hello world";
    assert_eq!(
        decode_gnome_copied_files(gnome),
        Some((false, vec!["file:///tmp/my%20file.txt".into()]))
    );
}
