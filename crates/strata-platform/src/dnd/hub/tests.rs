// SPDX-License-Identifier: MIT

use std::any::Any;
use std::cell::{Cell, RefCell};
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

struct RecSink(RefCell<Vec<Routed>>);
impl RecSink {
    fn new() -> Rc<Self> {
        Rc::new(Self(RefCell::new(Vec::new())))
    }
    fn mods(&self) -> Vec<rune::Mods> {
        self.0
            .borrow_mut()
            .drain(..)
            .filter_map(|r| match r {
                Routed::In(InEvent::Modifiers(m)) => Some(m),
                _ => None,
            })
            .collect()
    }
}
impl Sink for RecSink {
    fn queue(&self, r: Routed) {
        self.0.borrow_mut().push(r);
    }
    fn post(&self, _: Job) {}
}

fn win(key: &str) -> rune::WindowHandle {
    let spec = rune::AppSpec::new("dnd-test", (80.0, 60.0), || (), |_, _| rune::el());
    rune::open_window(rune::WindowSpec::from_app(key, rune::App::new(spec)))
}

fn poster() -> (Poster, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let c = n.clone();
    let cb = Arc::new(move |_: Job| {
        c.fetch_add(1, Ordering::Relaxed);
    });
    (cb, n)
}

fn cnt(n: &AtomicUsize) -> usize {
    n.load(Ordering::Relaxed)
}

fn stub_hub() -> Hub {
    let st = Status {
        backend: "wayland",
        shared: false,
        own: false,
        data_control: None,
        unsupported: None,
        x11: false,
    };
    let transfer = Transfer::stub_for_test(st);
    let sub = transfer.subscribe(|| {});
    let posters = Posters::default();
    Hub {
        transfer,
        sub,
        wins: Vec::new(),
        posters,
        wl_in: None,
        out: None,
        #[cfg(feature = "x11")]
        x11: None,
        next: 1,
    }
}

fn attach(hub: &mut Hub, id: u64, w: &rune::WindowHandle, s: &Rc<dyn Sink>) -> Arc<AtomicUsize> {
    let (poster, n) = poster();
    let core: Rc<dyn Any> = Rc::new(id);
    hub.transfer.attach_owner_unpruned(w.clone(), windows::DND);
    let a = Attach {
        window: w,
        id,
        sink: Rc::downgrade(s),
        core: Rc::downgrade(&core),
        poster,
        test: TestRoute::default(),
    };
    register_window(hub, a, None, true);
    n
}

#[test]
fn posters_rollback_window_lifecycle_and_modifier_routing() {
    let ps = Posters::default();
    let ((p1, w1), (p2, w2)) = (poster(), poster());
    ps.set(1, "main", p1.clone());
    ps.set(1, "main", p1);
    ps.set(2, "second", p2);
    assert!(ps.len() == 2 && ps.remove(2) && !ps.remove(2) && ps.len() == 1);
    ps.wake_all();
    assert_eq!((cnt(&w1), cnt(&w2)), (1, 0));

    let mut hub = stub_hub();
    let wf = win("dnd-fail");
    hub.transfer
        .attach_owner_unpruned(wf.clone(), windows::DIRECT);
    hub.transfer.attach_owner_unpruned(wf, windows::DND);
    let err = finish_or_rollback::<()>(&hub.transfer, "dnd-fail", Err(Error::Platform("x".into())));
    assert!(matches!(err, Err(Error::Platform(_))));
    assert!(!hub.transfer.has_owner("dnd-fail", windows::DND));
    assert!(hub.transfer.has_owner("dnd-fail", windows::DIRECT));

    // Stale handle detach keeps replacement sharing key; dead sink pruned; reattach moves key.
    let (s1, s2): (Rc<dyn Sink>, Rc<dyn Sink>) = (RecSink::new(), RecSink::new());
    let (k1, k2) = (win("p"), win("p"));
    let (n1, n2) = (attach(&mut hub, 1, &k1, &s1), attach(&mut hub, 2, &k2, &s2));
    hub.wl_in = Some(("p".into(), false));
    assert!(!detach_window(&mut hub, 1, Some("p")));
    assert_eq!(
        (hub.wins.len(), hub.wins[0].id, hub.posters.len()),
        (1, 2, 1)
    );
    hub.posters.wake_all();
    assert_eq!((cnt(&n1), cnt(&n2)), (0, 1));
    assert!(detach_window(&mut hub, 2, Some("p")));
    assert!(hub.wins.is_empty() && hub.wl_in.is_none());
    assert!(!hub.transfer.has_owner("p", windows::DND));

    let (ws, wf, wb) = (win("stale"), win("fresh"), win("win-b"));
    let (dead, live): (Rc<dyn Sink>, Rc<dyn Sink>) = (RecSink::new(), RecSink::new());
    let ns = attach(&mut hub, 1, &ws, &dead);
    hub.wl_in = Some(("stale".into(), false));
    drop(dead);
    let nf = attach(&mut hub, 2, &wf, &live);
    assert!(!hub.transfer.has_owner("stale", windows::DND) && hub.wl_in.is_none());
    hub.wl_in = Some(("fresh".into(), false));
    let nb = attach(&mut hub, 2, &wb, &live);
    assert_eq!((hub.wins.len(), hub.wins[0].key.as_str()), (1, "win-b"));
    assert!(!hub.transfer.has_owner("fresh", windows::DND));
    hub.posters.wake_all();
    assert_eq!((cnt(&ns), cnt(&nf), cnt(&nb)), (0, 0, 1));

    // start_drag preserves offered actions regardless of modifiers.
    let ctrl = rune::Mods {
        ctrl: true,
        cmd: true,
        ..rune::Mods::default()
    };
    let shift = rune::Mods {
        shift: true,
        ..rune::Mods::default()
    };
    let both = Actions::COPY | Actions::MOVE;
    FAKE_START.set(Some(Release::CancelPointer));
    for (acts, m) in [
        (both, rune::Mods::default()),
        (both, ctrl),
        (Actions::COPY, shift),
    ] {
        LAST_START_ACTIONS.set(None);
        start_drag(1, DragItem::new().text("a").actions(acts), m).unwrap();
        assert_eq!(LAST_START_ACTIONS.get(), Some(acts));
    }
    FAKE_START.set(None);
    LAST_START_ACTIONS.set(None);

    // Mid-drag modifiers route to hovered local window, ignore X11 focus-loss, route substrate.
    let mut hub = stub_hub();
    let (sa, sb) = (RecSink::new(), RecSink::new());
    let (da, db): (Rc<dyn Sink>, Rc<dyn Sink>) = (sa.clone(), sb.clone());
    let (wa, wb) = (win("win-a"), win("win-b"));
    attach(&mut hub, 1, &wa, &da);
    attach(&mut hub, 2, &wb, &db);
    hub.out = Some(Out {
        id: 10,
        win_id: 1,
        token: Some("tok".into()),
        payload: None,
        actions: both,
        mods: rune::Mods::default(),
        x11: false,
        wl: crate::dnd::wayland::OutState::default(),
    });
    hub.wl_in = Some(("win-b".into(), true));
    assert!(update_mods(&mut hub, 1, ctrl).is_some());
    assert_eq!(
        (local_mods(&hub, true), sb.mods(), sa.mods()),
        (Some(ctrl), vec![ctrl], vec![])
    );
    assert!(update_mods(&mut hub, 2, shift).is_none());
    assert_eq!((local_mods(&hub, true), sb.mods()), (Some(shift), vec![]));

    hub.out.as_mut().unwrap().x11 = true;
    hub.out.as_mut().unwrap().mods = ctrl;
    update_mods(&mut hub, 1, rune::Mods::default());
    assert_eq!(hub.out.as_ref().unwrap().mods, ctrl);

    hub.out.as_mut().unwrap().x11 = false;
    hub.out.as_mut().unwrap().mods = rune::Mods::default();
    hub.wl_in = Some(("main".into(), false));
    hub.transfer
        .emit_for_test(vec![crate::transfer::Event::DragModifiers { mods: ctrl }]);
    let mut routed = Vec::new();
    route_substrate(&mut hub, &mut |_, r, ev| {
        if let (Recipient::Key(k), Routed::In(InEvent::Modifiers(m))) = (r, ev) {
            routed.push((k.to_owned(), m));
        }
    });
    assert_eq!(hub.out.as_ref().unwrap().mods, ctrl);
    assert_eq!(routed, [("main".into(), ctrl)]);
}
