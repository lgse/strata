// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    io,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use super::*;
use crate::settings::{
    folder_view_file::tests::{file, folder, isolated, saved, views, write_file},
    lock_saves,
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
