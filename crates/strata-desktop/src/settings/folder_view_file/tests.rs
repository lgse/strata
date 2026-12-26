// SPDX-License-Identifier: MIT

use std::{fs, io, time::Duration};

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
