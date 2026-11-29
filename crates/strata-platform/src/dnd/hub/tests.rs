// SPDX-License-Identifier: MIT

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::dnd::api::Error;
use crate::transfer::{Status, Transfer, windows};

use super::{
    Attach, Hub, Job, Poster, Posters, Release, Routed, Sink, TestRoute, detach_window,
    finish_or_rollback, register_window,
};

thread_local! {
    pub(crate) static FAKE_START: Cell<Option<Release>> = const { Cell::new(None) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn next_id() -> u64 {
    NEXT.with(|n| {
        n.set(n.get() + 1);
        n.get()
    })
}

struct DummySink;

impl Sink for DummySink {
    fn queue(&self, _: Routed) {}
    fn post(&self, _: Job) {}
}

fn test_window(key: &str) -> rune::WindowHandle {
    let app = rune::App::new(rune::AppSpec::new(
        "dnd-test",
        (80.0, 60.0),
        || (),
        |_, _| rune::el(),
    ));
    rune::open_window(rune::WindowSpec::from_app(key, app))
}

fn counting_poster() -> (Poster, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let poster: Poster = Arc::new(move |_: Job| {
        w.fetch_add(1, Ordering::Relaxed);
    });
    (poster, wakes)
}

fn stub_hub() -> Hub {
    let transfer = Transfer::stub_for_test(Status {
        backend: "wayland",
        shared: false,
        own: false,
        data_control: None,
        unsupported: None,
        x11: false,
    });
    let posters = Posters::default();
    let sub = transfer.subscribe(|| {});
    Hub {
        transfer,
        sub,
        wins: Vec::new(),
        posters,
        wl_in: None,
        out: None,
        x11: None,
        next: 1,
    }
}

fn attach_stub(
    hub: &mut Hub,
    id: u64,
    window: &rune::WindowHandle,
    sink: &Rc<dyn Sink>,
) -> Arc<AtomicUsize> {
    let (poster, wakes) = counting_poster();
    let core: Rc<dyn Any> = Rc::new(id);
    hub.transfer
        .attach_owner_unpruned(window.clone(), windows::DND);
    register_window(
        hub,
        Attach {
            window,
            id,
            sink: Rc::downgrade(sink),
            core: Rc::downgrade(&core),
            poster,
            test: TestRoute::default(),
        },
        None,
        true,
    );
    wakes
}

#[test]
fn a_window_attached_again_keeps_one_poster() {
    let posters = Posters::default();
    let noop = || -> Poster { Arc::new(|_: Job| {}) };
    posters.set(1, "main", noop());
    posters.set(2, "second", noop());
    for _ in 0..10 {
        posters.set(1, "main", noop());
    }
    assert_eq!(posters.len(), 2);
}

#[test]
fn removing_a_window_drops_only_its_poster() {
    let posters = Posters::default();
    let (main_poster, main_wakes) = counting_poster();
    let (second_poster, second_wakes) = counting_poster();
    posters.set(1, "main", main_poster);
    posters.set(2, "second", second_poster);
    assert!(posters.remove(2));
    assert!(!posters.remove(2));
    assert_eq!(posters.len(), 1);
    posters.wake_all();
    assert_eq!(main_wakes.load(Ordering::Relaxed), 1);
    assert_eq!(second_wakes.load(Ordering::Relaxed), 0);
}

#[test]
fn failed_install_rolls_back_dnd_transfer_owner() {
    let window = test_window("dnd-fail");
    let transfer = Transfer::stub_for_test(Status {
        backend: "x11",
        shared: false,
        own: false,
        data_control: None,
        unsupported: None,
        x11: false,
    });
    transfer.attach_owner_unpruned(window.clone(), windows::DIRECT);
    transfer.attach_owner_unpruned(window, windows::DND);
    assert!(transfer.has_owner("dnd-fail", windows::DND));

    let err = finish_or_rollback::<()>(
        &transfer,
        "dnd-fail",
        Err(Error::Platform("the X11 connection is gone".into())),
    )
    .expect_err("install error propagates");
    assert!(matches!(err, Error::Platform(_)));
    assert!(
        !transfer.has_owner("dnd-fail", windows::DND),
        "failed install must roll back the DND owner bit"
    );
    assert!(
        transfer.has_owner("dnd-fail", windows::DIRECT),
        "other owners on the same window stay intact"
    );
}

#[test]
fn old_handle_detach_does_not_detach_replacement_with_same_key() {
    let mut hub = stub_hub();
    let win1 = test_window("portal-1");
    let win2 = test_window("portal-1");
    let sink1: Rc<dyn Sink> = Rc::new(DummySink);
    let sink2: Rc<dyn Sink> = Rc::new(DummySink);

    let wakes1 = attach_stub(&mut hub, 1, &win1, &sink1);
    let wakes2 = attach_stub(&mut hub, 2, &win2, &sink2);
    hub.wl_in = Some(("portal-1".to_owned(), false));

    assert!(
        !detach_window(&mut hub, 1, Some("portal-1")),
        "stale handle must not report detaching the replacement"
    );
    assert_eq!(hub.wins.len(), 1);
    assert_eq!(hub.wins[0].id, 2);
    assert_eq!(hub.posters.len(), 1);
    assert!(hub.transfer.has_owner("portal-1", windows::DND));
    assert_eq!(hub.wl_in, Some(("portal-1".to_owned(), false)));

    hub.posters.wake_all();
    assert_eq!(wakes1.load(Ordering::Relaxed), 0);
    assert_eq!(wakes2.load(Ordering::Relaxed), 1);

    assert!(detach_window(&mut hub, 2, Some("portal-1")));
    assert!(hub.wins.is_empty());
    assert_eq!(hub.posters.len(), 0);
    assert!(!hub.transfer.has_owner("portal-1", windows::DND));
    assert!(hub.wl_in.is_none());
}

#[test]
fn attach_prunes_dead_sinks_through_detach_window() {
    let mut hub = stub_hub();
    let stale_win = test_window("stale");
    let fresh_win = test_window("fresh");
    let stale_sink: Rc<dyn Sink> = Rc::new(DummySink);
    let fresh_sink: Rc<dyn Sink> = Rc::new(DummySink);

    let stale_wakes = attach_stub(&mut hub, 1, &stale_win, &stale_sink);
    hub.wl_in = Some(("stale".to_owned(), false));
    assert!(hub.transfer.has_owner("stale", windows::DND));

    drop(stale_sink);

    let fresh_wakes = attach_stub(&mut hub, 2, &fresh_win, &fresh_sink);
    assert_eq!(hub.wins.len(), 1);
    assert_eq!(hub.wins[0].key, "fresh");
    assert_eq!(hub.posters.len(), 1);
    assert!(
        !hub.transfer.has_owner("stale", windows::DND),
        "pruning dead sink must release its Transfer DND bit"
    );
    assert!(hub.transfer.has_owner("fresh", windows::DND));
    assert!(
        hub.wl_in.is_none(),
        "pruning dead sink must clear its hover state"
    );

    hub.posters.wake_all();
    assert_eq!(stale_wakes.load(Ordering::Relaxed), 0);
    assert_eq!(fresh_wakes.load(Ordering::Relaxed), 1);
}
