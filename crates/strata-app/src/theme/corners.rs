// SPDX-License-Identifier: MIT

//! Follows Hyprland's window corner radius for windows that follow Omarchy.
//!
//! An Omarchy theme, the user's own Hyprland config, and `omarchy hyprland corners` can each set
//! the radius, so Strata asks Hyprland for the value in effect instead of reading theme files.

use std::{cell::RefCell, io, os::unix::net::UnixStream, path::Path, thread, time::Duration};

use rune::Tx;
use strata_desktop::settings::CornerRoundness;
use strata_kit::shape;

use crate::{App, hyprland, slots::WeakLater};

#[cfg(test)]
mod tests;

/// Bounds the one query made on the UI thread, so the first frame has the right corners.
const STARTUP_TIMEOUT: Duration = Duration::from_millis(100);
/// Hyprland can be slow to answer just after a reload.
const RELOAD_TIMEOUT: Duration = Duration::from_secs(2);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(60);

thread_local! {
    /// The process's one follower, shared by every window and chooser.
    static SHARED: RefCell<Shared> = const {
        RefCell::new(Shared {
            started: false,
            radius: None,
            windows: Vec::new(),
        })
    };
}

struct Shared {
    started: bool,
    radius: Option<u32>,
    windows: Vec<WeakLater<App>>,
}

/// One window's view of Hyprland's corner radius.
pub(super) struct WindowCorners {
    later: WeakLater<App>,
    following: bool,
    radius: Option<u32>,
}

impl WindowCorners {
    pub(super) fn new(later: WeakLater<App>) -> Self {
        Self {
            later,
            following: false,
            radius: None,
        }
    }

    /// As [`Self::follow`], waiting briefly for the radius when no window has read it yet.
    pub(super) fn follow_at_startup(&mut self) {
        if SHARED.with_borrow(|shared| shared.radius.is_none())
            && let Some(socket) = hyprland::request_socket()
        {
            let radius = hyprland::window_rounding(&socket, STARTUP_TIMEOUT);
            SHARED.with_borrow_mut(|shared| shared.radius = radius);
        }
        self.follow();
    }

    /// Takes the radius known so far and hears of each change. Does nothing outside Hyprland.
    pub(super) fn follow(&mut self) {
        if self.following {
            return;
        }
        self.following = true;
        SHARED.with_borrow_mut(|shared| {
            self.radius = shared.radius;
            shared.windows.retain(WeakLater::is_live);
            shared.windows.push(self.later.clone());
            if !shared.started {
                shared.started = start_follower();
            }
        });
    }

    /// The roundness that gives menus the radius of the windows around them.
    pub(super) fn roundness(&self) -> Option<CornerRoundness> {
        self.radius
            .map(|radius| CornerRoundness::new(u32::from(shape::percent_for_menu_radius(radius))))
    }

    pub(super) fn adopt(&mut self, radius: u32) -> bool {
        self.radius.replace(radius) != Some(radius)
    }
}

fn start_follower() -> bool {
    let (Some(requests), Some(events)) = (hyprland::request_socket(), hyprland::event_socket())
    else {
        return false;
    };
    // Blocks on the event stream for the life of the process, so the window events Hyprland
    // sends all the time never wake the UI thread.
    thread::Builder::new()
        .name("hyprland-corners".to_owned())
        .spawn(move || follow_reloads(&requests, &events))
        .inspect_err(|error| tracing::warn!(%error, "could not follow Hyprland's corner radius"))
        .is_ok()
}

fn follow_reloads(requests: &Path, events: &Path) {
    let mut retry = FIRST_RETRY;
    loop {
        match UnixStream::connect(events) {
            Ok(stream) => {
                retry = FIRST_RETRY;
                // A reload may have come before this connection.
                report(requests);
                hyprland::for_each_reload(stream, || report(requests));
            }
            // The path is unique to one Hyprland instance, so that instance has ended.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(error) => tracing::debug!(%error, "Hyprland's event socket is unavailable"),
        }
        thread::sleep(retry);
        retry = (retry * 2).min(LAST_RETRY);
    }
}

fn report(requests: &Path) {
    if let Some(radius) = hyprland::window_rounding(requests, RELOAD_TIMEOUT) {
        glib::idle_add_once(move || publish(radius));
    }
}

fn publish(radius: u32) {
    let windows = SHARED.with_borrow_mut(|shared| {
        if shared.radius.replace(radius) == Some(radius) {
            return Vec::new();
        }
        shared.windows.retain(WeakLater::is_live);
        shared.windows.clone()
    });
    for later in windows.iter().filter_map(WeakLater::upgrade) {
        later.then(move |app: &mut App, tx: &mut Tx| {
            if !crate::shell::adopt_window_radius(app, radius) {
                return false;
            }
            crate::shell::follow_look_tx(app, tx);
            true
        });
    }
}
