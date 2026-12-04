// SPDX-License-Identifier: MIT

use std::{ffi::OsString, fs, os::unix::ffi::OsStringExt as _};

use super::*;
use crate::portal::local_uri;

fn saved_and_reloaded(memory: &FolderMemory) -> FolderMemory {
    let dir = tempfile::tempdir().expect("state dir");
    let path = dir.path().join("strata").join(FILE_NAME);
    save_to(&path, memory);
    load_from(&path)
}

#[test]
fn history_keeps_per_app_folders_with_a_global_fallback_across_restarts() {
    let root = tempfile::tempdir().expect("root");
    let docs = root.path().join("docs");
    let raw = root.path().join(OsString::from_vec(b"pics-\xff".to_vec()));
    let mut memory = FolderMemory::default();
    memory.record(normalize_app_id("org.gnome.Reco"), docs.clone());
    memory.record(normalize_app_id(" org.mozilla.firefox "), raw.clone());
    memory.record(normalize_app_id(""), raw.clone());

    let reloaded = saved_and_reloaded(&memory);
    assert_eq!(reloaded, memory);
    assert_eq!(
        reloaded.candidates(Some("org.gnome.Reco")),
        [docs, raw.clone()]
    );
    assert_eq!(
        reloaded.candidates(Some("org.mozilla.firefox")),
        std::slice::from_ref(&raw)
    );
    assert_eq!(
        reloaded.candidates(Some("com.example.Other")),
        std::slice::from_ref(&raw)
    );
    assert_eq!(reloaded.candidates(None), [raw]);
}

#[test]
fn app_history_is_bounded_and_keeps_the_most_recent_apps() {
    let root = tempfile::tempdir().expect("root");
    let mut memory = FolderMemory::default();
    for index in 0..MAX_APP_ENTRIES {
        memory.record(
            Some(format!("app.{index}")),
            root.path().join(format!("{index}")),
        );
    }
    memory.record(Some("app.0".into()), root.path().join("again"));
    memory.record(Some("app.new".into()), root.path().join("new"));

    let reloaded = saved_and_reloaded(&memory);
    let newest = root.path().join("new");
    assert_eq!(
        reloaded.candidates(Some("app.1")),
        std::slice::from_ref(&newest)
    );
    assert_eq!(
        reloaded.candidates(Some("app.0")),
        [root.path().join("again"), newest]
    );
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
        assert_eq!(load_from(&path), FolderMemory::default(), "{contents}");
    }
    assert_eq!(
        load_from(&dir.path().join("missing.toml")),
        FolderMemory::default()
    );
}

#[test]
fn untrusted_app_ids_are_not_remembered() {
    for app_id in ["", "   ", "bad\napp", &"a".repeat(MAX_APP_ID_BYTES + 1)] {
        assert_eq!(normalize_app_id(app_id), None, "{app_id:?}");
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

    let cases: [(&ChooserKind, Vec<String>, Option<PathBuf>); 6] = [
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
    ];
    for (kind, uris, expected) in cases {
        assert_eq!(accepted_folder(kind, &uris), expected, "{kind:?} {uris:?}");
    }
    assert_eq!(accepted_folder(&save, &[]), None);
}
