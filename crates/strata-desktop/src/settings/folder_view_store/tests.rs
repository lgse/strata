// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    io,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use super::*;
use crate::{
    adapters::private_volumes,
    settings::{
        folder_view_file::tests::{file, folder, isolated, saved, views, write_file},
        lock_saves,
    },
};

const DOWNLOADS: (&str, i32) = ("/home/me/Downloads", 96);
const PICTURES: (&str, i32) = ("/home/me/Pictures", 128);

fn settled<T>(pending: impl Future<Output = T>) -> T {
    writer::settle();
    match pin!(pending)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(ready) => ready,
        Poll::Pending => panic!("writer settled with no result"),
    }
}

fn written(store: &FolderViewStore, exit: bool) -> Written {
    let Ok(write) = store.begin_write(exit) else {
        panic!("saving is off");
    };
    settled(write.finished())
}

#[test]
fn write_in_flight_adopt_merge_busy_and_unreadable_lifecycle() {
    let dl = folder(DOWNLOADS.0, DOWNLOADS.1, 1);
    let before = format!("{dl}{}", folder(PICTURES.0, PICTURES.1, 2));
    isolated(
        "settings::folder_view_store::tests::write_in_flight_adopt_merge_busy_and_unreadable_lifecycle",
        Some(&before),
        || {
            let mut store = FolderViewStore::load();
            assert!(
                store.load_failure().is_none()
                    && !store.views().has_unsaved()
                    && settled(FolderViewStore::reread()).is_none()
            );

            // Change during in-flight write stays owed after finish_write.
            assert!(store.views_mut().prune_default_icons_size(PICTURES.1));
            let Ok(write) = store.begin_write(false) else {
                panic!("saving is off");
            };
            assert!(store.views_mut().prune_default_icons_size(DOWNLOADS.1));
            let Written::Saved {
                merged: None,
                write,
            } = settled(write.finished())
            else {
                panic!("expected clean write");
            };
            assert!(saved().same_views(&views(&dl)) && store.views().has_unsaved());
            store.finish_write(write);
            assert!(store.views().has_unsaved());

            // Lock produces Written::Busy without clobbering disk; retrying succeeds.
            let lock = lock_saves(&folder_views_path(), Duration::ZERO).expect("ok");
            assert!(matches!(written(&store, false), Written::Busy) && store.views().has_unsaved());
            drop(lock);
            let Written::Saved { write, .. } = written(&store, false) else {
                panic!("expected retry");
            };
            store.finish_write(write);
            assert!(saved().is_empty() && !store.views().has_unsaved());

            // Reread + adopt merges concurrent disk edits under local unsaved edits.
            write_file(&before);
            let mut store = FolderViewStore::load();
            assert!(store.views_mut().prune_default_icons_size(PICTURES.1));
            let music = folder("/home/me/Music", 64, 3);
            let elsewhere = format!("{dl}{}{music}", folder(PICTURES.0, 256, 4));
            write_file(&elsewhere);
            let reread = settled(FolderViewStore::reread()).expect("ok");
            assert!(
                store.adopt(reread)
                    && store.views().same_views(&views(&format!("{dl}{music}")))
                    && store.views().has_unsaved()
            );
            assert!(!store.adopt(views(&elsewhere)));

            // Write merges concurrent additions back via `merged`.
            let videos = folder("/home/me/Videos", 64, 5);
            write_file(&format!("{before}{videos}"));
            let Written::Saved {
                merged: Some(merged),
                write,
            } = written(&store, false)
            else {
                panic!("expected merged values");
            };
            assert!(store.adopt(merged));
            store.finish_write(write);
            let final_expected = views(&format!("{dl}{videos}"));
            assert!(
                store.views().same_views(&final_expected)
                    && saved().same_views(&final_expected)
                    && !store.views().has_unsaved()
            );

            // Unreadable file at startup is never overwritten.
            write_file("folder = [");
            let mut bad = FolderViewStore::load();
            assert_eq!(
                bad.load_failure().map(io::Error::kind),
                Some(io::ErrorKind::InvalidData)
            );
            assert!(!bad.views_mut().clear());
            let Err(UnreadableAtStartup { path, error }) = bad.begin_write(true) else {
                panic!("must refuse write over unreadable file");
            };
            assert!(path == folder_views_path() && error.kind() == io::ErrorKind::InvalidData);
            writer::settle();
            assert_eq!(file().as_deref(), Some("folder = ["));
        },
    );
}

fn save(store: &mut FolderViewStore) {
    let Written::Saved { write, .. } = written(store, false) else {
        panic!("the write did not reach the file");
    };
    store.finish_write(write);
    writer::settle();
}

fn locks_and_unlocks(store: &mut FolderViewStore, root: &Path, on_volume: &dyn Fn() -> String) {
    // Locked: nothing of the volume stays in memory, and its file keeps everything.
    assert!(store.detach_volume(root) && !store.detach_volume(root));
    let left = store.views().to_toml().expect("ok");
    assert!(
        !left.contains("kept-") && !store.views().has_unsaved(),
        "{left}"
    );
    assert!(on_volume().contains("kept-photos"));

    // Unlocked again.
    let read = settled(FolderViewStore::read_volume(root.to_path_buf()));
    let keyed = VolumeRoot {
        path: root.to_path_buf(),
        uuid: Some("ABCD-1234".to_owned()),
    };
    assert!(store.attach_volume(keyed, read));
    let back = store.views().to_toml().expect("ok");
    assert!(
        back.contains("kept-photos") && back.contains("kept-scans"),
        "{back}"
    );
    assert!(!store.views().has_unsaved(), "nothing to move this time");

    // A change to one of its folders is written to the volume only.
    assert!(store.views_mut().prune_default_icons_size(128));
    save(store);
    assert!(!on_volume().contains("kept-photos") && on_volume().contains("kept-scans"));
    assert!(!file().expect("ok").contains("kept-"));
}

#[test]
fn a_private_volumes_folders_are_saved_on_the_volume_and_forgotten_with_it() {
    let volume = tempfile::tempdir().expect("ok");
    let photos = volume.path().join("kept-photos");
    let photos = photos.to_str().expect("ok");
    let on_drive =
        "[[folder]]\nvolume = \"ABCD-1234\"\npath = \"kept-scans\"\nicons_size = 96\nused = 3\n\n";
    // From before the volume kept its own: the system disk's file names its folders.
    let before = format!(
        "{}{}{on_drive}",
        folder(DOWNLOADS.0, DOWNLOADS.1, 1),
        folder(photos, 128, 2)
    );
    let root = volume.path().to_path_buf();
    let on_volume = || {
        let name = format!(".strata-{}", rustix::process::geteuid().as_raw());
        std::fs::read_to_string(root.join(name).join("folder-views.toml")).unwrap_or_default()
    };
    isolated(
        "settings::folder_view_store::tests::a_private_volumes_folders_are_saved_on_the_volume_and_forgotten_with_it",
        Some(&before),
        || {
            let _declared = private_volumes::declare_for_test(&root);
            let mut store = FolderViewStore::load();
            let read = settled(FolderViewStore::read_volume(root.clone()));
            assert!(read.is_none(), "the volume has no file yet");
            let unkeyed = VolumeRoot {
                path: root.clone(),
                uuid: None,
            };
            assert!(!store.attach_volume(unkeyed, read) && store.views().has_unsaved());
            save(&mut store);
            let system = file().expect("ok");
            assert!(
                !system.contains("kept-photos") && system.contains(DOWNLOADS.0),
                "{system}"
            );
            assert!(on_volume().contains("kept-photos") && !on_volume().contains(DOWNLOADS.0));

            // GIO lists the drive later: the folders under its key move as well.
            let listed = [RemovableRoot {
                uuid: "ABCD-1234".to_owned(),
                path: root.clone(),
            }];
            assert_eq!(store.learn_removable(&listed), std::slice::from_ref(&root));
            assert!(store.learn_removable(&listed).is_empty());
            save(&mut store);
            assert!(!file().expect("ok").contains("kept-scans"));
            assert!(on_volume().contains("kept-scans") && on_volume().contains("kept-photos"));

            // What another process saved to the system disk's file leaves the volume's alone.
            assert!(store.adopt(views(&folder(PICTURES.0, PICTURES.1, 9))));
            let merged = store.views().to_toml().expect("ok");
            assert!(
                merged.contains("kept-photos") && merged.contains(PICTURES.0),
                "{merged}"
            );

            locks_and_unlocks(&mut store, &root, &on_volume);
        },
    );
}
