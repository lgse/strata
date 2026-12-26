// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use strata_core::{model::Location, trusted_command, util::ui_thread};
use strata_desktop::services::rollback_path;

use super::{
    process_start_time, remove_unless_replaced, restart_waiter, restart_with,
    schedule_rollback_cleanup_with,
};
use crate::{
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, held, in_own_process},
};

const MODULE: &str = "settings_dialog::updates::restart::tests";

fn write_script(path: &Path, value: &str, exit_code: i32) {
    fs::write(
        path,
        format!(
            "#!/bin/sh\nprintf '{value}' > \"$(dirname -- \"$0\")/result\"\nexit {exit_code}\n"
        ),
    )
    .expect("executable fixture");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("executable mode");
}

/// The binary's directory in an install under `root`, and the bundled plugins an update put
/// beside it.
fn updated_install(root: &Path) -> (PathBuf, PathBuf) {
    let bin = root.join("bin");
    let plugins = root.join("share/strata/plugins");
    fs::create_dir_all(&bin).expect("binary directory");
    fs::create_dir_all(plugins.join("strata.git-status")).expect("plugin directory");
    fs::write(plugins.join("strata.git-status/init.luau"), "-- updated").expect("plugin file");
    (bin, plugins)
}

fn kill_process(pid: u32) {
    if let Ok(mut cmd) = trusted_command::command("kill") {
        let _ = cmd.args(["-9", &pid.to_string()]).status();
    }
}

fn process_alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .map(|state| state != "Z")
        })
        .unwrap_or(false)
}

fn spawn_delayed_waiter(
    record: &Arc<Mutex<Vec<(std::thread::ThreadId, u32)>>>,
    release: &AtomicBool,
) -> Option<std::process::Child> {
    ui_thread::assert_off();
    let deadline = Instant::now() + PATIENCE;
    while !release.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    let waiter = trusted_command::command("sleep")
        .expect("sleep")
        .arg("30")
        .spawn()
        .expect("waiter");
    record
        .lock()
        .unwrap()
        .push((std::thread::current().id(), waiter.id()));
    Some(waiter)
}

#[test]
fn restart_waiter_recovers_early_failure_preserves_success_and_guards_pid_reuse() {
    for (exit_code, grace, expected, backup_remains) in [
        (1, "20", "restored", false),
        (0, "20", "updated", true),
        (1, "0", "updated", true),
    ] {
        let dir = tempfile::Builder::new()
            .prefix("strata restart ")
            .tempdir()
            .unwrap();
        let (bin, plugins) = updated_install(dir.path());
        let (binary, rollback, marker) =
            (bin.join("strata"), rollback_path(&bin), bin.join("result"));
        write_script(&binary, "updated", exit_code);
        write_script(&rollback, "restored", 0);

        let cmd = restart_waiter(&binary, u32::MAX).unwrap();
        let mut args: Vec<_> = cmd.get_args().map(std::ffi::OsStr::to_os_string).collect();
        *args.last_mut().unwrap() = grace.into();
        let status = std::process::Command::new(cmd.get_program())
            .args(args)
            .status()
            .unwrap();
        assert_eq!(status.success(), exit_code == 0 || !backup_remains);
        assert_eq!(fs::read_to_string(marker).unwrap(), expected);
        assert_eq!(rollback.exists(), backup_remains);
        assert_eq!(
            plugins.exists(),
            backup_remains,
            "the plugins a failed release installed go with its binary"
        );
        if !backup_remains {
            assert!(fs::read_to_string(binary).unwrap().contains("restored"));
        }
    }

    // PID-reuse guard: live parent PID with mismatched start time breaks out of the wait loop.
    let dir = tempfile::tempdir().unwrap();
    let (bin, _plugins) = updated_install(dir.path());
    let (binary, marker) = (bin.join("strata"), bin.join("result"));
    write_script(&binary, "reused", 0);
    let self_pid = std::process::id();
    let real_start = process_start_time(self_pid).unwrap();
    assert!(!real_start.is_empty());

    let cmd = restart_waiter(&binary, self_pid).unwrap();
    let mut args: Vec<_> = cmd.get_args().map(std::ffi::OsStr::to_os_string).collect();
    assert_eq!(args[6], real_start.as_str());
    args[6] = "0".into();
    assert!(
        std::process::Command::new(cmd.get_program())
            .args(args)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(fs::read_to_string(marker).unwrap(), "reused");
}

#[test]
fn rollback_cleanup_removes_only_the_preserved_copy_off_ui_thread_and_skips_symlinks() {
    in_own_process(
        &format!(
            "{MODULE}::rollback_cleanup_removes_only_the_preserved_copy_off_ui_thread_and_skips_symlinks"
        ),
        &[],
        || {
            let _ui = UiThread::claim().expect("UI thread");
            let ctx = glib::MainContext::default();
            let settle = |what: &str, until: &dyn Fn() -> bool| {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !until() {
                    assert!(Instant::now() < deadline, "{what}");
                    ctx.iteration(false);
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            let run_cleanup = |path: std::path::PathBuf, retention: Duration| {
                let steps = Arc::new(Mutex::new(Vec::new()));
                let (loc, rem) = (Arc::clone(&steps), Arc::clone(&steps));
                schedule_rollback_cleanup_with(
                    move || {
                        loc.lock().unwrap().push(ui_thread::is_current());
                        Some(path)
                    },
                    retention,
                    move |rb, preserved| {
                        rem.lock().unwrap().push(ui_thread::is_current());
                        remove_unless_replaced(rb, preserved);
                    },
                );
                steps
            };

            for replaced_later in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let rollback = rollback_path(dir.path());
                fs::write(&rollback, "previous").unwrap();
                let steps = run_cleanup(rollback.clone(), Duration::from_millis(300));
                settle("locate", &|| !steps.lock().unwrap().is_empty());
                assert_eq!(*steps.lock().unwrap(), [false]);

                if replaced_later {
                    let t0 = Instant::now();
                    settle("record", &|| t0.elapsed() > Duration::from_millis(100));
                    let staged = dir.path().join("staged");
                    fs::write(&staged, "newer").unwrap();
                    fs::rename(&staged, &rollback).unwrap();
                    settle("identity check", &|| steps.lock().unwrap().len() == 2);
                    assert_eq!(fs::read_to_string(&rollback).unwrap(), "newer");
                } else {
                    settle("removed", &|| !rollback.exists());
                }
                settle("identity check", &|| steps.lock().unwrap().len() == 2);
                assert_eq!(*steps.lock().unwrap(), [false, false]);
            }

            // Symlink at the rollback path is never unlinked or followed.
            let dir = tempfile::tempdir().unwrap();
            let (target, rollback) = (dir.path().join("unrelated"), rollback_path(dir.path()));
            fs::write(&target, "keep").unwrap();
            std::os::unix::fs::symlink(&target, &rollback).unwrap();
            let steps = run_cleanup(rollback.clone(), Duration::from_millis(100));
            settle("symlink locate", &|| !steps.lock().unwrap().is_empty());
            let t0 = Instant::now();
            settle("retention", &|| t0.elapsed() > Duration::from_millis(250));
            assert_eq!(*steps.lock().unwrap(), [false]);
            assert!(rollback.symlink_metadata().is_ok());
            assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        },
    );
}

#[test]
fn restart_runs_off_ui_thread_deduplicates_and_reaps_waiter_when_refused_or_closed() {
    in_own_process(
        &format!(
            "{MODULE}::restart_runs_off_ui_thread_deduplicates_and_reaps_waiter_when_refused_or_closed"
        ),
        &[],
        || {
            let ui_id = std::thread::current().id();
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();

            // 1. Failed waiter spawn leaves windows open and resets in-flight guard.
            let mut host = Offscreen::new(ui, startup::load_settings());
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .with_column_entries(0, |es| es.iter().any(|e| e.display_name == "todo.txt"))
                    .unwrap_or(false)
            }));
            let failed_runs = Arc::new(AtomicUsize::new(0));
            let fc = Arc::clone(&failed_runs);
            let mut accepted = false;
            host.runtime().update(|app, _| {
                accepted = restart_with(app, move || {
                    ui_thread::assert_off();
                    fc.fetch_add(1, Ordering::SeqCst);
                    None
                });
            });
            assert!(accepted);
            assert!(host.run_until(PATIENCE, |_| failed_runs.load(Ordering::SeqCst) == 1));
            while host.turn() {}
            assert!(!shell::close_requested(host.app()));

            // 2. Close guard becoming active mid-spawn kills & reaps the waiter.
            let blocked = Arc::new(Mutex::new(Vec::new()));
            let release = Arc::new(AtomicBool::new(false));
            let (br, rel) = (Arc::clone(&blocked), Arc::clone(&release));
            host.runtime().update(|app, _| {
                assert!(restart_with(app, move || spawn_delayed_waiter(&br, &rel)));
                held::busy(&app.browser, "todo.txt");
            });
            release.store(true, Ordering::Release);
            assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
            let blocked_pid = blocked.lock().unwrap()[0].1;
            assert!(host.run_until(PATIENCE, |_| !process_alive(blocked_pid)));
            assert!(!shell::close_requested(host.app()));

            // 3. Dropping the requesting window mid-spawn kills & reaps the waiter.
            drop(host);
            let mut closing = Offscreen::new(ui, startup::load_settings());
            while closing.turn() {}
            let closed = Arc::new(Mutex::new(Vec::new()));
            let release = Arc::new(AtomicBool::new(false));
            let (cr, rel) = (Arc::clone(&closed), Arc::clone(&release));
            closing.runtime().update(|app, _| {
                assert!(restart_with(app, move || spawn_delayed_waiter(&cr, &rel)));
            });
            drop(closing);
            release.store(true, Ordering::Release);
            let ctx = glib::MainContext::default();
            let deadline = Instant::now() + PATIENCE;
            while closed.lock().unwrap().is_empty() || process_alive(closed.lock().unwrap()[0].1) {
                assert!(
                    Instant::now() < deadline,
                    "waiter must be killed when window closes mid-spawn"
                );
                if !ctx.iteration(false) {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }

            // 4. Allowed restart runs off UI thread, deduplicates, closes siblings, and keeps waiter alive.
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            while first.turn() {}
            while second.turn() {}
            let entered = Arc::new(AtomicUsize::new(0));
            let started = Arc::new(Mutex::new(Vec::new()));
            let release = Arc::new(AtomicBool::new(false));
            let mut results = Vec::new();
            first.runtime().update(|app, _| {
                for _ in 0..2 {
                    let (en, rec, rel) = (
                        Arc::clone(&entered),
                        Arc::clone(&started),
                        Arc::clone(&release),
                    );
                    results.push(restart_with(app, move || {
                        en.fetch_add(1, Ordering::SeqCst);
                        spawn_delayed_waiter(&rec, &rel)
                    }));
                }
            });
            release.store(true, Ordering::Release);
            assert_eq!(results, [true, false]);
            assert!(first.run_until(PATIENCE, |h| shell::close_requested(h.app())));
            assert!(second.run_until(PATIENCE, |h| shell::close_requested(h.app())));
            let started = started.lock().unwrap().clone();
            assert_eq!((entered.load(Ordering::SeqCst), started.len()), (1, 1));
            assert_ne!(started[0].0, ui_id);
            assert!(process_alive(started[0].1));
            kill_process(started[0].1);
        },
    );
}
