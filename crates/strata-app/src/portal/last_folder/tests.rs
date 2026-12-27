// SPDX-License-Identifier: MIT

use std::{ffi::OsString, fs, os::unix::ffi::OsStringExt as _};

use super::*;
use crate::portal::local_uri;

#[test]
fn the_folder_accepted_last_is_kept_across_restarts() {
    let dir = tempfile::tempdir().expect("state dir");
    let path = dir.path().join("strata").join(FILE_NAME);
    let docs = dir.path().join("docs");
    let raw = dir.path().join(OsString::from_vec(b"pics-\xff".to_vec()));
    assert_eq!(load_from(&path), None);

    save_to(&path, &docs);
    assert_eq!(load_from(&path), Some(docs));
    save_to(&path, &raw);
    assert_eq!(load_from(&path), Some(raw));
}

#[test]
fn history_from_per_app_versions_keeps_its_last_folder() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join(FILE_NAME);
    fs::write(
        &path,
        "version = 1\nglobal = \"file:///srv/last\"\n\n[[apps]]\napp_id = \"com.google.Chrome\"\nuri = \"file:///srv/chrome\"\n",
    )
    .expect("history");
    assert_eq!(load_from(&path), Some(PathBuf::from("/srv/last")));
}

#[test]
fn unreadable_history_starts_empty() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join(FILE_NAME);
    for contents in [
        "not valid = [toml",
        "version = 999\nglobal = \"file:///tmp\"\n",
        "version = 1\nglobal = \"https://example.com/folder\"\n",
    ] {
        fs::write(&path, contents).expect("history");
        assert_eq!(load_from(&path), None, "{contents}");
    }
}

#[test]
fn accepted_folder_follows_the_request_kind() {
    let root = tempfile::tempdir().expect("root");
    let folder = root.path().join("sub");
    let file = local_uri(&folder.join("note.txt")).expect("file uri");
    let dir = local_uri(&folder).expect("dir uri");
    let download_dir = storage::private_download_dir().expect("download dir");
    let download = local_uri(download_dir.path()).expect("download uri");
    let open = |directory| ChooserKind::Open {
        directory,
        multiple: true,
    };
    let save = ChooserKind::SaveFile { current_name: None };
    let vault = tempfile::tempdir().expect("vault");
    let _unlocked = private_volumes::declare_for_test(vault.path());
    let secret = local_uri(&vault.path().join("sub/secret.txt")).expect("secret uri");

    let cases: [(&ChooserKind, Vec<String>, Option<PathBuf>); 7] = [
        (&open(false), vec![file.clone()], Some(folder.clone())),
        (&save, vec![file], Some(folder.clone())),
        (&open(true), vec![dir.clone()], Some(folder.clone())),
        (
            &open(true),
            vec![dir.clone(), dir],
            Some(root.path().to_path_buf()),
        ),
        (&open(false), vec!["https://example.com/a.txt".into()], None),
        (&open(true), vec![download], None),
        (&open(false), vec![secret], None),
    ];
    for (kind, uris, expected) in cases {
        assert_eq!(accepted_folder(kind, &uris), expected, "{kind:?} {uris:?}");
    }
    assert_eq!(accepted_folder(&save, &[]), None);
}
