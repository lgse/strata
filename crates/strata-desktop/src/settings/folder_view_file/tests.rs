// SPDX-License-Identifier: MIT

use std::{fs, io, path::Path, time::Duration};

use super::*;
use crate::settings::lock_saves;

pub(in crate::settings) fn isolated(name: &str, file: Option<&str>, run: impl FnOnce()) {
    crate::test_support::in_own_process(name, || {
        if let Some(contents) = file {
            write_file(contents);
        }
        run();
    });
}

pub(in crate::settings) fn write_file(contents: &str) {
    let path = folder_views_path();
    fs::create_dir_all(path.parent().expect("ok")).expect("ok");
    fs::write(path, contents).expect("ok");
}

pub(in crate::settings) fn file() -> Option<String> {
    fs::read_to_string(folder_views_path()).ok()
}

pub(in crate::settings) fn folder(path: &str, icons_size: i32, used: u64) -> String {
    format!("[[folder]]\npath = \"{path}\"\nicons_size = {icons_size}\nused = {used}\n\n")
}

pub(in crate::settings) fn views(contents: &str) -> FolderViews {
    let (views, repaired) = FolderViews::parse(contents).expect("ok");
    assert!(!repaired, "fixture needed repair: {contents}");
    views
}

pub(in crate::settings) fn saved() -> FolderViews {
    views(&file().expect("ok"))
}

fn changed(before: &str) -> FolderViews {
    let mut snapshot = views(before);
    assert!(snapshot.prune_default_icons_size(128) && snapshot.has_unsaved());
    snapshot
}

#[test]
fn load_save_merge_lock_and_unreadable_protection() {
    let downloads = folder("/home/me/Downloads", 96, 1);
    let pictures = folder("/home/me/Pictures", 128, 2);
    let ours = format!("{downloads}{pictures}");
    isolated(
        "settings::folder_view_file::tests::load_save_merge_lock_and_unreadable_protection",
        None,
        || {
            let path = folder_views_path();
            let (none, failure) = load_folder_views();
            assert!(none.is_empty() && failure.is_none() && file().is_none());

            assert!(matches!(
                save_folder_views(&path, views(&ours), false, |_| true),
                FolderViewsSave::Saved(None)
            ));
            let (loaded, failure) = load_folder_views();
            assert!(failure.is_none() && loaded.same_views(&views(&ours)) && !loaded.has_unsaved());

            let music = folder("/home/me/Music", 64, 3);
            write_file(&format!("{ours}{music}"));
            let FolderViewsSave::Saved(Some(merged)) =
                save_folder_views(&path, changed(&ours), false, |_| true)
            else {
                panic!("expected merged values");
            };
            let expected = views(&format!("{downloads}{music}"));
            assert!(merged.same_views(&expected) && saved().same_views(&expected));

            // Lock blocks normal saves; exit saves proceed.
            write_file(&pictures);
            let lock = lock_saves(&path, Duration::ZERO).expect("ok");
            assert!(matches!(
                save_folder_views(&path, changed(&pictures), false, |_| true),
                FolderViewsSave::Busy
            ));
            assert_eq!(file().as_deref(), Some(pictures.as_str()));
            assert!(matches!(
                save_folder_views(&path, changed(&pictures), true, |_| true),
                FolderViewsSave::Saved(None)
            ));
            assert!(saved().is_empty());
            drop(lock);

            // Unreadable files fail load and are never overwritten.
            for unreadable in ["folder = [", "version = 99\n"] {
                write_file(unreadable);
                let (loaded, failure) = load_folder_views();
                assert!(
                    loaded.is_empty() && failure.expect("ok").kind() == io::ErrorKind::InvalidData
                );
                let FolderViewsSave::Failed(err) =
                    save_folder_views(&path, changed(&pictures), false, |_| true)
                else {
                    panic!("unreadable file must not be overwritten");
                };
                assert!(
                    err.kind() == io::ErrorKind::InvalidData
                        && file().as_deref() == Some(unreadable)
                );
            }
        },
    );
}

#[test]
fn a_volumes_file_names_folders_from_its_root_and_applies_wherever_it_is_mounted() {
    let (first, second) = (
        tempfile::tempdir().expect("ok"),
        tempfile::tempdir().expect("ok"),
    );
    let store = format!(".strata-{}", rustix::process::geteuid().as_raw());
    let on_drive =
        "[[folder]]\nvolume = \"ABCD-1234\"\npath = \"scans\"\nicons_size = 96\nused = 3\n\n";
    let at = |root: &Path| {
        let photos = root.join("photos");
        format!(
            "{}{}{on_drive}",
            folder(root.to_str().expect("utf-8"), 64, 1),
            folder(photos.to_str().expect("utf-8"), 128, 2)
        )
    };
    let first_path = first.path().to_str().expect("utf-8");
    let shared = views(&at(first.path())).to_toml().expect("ok");
    assert!(
        shared.contains(&format!("path = \"{first_path}\"")),
        "{shared}"
    );

    let declared = private_volumes::declare_for_test(first.path());
    let volume = VolumeRoot {
        path: first.path().to_path_buf(),
        uuid: Some("ABCD-1234".to_owned()),
    };
    save_volume_folder_views(&volume, views(&at(first.path())));
    let written = fs::read_to_string(first.path().join(&store).join(FILE_NAME)).expect("ok");
    assert!(
        !written.contains(first_path)
            && written.contains("path = \"\"")
            && written.contains("path = \"photos\"")
            && written.contains("volume = \"ABCD-1234\""),
        "{written}"
    );
    drop(declared);

    // Moved to another mount point; then a file from before folders were named from the root.
    fs::create_dir(second.path().join(&store)).expect("ok");
    let legacy = at(first.path());
    for (contents, found) in [
        (&written, at(second.path())),
        (&legacy, on_drive.to_owned()),
    ] {
        fs::write(second.path().join(&store).join(FILE_NAME), contents).expect("ok");
        let _declared = private_volumes::declare_for_test(second.path());
        let loaded = load_volume_folder_views(second.path()).expect("loads");
        assert!(loaded.same_views(&views(&found)), "{contents}");
    }
    let _declared = private_volumes::declare_for_test(first.path());
    fs::write(first.path().join(&store).join(FILE_NAME), &legacy).expect("ok");
    let loaded = load_volume_folder_views(first.path()).expect("loads");
    assert!(loaded.same_views(&views(&legacy)));
}
