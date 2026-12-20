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
//! Pinned Rune (`13c3fb5`) API constraints on this route:
//! - Rune does not yet expose an owner-scoped `clipboard_clear()` API, so [`RuneHandle::clear`]
//!   returns [`Error::Refused`] for owned copies (and `Ok(false)` when already lost) instead of
//!   leaving a live Wayland offer advertising formats with revoked writers.
//! - [`rune::clipboard::clipboard_read_format`] hardcodes Rune's `MAX_FORMAT_BYTES` (32 MiB) cap
//!   and 1.5 s pipe read timeout and collapses read failures into `None`. Per-request
//!   [`Limits::idle`] timeouts and [`Limits::max_bytes`] checks up to 32 MiB are enforced here,
//!   stale selections are rejected with [`ReadError::Gone`], and `None` on a still-current offered
//!   MIME is reported as [`ReadError::Platform`] rather than [`ReadError::NothingOffered`].
//! - Rune's `QueueState::own_selection()` treats an owned offer as active while `newest` is set or
//!   `selection` is empty. After a silent refusal, seeds at the unchanged revision are suppressed
//!   so the uncancelled Rune offer cannot surface as an external offer; an external empty clear
//!   racing the exact sync RTT of a silently refused copy cannot be distinguished from our own
//!   echo through Rune `13c3fb5`'s public API.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};

use rune::clipboard::{
    self as rune_cb, ClipboardOffer, ClipboardSubscription, CopyError, clipboard_available_formats,
    clipboard_read_format, clipboard_write_formats,
};

use crate::transfer::{SourceId, SourceSpec};

use super::api::{CopyId, Error, Limits, ReadError};
use super::hub::Posters;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Platform operations delegated to Rune's clipboard (injectable for full-bridge tests).
pub(super) trait RuneOps: Send + Sync + 'static {
    fn subscribe(&self, callback: Arc<dyn Fn() + Send + Sync>) -> Option<ClipboardSubscription>;
    fn available_formats(&self) -> Vec<String>;
    fn read_format(&self, mime: &str) -> Option<Vec<u8>>;
    fn write_formats(&self, offer: ClipboardOffer) -> Result<(), CopyError>;
    fn revision(&self) -> Option<u64>;
}

struct SystemRuneOps;

impl RuneOps for SystemRuneOps {
    fn subscribe(&self, callback: Arc<dyn Fn() + Send + Sync>) -> Option<ClipboardSubscription> {
        Some(rune_cb::on_changed(move || callback()))
    }

    fn available_formats(&self) -> Vec<String> {
        clipboard_available_formats()
    }

    fn read_format(&self, mime: &str) -> Option<Vec<u8>> {
        clipboard_read_format(mime)
    }

    fn write_formats(&self, offer: ClipboardOffer) -> Result<(), CopyError> {
        clipboard_write_formats(offer)
    }

    fn revision(&self) -> Option<u64> {
        rune_cb::revision()
    }
}

/// Snapshot identity binding a [`RuneEvent::Selection`] and its reads to one observed offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct OfferToken {
    generation: u64,
    change_seq: u64,
    revision: Option<u64>,
}

impl OfferToken {
    pub(super) fn revision(self) -> Option<u64> {
        self.revision
    }

    #[cfg(test)]
    pub(super) fn for_test(generation: u64, change_seq: u64, revision: Option<u64>) -> Self {
        Self {
            generation,
            change_seq,
            revision,
        }
    }
}

/// Events delivered from Rune's clipboard callbacks to the hub's UI-thread pump.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RuneEvent {
    Selection {
        token: OfferToken,
        mimes: Option<Vec<String>>,
        from_seed: bool,
    },
    Lost(CopyId),
    /// A `wl_display.sync` barrier sent after `copy` completed and all earlier probes drained.
    EchoSyncDone(CopyId),
}

struct OwnedCopy {
    revoked: Arc<AtomicBool>,
}

type OwnedMap = Arc<Mutex<HashMap<CopyId, OwnedCopy>>>;

#[derive(Default)]
struct ProbeState {
    dirty: bool,
    seed_dirty: bool,
    stop: bool,
    generation: u64,
    change_seq: u64,
    sync_done: VecDeque<CopyId>,
    events: VecDeque<RuneEvent>,
}

enum ProbeWork {
    Fetch {
        generation: u64,
        change_seq: u64,
        from_seed: bool,
    },
    EchoSyncDone(CopyId),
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
        let mut st = lock(&self.state);
        if st.stop {
            return;
        }
        st.change_seq = st.change_seq.wrapping_add(1);
        st.dirty = true;
        self.cvar.notify_one();
    }

    fn request_seed(&self) {
        let mut st = lock(&self.state);
        if st.stop {
            return;
        }
        st.seed_dirty = true;
        self.cvar.notify_one();
    }

    /// Atomically bumps generation and discards any queued selection snapshots.
    fn invalidate_selections(&self) {
        let mut st = lock(&self.state);
        if st.stop {
            return;
        }
        st.dirty = false;
        st.seed_dirty = false;
        st.generation = st.generation.wrapping_add(1);
        st.change_seq = st.change_seq.wrapping_add(1);
        st.events
            .retain(|ev| !matches!(ev, RuneEvent::Selection { .. }));
    }

    fn commit_echo_sync(&self, copy: CopyId) {
        let mut st = lock(&self.state);
        if st.stop {
            return;
        }
        st.sync_done.push_back(copy);
        self.cvar.notify_one();
    }

    fn push_lost(&self, copy: CopyId) {
        let mut st = lock(&self.state);
        if st.stop {
            return;
        }
        st.events.push_back(RuneEvent::Lost(copy));
    }

    fn requeue_echo_if_dirty(&self, copy: CopyId) -> bool {
        let mut st = lock(&self.state);
        if st.stop {
            return true;
        }
        if st.dirty {
            st.sync_done.push_front(copy);
            return true;
        }
        false
    }

    fn requeue_fetch(&self, generation: u64, from_seed: bool) {
        let mut st = lock(&self.state);
        if st.stop || st.generation != generation {
            return;
        }
        if from_seed {
            st.seed_dirty = true;
        } else {
            st.dirty = true;
        }
    }

    /// Atomically validates `token` and enqueues the fetched selection under one lock.
    fn publish_selection(
        &self,
        token: OfferToken,
        mimes: Option<Vec<String>>,
        from_seed: bool,
    ) -> bool {
        let mut st = lock(&self.state);
        if st.stop || st.generation != token.generation || st.change_seq != token.change_seq {
            return false;
        }
        st.events.push_back(RuneEvent::Selection {
            token,
            mimes,
            from_seed,
        });
        true
    }

    fn publish_echo_sync(&self, copy: CopyId) -> bool {
        let mut st = lock(&self.state);
        if st.stop {
            return false;
        }
        st.events.push_back(RuneEvent::EchoSyncDone(copy));
        true
    }

    fn is_token_current(&self, token: OfferToken) -> bool {
        let st = lock(&self.state);
        !st.stop && st.generation == token.generation && st.change_seq == token.change_seq
    }

    fn drain(&self) -> Vec<RuneEvent> {
        let mut st = lock(&self.state);
        let generation = st.generation;
        st.events
            .drain(..)
            .filter(|ev| match ev {
                RuneEvent::Selection { token, .. } => token.generation == generation,
                RuneEvent::Lost(_) | RuneEvent::EchoSyncDone(_) => true,
            })
            .collect()
    }

    fn stop(&self) {
        let mut st = lock(&self.state);
        st.stop = true;
        st.sync_done.clear();
        self.cvar.notify_all();
    }

    fn next_work(&self) -> ProbeWork {
        let mut st = lock(&self.state);
        loop {
            if st.stop {
                return ProbeWork::Stop;
            }
            if st.dirty || st.seed_dirty {
                let from_seed = !st.dirty;
                st.dirty = false;
                st.seed_dirty = false;
                return ProbeWork::Fetch {
                    generation: st.generation,
                    change_seq: st.change_seq,
                    from_seed,
                };
            }
            if let Some(copy) = st.sync_done.pop_front() {
                return ProbeWork::EchoSyncDone(copy);
            }
            st = self.cvar.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn revoke_owned_map(owned: &OwnedMap, copy: CopyId) -> bool {
    let Some(entry) = lock(owned).remove(&copy) else {
        return false;
    };
    entry.revoked.store(true, Ordering::Release);
    true
}

/// Cloneable handle used outside the `HUB` `RefCell` borrow for writes, clears, and reads.
#[derive(Clone)]
pub(super) struct RuneHandle {
    ops: Arc<dyn RuneOps>,
    owned: OwnedMap,
    probe: Arc<Probe>,
    sync_barriers: Arc<Mutex<VecDeque<CopyId>>>,
    posters: Posters,
}

impl RuneHandle {
    pub(super) fn is_owned(&self, copy: CopyId) -> bool {
        lock(&self.owned).contains_key(&copy)
    }

    pub(super) fn revoke_owned(&self, copy: CopyId) -> bool {
        revoke_owned_map(&self.owned, copy)
    }

    pub(super) fn request_seed(&self) {
        self.probe.request_seed();
    }

    /// Called from Transfer's `wl_callback.done` hook on the UI thread (before Rune dispatches
    /// its own `wl_data_device` queue in the same turn); defers commitment to `hub::pump`.
    pub(super) fn record_echo_sync_done(&self, copy: CopyId) {
        lock(&self.sync_barriers).push_back(copy);
        self.posters.wake_all();
    }

    /// Commits completed `wl_display.sync` barriers after Rune's queue has dispatched for the turn.
    pub(super) fn flush_echo_syncs(&self) {
        let copies: Vec<CopyId> = lock(&self.sync_barriers).drain(..).collect();
        for copy in copies {
            self.probe.commit_echo_sync(copy);
        }
    }

    pub(super) fn is_offer_current(&self, token: OfferToken) -> bool {
        self.probe.is_token_current(token) && self.ops.revision() == token.revision
    }

    pub(super) fn write(&self, spec: &SourceSpec) -> Result<(CopyId, Vec<String>), Error> {
        let copy = CopyId(SourceId::next().get());
        let revoked = Arc::new(AtomicBool::new(false));
        let (offer, mimes) = self.build_offer(spec, copy, revoked.clone());
        if mimes.is_empty() {
            return Err(Error::Empty);
        }
        lock(&self.owned).insert(copy, OwnedCopy { revoked });
        match self.ops.write_formats(offer) {
            Ok(()) => {
                // Atomically invalidate any in-flight pre-write probe and discard any pre-write
                // selection drained inside Rune's `try_write_focused` before `set_selection`, so
                // a refused copy cannot trigger a self-read via Rune's `own_selection().newest`.
                self.probe.invalidate_selections();
                Ok((copy, mimes))
            }
            Err(err) => {
                self.revoke_owned(copy);
                Err(map_write_error(err))
            }
        }
    }

    pub(super) fn clear(&self, copy: CopyId) -> Result<bool, Error> {
        if !self.is_owned(copy) {
            return Ok(false);
        }
        Err(Error::Refused(
            "clearing a selection is not supported on this Wayland data-device route",
        ))
    }

    pub(super) fn read_offer(
        &self,
        token: OfferToken,
        mime: &str,
        limits: Limits,
    ) -> Result<Vec<u8>, ReadError> {
        if !self.is_offer_current(token) {
            return Err(ReadError::Gone);
        }
        if limits.idle.is_zero() {
            return Err(ReadError::TimedOut);
        }
        let (tx, rx) = mpsc::channel();
        let ops = self.ops.clone();
        let mime = mime.to_owned();
        if let Err(e) = std::thread::Builder::new()
            .name("clipboard-rune-read-io".into())
            .spawn(move || {
                let _ = tx.send(ops.read_format(&mime));
            })
        {
            return Err(ReadError::Platform(format!("no thread for the read: {e}")));
        }
        let bytes = match rx.recv_timeout(limits.idle) {
            Ok(bytes) => bytes,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(if self.is_offer_current(token) {
                    ReadError::TimedOut
                } else {
                    ReadError::Gone
                });
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(ReadError::Platform("clipboard read worker exited".into()));
            }
        };
        if !self.is_offer_current(token) {
            return Err(ReadError::Gone);
        }
        finish_read(bytes, limits)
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
        let probe = self.probe.clone();
        let posters = self.posters.clone();
        let offer = offer.on_lost(move || {
            if revoke_owned_map(&owned, copy) {
                probe.push_lost(copy);
                posters.wake_all();
            }
        });
        (offer, mimes)
    }

    fn spawn_probe(&self) {
        let probe = self.probe.clone();
        let ops = self.ops.clone();
        let posters = self.posters.clone();
        let _ = std::thread::Builder::new()
            .name("clipboard-rune-probe".into())
            .spawn(move || {
                loop {
                    match probe.next_work() {
                        ProbeWork::Stop => break,
                        ProbeWork::Fetch {
                            generation,
                            change_seq,
                            from_seed,
                        } => {
                            let rev_before = ops.revision();
                            let mimes = ops.available_formats();
                            let rev_after = ops.revision();
                            if rev_before != rev_after {
                                probe.requeue_fetch(generation, from_seed);
                                continue;
                            }
                            let token = OfferToken {
                                generation,
                                change_seq,
                                revision: rev_before,
                            };
                            let offered = (!mimes.is_empty()).then_some(mimes);
                            if probe.publish_selection(token, offered, from_seed) {
                                posters.wake_all();
                            }
                        }
                        ProbeWork::EchoSyncDone(copy) => {
                            // Pump Rune's `wl_data_device` queue so any `wl_data_device.selection`
                            // queued before `wl_callback.done` fires `on_changed` even when
                            // `transfer.dispatch()` ran mid-turn. Ignore the returned formats
                            // unless `on_changed` marked `dirty`, so Rune's `own_selection()`
                            // cannot spoof an echo for a silently refused copy.
                            let _ = ops.available_formats();
                            if probe.requeue_echo_if_dirty(copy) {
                                continue;
                            }
                            if probe.publish_echo_sync(copy) {
                                posters.wake_all();
                            }
                        }
                    }
                }
            });
    }
}

/// Hub-owned bridge to Rune's native Wayland `wl_data_device` clipboard.
pub(super) struct RuneDevice {
    handle: RuneHandle,
    _sub: Option<ClipboardSubscription>,
}

impl Drop for RuneDevice {
    fn drop(&mut self) {
        self.handle.probe.stop();
    }
}

impl RuneDevice {
    pub(super) fn start(posters: Posters) -> Self {
        Self::start_with(posters, Arc::new(SystemRuneOps))
    }

    pub(super) fn start_with(posters: Posters, ops: Arc<dyn RuneOps>) -> Self {
        let handle = RuneHandle {
            ops: ops.clone(),
            owned: Arc::new(Mutex::new(HashMap::new())),
            probe: Arc::new(Probe::new()),
            sync_barriers: Arc::new(Mutex::new(VecDeque::new())),
            posters,
        };
        let signal = handle.probe.clone();
        let sub = ops.subscribe(Arc::new(move || signal.mark_dirty()));
        // Initial seeding is deferred to `hub::pump` via `register_handle` so it runs strictly
        // after Rune's `Host::hold_wayland_clipboard()` on GNOME/Mutter.
        handle.spawn_probe();
        Self { handle, _sub: sub }
    }

    pub(super) fn revision(&self) -> Option<u64> {
        self.handle.ops.revision()
    }

    pub(super) fn handle(&self) -> RuneHandle {
        self.handle.clone()
    }

    pub(super) fn is_owned(&self, copy: CopyId) -> bool {
        self.handle.is_owned(copy)
    }

    pub(super) fn revoke_owned(&self, copy: CopyId) -> bool {
        self.handle.revoke_owned(copy)
    }

    pub(super) fn request_seed(&self) {
        self.handle.request_seed();
    }

    pub(super) fn flush_echo_syncs(&self) {
        self.handle.flush_echo_syncs();
    }

    pub(super) fn drain(&self) -> Vec<RuneEvent> {
        self.handle.probe.drain()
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

fn finish_read(bytes: Option<Vec<u8>>, limits: Limits) -> Result<Vec<u8>, ReadError> {
    match bytes {
        Some(b) if b.len() <= limits.max_bytes => Ok(b),
        Some(_) => Err(ReadError::TooLarge),
        None => Err(ReadError::Platform(
            "Rune clipboard read failed (exceeded 32 MiB limit, timed out, or peer closed)".into(),
        )),
    }
}

#[cfg(test)]
pub(super) mod tests;
