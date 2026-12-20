// SPDX-License-Identifier: MIT
//! Process-wide GVfs remote mount removal/addition notifications for browsers and remote loads.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gio::prelude::*;

use super::mount_lanes;
use crate::{
    adapters::location_for_file,
    model::Location,
    services::{LoadHandle, RemoteMountEvent, is_network_share},
};

type Listener = Weak<dyn Fn(RemoteMountEvent)>;

#[derive(Default)]
struct RemoteMountWatch {
    listeners: Vec<Listener>,
    _volumes: Option<gio::VolumeMonitor>,
}

thread_local! {
    static WATCH: RefCell<RemoteMountWatch> = RefCell::default();
}

fn ensure_volume_monitor() {
    if cfg!(test) {
        return;
    }
    WATCH.with(|watch| {
        let mut watch = watch.borrow_mut();
        if watch._volumes.is_some() {
            return;
        }
        let volumes = gio::VolumeMonitor::get();
        volumes.connect_mount_removed(|_, mount| {
            handle_gio_mount_event(mount, RemoteMountEvent::Removed);
        });
        volumes.connect_mount_added(|_, mount| {
            handle_gio_mount_event(mount, RemoteMountEvent::Added);
        });
        watch._volumes = Some(volumes);
    });
}

fn handle_gio_mount_event(mount: &gio::Mount, build: fn(Location) -> RemoteMountEvent) {
    let Some(root) = location_for_file(&mount.root()) else {
        return;
    };
    if !is_network_share(&root) {
        return;
    }
    emit(build(root));
}

pub(crate) fn emit(event: RemoteMountEvent) {
    if let RemoteMountEvent::Removed(root) = &event
        && let Some(uri) = root.uri_value()
    {
        mount_lanes::drop_remote(&mount_lanes::authority(uri));
    }
    let listeners: Vec<Rc<dyn Fn(RemoteMountEvent)>> = WATCH.with(|watch| {
        let mut watch = watch.borrow_mut();
        watch
            .listeners
            .retain(|listener| listener.strong_count() > 0);
        watch.listeners.iter().filter_map(Weak::upgrade).collect()
    });
    for notify in listeners {
        notify(event.clone());
    }
}

/// Subscribes to GVfs remote mount additions and removals until the returned handle drops.
pub fn follow(notify: Rc<dyn Fn(RemoteMountEvent)>) -> LoadHandle {
    ensure_volume_monitor();
    WATCH.with(|watch| {
        let mut watch = watch.borrow_mut();
        watch
            .listeners
            .retain(|listener| listener.strong_count() > 0);
        watch.listeners.push(Rc::downgrade(&notify));
    });
    LoadHandle::new(move || drop(notify))
}

/// Whether `VolumeMonitor` currently reports an active mount enclosing `location`.
pub(crate) fn location_mount_present(location: &Location) -> bool {
    if cfg!(test) || !is_network_share(location) {
        return true;
    }
    gio::VolumeMonitor::get()
        .mounts()
        .iter()
        .filter(|mount| !mount.is_shadowed())
        .filter_map(|mount| location_for_file(&mount.root()))
        .any(|root| location.is_within(&root))
}

#[cfg(any(test, feature = "test-support"))]
pub fn emit_for_test(event: RemoteMountEvent) {
    emit(event);
}
