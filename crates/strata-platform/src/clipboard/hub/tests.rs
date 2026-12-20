// SPDX-License-Identifier: MIT

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::clipboard::api::{
    Change, CopyId, Error, Limits, Lost, ReadError, Route, Selection, Status as ClipStatus,
};
use crate::clipboard::book::Book;
use crate::clipboard::handle::TestRoute;
use crate::transfer::{self, SelectionOffer, Status, Transfer, Unsupported, windows};

use super::super::rune_device::RuneEvent;
use super::{
    Attach, Hub, Inflight, Job, Posters, PumpOut, RemoteOffer, Sink, apply_rune_event,
    coalesce_push, read_theirs, register_handle, resolve_route, use_rune_device,
};

const C: Selection = Selection::Clipboard;
const P: Selection = Selection::Primary;

struct DummySink;
impl Sink for DummySink {
    fn queue(&self, _: Change) {}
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

#[test]
fn rune_device_event_transitions() {
    let mut hub = test_rune_hub();
    let mut out = PumpOut::default();
    let mimes = vec![
        "x-special/gnome-copied-files".to_owned(),
        "text/uri-list".to_owned(),
    ];
    apply_rune_event(
        &mut hub,
        RuneEvent::Selection(Some(mimes.clone())),
        &mut out,
    );
    assert_eq!(
        out.changes.pop_front(),
        Some(Change::Offered {
            selection: C,
            mimes: mimes.clone(),
        })
    );
    assert_eq!(hub.rune_offer.as_ref().map(|(_, m)| m), Some(&mimes));

    for (copy, event, expected_why, clearing) in [
        (CopyId(11), RuneEvent::Lost(CopyId(11)), Lost::Taken, false),
        (
            CopyId(12),
            RuneEvent::Refused(CopyId(12)),
            Lost::Refused,
            false,
        ),
        (CopyId(13), RuneEvent::Lost(CopyId(13)), Lost::Cleared, true),
    ] {
        hub.book.copied(C, copy, mimes.clone());
        if clearing {
            assert!(hub.book.clearing(copy, true));
        }
        apply_rune_event(&mut hub, event, &mut out);
        assert_eq!(
            out.changes.pop_front(),
            Some(Change::Lost {
                selection: C,
                copy,
                why: expected_why,
            })
        );
    }

    apply_rune_event(&mut hub, RuneEvent::Selection(None), &mut out);
    assert_eq!(
        out.changes.pop_front(),
        Some(Change::Emptied { selection: C })
    );
    assert!(hub.rune_offer.is_none());
}
