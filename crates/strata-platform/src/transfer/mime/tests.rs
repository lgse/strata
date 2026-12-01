// SPDX-License-Identifier: MIT

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::*;

fn path(bytes: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(bytes))
}

#[test]
fn file_uris_escape_like_glib() {
    let cases: &[(&[u8], &str)] = &[
        (b"/tmp/a b.txt", "file:///tmp/a%20b.txt"),
        (b"/tmp/100%.txt", "file:///tmp/100%25.txt"),
        (b"/tmp/#hash?q.txt", "file:///tmp/%23hash%3Fq.txt"),
        (b"/tmp/caf\xc3\xa9", "file:///tmp/caf%C3%A9"),
        (b"/tmp/\xff\xfe-raw", "file:///tmp/%FF%FE-raw"),
        (b"/tmp/!$&'()*+,;=:@~-._", "file:///tmp/!$&'()*+,%3B=:@~-._"),
        (
            b"/tmp/[x]{y}<z>|\\^`\"",
            "file:///tmp/%5Bx%5D%7By%7D%3Cz%3E%7C%5C%5E%60%22",
        ),
        (b"/tmp/tab\there", "file:///tmp/tab%09here"),
        (b"/tmp/new\nline", "file:///tmp/new%0Aline"),
    ];
    for (p, uri) in cases {
        assert_eq!(file_uri(path(p)), *uri, "{:?}", OsStr::from_bytes(p));
    }
}

#[test]
fn non_utf8_paths_round_trip_through_their_uris() {
    for p in [
        &b"/tmp/\xff\xfe-raw"[..],
        b"/tmp/100%25 not an escape",
        b"/tmp/caf\xc3\xa9/\x80",
        b"/",
    ] {
        let uri = file_uri(path(p));
        assert_eq!(
            file_path(&uri),
            Ok(FileUri::Local(path(p).to_owned())),
            "{uri}"
        );
    }
}

#[test]
fn uri_lists_end_every_line_in_crlf() {
    assert_eq!(
        encode_uri_list(&["file:///a", "file:///b%20c"]),
        b"file:///a\r\nfile:///b%20c\r\n"
    );
    assert_eq!(encode_uri_list::<&str>(&[]), b"");
}

#[test]
fn uri_list_decoding_skips_comments_blank_lines_non_uris_and_takes_lf() {
    let payload = b"# a comment\r\n\
        not a valid uri\r\n\
        /plain/path\r\n\
        ://missing\r\n\
        file:\r\n\
        sftp://\r\n\
        error: bad payload\r\n\
        C:\\Users\\example\r\n\
        file:///tmp/%zz\r\n\
        sftp://host/%zz\r\n\
        file:///a\r\n\r\n\
        file:///b\n\
        sftp://host/path\n\
        trash:///note.txt\n\
        smb://host/share/file\n\
        mtp://[usb:001,002]/DCIM\n\
        https://example.com/x\n\0\0";
    assert_eq!(
        decode_uri_list(payload),
        [
            "file:///a",
            "file:///b",
            "sftp://host/path",
            "trash:///note.txt",
            "smb://host/share/file",
            "mtp://[usb:001,002]/DCIM",
            "https://example.com/x",
        ]
    );
    assert!(decode_uri_list(b"# comment\r\nnot a valid uri\r\nfile:\r\n").is_empty());
}

#[test]
fn file_uri_decoding_rejects_bad_and_slash_escapes() {
    assert_eq!(file_path("file:///tmp/%zz"), Err(UriError::BadEscape));
    assert_eq!(file_path("file:///tmp/a%"), Err(UriError::BadEscape));
    assert_eq!(file_path("file:///tmp/a%2"), Err(UriError::BadEscape));
    assert_eq!(file_path("sftp://host/%zz"), Err(UriError::BadEscape));
    assert_eq!(
        file_path("file:///tmp/%2F"),
        Err(UriError::EscapedSeparator)
    );
    assert_eq!(
        file_path("file:///tmp/%00"),
        Err(UriError::EscapedSeparator)
    );
    for invalid in [
        "file:",
        "file://",
        "file:relative",
        "/tmp/no-scheme",
        "://missing",
        "not a valid uri",
        "http:",
        "sftp://",
        "error: something went wrong",
        r"C:\Users\example",
    ] {
        assert_eq!(file_path(invalid), Err(UriError::NotAUri), "{invalid}");
    }
}

#[test]
fn file_uri_decoding_takes_localhost_and_the_short_form_and_reports_other_hosts() {
    let local = |p: &str| Ok(FileUri::Local(PathBuf::from(p)));
    assert_eq!(file_path("file:///tmp/a"), local("/tmp/a"));
    assert_eq!(file_path("file://localhost/tmp/a"), local("/tmp/a"));
    assert_eq!(file_path("FILE:///tmp/a"), local("/tmp/a"));
    assert_eq!(file_path("file:/tmp/a"), local("/tmp/a"));
    // Qt leaves more unescaped than GLib; it still reads.
    assert_eq!(file_path("file:///tmp/a;b[1]"), local("/tmp/a;b[1]"));
    assert_eq!(file_path("file:///tmp/a#frag"), local("/tmp/a"));
    assert_eq!(
        file_path("file://host/tmp/a"),
        Ok(FileUri::Remote {
            host: "host".into(),
            path: PathBuf::from("/tmp/a")
        })
    );
    assert_eq!(
        file_path("smb://host/share/a"),
        Ok(FileUri::Other("smb://host/share/a".into()))
    );
}

#[test]
fn gnome_copied_files_has_no_trailing_newline() {
    assert_eq!(
        encode_gnome_copied_files(false, &["file:///a", "file:///b"]),
        b"copy\nfile:///a\nfile:///b"
    );
    assert_eq!(
        encode_gnome_copied_files(true, &["file:///a"]),
        b"cut\nfile:///a"
    );
}

#[test]
fn gnome_copied_files_reads_crlf_a_trailing_newline_and_nul() {
    let want = Some((true, vec!["file:///a".to_owned(), "file:///b".to_owned()]));
    assert_eq!(
        decode_gnome_copied_files(b"cut\nfile:///a\nfile:///b"),
        want
    );
    assert_eq!(
        decode_gnome_copied_files(b"cut\r\nfile:///a\r\nfile:///b\r\n"),
        want
    );
    assert_eq!(
        decode_gnome_copied_files(b"cut\nfile:///a\nfile:///b\n\0"),
        want
    );
    assert_eq!(
        decode_gnome_copied_files(b"copy\nfile:///a"),
        Some((false, vec!["file:///a".to_owned()]))
    );
}

#[test]
fn gnome_copied_files_ignores_an_unknown_action_or_no_files() {
    for payload in [
        &b"move\nfile:///a"[..],
        b"copy",
        b"copy\n\n",
        b"",
        b"copy\nnot a valid uri",
        b"cut\nfoo bar\n/plain/path\n://missing\nfile:\nfile:relative\nsftp://\nerror: bad\nfile:///tmp/%zz",
    ] {
        assert_eq!(decode_gnome_copied_files(payload), None, "{payload:?}");
    }
}

#[test]
fn gnome_copied_files_keeps_valid_uris_and_drops_malformed_lines() {
    let payload = b"cut\n\
        not a valid uri\n\
        file:///tmp/a%20b.txt\n\
        /plain/path\n\
        sftp://host.example/home/user/video.mp4\n\
        file:\n\
        trash:///note.txt\n\
        smb://host/share/doc.pdf\n\
        admin:///etc/hosts\n\
        davs://user@host/remote.php/dav/files/user\n\
        google-drive://user@example.com/item\n\
        mtp://[usb:001,002]/Internal%20storage\n\
        ://missing";
    assert_eq!(
        decode_gnome_copied_files(payload),
        Some((
            true,
            vec![
                "file:///tmp/a%20b.txt".to_owned(),
                "sftp://host.example/home/user/video.mp4".to_owned(),
                "trash:///note.txt".to_owned(),
                "smb://host/share/doc.pdf".to_owned(),
                "admin:///etc/hosts".to_owned(),
                "davs://user@host/remote.php/dav/files/user".to_owned(),
                "google-drive://user@example.com/item".to_owned(),
                "mtp://[usb:001,002]/Internal%20storage".to_owned(),
            ],
        ))
    );
}

#[test]
fn kde_cut_reads_the_first_byte() {
    assert_eq!(encode_kde_cut(true), b"1");
    assert_eq!(encode_kde_cut(false), b"0");
    assert!(decode_kde_cut(b"1"));
    assert!(decode_kde_cut(b"1\n"));
    assert!(decode_kde_cut(b"1\0"));
    assert!(!decode_kde_cut(b"0"));
    assert!(!decode_kde_cut(b""));
}

#[test]
fn utf8_text_aliases_utf8_string() {
    assert_eq!(x11_aliases("text/plain;charset=utf-8"), ["UTF8_STRING"]);
    assert_eq!(x11_aliases("text/plain; charset=UTF-8"), ["UTF8_STRING"]);
    assert_eq!(x11_aliases("text/plain"), ["STRING", "TEXT"]);
    assert!(x11_aliases(URI_LIST).is_empty());
}

#[test]
fn pixmap_is_data_and_meta_targets_match_by_exact_name() {
    for name in ["PIXMAP", "targets", "Save_Targets", "SAVE_TARGETS "] {
        assert!(!super::is_x11_meta(name), "{name}");
    }
}

#[test]
fn a_type_without_parameters_names_its_forms_with_parameters() {
    let cases = [
        ("application/octet-stream", "application/octet-stream", true),
        (
            "application/octet-stream",
            "application/octet-stream;name=\"a.jpg\"",
            true,
        ),
        ("text/plain", "text/plain;charset=utf-8", true),
        ("text/plain;charset=utf-8", "text/plain", false),
        (
            "text/plain;charset=utf-8",
            "text/plain;charset=latin1",
            false,
        ),
        ("text/plain", "text/plainer", false),
        ("text/uri-list", "text/plain", false),
    ];
    for (listed, offered, named) in cases {
        assert_eq!(names(listed, offered), named, "{listed} names {offered}");
    }
}
