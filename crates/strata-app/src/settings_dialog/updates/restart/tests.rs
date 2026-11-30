// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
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

fn kill_process(pid: u32) {
    if let Ok(mut command) = trusted_command::command("kill") {
        let _ = command.args(["-9", &pid.to_string()]).status();
    }
}

fn process_alive(pid: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    // A zombie ('Z') has already exited; only non-zombie processes are still running.
    stat.rsplit_once(") ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .is_some_and(|state| state != "Z")
}

#[test]
fn restart_waiter_recovers_early_failure_but_preserves_success_and_late_failure() {
    for (exit_code, grace, expected, backup_remains) in [
        (1, "20", "restored", false),
        (0, "20", "updated", true),
        (1, "0", "updated", true),
    ] {
        let directory = tempfile::Builder::new()
            .prefix("strata restart ")
            .tempdir()
            .expect("restart fixture");
        let binary = directory.path().join("strata");
        let rollback = rollback_path(directory.path());
        let marker = directory.path().join("result");
        write_script(&binary, "updated", exit_code);
        write_script(&rollback, "restored", 0);

        let command = restart_waiter(&binary, u32::MAX).expect("restart command");
        let mut arguments: Vec<_> = command
            .get_args()
            .map(std::ffi::OsStr::to_os_string)
            .collect();
        *arguments.last_mut().expect("grace period") = grace.into();
        let status = std::process::Command::new(command.get_program())
            .args(arguments)
            .status()
            .expect("run restart waiter");
        assert_eq!(status.success(), exit_code == 0 || !backup_remains);
        assert_eq!(
            fs::read_to_string(marker).expect("launched executable"),
            expected
        );
        assert_eq!(rollback.exists(), backup_remains);
        if !backup_remains {
            assert!(
                fs::read_to_string(binary)
                    .expect("restored binary")
                    .contains("restored")
            );
        }
    }

    // PID-reuse guard: a live parent PID with a mismatched start time breaks out of the wait loop.
    let directory = tempfile::tempdir().expect("pid reuse fixture");
    let binary = directory.path().join("strata");
    let marker = directory.path().join("result");
    write_script(&binary, "reused", 0);
    let self_pid = std::process::id();
    let real_start_time = process_start_time(self_pid).expect("current process start time");
    assert!(!real_start_time.is_empty());

    let command = restart_waiter(&binary, self_pid).expect("restart command for live pid");
    let mut arguments: Vec<_> = command
        .get_args()
        .map(std::ffi::OsStr::to_os_string)
        .collect();
    // args: ["-c", script, "strata-restart", pid, exe, sleep, born, rollback, date, mv, grace]
    assert_eq!(arguments[6], real_start_time.as_str());
    arguments[6] = "0".into();
    let status = std::process::Command::new(command.get_program())
        .args(arguments)
        .status()
        .expect("run waiter with mismatched start time");
    assert!(status.success());
    assert_eq!(fs::read_to_string(marker).expect("reused result"), "reused");
}

#[test]
fn rollback_cleanup_removes_only_the_preserved_copy_and_off_the_ui_thread() {
    in_own_process(
        &format!(
            "{MODULE}::rollback_cleanup_removes_only_the_preserved_copy_and_off_the_ui_thread"
        ),
        &[],
        || {
            let _ui = UiThread::claim().expect("the UI thread");
            let context = glib::MainContext::default();
            let settle_until = |what: &str, until: &dyn Fn() -> bool| {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !until() {
                    assert!(Instant::now() < deadline, "{what}");
                    context.iteration(false);
                    std::thread::sleep(Duration::from_millis(2));
                }
            };

            for replaced_later in [false, true] {
                let directory = tempfile::tempdir().expect("install fixture");
                let rollback = rollback_path(directory.path());
                fs::write(&rollback, "previous").expect("preserved previous version");
                let steps_on_ui_thread = Arc::new(Mutex::new(Vec::new()));
                let (located, removing, path) = (
                    Arc::clone(&steps_on_ui_thread),
                    Arc::clone(&steps_on_ui_thread),
                    rollback.clone(),
                );
                schedule_rollback_cleanup_with(
                    move || {
                        let on_ui_thread = ui_thread::is_current();
                        located.lock().expect("steps").push(on_ui_thread);
                        Some(path)
                    },
                    Duration::from_millis(300),
                    move |rollback, preserved| {
                        let on_ui_thread = ui_thread::is_current();
                        removing.lock().expect("steps").push(on_ui_thread);
                        remove_unless_replaced(rollback, preserved);
                    },
                );
                let steps = || steps_on_ui_thread.lock().expect("steps").clone();
                settle_until("the rollback copy is located", &|| !steps().is_empty());
                assert_eq!(steps(), [false], "the start-up check runs on a worker");
                if replaced_later {
                    let checked = Instant::now();
                    settle_until("the preserved copy is recorded", &|| {
                        checked.elapsed() > Duration::from_millis(100)
                    });
                    let staged = directory.path().join("staged");
                    fs::write(&staged, "newer").expect("a later install's rollback copy");
                    fs::rename(&staged, &rollback).expect("replace the preserved copy");
                    settle_until("the retention passes", &|| {
                        checked.elapsed() > Duration::from_millis(900)
                    });
                    assert_eq!(
                        fs::read_to_string(&rollback).expect("later rollback copy"),
                        "newer",
                        "a later install's rollback copy is kept"
                    );
                } else {
                    settle_until("the preserved copy is removed", &|| !rollback.exists());
                }
                settle_until("the identity check runs", &|| steps().len() == 2);
                assert_eq!(
                    steps(),
                    [false, false],
                    "the identity check and unlink run on a worker"
                );
            }

            // A symlink at the rollback path is never unlinked or followed.
            let directory = tempfile::tempdir().expect("symlink fixture");
            let target = directory.path().join("unrelated");
            fs::write(&target, "keep").expect("target");
            let rollback = rollback_path(directory.path());
            std::os::unix::fs::symlink(&target, &rollback).expect("rollback symlink");
            let steps = Arc::new(Mutex::new(Vec::new()));
            let (located, removing, path) =
                (Arc::clone(&steps), Arc::clone(&steps), rollback.clone());
            schedule_rollback_cleanup_with(
                move || {
                    located.lock().expect("steps").push(ui_thread::is_current());
                    Some(path)
                },
                Duration::from_millis(100),
                move |rollback, preserved| {
                    removing
                        .lock()
                        .expect("steps")
                        .push(ui_thread::is_current());
                    remove_unless_replaced(rollback, preserved);
                },
            );
            settle_until("symlink locate runs", &|| {
                !steps.lock().expect("steps").is_empty()
            });
            let waited = Instant::now();
            settle_until("retention elapses", &|| {
                waited.elapsed() > Duration::from_millis(250)
            });
            assert_eq!(*steps.lock().expect("steps"), [false]);
            assert!(rollback.symlink_metadata().is_ok());
            assert_eq!(fs::read_to_string(&target).expect("target intact"), "keep");
        },
    );
}

#[test]
fn restart_starts_waiter_off_ui_thread_deduplicates_and_stops_waiter_when_refused_or_closed() {
    in_own_process(
        &format!(
            "{MODULE}::restart_starts_waiter_off_ui_thread_deduplicates_and_stops_waiter_when_refused_or_closed"
        ),
        &[],
        || {
            let ui_id = std::thread::current().id();
            let ui = UiThread::claim().expect("the UI thread");
            let folder = fixture();

            // 1. Failed waiter spawn leaves windows open and resets the in-flight guard.
            let mut host = Offscreen::new(ui, startup::load_settings());
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .with_column_entries(0, |entries| {
                        entries.iter().any(|entry| entry.display_name == "todo.txt")
                    })
                    .unwrap_or(false)
            }));
            let failed_runs = Arc::new(AtomicUsize::new(0));
            let failed_counter = Arc::clone(&failed_runs);
            let mut accepted = false;
            host.runtime().update(|app, _| {
                accepted = restart_with(app, move || {
                    ui_thread::assert_off();
                    failed_counter.fetch_add(1, Ordering::SeqCst);
                    None
                });
            });
            assert!(accepted);
            assert!(host.run_until(PATIENCE, |_| failed_runs.load(Ordering::SeqCst) == 1));
            while host.turn() {}
            assert!(!shell::close_requested(host.app()));

            // 2. Close guard becoming active while waiter spawns kills and reaps the waiter.
            let blocked_started = Arc::new(Mutex::new(Vec::new()));
            let blocked_record = Arc::clone(&blocked_started);
            host.runtime().update(|app, _| {
                assert!(restart_with(app, move || {
                    ui_thread::assert_off();
                    std::thread::sleep(Duration::from_millis(150));
                    let waiter = trusted_command::command("sleep")
                        .expect("sleep")
                        .arg("30")
                        .spawn()
                        .expect("stand-in waiter");
                    blocked_record
                        .lock()
                        .expect("record")
                        .push((std::thread::current().id(), waiter.id()));
                    Some(waiter)
                }));
                // Activate a close guard before the background waiter finishes spawning.
                held::busy(&app.browser, "todo.txt");
            });
            assert!(host.run_until(PATIENCE, |h| {
                error_dialog::shown_details(h.app()).is_some()
            }));
            let blocked_pid = blocked_started.lock().expect("record")[0].1;
            assert!(
                host.run_until(PATIENCE, |_| !process_alive(blocked_pid)),
                "waiter must be killed and reaped when a close guard activates mid-spawn"
            );
            assert!(!shell::close_requested(host.app()));

            // 3. Dropping the requesting window mid-spawn kills and reaps the waiter.
            drop(host);
            let mut closing = Offscreen::new(ui, startup::load_settings());
            while closing.turn() {}
            let closed_started = Arc::new(Mutex::new(Vec::new()));
            let closed_record = Arc::clone(&closed_started);
            closing.runtime().update(|app, _| {
                assert!(restart_with(app, move || {
                    ui_thread::assert_off();
                    std::thread::sleep(Duration::from_millis(150));
                    let waiter = trusted_command::command("sleep")
                        .expect("sleep")
                        .arg("30")
                        .spawn()
                        .expect("stand-in waiter");
                    closed_record
                        .lock()
                        .expect("record")
                        .push((std::thread::current().id(), waiter.id()));
                    Some(waiter)
                }));
            });
            drop(closing);
            let context = glib::MainContext::default();
            let deadline = Instant::now() + PATIENCE;
            while closed_started.lock().expect("record").is_empty()
                || process_alive(closed_started.lock().expect("record")[0].1)
            {
                assert!(
                    Instant::now() < deadline,
                    "waiter must be killed when the requesting window closes mid-spawn"
                );
                if !context.iteration(false) {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }

            // 4. Allowed restart runs off UI thread, deduplicates concurrent calls, closes siblings,
            //    and leaves the waiter alive for post-exit relaunch.
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            while first.turn() {}
            while second.turn() {}

            let entered = Arc::new(AtomicUsize::new(0));
            let started = Arc::new(Mutex::new(Vec::new()));
            let mut results = Vec::new();
            first.runtime().update(|app, _| {
                for _ in 0..2 {
                    let (entered, record) = (Arc::clone(&entered), Arc::clone(&started));
                    results.push(restart_with(app, move || {
                        ui_thread::assert_off();
                        entered.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(150));
                        let waiter = trusted_command::command("sleep")
                            .expect("sleep")
                            .arg("30")
                            .spawn()
                            .expect("stand-in waiter");
                        record
                            .lock()
                            .expect("record")
                            .push((std::thread::current().id(), waiter.id()));
                        Some(waiter)
                    }));
                }
            });
            assert_eq!(
                results,
                [true, false],
                "second restart while in flight is ignored"
            );
            assert!(first.run_until(PATIENCE, |h| shell::close_requested(h.app())));
            assert!(second.run_until(PATIENCE, |h| shell::close_requested(h.app())));

            let started = started.lock().expect("record").clone();
            assert_eq!(entered.load(Ordering::SeqCst), 1);
            assert_eq!(started.len(), 1);
            let (thread, pid) = started[0];
            assert_ne!(thread, ui_id, "waiter spawns off the UI thread");
            assert!(
                process_alive(pid),
                "the waiter outlives a restart that goes ahead"
            );
            kill_process(pid);
        },
    );
}
