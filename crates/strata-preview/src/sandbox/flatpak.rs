// SPDX-License-Identifier: MIT

//! Runs the preview helper in a sub-sandbox started by Flatpak's portal. Flatpak does not let an
//! app create namespaces, so bubblewrap cannot start inside one.
//!
//! The portal is called directly because `flatpak-spawn` cannot forward SIGKILL: a decoder that
//! ignores the signals it does forward would outlive its cancellation.

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, PipeReader},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{ffi::OsStrExt, process::ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use gio::prelude::*;
use glib::variant::{Handle, ToVariant};
use rustix::process::Signal;

use super::runtime;

#[cfg(test)]
mod tests;

const PORTAL_BUS: &str = "org.freedesktop.portal.Flatpak";
const PORTAL_PATH: &str = "/org/freedesktop/portal/Flatpak";
const PORTAL_INTERFACE: &str = "org.freedesktop.portal.Flatpak";
const CALL_TIMEOUT_MSEC: i32 = 10_000;

const SPAWN_CLEAR_ENV: u32 = 1 << 0;
const SPAWN_SANDBOX: u32 = 1 << 2;
const SPAWN_NO_NETWORK: u32 = 1 << 3;
/// Interrupts the sandbox when Strata leaves the session bus.
const SPAWN_WATCH_BUS: u32 = 1 << 4;
const SPAWN_FLAGS: u32 = SPAWN_CLEAR_ENV | SPAWN_SANDBOX | SPAWN_NO_NETWORK | SPAWN_WATCH_BUS;

const SHARE_GPU: u32 = 1 << 2;

/// One sandboxed command. A readable or writable path has the same name inside and outside, and
/// nothing else of the user's is visible.
#[derive(Default)]
pub(super) struct Request {
    pub(super) arguments: Vec<OsString>,
    pub(super) environment: Vec<(&'static str, String)>,
    pub(super) readable: Vec<PathBuf>,
    pub(super) writable: Vec<PathBuf>,
    pub(super) stdin: Option<OwnedFd>,
    pub(super) capture_stdout: bool,
    pub(super) share_gpu: bool,
}

impl Request {
    /// Strata's own preview helper. Everything under `/app` is in the sub-sandbox too.
    pub(super) fn helper(
        limits: &[String],
        arguments: impl IntoIterator<Item = OsString>,
    ) -> io::Result<Self> {
        let runtime = runtime::current();
        let mut command = Vec::new();
        if !limits.is_empty() {
            command.push(OsString::from(&runtime.prlimit));
            command.extend(limits.iter().map(OsString::from));
            command.push("--".into());
        }
        command.push(std::env::current_exe()?.into_os_string());
        command.extend(arguments);
        Ok(Self {
            arguments: command,
            environment: vec![
                ("PATH", runtime.path.clone()),
                ("HOME", "/nonexistent".to_owned()),
                ("XDG_CACHE_HOME", "/tmp/cache".to_owned()),
                ("MALLOC_ARENA_MAX", "1".to_owned()),
                (runtime::PRLIMIT_VARIABLE, runtime.prlimit.clone()),
                // Its loaders would ask the portal, which the sub-sandbox cannot reach.
                ("GLYCIN_DISABLE_SANDBOX", "i-know-the-risks".to_owned()),
            ],
            ..Self::default()
        })
    }
}

enum Exit {
    Running,
    /// Its owner stopped waiting; the entry goes once the exit is reported.
    Abandoned,
    Exited(ExitStatus),
}

#[derive(Default)]
struct Exits {
    processes: Mutex<HashMap<u32, Exit>>,
    changed: Condvar,
}

impl Exits {
    fn processes(&self) -> MutexGuard<'_, HashMap<u32, Exit>> {
        self.processes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The exit can be reported before the call that started the process returns.
    fn started(&self, pid: u32) {
        let mut processes = self.processes();
        if !matches!(processes.get(&pid), Some(Exit::Exited(_))) {
            processes.insert(pid, Exit::Running);
        }
    }

    fn exited(&self, pid: u32, status: ExitStatus) {
        let mut processes = self.processes();
        if matches!(processes.get(&pid), Some(Exit::Abandoned)) {
            processes.remove(&pid);
        } else {
            processes.insert(pid, Exit::Exited(status));
        }
        drop(processes);
        self.changed.notify_all();
    }

    fn released(&self, pid: u32) {
        let mut processes = self.processes();
        if matches!(processes.get(&pid), Some(Exit::Running)) {
            processes.insert(pid, Exit::Abandoned);
        } else {
            processes.remove(&pid);
        }
    }

    fn status(&self, pid: u32) -> Option<ExitStatus> {
        match self.processes().get(&pid) {
            Some(Exit::Exited(status)) => Some(*status),
            _ => None,
        }
    }

    fn wait(&self, pid: u32, timeout: Duration) {
        let processes = self.processes();
        let _waited = self.changed.wait_timeout_while(processes, timeout, |all| {
            !matches!(all.get(&pid), Some(Exit::Exited(_)))
        });
    }
}

struct Portal {
    connection: gio::DBusConnection,
    exits: Arc<Exits>,
}

impl Portal {
    fn current() -> io::Result<Arc<Self>> {
        static PORTAL: Mutex<Option<Arc<Portal>>> = Mutex::new(None);
        let mut portal = PORTAL.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(portal) = portal.as_ref() {
            return Ok(Arc::clone(portal));
        }
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(portal_error)?;
        let connected = Arc::new(Self::connect(connection)?);
        *portal = Some(Arc::clone(&connected));
        Ok(connected)
    }

    /// Exits are reported on a thread of their own: the callers block, and block each other.
    fn connect(connection: gio::DBusConnection) -> io::Result<Self> {
        let exits = Arc::new(Exits::default());
        let (ready, subscribed) = std::sync::mpsc::sync_channel(1);
        let (listened, reported) = (connection.clone(), Arc::clone(&exits));
        thread::Builder::new()
            .name("flatpak-sandbox".into())
            .spawn(move || {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "this thread owns the context for as long as Strata runs"
                )]
                let context = glib::MainContext::new();
                let _running = context.with_thread_default(|| {
                    let _exited = subscribe_to_exits(&listened, reported);
                    let _sent = ready.send(());
                    glib::MainLoop::new(Some(&context), false).run();
                });
            })?;
        subscribed.recv().map_err(io::Error::other)?;
        Ok(Self { connection, exits })
    }

    fn spawn(self: &Arc<Self>, request: Request) -> io::Result<Instance> {
        let descriptors = gio::UnixFDList::new();
        let (stdout, stdout_end) = if request.capture_stdout {
            let (reader, writer) = io::pipe()?;
            (Some(reader), Some(OwnedFd::from(writer)))
        } else {
            (None, None)
        };
        let parameters = spawn_parameters(request, stdout_end, &descriptors)?;
        let (reply, _) = self
            .connection
            .call_with_unix_fd_list_sync(
                Some(PORTAL_BUS),
                PORTAL_PATH,
                PORTAL_INTERFACE,
                "Spawn",
                Some(&parameters),
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MSEC,
                Some(&descriptors),
                gio::Cancellable::NONE,
            )
            .map_err(portal_error)?;
        let (pid,) = reply
            .get::<(u32,)>()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
        self.exits.started(pid);
        Ok(Instance {
            portal: Arc::clone(self),
            pid,
            stdout,
        })
    }
}

/// The arguments of the portal's `Spawn`, whose descriptors are indexes into `descriptors`.
fn spawn_parameters(
    request: Request,
    stdout: Option<OwnedFd>,
    descriptors: &gio::UnixFDList,
) -> io::Result<glib::Variant> {
    let append = |fd: &dyn AsFd| {
        descriptors
            .append(fd.as_fd())
            .map(Handle)
            .map_err(portal_error)
    };
    let expose = |paths: &[PathBuf]| {
        paths
            .iter()
            .map(|path| append(&open_exposed(path)?))
            .collect::<io::Result<Vec<_>>>()
    };
    let null = File::options().read(true).write(true).open("/dev/null")?;
    let or_null = |stream: &Option<OwnedFd>| match stream {
        Some(stream) => append(stream),
        None => append(&null),
    };
    let standard_streams = HashMap::from([
        (0_u32, or_null(&request.stdin)?),
        (1, or_null(&stdout)?),
        (2, append(&null)?),
    ]);
    let sandbox_flags = if request.share_gpu { SHARE_GPU } else { 0 };
    let options = HashMap::from([
        (
            "sandbox-expose-fd-ro",
            expose(&request.readable)?.to_variant(),
        ),
        ("sandbox-expose-fd", expose(&request.writable)?.to_variant()),
        ("sandbox-flags", sandbox_flags.to_variant()),
    ]);
    let arguments: Vec<Vec<u8>> = request
        .arguments
        .iter()
        .map(|argument| nul_terminated(argument))
        .collect();
    let environment: HashMap<_, _> = request.environment.into_iter().collect();
    Ok((
        nul_terminated(OsStr::new("/")),
        arguments,
        standard_streams,
        environment,
        SPAWN_FLAGS,
        options,
    )
        .to_variant())
}

fn subscribe_to_exits(
    connection: &gio::DBusConnection,
    exits: Arc<Exits>,
) -> gio::SignalSubscription {
    connection.subscribe_to_signal(
        Some(PORTAL_BUS),
        Some(PORTAL_INTERFACE),
        Some("SpawnExited"),
        Some(PORTAL_PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some((pid, status)) = signal.parameters.get::<(u32, u32)>() {
                exits.exited(pid, ExitStatus::from_raw(status.cast_signed()));
            }
        },
    )
}

/// The portal takes only `O_PATH` descriptors, and refuses symbolic links.
fn open_exposed(path: &Path) -> io::Result<OwnedFd> {
    use rustix::fs::{Mode, OFlags, open};
    Ok(open(
        path,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

fn nul_terminated(text: &OsStr) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

fn portal_error(error: glib::Error) -> io::Error {
    io::Error::other(error)
}

/// A process the portal started, killed with everything it started by [`Self::kill`].
pub(super) struct Instance {
    portal: Arc<Portal>,
    pid: u32,
    stdout: Option<PipeReader>,
}

impl Instance {
    pub(super) fn spawn(request: Request) -> io::Result<Self> {
        Portal::current()?.spawn(request)
    }

    /// The process ID outside Strata's own sandbox.
    pub(super) fn id(&self) -> u32 {
        self.pid
    }

    pub(super) fn stdout(&mut self) -> Option<OwnedFd> {
        self.stdout.take().map(OwnedFd::from)
    }

    pub(super) fn try_wait(&self) -> io::Result<Option<ExitStatus>> {
        let status = self.portal.exits.status(self.pid);
        if status.is_none() && self.portal.connection.is_closed() {
            return Err(io::Error::from(io::ErrorKind::NotConnected));
        }
        Ok(status)
    }

    /// Returns early once the process exits.
    pub(super) fn wait_step(&self, timeout: Duration) {
        self.portal.exits.wait(self.pid, timeout);
    }

    pub(super) fn wait_until(&self, deadline: Instant) {
        self.wait_step(deadline.saturating_duration_since(Instant::now()));
    }

    /// Ends the sandbox's first process too, which takes every other process in it along.
    pub(super) fn kill(&self) {
        let to_process_group = true;
        let killed = self.portal.connection.call_sync(
            Some(PORTAL_BUS),
            PORTAL_PATH,
            PORTAL_INTERFACE,
            "SpawnSignal",
            Some(&(self.pid, Signal::KILL.as_raw() as u32, to_process_group).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MSEC,
            gio::Cancellable::NONE,
        );
        if let Err(error) = killed
            && self.portal.exits.status(self.pid).is_none()
        {
            tracing::warn!(pid = self.pid, %error, "could not stop a Flatpak sandbox");
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.portal.exits.released(self.pid);
    }
}
