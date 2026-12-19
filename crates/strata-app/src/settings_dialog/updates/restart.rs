// SPDX-License-Identifier: MIT

//! Relaunching the installed executable after an update, and the rollback copy
//! the restart waiter falls back to.

#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use rune::Tx;
use strata_core::{trusted_command, util::ui_thread};
use strata_desktop::{services, settings::plugins::installed_bundled_plugins_dir};

use crate::{App, shell};

const RESTART_GRACE_SECONDS: u64 = 20;
// Must outlast the restart waiter's recovery window.
const ROLLBACK_RETENTION: Duration = Duration::from_secs(60);

pub(crate) fn schedule_rollback_cleanup() {
    schedule_rollback_cleanup_with(
        || {
            let current_exe = services::installed_executable().ok()?;
            Some(services::rollback_path(current_exe.parent()?))
        },
        ROLLBACK_RETENTION,
        remove_unless_replaced,
    );
}

pub(super) fn schedule_rollback_cleanup_with(
    locate: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    retention: Duration,
    remove: impl FnOnce(&Path, &std::fs::Metadata) + Send + 'static,
) {
    glib::MainContext::default().spawn_local(async move {
        let preserved = gio::spawn_blocking(move || {
            ui_thread::assert_off();
            let rollback = locate()?;
            let preserved = std::fs::symlink_metadata(&rollback).ok()?;
            preserved.is_file().then_some((rollback, preserved))
        });
        let Ok(Some((rollback, preserved))) = preserved.await else {
            return;
        };
        glib::timeout_future(retention).await;
        let _removed = gio::spawn_blocking(move || remove(&rollback, &preserved)).await;
    });
}

pub(super) fn remove_unless_replaced(rollback: &Path, preserved: &std::fs::Metadata) {
    use std::os::unix::fs::MetadataExt;
    ui_thread::assert_off();
    // A later install owns its own rollback copy, even in this process.
    if !std::fs::symlink_metadata(rollback)
        .is_ok_and(|current| current.dev() == preserved.dev() && current.ino() == preserved.ino())
    {
        return;
    }
    if let Err(error) = std::fs::remove_file(rollback) {
        tracing::warn!(%error, "could not remove the preserved previous version");
    }
}

fn process_start_time(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm (field 2) may contain spaces or parentheses; the remaining fields
    // begin after its final closing parenthesis. starttime is field 22.
    stat.rsplit_once(") ")?
        .1
        .split_whitespace()
        .nth(19)
        .map(str::to_owned)
}

pub(super) fn restart_waiter(current_exe: &Path, parent_pid: u32) -> Option<Command> {
    use std::{os::unix::process::CommandExt, process::Stdio};

    ui_thread::assert_off();
    let mut command = trusted_command::command("sh").ok()?;
    let sleep = trusted_command::resolve("sleep").ok()?;
    let start_time = process_start_time(parent_pid).unwrap_or_default();
    let date = trusted_command::resolve("date").ok()?;
    let mv = trusted_command::resolve("mv").ok()?;
    let rm = trusted_command::resolve("rm").ok()?;
    let exe_dir = current_exe.parent()?;
    let rollback = services::rollback_path(exe_dir);
    // The update put its own plugins beside the binary. The previous version writes back the
    // ones it was built with when it finds none, so they are removed before it starts.
    let plugins = installed_bundled_plugins_dir(exe_dir);
    command
        .args([
            "-c",
            "pid=$1; binary=$2; sleeper=$3; born=$4; rollback=$5; clock=$6; mover=$7; remover=$8; plugins=$9; grace=${10}; while kill -0 \"$pid\" 2>/dev/null && [ -r \"/proc/$pid/stat\" ]; do IFS= read -r stat < \"/proc/$pid/stat\" || break; rest=${stat##*) }; set -- $rest; shift 19; [ \"${1:-}\" = \"$born\" ] || break; \"$sleeper\" 0.1; done; \"$sleeper\" 0.5; started=$(\"$clock\" +%s); \"$binary\" && exit 0; status=$?; [ $(($(\"$clock\" +%s) - started)) -lt \"$grace\" ] || exit \"$status\"; [ -f \"$rollback\" ] || exit \"$status\"; \"$mover\" -f -- \"$rollback\" \"$binary\" || exit \"$status\"; \"$remover\" -rf -- \"$plugins\"; exec \"$binary\"; exit \"$status\"",
            "strata-restart",
        ])
        .arg(parent_pid.to_string())
        .arg(current_exe)
        .arg(sleep)
        .arg(start_time)
        .arg(rollback)
        .arg(date)
        .arg(mv)
        .arg(rm)
        .arg(plugins)
        .arg(RESTART_GRACE_SECONDS.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    strata_fs::child_environment::restore_command(&mut command);
    Some(command)
}

#[cfg(not(test))]
fn start_restart_waiter() -> Option<std::process::Child> {
    let current_exe = match services::installed_executable() {
        Ok(exe) => exe,
        Err(error) => {
            tracing::warn!(%error, "could not resolve executable path for restart");
            return None;
        }
    };
    // Wait for this process to exit completely before relaunching so the old
    // and new single-instance / Wayland clients never overlap. Detach the
    // waiter from inherited terminal streams and put it in its own process
    // group so applying an update cannot disturb a launching terminal.
    let mut command = restart_waiter(&current_exe, std::process::id())?;
    match command.spawn() {
        Ok(child) => Some(child),
        Err(error) => {
            tracing::warn!(%error, "could not spawn restart relaunch waiter");
            None
        }
    }
}

/// Relaunches the (just-updated) executable and quits the current instance.
pub(in crate::settings_dialog) fn restart(app: &mut App, tx: &mut Tx) {
    #[cfg(not(test))]
    {
        let _ = tx;
        restart_with(app, start_restart_waiter);
    }
    #[cfg(test)]
    {
        shell::restart_application(app, tx, || true);
    }
}

pub(super) fn restart_with(
    app: &mut App,
    start: impl FnOnce() -> Option<std::process::Child> + Send + 'static,
) -> bool {
    shell::restart_application_async(app, start)
}
