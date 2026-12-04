// SPDX-License-Identifier: MIT

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use rune::{Key, KeyEvent, Mods};
use strata_core::{model::Location, storage::config_directory};
use strata_fs::services::{InvocationSource, JobRequest};

use super::{Refusal, refusal};
use crate::{
    App, custom_actions, error_dialog,
    host::offscreen::Offscreen,
    shell::{self, tabs},
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, held, in_own_process, send_key},
    transfer,
};

fn listed(host: &mut Offscreen, folder: &Path) {
    host.app().open(Location::local(folder));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .with_column_entries(0, |es| es.iter().any(|e| e.display_name == "todo.txt"))
            .unwrap_or(false)
    }));
}

fn running(app: &App) -> usize {
    custom_actions::job_service(app).map_or(0, |j| j.running_count())
}

fn start_waiting_job(host: &mut Offscreen, folder: &Path) {
    listed(host, folder);
    host.runtime().update(|a, _| {
        custom_actions::shared_registry(a);
    });
    let actions = |a: &App| {
        a.custom_actions
            .catalog()
            .map_or_else(Vec::new, |c| c.actions().to_vec())
    };
    assert!(host.run_until(PATIENCE, |h| actions(h.app()).len() == 1));
    let (target, parent) = (folder.join("todo.txt"), folder.to_owned());
    let mut started = false;
    host.runtime().update(|a, _| {
        let req = JobRequest {
            action: actions(a)[0].clone(),
            inputs: vec![target],
            parent,
            source: InvocationSource::Selection,
        };
        started = custom_actions::shared_jobs(a).enqueue(req).is_ok();
    });
    assert!(started && host.run_until(PATIENCE, |h| running(h.app()) == 1));
}

fn cancel_jobs(host: &mut Offscreen) {
    host.runtime().update(|a, _| {
        let jobs = custom_actions::shared_jobs(a);
        for j in jobs.snapshot() {
            jobs.cancel(j.id);
        }
    });
}

#[test]
fn close_and_restart_guards_for_jobs_operations_and_multi_window_siblings() {
    in_own_process(
        "shell::close_guard::tests::close_and_restart_guards_for_jobs_operations_and_multi_window_siblings",
        &[],
        || {
            let dir = config_directory().join("actions").join("wait");
            std::fs::create_dir_all(&dir).expect("action dir");
            std::fs::write(
                dir.join("action.toml"),
                "schema_version = 1\nid = \"wait\"\nname = \"Wait\"\nmenu = \"top\"\n[when]\nkinds = [\"file\", \"folder\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sleep\"\nargs = [\"30\"]\n",
            )
            .expect("action");
            let folder = fixture();
            let src = folder.path().join("todo.txt");
            let dest = folder.path().join("dest");
            std::fs::create_dir(&dest).expect("dest");

            let ui = UiThread::claim().expect("ui");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            listed(&mut first, folder.path());
            listed(&mut second, folder.path());

            // 1) Running job refuses only last window close and outlives originating window.
            assert_eq!(
                [refusal(first.app(), false), refusal(first.app(), true)],
                [None, None]
            );
            start_waiting_job(&mut first, folder.path());
            assert_eq!(
                [refusal(first.app(), false), refusal(first.app(), true)],
                [None, Some(Refusal::Jobs)]
            );
            assert_eq!(running(second.app()), 1);
            drop(first);
            while second.turn() {}
            assert_eq!(
                (running(second.app()), refusal(second.app(), true)),
                (1, Some(Refusal::Jobs))
            );
            cancel_jobs(&mut second);
            assert!(second.run_until(PATIENCE, |h| refusal(h.app(), true).is_none()));

            // 2) Preparing transfer on a sibling's parked tab blocks restart until finished.
            let mut first = Offscreen::new(ui, shell::share_settings(second.app()));
            listed(&mut first, folder.path());
            assert_eq!(super::application_refusal(first.app()), None);
            let (s_loc, d_loc, p) = (
                Location::local(&src),
                Location::local(&dest),
                folder.path().to_path_buf(),
            );
            second.runtime().update(move |a, tx| {
                transfer::start_drop_transfer(a, d_loc, vec![s_loc], false);
                assert!(tabs::is_busy(a, tabs::shown_tab(a)));
                tabs::open(a, Some(Location::local(&p)), 1, tx);
            });
            assert_eq!(
                super::application_refusal(first.app()),
                Some(Refusal::Operations)
            );
            assert!(second.run_until(PATIENCE, |_| dest.join("todo.txt").exists()));
            assert!(second.run_until(PATIENCE, |_| {
                super::application_refusal(first.app()).is_none()
            }));

            // 3) File op refuses every close & restart; background job refuses restart; then restart fires once.
            let spawns = Arc::new(AtomicUsize::new(0));
            let try_restart = |h: &mut Offscreen, sp: &Arc<AtomicUsize>| {
                let s = Arc::clone(sp);
                let mut ok = false;
                h.runtime().update(|a, tx| {
                    ok = shell::restart_application(a, tx, move || {
                        s.fetch_add(1, Ordering::SeqCst);
                        true
                    });
                });
                ok
            };

            let busy_tab = tabs::shown_tab(second.app());
            second
                .runtime()
                .update(|a, _| held::busy(&a.browser, "todo.txt"));
            assert_eq!(
                [refusal(second.app(), false), refusal(second.app(), true)],
                [Some(Refusal::Operations), Some(Refusal::Operations)]
            );
            let p = folder.path().to_path_buf();
            second.runtime().update(move |a, tx| {
                tabs::open(a, Some(Location::local(&p)), 1, tx);
            });
            assert_ne!(tabs::shown_tab(second.app()), busy_tab);

            assert!(!try_restart(&mut first, &spawns) && spawns.load(Ordering::SeqCst) == 0);
            assert!(!shell::close_requested(first.app()) && !shell::close_requested(second.app()));
            assert!(
                error_dialog::shown_details(first.app())
                    .is_some_and(|(_, _, t, _, _)| t.contains("File operations"))
            );
            while first.turn() {}
            send_key(
                &mut first,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while first.turn() {}
            assert_eq!(error_dialog::shown_details(first.app()), None);

            drop(second);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            start_waiting_job(&mut second, folder.path());
            assert!(!try_restart(&mut first, &spawns) && spawns.load(Ordering::SeqCst) == 0);
            assert!(
                error_dialog::shown_details(first.app())
                    .is_some_and(|(_, _, t, _, _)| t.contains("Background jobs"))
            );

            cancel_jobs(&mut second);
            assert!(second.run_until(PATIENCE, |h| super::application_refusal(h.app()).is_none()));
            assert!(try_restart(&mut first, &spawns) && spawns.load(Ordering::SeqCst) == 1);
            assert!(shell::close_requested(first.app()));
            assert!(second.run_until(PATIENCE, |h| shell::close_requested(h.app())));
            assert!(!try_restart(&mut first, &spawns) && spawns.load(Ordering::SeqCst) == 1);
        },
    );
}
