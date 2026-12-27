// SPDX-License-Identifier: MIT

//! The `wl_data_device` route through Rune's own clipboard.
//!
//! Without a data-control protocol (GNOME/Mutter), Rune binds a `wl_data_device` for its own
//! clipboard, and Mutter sends selection events only to a client's newest device, so a second
//! device of ours would never hear its own copies. This route shares Rune's device instead.
//!
//! Reads use Rune's bounded `Tx` API. Each copy retains its Rune token so completing a move
//! can withdraw that offer without clearing a newer copy. Rune reports an unechoed offer as the
//! selection, so a copy is judged refused when a `wl_display.sync` returns without an echo.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};

use rune::clipboard::{
    self as rune_cb, ClipboardOffer, ClipboardOfferToken, ClipboardSubscription, CopyError,
    clipboard_available_formats,
};
use rune::{ClipboardReadCancel, ClipboardReadError, ClipboardReadOptions};

use crate::transfer::{SourceId, SourceSpec};

use super::api::{CopyId, Error, Limits, ReadError};
use super::hub::{Job, Posters};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Rune's clipboard calls, so tests can stand in for the compositor.
pub(super) trait RuneOps: Send + Sync + 'static {
    fn subscribe(&self, callback: Arc<dyn Fn() + Send + Sync>) -> Option<ClipboardSubscription>;
    fn available_formats(&self) -> Vec<String>;
    fn read_format(
        &self,
        mime: &str,
        options: ClipboardReadOptions,
    ) -> Result<Vec<u8>, ClipboardReadError>;
    fn write_formats(&self, offer: ClipboardOffer) -> Result<ClipboardOfferToken, CopyError>;
    fn clear_offer(&self, token: ClipboardOfferToken);
    fn revision(&self) -> Option<u64>;
}

struct SystemRuneOps(Posters);

impl RuneOps for SystemRuneOps {
    fn subscribe(&self, callback: Arc<dyn Fn() + Send + Sync>) -> Option<ClipboardSubscription> {
        Some(rune_cb::on_changed(move || callback()))
    }

    fn available_formats(&self) -> Vec<String> {
        clipboard_available_formats()
    }

    fn read_format(
        &self,
        mime: &str,
        options: ClipboardReadOptions,
    ) -> Result<Vec<u8>, ClipboardReadError> {
        let post = self.0.latest().ok_or(ClipboardReadError::Cancelled)?;
        let (reply, rx) = mpsc::channel();
        let cancel = ClipboardReadCancel::new();
        let idle = options.idle_timeout.ok_or(ClipboardReadError::Failed)?;
        post(Job::RuneRead {
            mime: mime.to_owned(),
            options: options.cancel_token(cancel.clone()),
            reply,
        });
        // Keep the existing worker deadline even if the target window stops dispatching.
        rx.recv_timeout(idle).unwrap_or_else(|err| {
            cancel.cancel();
            Err(match err {
                mpsc::RecvTimeoutError::Timeout => ClipboardReadError::TimedOut,
                mpsc::RecvTimeoutError::Disconnected => ClipboardReadError::Cancelled,
            })
        })
    }

    fn write_formats(&self, offer: ClipboardOffer) -> Result<ClipboardOfferToken, CopyError> {
        rune_cb::clipboard_write_formats_with_token(offer)
    }

    fn clear_offer(&self, token: ClipboardOfferToken) {
        rune_cb::clipboard_clear_offer_if(token);
    }

    fn revision(&self) -> Option<u64> {
        rune_cb::revision()
    }
}

/// The offer a [`RuneEvent::Selection`] saw; a read for an older one fails as gone.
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

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RuneEvent {
    Selection {
        token: OfferToken,
        mimes: Option<Vec<String>>,
        from_seed: bool,
    },
    Lost(CopyId),
    /// The `wl_display.sync` sent after `copy` came back, and every earlier probe was published.
    EchoSyncDone(CopyId),
    Cleared(CopyId),
}

struct OwnedCopy {
    token: Option<ClipboardOfferToken>,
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

    fn push(&self, event: RuneEvent) {
        let mut st = lock(&self.state);
        if st.stop {
            return;
        }
        st.events.push_back(event);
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
                RuneEvent::Lost(_) | RuneEvent::EchoSyncDone(_) | RuneEvent::Cleared(_) => true,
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

fn revoke_owned_map(owned: &OwnedMap, copy: CopyId) -> Option<OwnedCopy> {
    let entry = lock(owned).remove(&copy)?;
    entry.revoked.store(true, Ordering::Release);
    Some(entry)
}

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
        revoke_owned_map(&self.owned, copy).is_some()
    }

    pub(super) fn request_seed(&self) {
        self.probe.request_seed();
    }

    /// Runs in Transfer's `wl_callback.done` hook, where Rune may not have dispatched the
    /// matching `selection` yet, so `hub::pump` hands the barrier to the probe afterwards.
    pub(super) fn record_echo_sync_done(&self, copy: CopyId) {
        lock(&self.sync_barriers).push_back(copy);
        self.posters.wake_all();
    }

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
        lock(&self.owned).insert(
            copy,
            OwnedCopy {
                revoked,
                token: None,
            },
        );
        match self.ops.write_formats(offer) {
            Ok(token) => {
                // on_lost may have run synchronously during publication.
                if let Some(entry) = lock(&self.owned).get_mut(&copy) {
                    entry.token = Some(token);
                }
                // A probe started before this write may read our own offer, which Rune
                // reports as the selection before any echo; drop it so a refused copy never
                // looks like someone else's.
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
        let Some(entry) = revoke_owned_map(&self.owned, copy) else {
            return Ok(false);
        };
        if let Some(token) = entry.token {
            self.ops.clear_offer(token);
        }
        self.probe.push(RuneEvent::Cleared(copy));
        self.posters.wake_all();
        Ok(true)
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
        let options = ClipboardReadOptions::new()
            .max_bytes(limits.max_bytes)
            .idle_timeout(limits.idle);
        let bytes = self.ops.read_format(mime, options);
        if !self.is_offer_current(token) {
            return Err(ReadError::Gone);
        }
        bytes.map_err(|err| match err {
            ClipboardReadError::TooLarge => ReadError::TooLarge,
            ClipboardReadError::TimedOut => ReadError::TimedOut,
            ClipboardReadError::Unavailable => ReadError::NothingOffered,
            ClipboardReadError::Cancelled => ReadError::Gone,
            _ => ReadError::Platform("Rune clipboard read failed".into()),
        })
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
            if revoke_owned_map(&owned, copy).is_some() {
                probe.push(RuneEvent::Lost(copy));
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
                            // Asking for the formats makes Rune dispatch its queue, so an echo
                            // already received has marked the probe dirty by now. The formats
                            // themselves prove nothing: Rune reports an unechoed offer of ours.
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
        Self::start_with(posters.clone(), Arc::new(SystemRuneOps(posters)))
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
        // No seed yet: Rune binds its device after `on_window`, so `hub::pump` seeds once a
        // handle has attached.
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

#[cfg(test)]
pub(super) mod tests;
