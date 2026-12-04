// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt as _};

use ashpd::desktop::file_chooser::SelectedFiles;

use super::*;

#[test]
fn round_trip_persists_per_app_and_global_fallback() {
    let state_dir = tempfile::tempdir().expect("state dir");
    let store_path = state_dir.path().join("chooser-last-folders.toml");
    let docs = tempfile::tempdir().expect("docs");
    let pics = tempfile::tempdir().expect("pics");

    let store = LastFolderStore::open(store_path.clone());
    assert!(store.fallback_candidates(Some("org.gnome.Reco")).is_empty());

    store.record(Some("org.gnome.Reco"), docs.path());
    store.record(Some("org.mozilla.firefox"), pics.path());
    writer::settle();

    let reloaded = LastFolderStore::open(store_path);
    assert_eq!(
        reloaded.fallback_candidates(Some("org.gnome.Reco")),
        vec![docs.path().to_path_buf(), pics.path().to_path_buf()]
    );
    assert_eq!(
        reloaded.fallback_candidates(Some("org.mozilla.firefox")),
        vec![pics.path().to_path_buf()]
    );
    assert_eq!(
        reloaded.fallback_candidates(Some("com.example.Other")),
        vec![pics.path().to_path_buf()]
    );
    assert_eq!(
        reloaded.fallback_candidates(None),
        vec![pics.path().to_path_buf()]
    );
}

#[test]
fn non_utf8_paths_survive_persistence() {
    let state_dir = tempfile::tempdir().expect("state dir");
    let store_path = state_dir.path().join("chooser-last-folders.toml");
    let parent = tempfile::tempdir().expect("parent");
    let folder = parent.path().join(OsString::from_vec(b"dir-\xff".to_vec()));
    fs::create_dir(&folder).expect("non-utf8 dir");

    let store = LastFolderStore::open(store_path.clone());
    store.record(Some("app.example.One"), &folder);
    writer::settle();

    let reloaded = LastFolderStore::open(store_path);
    assert_eq!(
        reloaded.fallback_candidates(Some("app.example.One")),
        vec![folder]
    );
}

#[test]
fn relative_and_temporary_download_paths_are_not_recorded() {
    let state_dir = tempfile::tempdir().expect("state dir");
    let store = LastFolderStore::open(state_dir.path().join("chooser-last-folders.toml"));

    store.record(Some("app.example.One"), Path::new("relative/folder"));
    let download_dir = crate::storage::private_download_dir().expect("download dir");
    store.record(Some("app.example.One"), download_dir.path());
    assert!(
        store
            .fallback_candidates(Some("app.example.One"))
            .is_empty()
    );
}

#[test]
fn app_history_is_bounded_and_moves_recent_apps_to_the_front() {
    let state_dir = tempfile::tempdir().expect("state dir");
    let store_path = state_dir.path().join("chooser-last-folders.toml");
    let store = LastFolderStore::open(store_path.clone());
    let root = tempfile::tempdir().expect("root");

    for index in 0..=MAX_APP_ENTRIES {
        let dir = root.path().join(format!("dir-{index}"));
        fs::create_dir(&dir).expect("dir");
        store.record(Some(&format!("app.{index}")), &dir);
    }
    writer::settle();

    let reloaded = LastFolderStore::open(store_path);
    let newest = root.path().join(format!("dir-{MAX_APP_ENTRIES}"));
    // Evicted app.0 falls back only to the global folder.
    assert_eq!(
        reloaded.fallback_candidates(Some("app.0")),
        vec![newest.clone()]
    );
    let retained = root.path().join("dir-1");
    assert_eq!(
        reloaded.fallback_candidates(Some("app.1")),
        vec![retained, newest]
    );
}

#[test]
fn corrupt_or_unknown_version_files_load_empty() {
    let dir = tempfile::tempdir().expect("dir");
    let store_path = dir.path().join("chooser-last-folders.toml");

    fs::write(&store_path, b"not valid = [toml").expect("corrupt write");
    assert!(
        LastFolderStore::open(store_path.clone())
            .fallback_candidates(None)
            .is_empty()
    );

    fs::write(
        &store_path,
        b"version = 999\nglobal = \"file:///tmp\"\napps = []\n",
    )
    .expect("future version write");
    assert!(
        LastFolderStore::open(store_path)
            .fallback_candidates(None)
            .is_empty()
    );
}

#[test]
fn normalize_app_id_rejects_empty_oversized_and_control_values() {
    assert_eq!(normalize_app_id(None), None);
    assert_eq!(normalize_app_id(Some("   ")), None);
    assert_eq!(normalize_app_id(Some("bad\napp")), None);
    assert_eq!(
        normalize_app_id(Some(&"a".repeat(MAX_APP_ID_BYTES + 1))),
        None
    );
    assert_eq!(
        normalize_app_id(Some(" org.gnome.Reco ")),
        Some("org.gnome.Reco".to_owned())
    );
}

#[test]
fn folder_from_selection_handles_directory_and_file_selections() {
    let root = tempfile::tempdir().expect("root");
    let sub = root.path().join("sub");
    fs::create_dir(&sub).expect("sub");
    let file = sub.join("note.txt");
    fs::write(&file, b"hi").expect("file");

    let file_uri = super::super::local_uri(&file).expect("file uri");
    let dir_uri = super::super::local_uri(&sub).expect("dir uri");

    let file_selected = SelectedFiles::default().uri(file_uri);
    assert_eq!(
        folder_from_selection(&file_selected, false),
        Some(sub.clone())
    );

    let single_dir_selected = SelectedFiles::default().uri(dir_uri.clone());
    assert_eq!(folder_from_selection(&single_dir_selected, true), Some(sub));

    let multi_dir_selected = SelectedFiles::default().uri(dir_uri.clone()).uri(dir_uri);
    assert_eq!(
        folder_from_selection(&multi_dir_selected, true),
        Some(root.path().to_path_buf())
    );
}
