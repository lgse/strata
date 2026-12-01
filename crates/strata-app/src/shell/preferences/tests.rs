// SPDX-License-Identifier: MIT

use strata_preview::sandbox::browser;

use crate::{
    host::offscreen::Offscreen,
    shell,
    thumbnails::{pool_counts, tests::RenderGate},
};

#[test]
fn follow_another_window_propagates_thumbnail_workers_and_wakes_queued_renders() {
    crate::test_support::in_own_process(
        "shell::preferences::tests::follow_another_window_propagates_thumbnail_workers_and_wakes_queued_renders",
        &[],
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("dir")).expect("mkdir");
            std::fs::write(file, "thumbnail_workers = 1\n").expect("settings");

            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let mut first = Offscreen::new(ui, crate::startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            assert_eq!(browser::worker_limit(), 1);

            let gate = RenderGate::new();
            gate.submit_images(3);
            assert!(gate.drive_until(|| gate.started() == 1 && pool_counts() == (0, 0, 2, 1)));

            first.runtime().update(|app, _| {
                shell::saved(app).change(|p| p.thumbnail_workers = 3);
            });
            assert_eq!((browser::worker_limit(), gate.started()), (1, 1));

            let mut followed = false;
            second
                .runtime()
                .update(|app, tx| followed = shell::follow_another_window(app, tx));
            assert!(followed);
            assert_eq!(browser::worker_limit(), 3);
            assert!(gate.drive_until(|| gate.started() == 3 && pool_counts() == (0, 0, 0, 3)));
            assert_eq!(gate.finished(), 0);

            first.runtime().update(|app, _| {
                shell::saved(app).change(|p| p.thumbnail_workers = 2);
            });
            second
                .runtime()
                .update(|app, tx| assert!(shell::follow_another_window(app, tx)));
            assert_eq!(browser::worker_limit(), 2);
            assert!(gate.drain(3));
        },
    );
}
