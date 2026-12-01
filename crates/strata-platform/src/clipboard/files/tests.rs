// SPDX-License-Identifier: MIT

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{Files, GNOME_COPIED_FILES, KDE_CUT_SELECTION, URI_LIST};
use crate::clipboard::Content;

fn payloads(files: &Files) -> Vec<(String, Vec<u8>)> {
    let (spec, _) = files.add_to(Content::new()).into_parts();
    spec.mimes()
        .map(|m| {
            (
                m.to_owned(),
                spec.writer(m).and_then(|w| w.get()).unwrap().to_vec(),
            )
        })
        .collect()
}

#[test]
fn files_encode_round_trip_precedence_and_fallback() {
    let p = payloads(&Files::new(["file:///tmp/a", "file:///tmp/b"], false));
    assert_eq!(
        p[0],
        (
            GNOME_COPIED_FILES.into(),
            b"copy\nfile:///tmp/a\nfile:///tmp/b".to_vec()
        )
    );
    assert_eq!(
        p[1],
        (
            URI_LIST.into(),
            b"file:///tmp/a\r\nfile:///tmp/b\r\n".to_vec()
        )
    );
    assert_eq!(p[2], (KDE_CUT_SELECTION.into(), b"0".to_vec()));
    let cut = payloads(&Files::new(["file:///tmp/a"], true));
    assert!(cut[0].1 == b"cut\nfile:///tmp/a" && cut[2].1 == b"1");

    let paths = [
        PathBuf::from(OsStr::from_bytes(b"/tmp/bad\xff.txt")),
        PathBuf::from("/tmp/a b/100%#?.txt"),
    ];
    let files = Files::from_paths(&paths, false);
    assert_eq!(files.uris[0], "file:///tmp/bad%FF.txt");
    assert_eq!(
        Files::decode(Some(&payloads(&files)[0].1), None, None)
            .unwrap()
            .paths(),
        paths
    );
    assert!(Files::offered(&[GNOME_COPIED_FILES]) && Files::offered(&[URI_LIST]));
    assert!(!Files::offered(&[KDE_CUT_SELECTION, "text/plain"]));
    assert_eq!(
        Files::new(["file:///a", "smb://host/b", "file://other/c"], false).paths(),
        [Path::new("/a")]
    );

    // GNOME header overrides KDE flag; invalid GNOME falls back to URI list + KDE flag.
    let a = Some(Files::new(["file:///a"], true));
    let a_copy = Some(Files::new(["file:///a"], false));
    assert_eq!(
        Files::decode(Some(b"cut\nfile:///a"), Some(b"file:///a\r\n"), Some(b"0")),
        a
    );
    assert_eq!(
        Files::decode(Some(b"copy\nfile:///a"), Some(b"file:///a\r\n"), Some(b"1")),
        a_copy
    );
    for gnome in [None, Some(&b"CUT\nfile:///x"[..]), Some(b"copy\nnot a uri")] {
        assert_eq!(Files::decode(gnome, Some(b"file:///a\r\n"), Some(b"1")), a);
        assert_eq!(Files::decode(gnome, Some(b"file:///a\r\n"), None), a_copy);
    }
    assert_eq!(Files::decode(None, None, Some(b"1")), None);
    assert_eq!(
        Files::decode(Some(b"copy"), Some(b"# comment\r\n"), None),
        None
    );
}
