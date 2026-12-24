// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::Entry},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, mpsc},
};

use futures_channel::oneshot;
use gio::prelude::*;

use crate::{
    adapters::{
        gio_file_for_location,
        local_operations::{self, Watched},
        mount_lanes::{self, Class},
    },
    model::Location,
    services::{LoadHandle, MountToken},
};

thread_local! {
    /// The mount each path was watched on, and by how many monitors. Only the worker uses it.
    static HELD: RefCell<HashMap<PathBuf, (MountToken, usize)>> = RefCell::default();
}

/// GLib gives every monitor of a path the watch of the first one, which stays on the folder that
/// a later mount covers.
fn held_on_another_mount(path: &Path, mount: &MountToken) -> bool {
    HELD.with_borrow(|held| held.get(path).is_some_and(|(on, _)| on != mount))
}

fn hold(path: PathBuf, mount: MountToken) {
    HELD.with_borrow_mut(|held| held.entry(path).or_insert((mount, 0)).1 += 1);
}

fn let_go(path: PathBuf) {
    HELD.with_borrow_mut(|held| {
        if let Entry::Occupied(mut on) = held.entry(path) {
            on.get_mut().1 -= 1;
            if on.get().1 == 0 {
                on.remove();
            }
        }
    });
}

pub(super) struct BareMonitor {
    monitor: Option<gio::FileMonitor>,
    file: gio::File,
    held: Option<PathBuf>,
}

#[expect(
    unsafe_code,
    reason = "a monitor without handlers moves between the UI thread and the monitors worker"
)]
// SAFETY: a bare monitor crosses threads only while no signal handler is connected (callers
// disconnect before dropping it), so no `Rc`-capturing closure is freed off the UI thread. GObject
// reference counts and `g_file_monitor_cancel` are thread-safe, and the monitor's source stays
// attached to the default main context.
unsafe impl Send for BareMonitor {}

impl BareMonitor {
    pub(super) fn monitor(&self) -> &gio::FileMonitor {
        self.monitor.as_ref().expect("held until dropped")
    }
}

impl Drop for BareMonitor {
    fn drop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            let release = BareMonitor {
                monitor: Some(monitor),
                file: self.file.clone(),
                held: self.held.take(),
            };
            if let Err(mpsc::SendError(Job::Release(mut unsent))) = send(Job::Release(release)) {
                std::mem::forget(unsent.monitor.take());
            }
        }
    }
}

enum Job {
    Start {
        file: gio::File,
        watched: Watched,
        lane: Lane,
        flags: gio::FileMonitorFlags,
        mount: Option<MountToken>,
        reply: oneshot::Sender<BareMonitor>,
    },
    Release(BareMonitor),
}

enum Lane {
    Native(PathBuf),
    Remote(String),
}

fn send(job: Job) -> Result<(), mpsc::SendError<Job>> {
    static JOBS: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (jobs, received) = mpsc::channel();
        std::thread::Builder::new()
            .name("strata-monitors".to_owned())
            .spawn(move || received.into_iter().for_each(run))
            .expect("spawn the monitors worker");
        Mutex::new(jobs)
    });
    jobs.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .send(job)
}

fn run(job: Job) {
    match job {
        Job::Start {
            file,
            watched,
            lane,
            flags,
            mount,
            reply,
        } => {
            if reply.is_canceled() {
                return;
            }
            let held = file.path().zip(mount);
            if held
                .as_ref()
                .is_some_and(|(path, mount)| held_on_another_mount(path, mount))
            {
                tracing::debug!("directory still watched under the mount that covers it");
                return;
            }
            let admitted = match &lane {
                Lane::Native(path) => mount_lanes::admit(path, Class::Interactive),
                Lane::Remote(authority) => {
                    mount_lanes::admit_remote(authority.clone(), Class::Interactive)
                }
            };
            let Ok(admitted) = admitted else {
                return;
            };
            let created = local_operations::watch(&file, watched, flags);
            admitted.progress().answered(&created);
            drop(admitted);
            match created {
                Ok(monitor) => {
                    let path = held.map(|(path, mount)| {
                        hold(path.clone(), mount);
                        path
                    });
                    let _ = reply.send(BareMonitor {
                        monitor: Some(monitor),
                        file,
                        held: path,
                    });
                }
                Err(error) => tracing::warn!(
                    error_domain = ?error.domain(),
                    error_code = error.code(),
                    "directory monitoring unavailable"
                ),
            }
        }
        Job::Release(mut bare) => {
            if let Some(monitor) = bare.monitor.take() {
                local_operations::unwatch(&bare.file, monitor);
            }
            if let Some(path) = bare.held.take() {
                let_go(path);
            }
        }
    }
}

pub(super) fn start(
    location: &Location,
    watched: Watched,
    flags: gio::FileMonitorFlags,
    mount: Option<MountToken>,
) -> impl std::future::Future<Output = Option<BareMonitor>> + use<> {
    let file = gio_file_for_location(location);
    let lane = match location.native_path() {
        Some(path) => Lane::Native(path.to_path_buf()),
        None => Lane::Remote(mount_lanes::authority(
            location.uri_value().unwrap_or_default(),
        )),
    };
    let (reply, started) = oneshot::channel();
    let sent = send(Job::Start {
        file,
        watched,
        lane,
        flags,
        mount,
        reply,
    })
    .is_ok();
    async move {
        if !sent {
            return None;
        }
        started.await.ok()
    }
}

pub fn watch(
    location: &Location,
    watched: Watched,
    changed: impl Fn(&gio::File, Option<&gio::File>) + 'static,
    live: impl FnOnce() + 'static,
) -> LoadHandle {
    let started = start(location, watched, gio::FileMonitorFlags::NONE, None);
    let held = std::rc::Rc::new(std::cell::RefCell::new(
        None::<(BareMonitor, glib::SignalHandlerId)>,
    ));
    let slot = held.clone();
    let task = glib::MainContext::default().spawn_local(async move {
        if let Some(bare) = started.await {
            let handler = bare
                .monitor()
                .connect_changed(move |_, file, other_file, _| changed(file, other_file));
            slot.replace(Some((bare, handler)));
            live();
        }
    });
    LoadHandle::new(move || {
        task.abort();
        if let Some((bare, handler)) = held.take() {
            bare.monitor().disconnect(handler);
        }
    })
}
