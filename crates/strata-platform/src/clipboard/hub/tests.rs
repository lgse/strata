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

use super::{
    Attach, Hub, Inflight, Job, Posters, RemoteOffer, Sink, coalesce_push, read_theirs,
    register_handle, resolve_route,
};

const C: Selection = Selection::Clipboard;
const P: Selection = Selection::Primary;

fn offered(selection: Selection, mimes: &[&str]) -> Change {
    Change::Offered {
        selection,
        mimes: mimes.iter().map(|m| (*m).to_owned()).collect(),
    }
}

#[test]
fn coalesce_push_keeps_only_the_latest_offer_or_empty_per_selection() {
    let mut q = VecDeque::new();
    coalesce_push(
        &mut q,
        Change::Lost {
            selection: C,
            copy: CopyId(1),
            why: Lost::Taken,
        },
    );
    coalesce_push(&mut q, offered(C, &["text/uri-list"]));
    coalesce_push(&mut q, offered(P, &["text/plain"]));
    coalesce_push(&mut q, offered(C, &["text/plain"]));
    coalesce_push(&mut q, Change::Emptied { selection: C });
    coalesce_push(&mut q, offered(C, &["image/png"]));

    assert_eq!(
        q.into_iter().collect::<Vec<_>>(),
        vec![
            Change::Lost {
                selection: C,
                copy: CopyId(1),
                why: Lost::Taken,
            },
            offered(P, &["text/plain"]),
            offered(C, &["image/png"]),
        ]
    );
}

#[test]
fn coalesce_push_drops_stale_offer_when_our_copy_holds() {
    let mut q = VecDeque::new();
    coalesce_push(&mut q, offered(C, &["text/uri-list"]));
    coalesce_push(
        &mut q,
        Change::Holding {
            selection: C,
            copy: CopyId(2),
        },
    );
    assert_eq!(
        q.into_iter().collect::<Vec<_>>(),
        vec![Change::Holding {
            selection: C,
            copy: CopyId(2),
        }]
    );
}

#[test]
fn posters_coalesce_pump_wakeups_and_drop_detached_handles() {
    let posters = Posters::default();
    let wakes_a = Arc::new(AtomicUsize::new(0));
    let wakes_b = Arc::new(AtomicUsize::new(0));
    let pending_a = Arc::new(AtomicBool::new(false));
    let pending_b = Arc::new(AtomicBool::new(false));

    let wa = wakes_a.clone();
    posters.set(
        1,
        Arc::new(move |_: Job| {
            wa.fetch_add(1, Ordering::Relaxed);
        }),
        pending_a.clone(),
    );
    let wb = wakes_b.clone();
    posters.set(
        2,
        Arc::new(move |_: Job| {
            wb.fetch_add(1, Ordering::Relaxed);
        }),
        pending_b.clone(),
    );

    posters.wake_all();
    posters.wake_all();
    posters.wake_all();
    assert_eq!(wakes_a.load(Ordering::Relaxed), 1);
    assert_eq!(wakes_b.load(Ordering::Relaxed), 1);

    assert!(posters.remove(2));
    assert!(!posters.remove(2));
    assert_eq!(posters.len(), 1);

    pending_a.store(false, Ordering::SeqCst);
    pending_b.store(false, Ordering::SeqCst);
    posters.wake_all();
    assert_eq!(wakes_a.load(Ordering::Relaxed), 2);
    assert_eq!(wakes_b.load(Ordering::Relaxed), 1);
}

#[test]
fn failed_route_resolution_rolls_back_clipboard_transfer_owner() {
    let app = rune::App::new(rune::AppSpec::new(
        "clip-test",
        (80.0, 60.0),
        || (),
        |_, _| rune::el(),
    ));
    let window = rune::open_window(rune::WindowSpec::from_app("clip-fail", app));
    let transfer = Transfer::stub_for_test(Status {
        backend: "wayland",
        shared: false,
        own: false,
        data_control: None,
        unsupported: Some(Unsupported::NoSharedDisplay),
        x11: false,
    });
    transfer.attach_owner_unpruned(window.clone(), windows::DIRECT);
    transfer.attach_owner_unpruned(window, windows::CLIPBOARD);
    assert!(transfer.has_owner("clip-fail", windows::CLIPBOARD));

    let err = resolve_route(&transfer, "clip-fail").expect_err("no route on stub");
    assert!(matches!(err, Error::Unsupported(_)));
    assert!(
        !transfer.has_owner("clip-fail", windows::CLIPBOARD),
        "failed route_of must roll back the CLIPBOARD owner bit"
    );
    assert!(
        transfer.has_owner("clip-fail", windows::DIRECT),
        "other owners on the same window stay intact"
    );
}

struct DummySink;

impl Sink for DummySink {
    fn queue(&self, _: Change) {}
}

fn test_window(key: &str) -> rune::WindowHandle {
    let app = rune::App::new(rune::AppSpec::new(
        "clip-test",
        (80.0, 60.0),
        || (),
        |_, _| rune::el(),
    ));
    rune::open_window(rune::WindowSpec::from_app(key, app))
}

fn stub_hub() -> Hub {
    let transfer = Transfer::stub_for_test(Status {
        backend: "wayland",
        shared: true,
        own: false,
        data_control: None,
        unsupported: None,
        x11: false,
    });
    let sub = transfer.subscribe(|| {});
    Hub {
        transfer,
        sub,
        route: Route::DataDevice,
        status: ClipStatus {
            backend: "wayland",
            route: Route::DataDevice,
            hears_unfocused: false,
            primary: false,
            keeps_after_exit: false,
            xwayland: false,
            unsupported: None,
        },
        book: Book::default(),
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
fn reattaching_handle_releases_old_key_only_when_unshared() {
    let mut hub = stub_hub();
    let win_a = test_window("win-a");
    let win_b = test_window("win-b");
    let sink1: Rc<dyn Sink> = Rc::new(DummySink);
    let sink2: Rc<dyn Sink> = Rc::new(DummySink);
    let pending1 = Arc::new(AtomicBool::new(false));
    let pending2 = Arc::new(AtomicBool::new(false));
    let attach = |hub: &mut Hub,
                  id: u64,
                  win: &rune::WindowHandle,
                  sink: &Rc<dyn Sink>,
                  pending: &Arc<AtomicBool>| {
        hub.transfer
            .attach_owner_unpruned(win.clone(), windows::CLIPBOARD);
        register_handle(
            hub,
            Attach {
                window: win,
                id,
                sink: Rc::downgrade(sink),
                poster: Arc::new(|_: Job| {}),
                pump_pending: pending.clone(),
                test: TestRoute::default(),
            },
            true,
        );
    };

    attach(&mut hub, 1, &win_a, &sink1, &pending1);
    attach(&mut hub, 2, &win_a, &sink2, &pending2);
    assert!(hub.transfer.has_owner("win-a", windows::CLIPBOARD));

    // Moving handle 1 to win-b keeps win-a attached while handle 2 still uses it.
    attach(&mut hub, 1, &win_b, &sink1, &pending1);
    assert!(hub.transfer.has_owner("win-a", windows::CLIPBOARD));
    assert!(hub.transfer.has_owner("win-b", windows::CLIPBOARD));

    // Moving handle 2 off win-a releases win-a's CLIPBOARD owner bit.
    attach(&mut hub, 2, &win_b, &sink2, &pending2);
    assert!(!hub.transfer.has_owner("win-a", windows::CLIPBOARD));
    assert!(hub.transfer.has_owner("win-b", windows::CLIPBOARD));
}

struct GateOffer {
    mimes: Vec<String>,
    calls: AtomicUsize,
    pending: Mutex<Vec<transfer::Done>>,
}

impl transfer::ReadOffer for GateOffer {
    fn mimes(&self) -> &[String] {
        &self.mimes
    }

    fn read(&self, _mime: &str, _limits: transfer::ReadLimits, done: transfer::Done) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.pending.lock().expect("lock").push(done);
    }
}

#[test]
fn concurrent_reads_of_the_same_offer_and_limit_share_one_platform_read() {
    let gate = Arc::new(GateOffer {
        mimes: vec!["text/uri-list".into()],
        calls: AtomicUsize::new(0),
        pending: Mutex::new(Vec::new()),
    });
    let remote = RemoteOffer {
        serial: 7,
        offer: SelectionOffer(gate.clone()),
        inflight: Inflight::default(),
    };
    let limits = Limits {
        max_bytes: 64 << 10,
        ..Limits::default()
    };
    type Results = Arc<Mutex<Vec<Result<Vec<u8>, ReadError>>>>;
    let got: Results = Arc::default();
    for _ in 0..3 {
        let g = got.clone();
        read_theirs(
            &remote,
            "text/uri-list",
            limits,
            Box::new(move |r| g.lock().expect("lock").push(r)),
        );
    }
    assert_eq!(
        gate.calls.load(Ordering::SeqCst),
        1,
        "three concurrent readers share one platform read"
    );
    let done = gate.pending.lock().expect("lock").pop().expect("pending");
    done(Ok(b"file:///tmp/a\r\n".to_vec()));
    let results = got.lock().expect("lock");
    assert_eq!(results.len(), 3);
    assert!(
        results
            .iter()
            .all(|r| r.as_deref() == Ok(b"file:///tmp/a\r\n".as_slice()))
    );
}
