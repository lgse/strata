// SPDX-License-Identifier: MIT

use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::dnd::api::{Actions, DragItem, Error};
use crate::transfer::{Status, Transfer, windows};

use super::{
    Attach, Hub, InEvent, Job, Out, Poster, Posters, Recipient, Release, Routed, Sink, TestRoute,
    detach_window, finish_or_rollback, local_mods, register_window, route_substrate, start_drag,
    update_mods,
};

thread_local! {
    pub(crate) static FAKE_START: Cell<Option<Release>> = const { Cell::new(None) };
    pub(crate) static LAST_START_ACTIONS: Cell<Option<Actions>> = const { Cell::new(None) };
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

fn assert_only_window(hub: &Hub, id: u64, key: &str) {
    assert_eq!(hub.wins.len(), 1);
    assert_eq!(hub.wins[0].id, id);
    assert_eq!(hub.wins[0].key, key);
    assert_eq!(hub.posters.len(), 1);
    assert!(hub.transfer.has_owner(key, windows::DND));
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
    assert_only_window(&hub, 2, "portal-1");
    assert_eq!(hub.wl_in, Some(("portal-1".to_owned(), false)));

    hub.posters.wake_all();
    assert_eq!(wakes1.load(Ordering::Relaxed), 0);
    assert_eq!(wakes2.load(Ordering::Relaxed), 1);

    assert!(detach_window(&mut hub, 2, Some("portal-1")));
    assert!(hub.wins.is_empty() && hub.posters.len() == 0 && hub.wl_in.is_none());
    assert!(!hub.transfer.has_owner("portal-1", windows::DND));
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
    assert_only_window(&hub, 2, "fresh");
    assert!(
        !hub.transfer.has_owner("stale", windows::DND) && hub.wl_in.is_none(),
        "pruning dead sink must release its Transfer DND bit and hover state"
    );

    hub.posters.wake_all();
    assert_eq!(stale_wakes.load(Ordering::Relaxed), 0);
    assert_eq!(fresh_wakes.load(Ordering::Relaxed), 1);
}

#[test]
fn reattaching_handle_to_new_key_detaches_old_window_resources() {
    let mut hub = stub_hub();
    let win_a = test_window("win-a");
    let win_b = test_window("win-b");
    let sink: Rc<dyn Sink> = Rc::new(DummySink);

    let wakes_a = attach_stub(&mut hub, 1, &win_a, &sink);
    hub.wl_in = Some(("win-a".to_owned(), false));
    assert!(hub.transfer.has_owner("win-a", windows::DND));

    let wakes_b = attach_stub(&mut hub, 1, &win_b, &sink);
    assert_only_window(&hub, 1, "win-b");
    assert!(!hub.transfer.has_owner("win-a", windows::DND) && hub.wl_in.is_none());

    hub.posters.wake_all();
    assert_eq!(wakes_a.load(Ordering::Relaxed), 0);
    assert_eq!(wakes_b.load(Ordering::Relaxed), 1);
}

#[test]
fn start_drag_preserves_item_actions_regardless_of_start_modifiers() {
    FAKE_START.set(Some(Release::CancelPointer));
    let both = Actions::COPY | Actions::MOVE;
    let modifiers = [
        rune::Mods::default(),
        rune::Mods {
            ctrl: true,
            ..rune::Mods::default()
        },
        rune::Mods {
            shift: true,
            ..rune::Mods::default()
        },
        rune::Mods {
            ctrl: true,
            shift: true,
            ..rune::Mods::default()
        },
    ];
    for mods in modifiers {
        LAST_START_ACTIONS.set(None);
        start_drag(1, DragItem::new().text("a").actions(both), mods).expect("fake start");
        assert_eq!(
            LAST_START_ACTIONS.get(),
            Some(both),
            "start_drag must preserve COPY|MOVE when started with {mods:?}"
        );
    }

    LAST_START_ACTIONS.set(None);
    start_drag(
        1,
        DragItem::new().text("ro").actions(Actions::COPY),
        rune::Mods {
            shift: true,
            ..rune::Mods::default()
        },
    )
    .expect("fake start");
    assert_eq!(
        LAST_START_ACTIONS.get(),
        Some(Actions::COPY),
        "copy-only items stay COPY even when Shift is held at start"
    );

    FAKE_START.set(None);
    LAST_START_ACTIONS.set(None);
}

struct RecordingSink {
    queued: std::cell::RefCell<Vec<Routed>>,
    posts: std::cell::Cell<usize>,
}

impl RecordingSink {
    fn new() -> Self {
        Self {
            queued: std::cell::RefCell::new(Vec::new()),
            posts: std::cell::Cell::new(0),
        }
    }

    fn take_mods(&self) -> Vec<rune::Mods> {
        self.queued
            .borrow_mut()
            .drain(..)
            .filter_map(|r| match r {
                Routed::In(InEvent::Modifiers(m)) => Some(m),
                _ => None,
            })
            .collect()
    }
}

impl Sink for RecordingSink {
    fn queue(&self, r: Routed) {
        self.queued.borrow_mut().push(r);
    }

    fn post(&self, _: Job) {
        self.posts.set(self.posts.get() + 1);
    }
}

fn ctrl() -> rune::Mods {
    rune::Mods {
        ctrl: true,
        cmd: true,
        ..rune::Mods::default()
    }
}

fn shift() -> rune::Mods {
    rune::Mods {
        shift: true,
        ..rune::Mods::default()
    }
}

#[test]
fn update_mods_updates_wayland_out_and_notifies_other_hovered_window() {
    let mut hub = stub_hub();
    let win_a = test_window("win-a");
    let win_b = test_window("win-b");
    let sink_a = Rc::new(RecordingSink::new());
    let sink_b = Rc::new(RecordingSink::new());
    let sink_a_dyn: Rc<dyn Sink> = sink_a.clone();
    let sink_b_dyn: Rc<dyn Sink> = sink_b.clone();

    attach_stub(&mut hub, 1, &win_a, &sink_a_dyn);
    attach_stub(&mut hub, 2, &win_b, &sink_b_dyn);

    hub.out = Some(Out {
        id: 10,
        win_id: 1,
        token: Some("tok".into()),
        payload: None,
        actions: Actions::COPY | Actions::MOVE,
        mods: rune::Mods::default(),
        x11: false,
        wl: crate::dnd::wayland::OutState::default(),
    });
    hub.wl_in = Some(("win-b".to_owned(), true));

    // Source window (id=1) hears Ctrl mid-drag while pointer hovers over win-b (id=2).
    let woken = update_mods(&mut hub, 1, ctrl());
    assert!(woken.is_some(), "other hovered window must be woken");
    assert_eq!(
        local_mods(&hub, true),
        Some(ctrl()),
        "Wayland outgoing drag mods must reflect live mid-drag Ctrl"
    );
    assert_eq!(sink_b.take_mods(), vec![ctrl()]);
    assert!(sink_a.take_mods().is_empty());

    // Calling from the hovered window itself (id=2) updates hub.out without double-queueing.
    let woken_self = update_mods(&mut hub, 2, shift());
    assert!(woken_self.is_none());
    assert_eq!(local_mods(&hub, true), Some(shift()));
    assert!(sink_b.take_mods().is_empty());

    // X11 outgoing drag mods are owned by X11 query_pointer and must not be clobbered.
    hub.out.as_mut().expect("out").x11 = true;
    hub.out.as_mut().expect("out").mods = ctrl();
    update_mods(&mut hub, 1, rune::Mods::default());
    assert_eq!(hub.out.as_ref().expect("out").mods, ctrl());
}

#[test]
fn route_substrate_drag_modifiers_updates_local_out_and_routes_to_hovered_window() {
    let mut hub = stub_hub();
    hub.out = Some(Out {
        id: 11,
        win_id: 1,
        token: None,
        payload: None,
        actions: Actions::COPY | Actions::MOVE,
        mods: rune::Mods::default(),
        x11: false,
        wl: crate::dnd::wayland::OutState::default(),
    });
    // External drag over "main" (local == false).
    hub.wl_in = Some(("main".to_owned(), false));

    hub.transfer
        .emit_for_test(vec![crate::transfer::Event::DragModifiers { mods: ctrl() }]);
    let mut routed = Vec::new();
    route_substrate(&mut hub, &mut |_, recipient, ev| {
        let key = match recipient {
            Recipient::Key(k) => k.to_owned(),
            Recipient::Id(id) => id.to_string(),
        };
        if let Routed::In(InEvent::Modifiers(m)) = ev {
            routed.push((key, m));
        }
    });

    assert_eq!(hub.out.as_ref().expect("out").mods, ctrl());
    assert_eq!(routed, vec![("main".to_owned(), ctrl())]);
}
