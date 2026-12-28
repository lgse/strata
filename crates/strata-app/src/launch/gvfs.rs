// SPDX-License-Identifier: MIT

//! A hung `gvfsd` blocks GIO's default VFS for about 25 s: probe it in a child first and
//! fall back to local files for the session when it does not answer.

use std::{
    ffi::OsString,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use strata_preview::sandbox_helper;

use super::setup::GVFS_PROBE;

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const FALLBACK_BACKENDS: [(&str, &str); 2] =
    [("GIO_USE_VFS", "local"), ("GIO_USE_VOLUME_MONITOR", "unix")];

/// Must run before anything creates GIO's default VFS. Returns unless it restarts the process.
pub(super) fn restart_with_local_vfs_if_unresponsive() {
    if std::env::var_os("GIO_USE_VFS").is_some() || marker_is_fresh() {
        return;
    }
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    let responsive = sandbox_helper::run_command_with_timeout(
        Command::new(&executable)
            .arg(GVFS_PROBE)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        PROBE_TIMEOUT,
    )
    .unwrap_or(true);
    if responsive {
        write_marker();
        return;
    }
    eprintln!("GVFS is unresponsive; using local filesystem and volume support for this session.");
    let error = Command::new(executable)
        .args(std::env::args_os().skip(1))
        .envs(FALLBACK_BACKENDS)
        .exec();
    eprintln!("Unable to restart Strata with local filesystem and volume support: {error}");
}

/// Creates GIO's default VFS before Rune starts its threads. GIO holds one lock while it loads
/// either the VFS or the settings backend, and dconf's backend asks for the VFS: with Rune's
/// appearance thread loading the settings and GLib's worker the VFS, each waits for the other, and
/// the volume monitor waits for GLib's worker before the first window shows.
pub(super) fn load_default_vfs() {
    let _vfs = gio::Vfs::default();
}

fn marker_path() -> Option<PathBuf> {
    marker_path_in(std::env::var_os("XDG_RUNTIME_DIR"))
}

pub(super) fn marker_path_in(runtime: Option<OsString>) -> Option<PathBuf> {
    let runtime = runtime.filter(|runtime| !runtime.is_empty())?;
    Some(Path::new(&runtime).join("strata-gvfs-probe-ok"))
}

/// The pids of the `gvfsd` processes: a restarted daemon re-arms the probe. Its backends
/// (`gvfsd-trash`, `gvfsd-sftp` and the like) come and go with use and the probe asks none.
pub(super) fn daemon_pids(proc_root: &Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut pids: Vec<u32> = entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let comm = std::fs::read_to_string(entry.path().join("comm")).ok()?;
            (comm.trim_end() == "gvfsd").then_some(pid)
        })
        .collect();
    pids.sort_unstable();
    pids
}

fn encode(pids: &[u32]) -> String {
    let pids: Vec<String> = pids.iter().map(u32::to_string).collect();
    pids.join(",")
}

fn marker_is_fresh() -> bool {
    marker_path().is_some_and(|path| marker_is_fresh_at(&path, Path::new("/proc")))
}

pub(super) fn marker_is_fresh_at(path: &Path, proc_root: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|stored| stored == encode(&daemon_pids(proc_root)))
}

fn write_marker() {
    let Some(path) = marker_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ignored = std::fs::create_dir_all(parent);
    }
    let _ignored = std::fs::write(&path, encode(&daemon_pids(Path::new("/proc"))));
}
