// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::clipboard::api::{
    Change, CopyId, CopyState, Data, Error, Limits, Lost, ReadError, Route, Selection,
    Status as ClipStatus,
};
use crate::clipboard::book::Book;
use crate::clipboard::files::{Files, GNOME_COPIED_FILES, KDE_CUT_SELECTION, URI_LIST};
use crate::clipboard::handle::TestRoute;
use crate::transfer::{
    self, SelectionOffer, SourceSpec, Status, Transfer, Unsupported, Writer, windows,
};

use super::super::rune_device::tests::{FakeRuneOps, WriteBehavior};
use super::super::rune_device::{OfferToken, RuneDevice, RuneEvent, RuneHandle};
use super::{
    Attach, HUB, Hub, Inflight, Job, Posters, PumpOut, RemoteOffer, Sink, apply_rune_event, clear,
    coalesce_push, copy, offered as hub_offered, pump, read, read_files, read_theirs,
    register_handle, resolve_route, state, use_rune_device, with,
};

const C: Selection = Selection::Clipboard;
const P: Selection = Selection::Primary;

struct DummySink;
impl Sink for DummySink {
    fn queue(&self, _: Change) {}
}

struct RecordingSink(RefCell<Vec<Change>>);
impl RecordingSink {
    fn new() -> Rc<Self> {
        Rc::new(Self(RefCell::new(Vec::new())))
    }

    fn take(&self) -> Vec<Change> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}
impl Sink for RecordingSink {
    fn queue(&self, change: Change) {
        self.0.borrow_mut().push(change);
    }
}

struct HubGuard;
impl Drop for HubGuard {
    fn drop(&mut self) {
        HUB.with(|h| {
            *h.borrow_mut() = None;
        });
    }
}

struct GateOffer(Vec<String>, AtomicUsize, Mutex<Vec<transfer::Done>>);
impl transfer::ReadOffer for GateOffer {
    fn mimes(&self) -> &[String] {
        &self.0
    }
    fn read(&self, _: &str, _: transfer::ReadLimits, done: transfer::Done) {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.2.lock().unwrap().push(done);
    }
}

fn offered(selection: Selection, mime: &str) -> Change {
    Change::Offered {
        selection,
        mimes: vec![mime.into()],
    }
}

fn win(key: &str) -> rune::WindowHandle {
    let spec = rune::AppSpec::new("clip", (80.0, 60.0), || (), |_, _| rune::el());
    rune::open_window(rune::WindowSpec::from_app(key, rune::App::new(spec)))
}

fn stub_transfer(shared: bool, unsupported: Option<Unsupported>) -> Transfer {
    Transfer::stub_for_test(Status {
        backend: "wayland",
        shared,
        own: false,
        data_control: None,
        unsupported,
        x11: false,
    })
}

fn cnt(n: &AtomicUsize) -> usize {
    n.load(Ordering::Relaxed)
}

#[test]
fn coalesce_posters_route_rollback_reattach_and_inflight_sharing() {
    let mut q = VecDeque::new();
    let lost = Change::Lost {
        selection: C,
        copy: CopyId(1),
        why: Lost::Taken,
    };
    for ch in [
        lost.clone(),
        offered(C, "text/uri-list"),
        offered(P, "text/plain"),
        offered(C, "text/plain"),
        Change::Emptied { selection: C },
        offered(C, "image/png"),
    ] {
        coalesce_push(&mut q, ch);
    }
    let got: Vec<_> = q.into_iter().collect();
    assert_eq!(
        got,
        [lost, offered(P, "text/plain"), offered(C, "image/png")]
    );
    let mut q = VecDeque::new();
    let hold = Change::Holding {
        selection: C,
        copy: CopyId(2),
    };
    coalesce_push(&mut q, offered(C, "text/uri-list"));
    coalesce_push(&mut q, hold.clone());
    assert_eq!(q.into_iter().collect::<Vec<_>>(), [hold]);

    let posters = Posters::default();
    let (wa, wb) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (pa, pb) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    for (id, w, p) in [(1, &wa, &pa), (2, &wb, &pb)] {
        let w = w.clone();
        posters.set(
            id,
            Arc::new(move |_| {
                w.fetch_add(1, Ordering::Relaxed);
            }),
            p.clone(),
        );
    }
    for _ in 0..3 {
        posters.wake_all();
    }
    assert_eq!((cnt(&wa), cnt(&wb)), (1, 1));
    assert!(posters.remove(2) && !posters.remove(2) && posters.len() == 1);
    pa.store(false, Ordering::SeqCst);
    pb.store(false, Ordering::SeqCst);
    posters.wake_all();
    assert_eq!((cnt(&wa), cnt(&wb)), (2, 1));

    let w = win("clip-fail");
    let stub = stub_transfer(false, Some(Unsupported::NoSharedDisplay));
    stub.attach_owner_unpruned(w.clone(), windows::DIRECT);
    stub.attach_owner_unpruned(w, windows::CLIPBOARD);
    assert!(matches!(
        resolve_route(&stub, "clip-fail"),
        Err(Error::Unsupported(_))
    ));
    assert!(!stub.has_owner("clip-fail", windows::CLIPBOARD));
    assert!(stub.has_owner("clip-fail", windows::DIRECT));

    // Reattaching handle releases old window key only once unshared.
    let transfer = stub_transfer(true, None);
    let sub = transfer.subscribe(|| {});
    let status = ClipStatus {
        backend: "wayland",
        route: Route::DataDevice,
        hears_unfocused: false,
        primary: false,
        keeps_after_exit: false,
        xwayland: false,
        unsupported: None,
    };
    let mut hub = Hub {
        transfer,
        sub,
        route: Route::DataDevice,
        status,
        book: Book::default(),
        rune: None,
        rune_offer: None,
        rune_seed_pending: false,
        rune_stale_rev: None,
        offers: HashMap::new(),
        next_offer: 0,
        inflight: Inflight::default(),
        specs: HashMap::new(),
        sinks: Vec::new(),
        window_keys: HashMap::new(),
        posters: Posters::default(),
        failed: false,
    };
    let (wa, wb) = (win("win-a"), win("win-b"));
    let (s1, s2): (Rc<dyn Sink>, Rc<dyn Sink>) = (Rc::new(DummySink), Rc::new(DummySink));
    let p = Arc::new(AtomicBool::new(false));
    let attach = |hub: &mut Hub, id, w: &rune::WindowHandle, s: &Rc<dyn Sink>| {
        hub.transfer
            .attach_owner_unpruned(w.clone(), windows::CLIPBOARD);
        let a = Attach {
            window: w,
            id,
            sink: Rc::downgrade(s),
            poster: Arc::new(|_: Job| {}),
            pump_pending: p.clone(),
            test: TestRoute::default(),
        };
        register_handle(hub, a, true);
    };
    attach(&mut hub, 1, &wa, &s1);
    attach(&mut hub, 2, &wa, &s2);
    attach(&mut hub, 1, &wb, &s1);
    assert!(hub.transfer.has_owner("win-a", windows::CLIPBOARD));
    assert!(hub.transfer.has_owner("win-b", windows::CLIPBOARD));
    attach(&mut hub, 2, &wb, &s2);
    assert!(!hub.transfer.has_owner("win-a", windows::CLIPBOARD));
    assert!(hub.transfer.has_owner("win-b", windows::CLIPBOARD));

    // Concurrent reads of the same offer/MIME share one platform read.
    let gate = Arc::new(GateOffer(
        vec!["text/uri-list".into()],
        AtomicUsize::new(0),
        Mutex::default(),
    ));
    let remote = RemoteOffer {
        serial: 7,
        offer: SelectionOffer(gate.clone()),
        inflight: Inflight::default(),
    };
    let lim = Limits {
        max_bytes: 64 << 10,
        ..Limits::default()
    };
    type Results = Mutex<Vec<Result<Vec<u8>, ReadError>>>;
    let got: Arc<Results> = Arc::default();
    for _ in 0..3 {
        let g = got.clone();
        let cb = Box::new(move |r| g.lock().unwrap().push(r));
        read_theirs(&remote, "text/uri-list", lim, cb);
    }
    assert_eq!(gate.1.load(Ordering::SeqCst), 1);
    gate.2.lock().unwrap().pop().unwrap()(Ok(b"file:///tmp/a\r\n".to_vec()));
    let res = got.lock().unwrap();
    assert_eq!(res.len(), 3);
    assert!(
        res.iter()
            .all(|r| r.as_deref() == Ok(&b"file:///tmp/a\r\n"[..]))
    );
}

#[test]
fn rune_device_routing_selection() {
    assert!(use_rune_device(Route::DataDevice, TestRoute::default()));
    assert!(!use_rune_device(Route::DataControl, TestRoute::default()));
    assert!(!use_rune_device(Route::X11, TestRoute::default()));
    assert!(!use_rune_device(
        Route::DataDevice,
        TestRoute {
            as_if_no_data_control: true,
            as_if_no_shared_display: false,
        }
    ));
}

fn test_rune_hub() -> Hub {
    let transfer = stub_transfer(true, None);
    let sub = transfer.subscribe(|| {});
    let status = ClipStatus {
        backend: "wayland",
        route: Route::DataDevice,
        hears_unfocused: false,
        primary: false,
        keeps_after_exit: false,
        xwayland: false,
        unsupported: None,
    };
    Hub {
        transfer,
        sub,
        route: Route::DataDevice,
        status,
        book: Book::default(),
        rune: None,
        rune_offer: None,
        rune_seed_pending: false,
        rune_stale_rev: None,
        offers: HashMap::new(),
        next_offer: 0,
        inflight: Inflight::default(),
        specs: HashMap::new(),
        sinks: Vec::new(),
        window_keys: HashMap::new(),
        posters: Posters::default(),
        failed: false,
    }
}

struct BridgeRig {
    _guard: HubGuard,
    rune: RuneHandle,
    sink: Rc<RecordingSink>,
    pending: Arc<AtomicBool>,
    wake_rx: mpsc::Receiver<()>,
}

impl BridgeRig {
    fn start(ops: Arc<FakeRuneOps>) -> Self {
        let guard = HubGuard;
        let posters = Posters::default();
        let (tx, wake_rx) = mpsc::channel();
        let pending = Arc::new(AtomicBool::new(false));
        posters.set(
            1,
            Arc::new(move |_: Job| {
                let _ = tx.send(());
            }),
            pending.clone(),
        );
        let rune_dev = RuneDevice::start_with(posters.clone(), ops);
        let rune = rune_dev.handle();
        let sink = RecordingSink::new();
        let sink_dyn: Rc<dyn Sink> = sink.clone();
        let mut hub = test_rune_hub();
        hub.posters = posters;
        hub.rune = Some(rune_dev);
        // Matches `register_handle`: startup seeding runs on the first `pump()` after attach.
        hub.rune_seed_pending = true;
        hub.sinks.push((1, Rc::downgrade(&sink_dyn)));
        HUB.with(|h| *h.borrow_mut() = Some(hub));
        Self {
            _guard: guard,
            rune,
            sink,
            pending,
            wake_rx,
        }
    }

    fn pump_until(&self, mut pred: impl FnMut(&[Change]) -> bool) -> Vec<Change> {
        let mut all = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            self.pending.store(false, Ordering::SeqCst);
            pump();
            all.extend(self.sink.take());
            if pred(&all) {
                return all;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "timed out waiting for changes; got {all:?}"
            );
            let _ = self
                .wake_rx
                .recv_timeout(left.min(Duration::from_millis(25)));
        }
    }

    fn read_sync(&self, mimes: &[&str], limits: Limits) -> Result<Data, ReadError> {
        let (tx, rx) = mpsc::channel();
        read(
            C,
            mimes.iter().map(|m| (*m).to_owned()).collect(),
            limits,
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        rx.recv_timeout(Duration::from_secs(2)).expect("read reply")
    }

    fn read_files_sync(&self, limits: Limits) -> Result<Files, ReadError> {
        let (tx, rx) = mpsc::channel();
        read_files(
            C,
            limits,
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        rx.recv_timeout(Duration::from_secs(2))
            .expect("read_files reply")
    }
}

#[test]
fn rune_device_event_transitions() {
    let mut hub = test_rune_hub();
    let mut out = PumpOut::default();
    let mimes = vec![GNOME_COPIED_FILES.to_owned(), URI_LIST.to_owned()];
    apply_rune_event(
        &mut hub,
        RuneEvent::Selection {
            token: OfferToken::for_test(0, 1, Some(1)),
            mimes: Some(mimes.clone()),
            from_seed: false,
        },
        &mut out,
    );
    assert_eq!(
        out.changes.pop_front(),
        Some(Change::Offered {
            selection: C,
            mimes: mimes.clone(),
        })
    );
    assert_eq!(hub.rune_offer.as_ref().map(|o| &o.mimes), Some(&mimes));

    // Seed with matching revision refreshes OfferToken without emitting a duplicate Offered.
    let refreshed = OfferToken::for_test(2, 5, Some(1));
    apply_rune_event(
        &mut hub,
        RuneEvent::Selection {
            token: refreshed,
            mimes: Some(mimes.clone()),
            from_seed: true,
        },
        &mut out,
    );
    assert!(out.changes.is_empty());
    assert_eq!(hub.rune_offer.as_ref().map(|o| o.token), Some(refreshed));

    // Seed without a revision (`None`) cannot prove the selection is unchanged, so it is delivered.
    apply_rune_event(
        &mut hub,
        RuneEvent::Selection {
            token: OfferToken::for_test(2, 6, None),
            mimes: Some(mimes.clone()),
            from_seed: true,
        },
        &mut out,
    );
    assert_eq!(
        out.changes.pop_front(),
        Some(Change::Offered {
            selection: C,
            mimes: mimes.clone(),
        })
    );

    for (copy_id, event, expected_why) in [
        (CopyId(11), RuneEvent::Lost(CopyId(11)), Lost::Taken),
        (
            CopyId(12),
            RuneEvent::EchoSyncDone(CopyId(12)),
            Lost::Refused,
        ),
    ] {
        hub.book.copied(C, copy_id, mimes.clone());
        apply_rune_event(&mut hub, event, &mut out);
        assert_eq!(
            out.changes.pop_front(),
            Some(Change::Lost {
                selection: C,
                copy: copy_id,
                why: expected_why,
            })
        );
    }

    apply_rune_event(
        &mut hub,
        RuneEvent::Selection {
            token: OfferToken::for_test(0, 2, Some(2)),
            mimes: None,
            from_seed: false,
        },
        &mut out,
    );
    assert_eq!(
        out.changes.pop_front(),
        Some(Change::Emptied { selection: C })
    );
    assert!(hub.rune_offer.is_none());
}

#[test]
fn full_rune_bridge_copy_echo_refused_delayed_and_clear() {
    let ops = FakeRuneOps::new();
    let rig = BridgeRig::start(ops.clone());

    // Primary selection is refused on the Wayland data-device route.
    let spec = SourceSpec::new().with("text/plain;charset=utf-8", Writer::bytes(*b"hello"));
    assert!(matches!(
        copy(P, spec.clone(), None),
        Err(Error::Refused(_))
    ));

    // Missing Wayland input serial maps to Error::NoSerial and leaves no leaked copy.
    ops.set_write_behavior(WriteBehavior::Fail(
        "no Wayland input to own the clipboard with yet".into(),
    ));
    assert_eq!(copy(C, spec.clone(), None), Err(Error::NoSerial));
    ops.set_write_behavior(WriteBehavior::Accept);

    // 1. Legitimate delayed echo (slow UI thread): stays Pending until echo + sync arrive,
    // never revoked by a wall-clock timeout, then promotes to Holding.
    let c1 = copy(C, spec.clone(), None).expect("copy c1");
    assert_eq!(state(c1), Some(CopyState::Pending));
    std::thread::sleep(Duration::from_millis(60));
    pump();
    assert_eq!(state(c1), Some(CopyState::Pending));

    // Simulate mid-turn wl_callback.done before Rune's queue dispatched wl_data_device.selection:
    // pumping Rune's queue inside EchoSyncDone surfaces the echo before evaluating refusal.
    let pumped = Arc::new(AtomicBool::new(false));
    let pumped_ref = pumped.clone();
    ops.state.lock().unwrap().formats_hook = Some(Box::new(move |st| {
        if !pumped_ref.swap(true, Ordering::SeqCst) {
            st.revision = st.revision.map(|r| r + 1);
            st.owned_newest = false;
            st.mimes = vec!["text/plain;charset=utf-8".to_owned()];
            if let Some(cb) = st.on_changed.clone() {
                cb();
            }
        }
        st.mimes.clone()
    }));
    rig.rune.record_echo_sync_done(c1);
    let changes = rig.pump_until(|c| {
        c.contains(&Change::Holding {
            selection: C,
            copy: c1,
        })
    });
    ops.state.lock().unwrap().formats_hook = None;
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, Change::Lost { copy, .. } if *copy == c1)),
        "accepted copy with delayed echo must not be revoked: {changes:?}"
    );
    assert_eq!(state(c1), Some(CopyState::Holding));

    assert_eq!(hub_offered(C).and_then(|o| o.ours), Some(c1));
    assert_eq!(
        rig.read_sync(&["text/plain;charset=utf-8"], Limits::default())
            .expect("in-process read")
            .bytes,
        b"hello"
    );

    // External takeover with on_changed firing BEFORE wl_data_source.cancelled (fire_lost):
    // must still emit Offered + Lost(Taken) and keep the external offer readable.
    ops.set_external_ordered(
        vec!["text/plain;charset=utf-8".to_owned()],
        vec![("text/plain;charset=utf-8", Some(b"theirs".to_vec()))],
        true,
        true,
    );
    let changes = rig.pump_until(|c| {
        c.iter()
            .any(|ch| matches!(ch, Change::Lost { copy, why: Lost::Taken, .. } if *copy == c1))
            && c.iter().any(|ch| matches!(ch, Change::Offered { .. }))
    });
    assert!(changes.contains(&Change::Offered {
        selection: C,
        mimes: vec!["text/plain;charset=utf-8".to_owned()],
    }));
    assert_eq!(clear(c1), Ok(false));
    assert_eq!(
        rig.read_sync(&["text/plain;charset=utf-8"], Limits::default())
            .expect("external read after takeover")
            .bytes,
        b"theirs"
    );

    // Failed write while holding an external offer must NOT invalidate reads of that offer.
    ops.set_write_behavior(WriteBehavior::Fail(
        "no Wayland input to own the clipboard with yet".into(),
    ));
    assert_eq!(copy(C, spec.clone(), None), Err(Error::NoSerial));
    assert_eq!(
        rig.read_sync(&["text/plain;charset=utf-8"], Limits::default())
            .expect("external offer remains readable after failed copy")
            .bytes,
        b"theirs"
    );

    // Back-to-back copies: c_prev is replaced by c_next before c_prev's echo arrives.
    ops.set_write_behavior(WriteBehavior::Accept);
    let c_prev = copy(C, spec.clone(), None).expect("copy c_prev");
    let spec2 = SourceSpec::new().with("text/plain;charset=utf-8", Writer::bytes(*b"second"));
    let c_next = copy(C, spec2, None).expect("copy c_next");
    ops.emit_echo_for_owned();
    rig.rune.record_echo_sync_done(c_prev);
    rig.rune.record_echo_sync_done(c_next);
    let changes = rig.pump_until(|c| {
        c.contains(&Change::Lost {
            selection: C,
            copy: c_prev,
            why: Lost::Replaced,
        }) && c.contains(&Change::Holding {
            selection: C,
            copy: c_next,
        })
    });
    assert!(
        !changes
            .iter()
            .any(|ch| matches!(ch, Change::Lost { copy, .. } if *copy == c_next))
    );
    assert_eq!(state(c_prev), Some(CopyState::Lost(Lost::Replaced)));
    assert_eq!(state(c_next), Some(CopyState::Holding));

    // Rune cannot take an offer back, so a clear ends the copy here: the selection reads as
    // empty, and a reattach seed does not bring the dead offer back as someone else's.
    assert_eq!(clear(c_next), Ok(true));
    rig.pump_until(|c| {
        c.contains(&Change::Lost {
            selection: C,
            copy: c_next,
            why: Lost::Cleared,
        }) && c.contains(&Change::Emptied { selection: C })
    });
    assert_eq!(hub_offered(C), None);
    assert_eq!(
        rig.read_sync(&["text/plain;charset=utf-8"], Limits::default()),
        Err(ReadError::NothingOffered)
    );
    let seeded = ops.watch_next_formats();
    rig.rune.request_seed();
    assert!(seeded.recv_timeout(Duration::from_secs(2)).is_ok());
    let seeded_again = ops.watch_next_formats();
    rig.rune.request_seed();
    assert!(seeded_again.recv_timeout(Duration::from_secs(2)).is_ok());
    pump();
    let after_seed = rig.sink.take();
    assert!(
        !after_seed
            .iter()
            .any(|ch| matches!(ch, Change::Offered { .. })),
        "a cleared offer must not come back as an external one: {after_seed:?}"
    );

    // 2. Silently refused copy with NO selection event -> revoked as Lost::Refused on sync done,
    // and a subsequent reattach seed at the unchanged revision does not surface the zombie offer.
    ops.set_write_behavior(WriteBehavior::SilentRefuse);
    let file_spec = SourceSpec::new()
        .with(GNOME_COPIED_FILES, Writer::bytes(*b"copy\nfile:///tmp/x"))
        .with(URI_LIST, Writer::bytes(*b"file:///tmp/x\r\n"));
    let c2 = copy(C, file_spec.clone(), None).expect("copy c2");
    rig.rune.record_echo_sync_done(c2);
    rig.pump_until(|c| {
        c.contains(&Change::Lost {
            selection: C,
            copy: c2,
            why: Lost::Refused,
        })
    });
    assert_eq!(state(c2), Some(CopyState::Lost(Lost::Refused)));
    assert!(!rig.rune.is_owned(c2));

    let seed_done = ops.watch_next_formats();
    rig.rune.request_seed();
    assert!(seed_done.recv_timeout(Duration::from_secs(2)).is_ok());
    // Wait until the probe finishes publishing (if it were going to) by sending a second barrier.
    let done2 = ops.watch_next_formats();
    rig.rune.request_seed();
    assert!(done2.recv_timeout(Duration::from_secs(2)).is_ok());
    pump();
    assert!(
        !rig.sink
            .take()
            .iter()
            .any(|ch| matches!(ch, Change::Offered { mimes, .. } if mimes.contains(&GNOME_COPIED_FILES.to_owned()))),
        "zombie uncancelled Rune offer must not surface as an external Offered after Refused"
    );

    // 3. Silently refused copy + unrelated external selection before sync completes:
    // the unrelated change must NOT clear echo tracking or leave c3 owned indefinitely.
    let c3 = copy(C, file_spec, None).expect("copy c3");
    ops.set_external(
        vec!["text/plain;charset=utf-8".to_owned()],
        vec![("text/plain;charset=utf-8", Some(b"external".to_vec()))],
        true,
    );
    rig.rune.record_echo_sync_done(c3);
    let changes = rig.pump_until(|c| {
        c.contains(&Change::Lost {
            selection: C,
            copy: c3,
            why: Lost::Refused,
        })
    });
    assert!(changes.contains(&Change::Offered {
        selection: C,
        mimes: vec!["text/plain;charset=utf-8".to_owned()],
    }));
    assert_eq!(state(c3), Some(CopyState::Lost(Lost::Refused)));
    assert!(!rig.rune.is_owned(c3));
}

#[test]
fn full_rune_bridge_seed_reattach_limits_and_stale_read_files_rejection() {
    let ops = FakeRuneOps::new();
    ops.set_initial(
        Some(100),
        vec![
            GNOME_COPIED_FILES.to_owned(),
            URI_LIST.to_owned(),
            KDE_CUT_SELECTION.to_owned(),
            "application/x-oversize".to_owned(),
        ],
        vec![
            (GNOME_COPIED_FILES, Some(b"cut\nfile:///tmp/a.txt".to_vec())),
            (URI_LIST, Some(b"file:///tmp/a.txt\r\n".to_vec())),
            (KDE_CUT_SELECTION, Some(b"1".to_vec())),
            ("application/x-oversize", None),
        ],
    );
    let rig = BridgeRig::start(ops.clone());

    // 1. Startup seeds the existing selection via deferred pump without any on_changed event.
    rig.pump_until(|c| c.iter().any(|ch| matches!(ch, Change::Offered { .. })));
    let files = rig.read_files_sync(Limits::default()).expect("read files");
    assert_eq!(
        files,
        Files {
            uris: vec!["file:///tmp/a.txt".to_owned()],
            cut: true,
        }
    );

    // 2. Per-request limits and error distinction through hub::read.
    assert_eq!(
        rig.read_sync(&["image/png"], Limits::default()),
        Err(ReadError::NothingOffered)
    );
    assert_eq!(
        rig.read_sync(
            &[URI_LIST],
            Limits {
                max_bytes: 4,
                idle: Duration::from_secs(1),
            }
        ),
        Err(ReadError::TooLarge)
    );
    assert!(matches!(
        rig.read_sync(&["application/x-oversize"], Limits::default()),
        Err(ReadError::Platform(_))
    ));
    let release = ops.block_next_read();
    assert_eq!(
        rig.read_sync(
            &[URI_LIST],
            Limits {
                max_bytes: 1024,
                idle: Duration::from_millis(30),
            }
        ),
        Err(ReadError::TimedOut)
    );
    let _ = release.send(());

    // 3. Reattach: unchanged selection does not duplicate Offered to existing sink, while a
    // selection that changed silently (no on_changed) is seeded on reattach + pump.
    let w2 = win("reattach-w2");
    let sink2 = RecordingSink::new();
    let sink2_dyn: Rc<dyn Sink> = sink2.clone();
    let seed_done = ops.watch_next_formats();
    let (_, init2) = with(|hub| {
        register_handle(
            hub,
            Attach {
                window: &w2,
                id: 2,
                sink: Rc::downgrade(&sink2_dyn),
                poster: Arc::new(|_: Job| {}),
                pump_pending: Arc::new(AtomicBool::new(false)),
                test: TestRoute::default(),
            },
            false,
        )
    })
    .expect("hub");
    assert!(init2.iter().any(|ch| matches!(ch, Change::Offered { .. })));
    pump();
    assert!(seed_done.recv_timeout(Duration::from_secs(2)).is_ok());
    // Wait for the probe to finish enqueuing the seed Selection, then pump and verify no duplicate.
    let _ = rig.wake_rx.recv_timeout(Duration::from_secs(2));
    pump();
    assert!(
        rig.sink.take().is_empty(),
        "unchanged reattach seed must not emit duplicate Offered"
    );

    // Silently change selection (no on_changed), then reattach again: seed picks it up.
    ops.set_external(
        vec![
            GNOME_COPIED_FILES.to_owned(),
            URI_LIST.to_owned(),
            KDE_CUT_SELECTION.to_owned(),
        ],
        vec![
            (
                GNOME_COPIED_FILES,
                Some(b"cut\nfile:///tmp/first.txt".to_vec()),
            ),
            (URI_LIST, Some(b"file:///tmp/first.txt\r\n".to_vec())),
            (KDE_CUT_SELECTION, Some(b"1".to_vec())),
        ],
        false,
    );
    with(|hub| {
        register_handle(
            hub,
            Attach {
                window: &w2,
                id: 2,
                sink: Rc::downgrade(&sink2_dyn),
                poster: Arc::new(|_: Job| {}),
                pump_pending: Arc::new(AtomicBool::new(false)),
                test: TestRoute::default(),
            },
            false,
        )
    });
    rig.pump_until(|c| {
        c.contains(&Change::Offered {
            selection: C,
            mimes: vec![
                GNOME_COPIED_FILES.to_owned(),
                URI_LIST.to_owned(),
                KDE_CUT_SELECTION.to_owned(),
            ],
        })
    });

    // 4. Stale read_files rejection: selection changes between GNOME_COPIED_FILES and URI_LIST
    // reads -> returns Err(ReadError::Gone) instead of mixing payloads or losing cut metadata.
    let switched = Arc::new(AtomicBool::new(false));
    let switched_ref = switched.clone();
    ops.state.lock().unwrap().read_hook = Some(Box::new(move |st, mime| {
        if mime == GNOME_COPIED_FILES {
            let bytes = st.payloads.get(mime).cloned().flatten();
            if !switched_ref.swap(true, Ordering::SeqCst) {
                st.revision = st.revision.map(|r| r + 1);
                st.payloads.insert(
                    URI_LIST.to_owned(),
                    Some(b"file:///tmp/second.txt\r\n".to_vec()),
                );
            }
            bytes
        } else {
            st.payloads.get(mime).cloned().flatten()
        }
    }));
    assert_eq!(rig.read_files_sync(Limits::default()), Err(ReadError::Gone));
    ops.state.lock().unwrap().read_hook = None;
}
