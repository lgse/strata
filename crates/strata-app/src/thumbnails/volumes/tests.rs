// SPDX-License-Identifier: MIT

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use strata_components::thumbnails::State;
use strata_core::model::Location;
use strata_fs::adapters::private_volumes;
use strata_preview::sandbox::browser::Thumbnail;

use crate::{
    test_support::{PATIENCE, view::hosted_in},
    thumbnails::{
        install_test_png_render, persist,
        tests::{encode_png, pngs_in},
    },
};

#[test]
fn a_private_volumes_thumbnail_is_saved_on_the_volume_and_leaves_memory_when_it_locks() {
    hosted_in(
        "thumbnails::volumes::tests",
        "icons",
        "a_private_volumes_thumbnail_is_saved_on_the_volume_and_leaves_memory_when_it_locks",
        |mut host| {
            let renders = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&renders);
            let png = encode_png(48, 32);
            let _render = install_test_png_render(move |_, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(Thumbnail {
                    png: png.clone(),
                    metadata: None,
                })
            });
            let volume = tempfile::tempdir().unwrap();
            let file = volume.path().join("photo.png");
            std::fs::write(&file, b"raw").unwrap();
            let on_volume = volume
                .path()
                .join(format!(".strata-{}", rustix::process::geteuid().as_raw()))
                .join("thumbnails/large");
            let on_system_disk =
                PathBuf::from(std::env::var_os("XDG_CACHE_HOME").unwrap()).join("thumbnails/large");

            let unlocked = private_volumes::declare_for_test(volume.path());
            let location = Location::local(&file);
            host.app().open(Location::local(volume.path()));
            let ready = |app: &crate::App| {
                crate::shell::known_id(app, &location)
                    .and_then(|id| app.icons.single.pane.thumbnail_of(id))
                    .is_some_and(|key| {
                        matches!(
                            crate::shell::thumbnails(app).state(key),
                            State::Ready { .. }
                        )
                    })
            };
            assert!(host.run_until(PATIENCE, |h| ready(h.app())));
            assert!(persist::wait_idle(PATIENCE));
            assert_eq!((pngs_in(&on_volume), pngs_in(&on_system_disk)), (1, 0));
            assert_eq!(renders.load(Ordering::SeqCst), 1);

            // Locked: the pixels are gone, so the picture has to be made again to be shown.
            drop(unlocked);
            assert!(host.run_until(PATIENCE, |h| {
                renders.load(Ordering::SeqCst) == 2 && ready(h.app())
            }));
        },
    );
}
