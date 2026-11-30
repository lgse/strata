// SPDX-License-Identifier: MIT

use strata_preview::sandbox::browser;

use crate::{
    host::offscreen::Offscreen,
    shell,
    thumbnails::{pool_counts, tests::RenderGate},
};

const MODULE: &str = "shell::preferences::tests";

fn write_settings(contents: &str) {
    let file = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(file.parent().expect("settings dir")).expect("create settings dir");
    std::fs::write(file, contents).expect("write settings");
}

#[test]
fn follow_another_window_propagates_thumbnail_workers_and_wakes_queued_renders() {
    crate::test_support::in_own_process(
        &format!(
            "{MODULE}::follow_another_window_propagates_thumbnail_workers_and_wakes_queued_renders"
        ),
        &[],
        || {
            write_settings("thumbnail_workers = 1\n");
            let ui = crate::startup::UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, crate::startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            assert_eq!(browser::worker_limit(), 1);

            let gate = RenderGate::new();
            gate.submit_images(3);
            assert!(
                gate.drive_until(|| gate.started() == 1 && pool_counts() == (0, 0, 2, 1)),
                "one render running and two queued at limit 1; started={}, pool={:?}",
                gate.started(),
                pool_counts()
            );

            // Simulate another window updating shared preferences without directly calling
            // thumbnails::set_worker_limit in this window.
            first.runtime().update(|app, _| {
                shell::saved(app).change(|prefs| prefs.thumbnail_workers = 3);
            });
            assert_eq!(browser::worker_limit(), 1);
            assert_eq!(gate.started(), 1);

            let mut followed = false;
            second.runtime().update(|app, tx| {
                followed = shell::follow_another_window(app, tx);
            });
            assert!(followed, "sibling window followed shared settings change");
            assert_eq!(
                browser::worker_limit(),
                3,
                "follow_another_window applied saved.thumbnail_workers"
            );
            assert!(
                gate.drive_until(|| gate.started() == 3 && pool_counts() == (0, 0, 0, 3)),
                "queued renders woke immediately on follow; started={}, pool={:?}",
                gate.started(),
                pool_counts()
            );
            assert_eq!(
                gate.finished(),
                0,
                "queued renders woke while the first render remained blocked"
            );

            // Lowering thumbnail_workers in the other window also propagates on follow.
            first.runtime().update(|app, _| {
                shell::saved(app).change(|prefs| prefs.thumbnail_workers = 2);
            });
            second.runtime().update(|app, tx| {
                assert!(shell::follow_another_window(app, tx));
            });
            assert_eq!(browser::worker_limit(), 2);

            assert!(
                gate.drain(3),
                "all renders complete cleanly; finished={}, pool={:?}",
                gate.finished(),
                pool_counts()
            );
        },
    );
}
