// SPDX-License-Identifier: MIT

//! Wayland `wl_data_device` clipboard bridge backed by Rune's native clipboard.
//!
//! On compositors without `ext_data_control_v1` or `zwlr_data_control_v1` (notably GNOME/Mutter),
//! Rune's `Host::announce_created` binds a `wl_data_device` on winit's shared `wl_display` right
//! after `on_window`. Mutter keeps only one `wl_data_device` per client in its selection resource
//! list and unlinks any earlier device, leaving a second shim-owned `wl_data_device` unable to
//! receive `wl_data_device.selection` events (which causes write echo checks to destroy the
//! source). Routing `Route::DataDevice` through Rune's clipboard shares that single
//! `wl_data_device` (tracking upstream [anomalyco/rune#523](https://github.com/anomalyco/rune/issues/523)).
//!
//! Current Rune API constraints on this route:
//! - Rune does not yet expose a direct `clipboard_clear()` function, so [`RuneHandle::clear`]
//!   revokes the copy's lazy writers locally and emits `Lost` without overwriting another client's
//!   selection.
//! - [`rune::clipboard::clipboard_read_format`] uses Rune's own format byte cap and read timeout
//!   and collapses read failures into `None`, which maps to [`ReadError::NothingOffered`] unless
//!   returned bytes exceed `Limits::max_bytes` ([`ReadError::TooLarge`]).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rune::clipboard::{
    self as rune_cb, ClipboardOffer, ClipboardSubscription, CopyError, clipboard_available_formats,
    clipboard_read_format, clipboard_write_formats,
};

use crate::transfer::{SourceId, SourceSpec};

use super::api::{CopyId, Error, Limits, ReadError};
use super::hub::Posters;

/// How long a write waits for the compositor's `wl_data_device.selection` echo before being
/// treated as silently dropped (for example, a stale input serial on Mutter).
const ECHO_TIMEOUT: Duration = Duration::from_millis(500);

/// Events delivered from Rune's clipboard callbacks to the hub's UI-thread pump.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RuneEvent {
    Selection(Option<Vec<String>>),
    Lost(CopyId),
    Refused(CopyId),
}

struct OwnedCopy {
    revoked: Arc<AtomicBool>,
}

type OwnedMap = Arc<Mutex<HashMap<CopyId, OwnedCopy>>>;
type EventQueue = Arc<Mutex<VecDeque<RuneEvent>>>;

#[derive(Default)]
struct ProbeState {
    dirty: bool,
    stop: bool,
    generation: u64,
    pending_echo: Option<(CopyId, Instant)>,
}

enum ProbeWork {
    Fetch(u64),
    EchoTimedOut(CopyId),
    Stop,
}

struct Probe {
    state: Mutex<ProbeState>,
    cvar: Condvar,
}

impl Probe {
    fn new() -> Self {
        Self {
            state: Mutex::new(ProbeState::default()),
            cvar: Condvar::new(),
        }
    }

    fn mark_dirty(&self) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.stop {
            return;
        }
        st.dirty = true;
        st.pending_echo = None;
        self.cvar.notify_one();
    }

    fn arm_write(&self, copy: CopyId, timeout: Duration) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.stop {
            return;
        }
        st.dirty = false;
        st.generation = st.generation.wrapping_add(1);
        st.pending_echo = Some((copy, Instant::now() + timeout));
        self.cvar.notify_one();
    }

    fn cancel_copy(&self, copy: CopyId, bump_generation: bool) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if bump_generation {
            st.dirty = false;
            st.generation = st.generation.wrapping_add(1);
        }
        if st.pending_echo.is_some_and(|(id, _)| id == copy) {
            st.pending_echo = None;
            self.cvar.notify_one();
        }
    }

    fn is_current(&self, generation: u64) -> bool {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        !st.stop && st.generation == generation
    }

    fn stop(&self) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.stop = true;
        st.pending_echo = None;
        self.cvar.notify_all();
    }

    fn next_work(&self) -> ProbeWork {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if st.stop {
                return ProbeWork::Stop;
            }
            if st.dirty {
                st.dirty = false;
                return ProbeWork::Fetch(st.generation);
            }
            if let Some((copy, deadline)) = st.pending_echo {
                let now = Instant::now();
                if now >= deadline {
                    st.pending_echo = None;
                    return ProbeWork::EchoTimedOut(copy);
                }
                let (guard, _) = self
                    .cvar
                    .wait_timeout(st, deadline.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner);
                st = guard;
            } else {
                st = self.cvar.wait(st).unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}

fn discard_stale_selections(events: &EventQueue) {
    events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|ev| !matches!(ev, RuneEvent::Selection(_)));
}

fn revoke_owned(owned: &OwnedMap, copy: CopyId) -> bool {
    let Some(entry) = owned
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&copy)
    else {
        return false;
    };
    entry.revoked.store(true, Ordering::Release);
    true
}

/// Cloneable handle used outside the `HUB` `RefCell` borrow for writes and clears.
#[derive(Clone)]
pub(super) struct RuneHandle {
    events: EventQueue,
    owned: OwnedMap,
    probe: Arc<Probe>,
    posters: Posters,
}

impl RuneHandle {
    pub(super) fn is_owned(&self, copy: CopyId) -> bool {
        self.owned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&copy)
    }

    pub(super) fn write(&self, spec: &SourceSpec) -> Result<(CopyId, Vec<String>), Error> {
        let copy = CopyId(SourceId::next().get());
        let revoked = Arc::new(AtomicBool::new(false));
        let (offer, mimes) = self.build_offer(spec, copy, revoked.clone());
        if mimes.is_empty() {
            return Err(Error::Empty);
        }
        self.owned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(copy, OwnedCopy { revoked });
        match clipboard_write_formats(offer) {
            Ok(()) => {
                // Arm after `clipboard_write_formats` so any pre-existing selection drained inside
                // Rune's `try_write_focused` cannot clear `pending_echo` before our write's echo.
                discard_stale_selections(&self.events);
                if self.is_owned(copy) {
                    self.probe.arm_write(copy, ECHO_TIMEOUT);
                }
                Ok((copy, mimes))
            }
            Err(err) => {
                revoke_owned(&self.owned, copy);
                Err(map_write_error(err))
            }
        }
    }

    pub(super) fn clear(&self, copy: CopyId) -> Result<bool, Error> {
        if !revoke_owned(&self.owned, copy) {
            return Ok(false);
        }
        discard_stale_selections(&self.events);
        self.probe.cancel_copy(copy, true);
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        events.push_back(RuneEvent::Lost(copy));
        events.push_back(RuneEvent::Selection(None));
        drop(events);
        self.posters.wake_all();
        Ok(true)
    }

    fn build_offer(
        &self,
        spec: &SourceSpec,
        copy: CopyId,
        revoked: Arc<AtomicBool>,
    ) -> (ClipboardOffer, Vec<String>) {
        let mut offer = ClipboardOffer::new();
        for mime in spec.mimes() {
            if let Some(writer) = spec.writer(mime).cloned() {
                let flag = revoked.clone();
                offer = offer.mime_lazy(mime, move || {
                    if flag.load(Ordering::Acquire) {
                        return None;
                    }
                    writer.get().map(|b| b.to_vec())
                });
            }
        }
        let mimes = offer.format_names();
        let owned = self.owned.clone();
        let events = self.events.clone();
        let probe = self.probe.clone();
        let posters = self.posters.clone();
        let offer = offer.on_lost(move || {
            probe.cancel_copy(copy, false);
            if revoke_owned(&owned, copy) {
                events
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push_back(RuneEvent::Lost(copy));
                posters.wake_all();
            }
        });
        (offer, mimes)
    }
}

/// Hub-owned bridge to Rune's native Wayland `wl_data_device` clipboard.
pub(super) struct RuneDevice {
    handle: RuneHandle,
    _sub: ClipboardSubscription,
}

impl Drop for RuneDevice {
    fn drop(&mut self) {
        self.handle.probe.stop();
    }
}

impl RuneDevice {
    pub(super) fn start(posters: Posters) -> Self {
        let handle = RuneHandle {
            events: Arc::new(Mutex::new(VecDeque::new())),
            owned: Arc::new(Mutex::new(HashMap::new())),
            probe: Arc::new(Probe::new()),
            posters,
        };
        handle.spawn_probe(clipboard_available_formats);
        let signal = handle.probe.clone();
        let sub = rune_cb::on_changed(move || signal.mark_dirty());
        Self { handle, _sub: sub }
    }

    pub(super) fn handle(&self) -> RuneHandle {
        self.handle.clone()
    }

    pub(super) fn is_owned(&self, copy: CopyId) -> bool {
        self.handle.is_owned(copy)
    }

    pub(super) fn drain(&self) -> Vec<RuneEvent> {
        self.handle
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect()
    }
}

impl RuneHandle {
    fn spawn_probe<F>(&self, fetch_formats: F)
    where
        F: Fn() -> Vec<String> + Send + 'static,
    {
        let probe = self.probe.clone();
        let owned = self.owned.clone();
        let events = self.events.clone();
        let posters = self.posters.clone();
        let _ = std::thread::Builder::new()
            .name("clipboard-rune-probe".into())
            .spawn(move || {
                loop {
                    match probe.next_work() {
                        ProbeWork::Stop => break,
                        ProbeWork::Fetch(generation) => {
                            let mimes = fetch_formats();
                            if !probe.is_current(generation) {
                                continue;
                            }
                            let offered = (!mimes.is_empty()).then_some(mimes);
                            events
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .push_back(RuneEvent::Selection(offered));
                            posters.wake_all();
                        }
                        ProbeWork::EchoTimedOut(copy) => {
                            if revoke_owned(&owned, copy) {
                                events
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .push_back(RuneEvent::Refused(copy));
                                posters.wake_all();
                            }
                        }
                    }
                }
            });
    }
}

fn map_write_error(err: CopyError) -> Error {
    let msg = err.to_string();
    if msg.contains("no Wayland input") {
        Error::NoSerial
    } else {
        Error::Platform(msg)
    }
}

pub(super) fn read_format(mime: &str, limits: Limits) -> Result<Vec<u8>, ReadError> {
    finish_read(clipboard_read_format(mime), limits)
}

fn finish_read(bytes: Option<Vec<u8>>, limits: Limits) -> Result<Vec<u8>, ReadError> {
    match bytes {
        Some(b) if b.len() <= limits.max_bytes => Ok(b),
        Some(_) => Err(ReadError::TooLarge),
        None => Err(ReadError::NothingOffered),
    }
}

#[cfg(test)]
mod tests;
