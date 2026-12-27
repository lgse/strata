// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rune::clipboard::{ClipboardOffer, ClipboardOfferToken, ClipboardSubscription, CopyError};

use crate::clipboard::api::{Limits, ReadError};
use crate::clipboard::files::{GNOME_COPIED_FILES, KDE_CUT_SELECTION, URI_LIST};
use crate::clipboard::hub::{Job, Posters};
use crate::transfer::{SourceSpec, Writer};

use super::{ClipboardReadError, ClipboardReadOptions, RuneDevice, RuneEvent, RuneOps};

type FormatsHook = Box<dyn FnMut(&mut FakeState) -> Vec<String> + Send>;
type ReadHook = Box<dyn FnMut(&mut FakeState, &str) -> Option<Vec<u8>> + Send>;
type GateRx = Arc<Mutex<mpsc::Receiver<()>>>;
type FormatsBarrier = (mpsc::Sender<()>, GateRx);

pub(in crate::clipboard) enum WriteBehavior {
    Accept,
    SilentRefuse,
    Fail(String),
}

pub(in crate::clipboard) struct FakeState {
    pub(in crate::clipboard) revision: Option<u64>,
    pub(in crate::clipboard) mimes: Vec<String>,
    pub(in crate::clipboard) payloads: HashMap<String, Option<Vec<u8>>>,
    pub(in crate::clipboard) owned_offer: Option<ClipboardOffer>,
    token: Option<ClipboardOfferToken>,
    /// Mirrors Rune's `OwnedClipboard::newest`: stays true until a `selection` event arrives.
    pub(in crate::clipboard) owned_newest: bool,
    pub(in crate::clipboard) write_behavior: WriteBehavior,
    pub(in crate::clipboard) formats_hook: Option<FormatsHook>,
    pub(in crate::clipboard) read_hook: Option<ReadHook>,
    pub(in crate::clipboard) on_changed: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            revision: Some(1),
            mimes: Vec::new(),
            payloads: HashMap::new(),
            owned_offer: None,
            token: None,
            owned_newest: false,
            write_behavior: WriteBehavior::Accept,
            formats_hook: None,
            read_hook: None,
            on_changed: None,
        }
    }
}

pub(in crate::clipboard) struct FakeRuneOps {
    pub(in crate::clipboard) state: Mutex<FakeState>,
    read_delay: Mutex<Option<GateRx>>,
    formats_barrier: Mutex<Option<FormatsBarrier>>,
    formats_done: Mutex<Option<mpsc::Sender<()>>>,
    read_count: AtomicUsize,
}

impl FakeRuneOps {
    pub(in crate::clipboard) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeState::default()),
            read_delay: Mutex::new(None),
            formats_barrier: Mutex::new(None),
            formats_done: Mutex::new(None),
            read_count: AtomicUsize::new(0),
        })
    }

    pub(in crate::clipboard) fn set_initial(
        &self,
        revision: Option<u64>,
        mimes: Vec<String>,
        payloads: Vec<(&str, Option<Vec<u8>>)>,
    ) {
        let mut st = self.state.lock().unwrap();
        st.revision = revision;
        st.mimes = mimes;
        st.payloads = payloads
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
    }

    pub(in crate::clipboard) fn set_external(
        &self,
        mimes: Vec<String>,
        payloads: Vec<(&str, Option<Vec<u8>>)>,
        notify: bool,
    ) {
        self.set_external_ordered(mimes, payloads, notify, false);
    }

    /// Simulates an external takeover; when `notify_before_lost` is true, `on_changed` fires
    /// before `wl_data_source.cancelled` (`fire_lost`).
    pub(in crate::clipboard) fn set_external_ordered(
        &self,
        mimes: Vec<String>,
        payloads: Vec<(&str, Option<Vec<u8>>)>,
        notify: bool,
        notify_before_lost: bool,
    ) {
        let (lost, cb) = {
            let mut st = self.state.lock().unwrap();
            st.revision = st.revision.map(|r| r + 1);
            st.mimes = mimes;
            st.payloads = payloads
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect();
            st.owned_newest = false;
            let lost = if matches!(st.write_behavior, WriteBehavior::Accept) {
                st.owned_offer.take()
            } else {
                None
            };
            (lost, notify.then(|| st.on_changed.clone()).flatten())
        };
        if notify_before_lost {
            if let Some(cb) = cb {
                cb();
            }
            if let Some(offer) = lost {
                offer.fire_lost();
            }
        } else {
            if let Some(offer) = lost {
                offer.fire_lost();
            }
            if let Some(cb) = cb {
                cb();
            }
        }
    }

    pub(in crate::clipboard) fn emit_echo_for_owned(&self) {
        let cb = {
            let mut st = self.state.lock().unwrap();
            st.revision = st.revision.map(|r| r + 1);
            st.owned_newest = false;
            if let Some(offer) = &st.owned_offer {
                st.mimes = offer.format_names();
            }
            st.on_changed.clone()
        };
        if let Some(cb) = cb {
            cb();
        }
    }

    pub(in crate::clipboard) fn fire_owned_lost(&self) {
        let lost = {
            let mut st = self.state.lock().unwrap();
            st.owned_newest = false;
            st.owned_offer.take()
        };
        if let Some(offer) = lost {
            offer.fire_lost();
        }
    }

    pub(in crate::clipboard) fn set_write_behavior(&self, behavior: WriteBehavior) {
        self.state.lock().unwrap().write_behavior = behavior;
    }

    pub(in crate::clipboard) fn block_next_read(&self) -> mpsc::Sender<()> {
        let (tx, rx) = mpsc::channel();
        *self.read_delay.lock().unwrap() = Some(Arc::new(Mutex::new(rx)));
        tx
    }

    pub(in crate::clipboard) fn block_next_formats(
        &self,
    ) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (enter_tx, enter_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *self.formats_barrier.lock().unwrap() = Some((enter_tx, Arc::new(Mutex::new(release_rx))));
        (enter_rx, release_tx)
    }

    pub(in crate::clipboard) fn watch_next_formats(&self) -> mpsc::Receiver<()> {
        let (tx, rx) = mpsc::channel();
        *self.formats_done.lock().unwrap() = Some(tx);
        rx
    }

    pub(in crate::clipboard) fn read_calls(&self) -> usize {
        self.read_count.load(Ordering::SeqCst)
    }
}

impl RuneOps for FakeRuneOps {
    fn subscribe(&self, callback: Arc<dyn Fn() + Send + Sync>) -> Option<ClipboardSubscription> {
        self.state.lock().unwrap().on_changed = Some(callback);
        None
    }

    fn available_formats(&self) -> Vec<String> {
        if let Some((enter, release)) = self.formats_barrier.lock().unwrap().take() {
            let _ = enter.send(());
            let _ = release.lock().unwrap().recv();
        }
        let result = {
            let mut st = self.state.lock().unwrap();
            if let Some(mut hook) = st.formats_hook.take() {
                let res = hook(&mut st);
                if st.formats_hook.is_none() {
                    st.formats_hook = Some(hook);
                }
                res
            } else if st.owned_newest
                && let Some(offer) = &st.owned_offer
            {
                // Mirrors Rune's `QueueState::own_selection()` returning `owned` while `newest`.
                offer.format_names()
            } else {
                st.mimes.clone()
            }
        };
        if let Some(done) = self.formats_done.lock().unwrap().take() {
            let _ = done.send(());
        }
        result
    }

    fn read_format(
        &self,
        mime: &str,
        options: ClipboardReadOptions,
    ) -> Result<Vec<u8>, ClipboardReadError> {
        self.read_count.fetch_add(1, Ordering::SeqCst);
        if let Some(rx) = self.read_delay.lock().unwrap().take() {
            rx.lock()
                .unwrap()
                .recv_timeout(options.idle_timeout.unwrap())
                .map_err(|_| ClipboardReadError::TimedOut)?;
        }
        let mut st = self.state.lock().unwrap();
        if let Some(mut hook) = st.read_hook.take() {
            let res = hook(&mut st, mime);
            if st.read_hook.is_none() {
                st.read_hook = Some(hook);
            }
            return options.apply_to_bytes(res);
        }
        options.apply_to_bytes(st.payloads.get(mime).cloned().flatten())
    }

    fn write_formats(&self, offer: ClipboardOffer) -> Result<ClipboardOfferToken, CopyError> {
        let mut st = self.state.lock().unwrap();
        match &st.write_behavior {
            WriteBehavior::Fail(msg) => {
                let err = CopyError::Failed(msg.clone());
                drop(st);
                offer.fire_lost();
                Err(err)
            }
            WriteBehavior::Accept | WriteBehavior::SilentRefuse => {
                st.owned_newest = true;
                let token = ClipboardOfferToken::next();
                st.token = Some(token);
                let old = st.owned_offer.replace(offer);
                drop(st);
                if let Some(old) = old {
                    old.fire_lost();
                }
                Ok(token)
            }
        }
    }

    fn clear_offer(&self, token: ClipboardOfferToken) {
        let mut st = self.state.lock().unwrap();
        if st.token == Some(token) {
            st.token = None;
            st.owned_newest = false;
        }
    }

    fn revision(&self) -> Option<u64> {
        self.state.lock().unwrap().revision
    }
}

fn test_posters() -> (Posters, Arc<AtomicBool>, mpsc::Receiver<()>) {
    let posters = Posters::default();
    let (tx, rx) = mpsc::channel();
    let pending = Arc::new(AtomicBool::new(false));
    posters.set(
        1,
        Arc::new(move |_: Job| {
            let _ = tx.send(());
        }),
        pending.clone(),
    );
    (posters, pending, rx)
}

fn wait_events(dev: &RuneDevice, pending: &AtomicBool, rx: &mpsc::Receiver<()>) -> Vec<RuneEvent> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let events = dev.drain();
        if !events.is_empty() {
            pending.store(false, Ordering::SeqCst);
            return events;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out waiting for RuneDevice event");
        let _ = rx.recv_timeout(left.min(Duration::from_millis(50)));
        pending.store(false, Ordering::SeqCst);
    }
}

#[test]
fn start_defers_seed_until_requested_and_retries_mid_fetch_revision_change() {
    let ops = FakeRuneOps::new();
    ops.set_initial(
        Some(7),
        vec![GNOME_COPIED_FILES.to_owned(), URI_LIST.to_owned()],
        vec![],
    );
    let (posters, pending, rx) = test_posters();
    let dev = RuneDevice::start_with(posters, ops.clone());
    // Must not eagerly probe inside start_with (which runs before Rune's hold_wayland_clipboard).
    assert!(dev.drain().is_empty());

    dev.request_seed();
    let seeded = wait_events(&dev, &pending, &rx);
    assert_eq!(seeded.len(), 1);
    match &seeded[0] {
        RuneEvent::Selection {
            token,
            mimes,
            from_seed,
        } => {
            assert_eq!(token.revision(), Some(7));
            assert_eq!(
                mimes.as_deref(),
                Some(&[GNOME_COPIED_FILES.to_owned(), URI_LIST.to_owned()][..])
            );
            assert!(*from_seed);
        }
        other => panic!("expected seeded Selection, got {other:?}"),
    }

    // Revision changes while available_formats is running: probe retries and only publishes the
    // consistent snapshot.
    let step = Arc::new(AtomicU64::new(0));
    let step_ref = step.clone();
    ops.state.lock().unwrap().formats_hook = Some(Box::new(move |st| {
        if step_ref.fetch_add(1, Ordering::SeqCst) == 0 {
            st.revision = Some(9);
            vec!["text/stale".to_owned()]
        } else {
            vec!["text/fresh".to_owned()]
        }
    }));
    ops.set_external(vec!["text/fresh".to_owned()], vec![], true);
    let events = wait_events(&dev, &pending, &rx);
    assert_eq!(events.len(), 1);
    match &events[0] {
        RuneEvent::Selection {
            token,
            mimes,
            from_seed,
        } => {
            assert_eq!(token.revision(), Some(9));
            assert_eq!(mimes.as_deref(), Some(&["text/fresh".to_owned()][..]));
            assert!(!*from_seed);
        }
        other => panic!("expected consistent Selection, got {other:?}"),
    }
}

#[test]
fn clear_revokes_owned_writers_once_and_reports_cleared() {
    let ops = FakeRuneOps::new();
    let (posters, pending, rx) = test_posters();
    let dev = RuneDevice::start_with(posters, ops.clone());

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = calls.clone();
    let spec = SourceSpec::new()
        .with(
            GNOME_COPIED_FILES,
            Writer::lazy(move || {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                b"cut\nfile:///tmp/demo.txt".to_vec()
            }),
        )
        .with("bad mime with spaces", Writer::bytes(*b"ignored"))
        .with(URI_LIST, Writer::bytes(*b"file:///tmp/demo.txt\r\n"))
        .with(KDE_CUT_SELECTION, Writer::bytes(*b"1"));

    let handle = dev.handle();
    let (copy, mimes) = handle.write(&spec).expect("write");
    assert_eq!(mimes, vec![GNOME_COPIED_FILES, URI_LIST, KDE_CUT_SELECTION]);
    assert!(handle.is_owned(copy));

    // Withdraw the native offer and deny pending reads before the loss callback arrives.
    assert_eq!(handle.clear(copy), Ok(true));
    assert!(!ops.state.lock().unwrap().owned_newest);
    assert!(!handle.is_owned(copy));
    assert_eq!(
        wait_events(&dev, &pending, &rx),
        vec![RuneEvent::Cleared(copy)]
    );
    let resolved = ops
        .state
        .lock()
        .unwrap()
        .owned_offer
        .as_ref()
        .expect("offer still on the compositor")
        .resolve(GNOME_COPIED_FILES);
    assert_eq!(resolved, None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Losing the offer afterwards reports nothing more, and a second clear has nothing to do.
    ops.fire_owned_lost();
    assert_eq!(handle.clear(copy), Ok(false));
    assert!(dev.drain().is_empty());
}

#[test]
fn atomic_publish_drops_obsolete_probe_across_write() {
    let ops = FakeRuneOps::new();
    let (posters, pending, rx) = test_posters();
    let dev = RuneDevice::start_with(posters, ops.clone());

    let (enter_rx, release_tx) = ops.block_next_formats();
    ops.set_external(vec!["text/obsolete".to_owned()], vec![], true);
    assert!(enter_rx.recv_timeout(Duration::from_secs(2)).is_ok());

    let handle = dev.handle();
    let spec = SourceSpec::new().with("text/plain;charset=utf-8", Writer::bytes(*b"ours"));
    let (copy, _) = handle.write(&spec).expect("write");
    let _ = release_tx.send(());

    // Queue a sync barrier after the write: because the probe processes work in FIFO order,
    // seeing EchoSyncDone proves the blocked Fetch already finished and was dropped atomically.
    handle.record_echo_sync_done(copy);
    handle.flush_echo_syncs();
    let events = wait_events(&dev, &pending, &rx);
    assert_eq!(events, vec![RuneEvent::EchoSyncDone(copy)]);
}

#[test]
fn push_lost_does_not_drop_in_flight_takeover_selection_or_invalidate_token() {
    let ops = FakeRuneOps::new();
    let (posters, pending, rx) = test_posters();
    let dev = RuneDevice::start_with(posters, ops.clone());
    let handle = dev.handle();

    let spec = SourceSpec::new().with("text/plain", Writer::bytes(*b"ours"));
    let (copy, _) = handle.write(&spec).expect("write");

    // Mode A: on_changed fires first and starts Fetch; fire_lost runs while Fetch is in flight.
    let (enter_rx, release_tx) = ops.block_next_formats();
    {
        let mut st = ops.state.lock().unwrap();
        st.revision = Some(20);
        st.mimes = vec!["text/plain".to_owned()];
        st.payloads
            .insert("text/plain".to_owned(), Some(b"takeover".to_vec()));
        st.owned_newest = false;
        let cb = st.on_changed.clone().unwrap();
        drop(st);
        cb();
    }
    assert!(enter_rx.recv_timeout(Duration::from_secs(2)).is_ok());
    ops.fire_owned_lost();
    let _ = release_tx.send(());

    let mut all = Vec::new();
    while !all.iter().any(|e| matches!(e, RuneEvent::Selection { .. }))
        || !all.contains(&RuneEvent::Lost(copy))
    {
        all.extend(wait_events(&dev, &pending, &rx));
    }
    let token = all
        .iter()
        .find_map(|e| match e {
            RuneEvent::Selection { token, .. } => Some(*token),
            _ => None,
        })
        .expect("takeover Selection must not be dropped by Lost");
    assert_eq!(
        handle.read_offer(token, "text/plain", Limits::default()),
        Ok(b"takeover".to_vec())
    );
}

#[test]
fn a_stalled_window_cannot_start_a_clipboard_transfer_after_the_worker_times_out() {
    let (send, queued) = mpsc::channel();
    let posters = Posters::default();
    posters.set(
        1,
        Arc::new(move |job| send.send(job).unwrap()),
        Arc::new(AtomicBool::new(false)),
    );
    let ops = super::SystemRuneOps(posters);
    let options = ClipboardReadOptions::new().idle_timeout(Duration::from_millis(20));
    assert_eq!(
        ops.read_format(URI_LIST, options),
        Err(ClipboardReadError::TimedOut)
    );
    let Job::RuneRead { options, .. } = queued.try_recv().unwrap() else {
        panic!("expected a clipboard read");
    };
    assert!(options.is_cancelled());
}

#[test]
fn read_offer_binds_to_token_enforces_limits_and_distinguishes_errors() {
    let ops = FakeRuneOps::new();
    ops.set_initial(
        Some(10),
        vec![
            "text/plain".to_owned(),
            "application/octet-stream".to_owned(),
        ],
        vec![
            ("text/plain", Some(b"hello".to_vec())),
            ("application/octet-stream", None),
        ],
    );
    let (posters, pending, rx) = test_posters();
    let dev = RuneDevice::start_with(posters, ops.clone());
    dev.request_seed();
    let seeded = wait_events(&dev, &pending, &rx);
    let RuneEvent::Selection { token, .. } = seeded[0] else {
        panic!("expected Selection");
    };
    let handle = dev.handle();

    // Within limits.
    assert_eq!(
        handle.read_offer(token, "text/plain", Limits::default()),
        Ok(b"hello".to_vec())
    );
    // Exceeds caller max_bytes -> TooLarge.
    let small = Limits {
        max_bytes: 4,
        idle: Duration::from_secs(1),
    };
    assert_eq!(
        handle.read_offer(token, "text/plain", small),
        Err(ReadError::TooLarge)
    );
    // Zero idle -> TimedOut without blocking.
    assert_eq!(
        handle.read_offer(
            token,
            "text/plain",
            Limits {
                max_bytes: 64,
                idle: Duration::ZERO,
            }
        ),
        Err(ReadError::TimedOut)
    );
    assert_eq!(
        handle.read_offer(token, "application/octet-stream", Limits::default()),
        Err(ReadError::NothingOffered)
    );
    // Slow read exceeds caller's idle -> TimedOut.
    let release = ops.block_next_read();
    let short_idle = Limits {
        max_bytes: 64,
        idle: Duration::from_millis(30),
    };
    assert_eq!(
        handle.read_offer(token, "text/plain", short_idle),
        Err(ReadError::TimedOut)
    );
    let _ = release.send(());

    // Selection changes mid-read (simulating Rune returning bytes from a newer selection):
    // post-read revision check rejects the newer bytes with Gone.
    ops.state.lock().unwrap().read_hook = Some(Box::new(|st, _| {
        st.revision = Some(11);
        Some(b"from-newer-selection".to_vec())
    }));
    assert_eq!(
        handle.read_offer(token, "text/plain", Limits::default()),
        Err(ReadError::Gone)
    );
    ops.state.lock().unwrap().read_hook = None;

    // Pre-read check rejects stale token immediately without invoking Rune's read_format.
    let before = ops.read_calls();
    assert_eq!(
        handle.read_offer(token, "text/plain", Limits::default()),
        Err(ReadError::Gone)
    );
    assert_eq!(ops.read_calls(), before);
}
