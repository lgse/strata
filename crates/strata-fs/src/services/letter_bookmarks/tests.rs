// SPDX-License-Identifier: MIT

use std::{
    ffi::OsString,
    os::unix::{ffi::OsStringExt, fs::symlink},
};

use super::*;

#[test]
fn letter_bookmarks_round_trip_validate_recover_and_reject_symlinks() {
    let root = tempfile::tempdir().expect("ok");
    let store = root.path().join("state/marks.json");
    assert!(read(&store, 'a').expect("ok").is_none() && read_all(&store).expect("ok").is_empty());

    for (l, p) in [('A', "/abs"), ('1', "/abs"), ('a', "rel")] {
        assert!(write(&store, l, Path::new(p)).is_err() && !store.exists());
    }

    write(&store, 'a', Path::new("/first folder")).expect("ok");
    write(&store, 'z', Path::new("/other/#percent%")).expect("ok");
    write(&store, 'a', Path::new("/replacement")).expect("ok");
    let raw = PathBuf::from(OsString::from_vec(b"/dir-\xff".to_vec()));
    write(&store, 'b', &raw).expect("ok");
    assert_eq!(
        read(&store, 'a').expect("ok"),
        Some(PathBuf::from("/replacement"))
    );
    assert_eq!(read(&store, 'b').expect("ok"), Some(raw.clone()));
    assert_eq!(read(&store, 'c').expect("ok"), None);
    let all = read_all(&store).expect("ok");
    assert_eq!(
        all,
        vec![
            ('a', "/replacement".into()),
            ('b', raw),
            ('z', "/other/#percent%".into())
        ]
    );

    for corrupt in [&b"not JSON"[..], b"{\"entries\":[]}"] {
        std::fs::write(&store, corrupt).expect("ok");
        assert!(read(&store, 'a').is_err() && read_all(&store).is_err());
        write(&store, 'b', Path::new("/recovered")).expect("ok");
        assert_eq!(
            read_all(&store).expect("ok"),
            vec![('b', "/recovered".into())]
        );
    }
    let ext = br#"{"version":2,"entries":{"a":"file:///kept","ab":"file:///long","":"file:///e"}}"#;
    std::fs::write(&store, ext).expect("ok");
    assert_eq!(read_all(&store).expect("ok"), vec![('a', "/kept".into())]);
    write(&store, 'c', Path::new("/added")).expect("ok");
    assert_eq!(
        read_all(&store).expect("ok"),
        vec![('a', "/kept".into()), ('c', "/added".into())]
    );

    let (target, link) = (root.path().join("orig.json"), root.path().join("link.json"));
    write(&target, 'z', Path::new("/orig")).expect("ok");
    let orig = std::fs::read(&target).expect("ok");
    symlink(&target, &link).expect("ok");
    assert!(write(&link, 'a', Path::new("/new")).is_err());
    assert!(link.is_symlink() && std::fs::read(&target).expect("ok") == orig);
}

#[test]
fn letter_bookmarks_ignore_and_repair_remote_uri_targets() {
    let fuse_cb = Some(Box::new(|_: &gio::Vfs, _: &str| {
        Some(gio::File::for_path(
            "/run/user/1000/gvfs/sftp:host=example.test",
        ))
    }) as _);
    assert!(gio::Vfs::default().register_uri_scheme("strata-test-fuse", fuse_cb, None));
    let root = tempfile::tempdir().expect("ok");
    let store = root.path().join("marks.json");
    std::fs::write(
        &store,
        br#"{"entries":{"a":"sftp://example.test/private","d":"strata-test-fuse://example.test/","e":"file://example.test/private","Z":"file:///upper","b":"file:///local%20folder"}}"#,
    ).expect("ok");
    for letter in ['a', 'd', 'e'] {
        assert_eq!(
            read(&store, letter).expect_err("err").kind(),
            io::ErrorKind::InvalidData
        );
    }
    assert_eq!(
        read_all(&store).expect("ok"),
        vec![('b', "/local folder".into())]
    );
    write(&store, 'c', Path::new("/new folder")).expect("ok");
    let keys: Vec<_> = load(&store).expect("ok").entries.into_keys().collect();
    assert_eq!(keys, ["b", "c"]);
    assert_eq!(read(&store, 'a').expect("ok"), None);
}
