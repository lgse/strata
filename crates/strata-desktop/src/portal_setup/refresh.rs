// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::{ffi::OsStrExt as _, fs::MetadataExt as _},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use super::{
    PORTAL_BACKEND_BUS_NAME, PORTAL_BACKEND_UNIT, PORTAL_RESTART_WARNING, SESSION_COMMAND_DEADLINE,
    reload_dbus_config, run_trusted,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PortalOwner {
    None,
    Pid(u32),
    Unknown,
}

pub(super) fn is_stale_portal_process(
    proc_entry: &Path,
    executable: &Path,
    installed: &fs::Metadata,
) -> bool {
    if !fs::metadata(proc_entry)
        .is_ok_and(|process| process.uid() == rustix::process::getuid().as_raw())
    {
        return false;
    }
    let Ok(arguments) = fs::read(proc_entry.join("cmdline")) else {
        return false;
    };
    let mut arguments = arguments.split(|byte| *byte == 0);
    let Some(program) = arguments.next() else {
        return false;
    };
    if arguments.next() != Some(b"--portal") {
        return false;
    }
    let Ok(running) = fs::metadata(proc_entry.join("exe")) else {
        return false;
    };
    // Replacing a running executable preserves its old inode under /proc.
    if (running.dev(), running.ino()) == (installed.dev(), installed.ino()) {
        return false;
    }
    if program == executable.as_os_str().as_bytes() {
        return true;
    }
    let mut deleted_path = executable.as_os_str().to_os_string();
    deleted_path.push(" (deleted)");
    fs::read_link(proc_entry.join("exe")).is_ok_and(|path| path.as_os_str() == deleted_path)
}

// Binary-only updates leave `.portal` and D-Bus service files unchanged, so
// stopping only Strata's backend lets D-Bus activate the new binary on demand
// without restarting `xdg-desktop-portal.service` (which can orphan active
// portal sessions such as sleep inhibitors held by other backends). Because
// `systemctl stop` with a wildcard succeeds when `dbus-daemon` or a manual
// backend runs outside a transient unit, verify the D-Bus owner exited and
// fall back to pidfd-pinned termination if it is still running.
pub(super) fn refresh_portal_backend(executable: &Path, proc_root: &Path) -> &'static str {
    let Ok(installed) = fs::metadata(executable) else {
        return PORTAL_RESTART_WARNING;
    };
    refresh_portal_backend_with(
        portal_backend_owner,
        |pid| is_stale_portal_process(&proc_root.join(pid.to_string()), executable, &installed),
        run_trusted,
        |pid| terminate_stale_portal_owner(pid, executable, &installed, proc_root),
    )
}

fn stale_owner_pid(
    query_owner: &mut impl FnMut() -> PortalOwner,
    is_stale: &mut impl FnMut(u32) -> bool,
) -> Result<Option<u32>, ()> {
    match query_owner() {
        PortalOwner::None => Ok(None),
        PortalOwner::Pid(pid) if is_stale(pid) => Ok(Some(pid)),
        PortalOwner::Pid(_) => Ok(None),
        PortalOwner::Unknown => Err(()),
    }
}

pub(super) fn refresh_portal_backend_with(
    mut query_owner: impl FnMut() -> PortalOwner,
    mut is_stale: impl FnMut(u32) -> bool,
    mut run: impl FnMut(&str, &[&str]) -> bool,
    mut terminate_owner: impl FnMut(u32) -> bool,
) -> &'static str {
    match stale_owner_pid(&mut query_owner, &mut is_stale) {
        Ok(Some(_)) => {}
        Ok(None) => return "",
        Err(()) => return PORTAL_RESTART_WARNING,
    }
    let _ = run("systemctl", &["--user", "stop", PORTAL_BACKEND_UNIT]);
    let remaining = match stale_owner_pid(&mut query_owner, &mut is_stale) {
        Ok(Some(pid)) => pid,
        Ok(None) => return "",
        Err(()) => return PORTAL_RESTART_WARNING,
    };
    if !terminate_owner(remaining) {
        return PORTAL_RESTART_WARNING;
    }
    match stale_owner_pid(&mut query_owner, &mut is_stale) {
        Ok(None) => "",
        Ok(Some(_)) | Err(()) => PORTAL_RESTART_WARNING,
    }
}

pub(super) fn refresh_portals() -> &'static str {
    refresh_portals_with(run_trusted, reload_dbus_config)
}

pub(super) fn refresh_portals_with(
    mut run: impl FnMut(&str, &[&str]) -> bool,
    reload_dbus: impl FnOnce() -> bool,
) -> &'static str {
    let steps = [
        run("systemctl", &["--user", "stop", PORTAL_BACKEND_UNIT]),
        reload_dbus(),
        run(
            "systemctl",
            &["--user", "restart", "xdg-desktop-portal.service"],
        ),
    ];
    if steps.into_iter().all(|ok| ok) {
        ""
    } else {
        PORTAL_RESTART_WARNING
    }
}

fn portal_backend_owner() -> PortalOwner {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return PortalOwner::Unknown;
    };
    portal_backend_owner_on(&connection)
}

fn portal_backend_owner_on(connection: &gio::DBusConnection) -> PortalOwner {
    use glib::variant::ToVariant as _;

    let timeout_ms = i32::try_from(SESSION_COMMAND_DEADLINE.as_millis()).unwrap_or(5_000);
    match connection.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetConnectionUnixProcessID",
        Some(&(PORTAL_BACKEND_BUS_NAME,).to_variant()),
        glib::VariantTy::new("(u)").ok(),
        gio::DBusCallFlags::NONE,
        timeout_ms,
        gio::Cancellable::NONE,
    ) {
        Ok(reply) => reply
            .get::<(u32,)>()
            .map_or(PortalOwner::Unknown, |(pid,)| PortalOwner::Pid(pid)),
        Err(error)
            if gio::DBusError::remote_error(&error).as_deref()
                == Some("org.freedesktop.DBus.Error.NameHasNoOwner") =>
        {
            PortalOwner::None
        }
        Err(_) => PortalOwner::Unknown,
    }
}

fn terminate_stale_portal_owner(
    pid: u32,
    executable: &Path,
    installed: &fs::Metadata,
    proc_root: &Path,
) -> bool {
    if pid == std::process::id() {
        return false;
    }
    let Some(raw_pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return false;
    };
    let proc_entry = proc_root.join(pid.to_string());
    let exited = match rustix::process::pidfd_open(raw_pid, rustix::process::PidfdFlags::empty()) {
        Ok(fd) => {
            if is_stale_portal_process(&proc_entry, executable, installed) {
                signal_pidfd_to_exit(&fd)
            } else {
                true
            }
        }
        Err(rustix::io::Errno::SRCH) => true,
        Err(_) => false,
    };
    if exited {
        wait_bus_owner_release(pid, Duration::from_millis(500));
    }
    exited
}

fn signal_pidfd_to_exit(fd: &rustix::fd::OwnedFd) -> bool {
    match rustix::process::pidfd_send_signal(fd, rustix::process::Signal::TERM) {
        Ok(()) => {
            if wait_pidfd_exit(fd, SESSION_COMMAND_DEADLINE) {
                return true;
            }
            match rustix::process::pidfd_send_signal(fd, rustix::process::Signal::KILL) {
                Ok(()) => wait_pidfd_exit(fd, Duration::from_secs(2)),
                Err(rustix::io::Errno::SRCH) => true,
                Err(_) => false,
            }
        }
        Err(rustix::io::Errno::SRCH) => true,
        Err(_) => false,
    }
}

fn wait_pidfd_exit(fd: &rustix::fd::OwnedFd, limit: Duration) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    let deadline = Instant::now() + limit;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout = Timespec {
            tv_sec: remaining.as_secs() as i64,
            tv_nsec: i64::from(remaining.subsec_nanos()),
        };
        match poll(&mut [PollFd::new(fd, PollFlags::IN)], Some(&timeout)) {
            Ok(ready) if ready > 0 => return true,
            Ok(_) => return false,
            Err(rustix::io::Errno::INTR) if Instant::now() < deadline => continue,
            Err(_) => return false,
        }
    }
}

fn wait_bus_owner_release(exited_pid: u32, limit: Duration) {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    let deadline = Instant::now() + limit;
    while portal_backend_owner_on(&connection) == PortalOwner::Pid(exited_pid)
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(25));
    }
}
