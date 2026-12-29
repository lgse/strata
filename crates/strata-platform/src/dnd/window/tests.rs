// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rune::{Cx, El, Env, KeyEvent, Mods, Phase, Runtime, Tx, col, el};

use super::super::api::{
    Actions, DragAction, DragItem, DragSource, DropData, DropOffer, DropTarget, Hover,
};
use super::super::hub::tests::FAKE_START;
use super::super::hub::{self, InEvent, InPort, Job, Poster, Routed};
use super::super::session::{Landing, Release};
use super::{Dnd, InDrag, pass_through};
use crate::transfer::ReadError;

const LISTED: [&str; 3] = ["a/first", "a/second", "a/third"];

type ReadFn = Box<dyn Fn(&str) -> Result<Vec<u8>, ReadError>>;

struct MockPort {
    tracks_mods: bool,
    read_fn: ReadFn,
    last: RefCell<Option<(Option<String>, Option<DragAction>)>>,
    reads: RefCell<Vec<String>>,
    finished: RefCell<Vec<Option<DragAction>>>,
}

impl MockPort {
    fn new(tracks_mods: bool, bytes: &[u8]) -> Rc<Self> {
        let b = bytes.to_vec();
        Self::with(tracks_mods, move |_| Ok(b.clone()))
    }
    fn with(
        tracks_mods: bool,
        f: impl Fn(&str) -> Result<Vec<u8>, ReadError> + 'static,
    ) -> Rc<Self> {
        Rc::new(Self {
            tracks_mods,
            read_fn: Box::new(f),
            last: RefCell::default(),
            reads: RefCell::default(),
            finished: RefCell::default(),
        })
    }
    fn act(&self) -> Option<DragAction> {
        self.last.borrow().as_ref().and_then(|(_, a)| *a)
    }
}

impl InPort for MockPort {
    fn tracks_mods(&self) -> bool {
        self.tracks_mods
    }
    fn status(&self, accept: Option<&str>, action: Option<DragAction>) {
        *self.last.borrow_mut() = Some((accept.map(str::to_owned), action));
    }
    fn read(&self, mime: &str, done: Box<dyn FnOnce(Result<Vec<u8>, ReadError>) + Send>) {
        self.reads.borrow_mut().push(mime.to_owned());
        done((self.read_fn)(mime));
    }
    fn dropped_action(&self, chosen: DragAction) -> DragAction {
        chosen
    }
    fn finish(&self, action: Option<DragAction>) {
        self.finished.borrow_mut().push(action);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Plain,
    Clipped,
    HideOnStart,
    ModalOnStart,
    ModalOnEnd,
}

#[derive(Default)]
struct S {
    dnd: Dnd<S>,
    mode: Mode,
    started: u32,
    phases: Vec<(Phase, bool)>,
    own: Vec<(Phase, bool)>,
    keys: Vec<String>,
    dialog: bool,
    dismissed: u32,
    hovers: Vec<(&'static str, Hover, Option<Vec<u8>>)>,
    drops: Vec<DropData>,
    rejects: usize,
    policy: Option<Option<DragAction>>,
    overlay: Option<bool>,
}

fn zone(
    name: &'static str,
    peek: bool,
    act: impl Fn(&S, &DropOffer, Option<Mods>) -> Option<DragAction> + 'static,
) -> DropTarget<S> {
    let t = DropTarget::new(|s: &mut S, d, _| s.drops.push(d))
        .on_hover(move |s: &mut S, h, o, _| {
            let p = peek.then(|| o.peeked("text/uri-list").map(<[u8]>::to_vec));
            s.hovers.push((name, h, p.flatten()));
        })
        .on_reject(|s: &mut S, _, _| s.rejects += 1)
        .action(act);
    if peek { t.peek(&["text/uri-list"]) } else { t }
}

fn view(s: &S, _: &mut Cx<S>) -> El {
    let src = DragSource::new(|_: &S, _| Some(DragItem::new().text("hello")))
        .on_start(|s: &mut S, _| {
            s.started += 1;
            s.dialog |= s.mode == Mode::ModalOnStart;
        })
        .on_end(|s: &mut S, _, _| s.dialog |= s.mode == Mode::ModalOnEnd)
        .on_drag(|s: &mut S, d: &mut rune::Drag, _| s.phases.push((d.phase, d.cancelled())));
    let tile = s.dnd.drag_source(el().size(100.0, 30.0), "tile", src);
    let own = el()
        .key("own")
        .size(100.0, 30.0)
        .on_drag(|s: &mut S, d, tx| {
            s.own.push((d.phase, d.cancelled()));
            if d.phase == Phase::Move && d.dx > 8.0 && s.started == 0 {
                s.started += 1;
                let item = DragItem::new().text("own");
                s.dnd
                    .clone()
                    .start_drag(tx, item, |_: &mut S, _, _| {})
                    .unwrap();
            }
        });
    let f = zone("folder", false, |s, _, m| {
        s.policy.unwrap_or_else(|| {
            Some(if m.unwrap_or_default().ctrl {
                DragAction::Copy
            } else {
                DragAction::Move
            })
        })
    });
    let t = zone("trash", true, |_, o, _| match o.peeked("text/uri-list") {
        Some(b) if !b.starts_with(b"file://") => None,
        _ => Some(DragAction::Move),
    });
    let l = zone("local", true, |_, o, _| {
        o.peeked("text/uri-list")
            .is_some_and(|b| b.starts_with(b"file://"))
            .then_some(DragAction::Copy)
    });
    let seq = DropTarget::new(|s: &mut S, d, _| s.drops.push(d))
        .mime_types(&LISTED)
        .read_next(|d| match (d.items.is_empty(), d.failed.is_empty()) {
            (true, true) => Some(LISTED[0].into()),
            (true, false) => Some(LISTED[1].into()),
            (false, _) => Some(d.items[0].0.clone()),
        });
    let mut root = col().w_full().h_full();
    match s.mode {
        Mode::Clipped => {
            let clip = col().key("clip").w(100.0).h(30.0).clip_rounded(0.5);
            root = root.child(clip.child(el().size(100.0, 20.0)).child(tile));
        }
        Mode::HideOnStart if s.started > 0 => {}
        _ => root = root.child(tile),
    }
    root = root
        .child(own)
        .child(s.dnd.drop_target(el().size(200.0, 30.0), "folder", f))
        .child(s.dnd.drop_target(el().size(200.0, 30.0), "trash", t))
        .child(s.dnd.drop_target(el().size(200.0, 30.0), "local", l))
        .child(s.dnd.drop_target(el().size(200.0, 30.0), "seq", seq));
    if s.dialog {
        let dlg = el()
            .key("dlg")
            .size(100.0, 30.0)
            .focusable(true)
            .modal(false, |s: &mut S| {
                s.dismissed += 1;
                s.dialog = false;
            });
        root = root.child(dlg);
    }
    let full = || el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    match s.overlay {
        None => {}
        Some(true) => root = root.child(pass_through(full().key("m").inert().child(full()))),
        Some(false) => root = root.child(full().key("modal")),
    }
    root
}

fn make_offer(mimes: &[&str]) -> DropOffer {
    DropOffer {
        mimes: mimes.iter().map(|&m| m.to_owned()).collect(),
        actions: Actions::COPY,
        local: false,
        mods: None,
        serial: hub::next_id(),
        peeked: Vec::new(),
    }
}

struct Fx {
    rt: Runtime<S>,
    jobs: Arc<Mutex<Vec<Job>>>,
}

impl Fx {
    fn new(release: Release, mode: Mode) -> Self {
        FAKE_START.set(Some(release));
        let jobs: Arc<Mutex<Vec<Job>>> = Arc::default();
        let sink = jobs.clone();
        let st = S {
            mode,
            ..S::default()
        };
        *st.dnd.0.poster.borrow_mut() = Some(Arc::new(move |j| {
            sink.lock().unwrap_or_else(PoisonError::into_inner).push(j);
        }));
        let mut rt = Runtime::new(st, view, (240.0, 300.0), Env::new(true, 1.0));
        rt.on_key = Some(|s: &mut S, ev: &KeyEvent, _: &mut Tx| {
            s.keys.push(format!("{:?}", ev.key));
            false
        });
        rt.frame(0.0);
        Self { rt, jobs }
    }
    fn run(&mut self, f: impl FnOnce(&mut S, &mut Tx) + 'static) {
        let cell = Cell::new(Some(f));
        self.rt.update_if(move |s, tx| {
            if let Some(f) = cell.take() {
                f(s, tx);
            }
            true
        });
        self.rt.frame(0.0);
    }
    fn route(&mut self, r: Routed) {
        self.run(move |s, tx| {
            s.dnd.0.queue.borrow_mut().push_back(r);
            s.dnd.clone().0.drain(s, tx);
        });
    }
    fn enter(&mut self, port: Rc<MockPort>, key: &str, mods: Option<Mods>) {
        let (x, y) = self.rt.find(key).unwrap();
        let ev = InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".into()],
            actions: Actions::COPY | Actions::MOVE,
            x: x.into(),
            y: y.into(),
            mods,
        };
        self.route(Routed::In(ev));
    }
    fn set_mods(&mut self, mods: Mods) {
        self.run(move |s, tx| s.dnd.clone().set_mods(mods, tx));
    }
    fn drain(&mut self) -> bool {
        let posted = std::mem::take(&mut *self.jobs.lock().unwrap());
        let ran = !posted.is_empty();
        for job in posted {
            let c = Cell::new(Some(job));
            self.rt.update_if(move |s, tx| {
                c.take().is_some_and(|j| s.dnd.clone().0.run_job(j, s, tx))
            });
            self.rt.frame(0.0);
        }
        ran
    }
    fn drop_now(&mut self) -> (DragAction, Option<Mods>) {
        self.route(Routed::In(InEvent::Drop));
        self.drain();
        let d = self.rt.state.drops.last().unwrap();
        (d.action, d.offer.mods)
    }
    fn press(&mut self, x: f32, y: f32) {
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.frame(0.0);
    }
    fn drag(&mut self, x: f32, y: f32) -> u64 {
        self.press(x, y);
        self.rt.pointer_move(x + 12.0, y);
        self.rt.frame(0.0);
        assert!(self.rt.state.started > 0);
        self.rt.state.dnd.0.out.get().unwrap()
    }
    fn end_drag(&mut self) {
        let (x, y) = self.rt.find("tile").unwrap();
        let id = self.drag(x, y);
        self.route(Routed::Ended {
            id,
            outcome: rune::DragOutcome::Cancelled,
        });
    }
}

#[test]
fn failed_attach_live_modifiers_peek_repick_overlays_and_read_next() {
    let spec = rune::AppSpec::new("dnd-fail", (80.0, 60.0), || (), |_, _| el());
    let app = rune::App::new(spec);
    let h = app.handle();
    let win = rune::open_window(rune::WindowSpec::from_app("c", app));
    let dnd = Dnd::<()>::new();
    let p: Poster = Arc::new(|_: Job| {});
    *dnd.0.key.borrow_mut() = Some("kept".into());
    *dnd.0.poster.borrow_mut() = Some(p.clone());
    assert!(dnd.attach(&win, &h).is_err());
    assert_eq!(dnd.0.key.borrow().as_deref(), Some("kept"));
    assert!(
        dnd.0
            .poster
            .borrow()
            .as_ref()
            .is_some_and(|q| Arc::ptr_eq(q, &p))
    );

    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let (web, file) = (b"https://example.com\r\n", b"file:///tmp/folder\r\n");

    let mut fx = Fx::new(Release::CancelPointer, Mode::Plain);
    let port = MockPort::new(false, file);
    fx.enter(port.clone(), "folder", Some(Mods::default()));
    assert_eq!(port.act(), Some(DragAction::Move));
    fx.set_mods(ctrl);
    assert_eq!(port.act(), Some(DragAction::Copy));
    assert_eq!(fx.drop_now(), (DragAction::Copy, Some(ctrl)));

    let port = MockPort::new(false, file);
    let (x, y) = fx.rt.find("folder").unwrap();
    fx.enter(port.clone(), "folder", None);
    fx.route(Routed::In(InEvent::Modifiers(ctrl)));
    let mot = InEvent::Motion {
        x: (x + 2.0).into(),
        y: (y + 2.0).into(),
        mods: None,
    };
    fx.route(Routed::In(mot));
    assert_eq!(port.act(), Some(DragAction::Copy));
    fx.set_mods(shift);
    assert_eq!(fx.drop_now(), (DragAction::Move, Some(shift)));

    let port = MockPort::new(true, file);
    fx.enter(port.clone(), "folder", Some(ctrl));
    fx.set_mods(Mods::default());
    assert_eq!(fx.drop_now(), (DragAction::Copy, Some(ctrl)));

    let (lx, ly) = fx.rt.find("local").unwrap();
    let port = MockPort::new(false, web);
    assert!(!fx.rt.state.dnd.has_incoming_drag());
    fx.enter(port.clone(), "trash", None);
    assert!(fx.rt.state.dnd.has_incoming_drag() && port.act() == Some(DragAction::Move));
    fx.drain();
    let offer = fx.rt.state.dnd.incoming_offer().unwrap();
    assert_eq!(offer.peeked("text/uri-list"), Some(&web[..]));
    assert_eq!(*port.last.borrow(), Some((None, None)));
    assert_eq!(*port.reads.borrow(), ["text/uri-list"]);
    let h = ("trash", Hover::Rejecting, Some(web.to_vec()));
    assert_eq!(fx.rt.state.hovers.last(), Some(&h));
    fx.route(Routed::In(InEvent::Drop));
    fx.drain();
    assert_eq!((fx.rt.state.rejects, fx.rt.state.drops.len()), (1, 3));
    assert!(*port.finished.borrow() == [None] && !fx.rt.state.dnd.has_incoming_drag());

    let port = MockPort::new(false, file);
    fx.enter(port.clone(), "trash", None);
    let mot = InEvent::Motion {
        x: lx.into(),
        y: ly.into(),
        mods: None,
    };
    fx.route(Routed::In(mot));
    assert_eq!(*port.last.borrow(), Some((None, None)));
    fx.drain();
    assert_eq!(port.act(), Some(DragAction::Copy));
    assert_eq!(*port.reads.borrow(), ["text/uri-list"]);
    fx.route(Routed::In(InEvent::Leave));

    fx.rt.state.hovers.clear();
    fx.run(|s, tx| s.dnd.clone().repick(tx));
    assert!(fx.rt.state.hovers.is_empty());
    let port = MockPort::new(false, file);
    fx.enter(port.clone(), "folder", None);
    for p in [Some(DragAction::Copy), None] {
        fx.run(move |s, tx| {
            s.policy = Some(p);
            s.dnd.clone().repick(tx);
        });
        assert_eq!(port.act(), p);
    }
    fx.route(Routed::In(InEvent::Leave));

    fx.run(|s, _| (s.policy, s.overlay) = (None, Some(true)));
    fx.rt.state.drops.clear();
    fx.enter(MockPort::new(false, file), "folder", None);
    assert_eq!(fx.drop_now().0, DragAction::Move);
    fx.run(|s, _| s.overlay = Some(false));
    let port = MockPort::new(false, file);
    fx.enter(port.clone(), "folder", None);
    assert_eq!(*port.last.borrow(), Some((None, None)));
    fx.route(Routed::In(InEvent::Drop));
    assert_eq!(fx.rt.state.drops.len(), 1);

    let (o, u, p) = (
        "application/octet-stream",
        "text/plain;charset=utf-8",
        "text/plain",
    );
    let want = ["application/octet-stream;name=\"a.jpg\"", u, p];
    let offer = make_offer(&[want[2], want[1], want[0]]);
    let all = DropTarget::<S>::new(|_, _, _| {})
        .mime_types(&[o, u, p])
        .read_all();
    assert_eq!(all.reads(&offer), want);
    assert!(offer.offers(o) && !offer.offers("image/png"));
    let one = DropTarget::<S>::new(|_, _, _| {}).mime_types(&[o]);
    assert_eq!(one.reads(&offer), [want[0]]);

    for (fail_first, timeout) in [(false, false), (true, false), (true, true)] {
        let port = MockPort::with(false, move |m| match m {
            m if m == LISTED[1] && timeout => Err(ReadError::TimedOut),
            m if m == LISTED[0] && fail_first => Err(ReadError::TooLarge),
            m if m == LISTED[0] => Ok(b"first".to_vec()),
            m if m == LISTED[1] => Ok(b"second".to_vec()),
            _ => Err(ReadError::NotOffered),
        });
        let p_in: Rc<dyn InPort> = port.clone();
        let mut sfx = Fx::new(Release::CancelPointer, Mode::Plain);
        sfx.run(move |s, tx| {
            let landing = Landing::Accepting {
                key: "seq".into(),
                action: DragAction::Copy,
                accept: String::new(),
            };
            *s.dnd.0.drag.borrow_mut() = Some(InDrag {
                port: p_in,
                offer: make_offer(&LISTED),
                local: None,
                landing,
                at: (0.0, 0.0),
                peeks: HashSet::new(),
                peek_dirty: false,
            });
            s.dnd.clone().0.dropped(s, tx);
        });
        while sfx.drain() {}
        assert_eq!(*port.reads.borrow(), LISTED[..1 + usize::from(fail_first)]);
        let d = &sfx.rt.state.drops[0];
        let got: Vec<_> = d.failed.iter().map(|(_, e)| e.clone()).collect();
        let want: Vec<_> = fail_first
            .then_some(ReadError::TooLarge)
            .into_iter()
            .chain(timeout.then_some(ReadError::TimedOut))
            .collect();
        assert_eq!((got, d.items.len()), (want, usize::from(!timeout)));
        assert_eq!(
            *port.finished.borrow(),
            [(!timeout).then_some(DragAction::Copy)]
        );
    }
}

#[test]
fn capture_release_across_backends_mutations_and_modals() {
    let mut fx = Fx::new(Release::CancelPointer, Mode::Plain);
    let (x, y) = fx.rt.find("tile").unwrap();
    fx.press(x, y);
    fx.rt.pointer_move(x + 4.0, y);
    fx.rt.frame(0.0);
    assert_eq!(fx.rt.state.started, 0);
    fx.rt.pointer_move(x + 12.0, y);
    fx.rt.frame(0.0);
    assert!(fx.rt.state.started == 1 && !fx.rt.pressing());
    fx.rt.pointer_leave();
    fx.rt.pointer_move(x + 40.0, y + 20.0);
    fx.rt.frame(0.0);
    assert_eq!(
        fx.rt.state.phases,
        [(Phase::Down, false), (Phase::Move, false)]
    );
    fx.rt.pointer_down(x, y);
    fx.rt.frame(0.0);
    assert_eq!(fx.rt.state.phases.last(), Some(&(Phase::Down, false)));
    assert!(fx.rt.state.keys.is_empty());

    let mut flick = Fx::new(Release::CancelPointer, Mode::Plain);
    let (fx0, fy0) = flick.rt.find("tile").unwrap();
    flick.press(fx0, fy0);
    flick.rt.pointer_move(fx0 + 12.0, fy0);
    flick.rt.pointer_up(fx0 + 12.0, fy0);
    flick.rt.frame(0.0);
    assert!(flick.rt.state.started == 1 && !flick.rt.pressing() && flick.rt.state.keys.is_empty());

    let mut x11 = Fx::new(Release::RealUp, Mode::Plain);
    let (x, y) = x11.rt.find("tile").unwrap();
    x11.drag(x, y);
    assert!(x11.rt.pressing());
    x11.rt.pointer_up(x + 30.0, y);
    x11.rt.frame(0.0);
    assert!(!x11.rt.pressing() && x11.rt.state.phases == [(Phase::Down, false)]);

    let mut manual = Fx::new(Release::CancelPointer, Mode::Plain);
    let (ox, oy) = manual.rt.find("own").unwrap();
    manual.drag(ox, oy);
    assert!(!manual.rt.state.own.iter().any(|(_, c)| *c) && manual.rt.state.keys.is_empty());

    for mode in [Mode::Clipped, Mode::HideOnStart, Mode::ModalOnStart] {
        let mut fx = Fx::new(Release::CancelPointer, mode);
        let (x, y) = match mode {
            Mode::Clipped => {
                let (cx, cy) = fx.rt.find("clip").unwrap();
                (cx, cy + 10.0)
            }
            _ => fx.rt.find("tile").unwrap(),
        };
        fx.drag(x, y);
        fx.rt.frame(0.0);
        assert!(!fx.rt.pressing() && fx.rt.state.keys.is_empty(), "{mode:?}");
        if mode == Mode::ModalOnStart {
            assert!(fx.rt.state.dialog && fx.rt.state.dismissed == 0);
        }
    }

    let (mut next, mut modal) = (
        Fx::new(Release::CancelPointer, Mode::Plain),
        Fx::new(Release::CancelPointer, Mode::ModalOnEnd),
    );
    next.end_drag();
    let (ox, oy) = next.rt.find("own").unwrap();
    next.press(ox, oy);
    modal.end_drag();
    modal.rt.frame(0.0);
    assert!(modal.rt.state.dialog);

    std::thread::sleep(Duration::from_millis(400));
    for fx in [&mut next, &mut modal] {
        fx.drain();
        assert!(fx.rt.state.keys.is_empty());
    }
    assert!(next.rt.pressing() && next.rt.state.own == [(Phase::Down, false)]);
    assert!(modal.rt.state.dialog && modal.rt.state.dismissed == 0);
}

type DeferredRead = Box<dyn FnOnce(Result<Vec<u8>, ReadError>) + Send>;

struct DeferredPort {
    pending_reads: RefCell<Vec<DeferredRead>>,
    finished: RefCell<Vec<Option<DragAction>>>,
}

impl DeferredPort {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            pending_reads: RefCell::default(),
            finished: RefCell::default(),
        })
    }
}

impl InPort for DeferredPort {
    fn status(&self, _: Option<&str>, _: Option<DragAction>) {}

    fn read(&self, _: &str, done: DeferredRead) {
        self.pending_reads.borrow_mut().push(done);
    }

    fn dropped_action(&self, chosen: DragAction) -> DragAction {
        chosen
    }

    fn finish(&self, action: Option<DragAction>) {
        self.finished.borrow_mut().push(action);
    }
}

#[test]
fn detach_and_drop_finish_in_flight_and_active_offers() {
    // 1. Detaching mid-read finishes the pending drop offer once and ignores late read completion.
    let mut fx = Fx::new(Release::CancelPointer, Mode::Plain);
    let port = DeferredPort::new();
    let p_in: Rc<dyn InPort> = port.clone();
    fx.run(move |s, tx| {
        let landing = Landing::Accepting {
            key: "folder".into(),
            action: DragAction::Copy,
            accept: "text/uri-list".into(),
        };
        *s.dnd.0.drag.borrow_mut() = Some(InDrag {
            port: p_in,
            offer: make_offer(&["text/uri-list"]),
            local: None,
            landing,
            at: (0.0, 0.0),
            peeks: HashSet::new(),
            peek_dirty: false,
        });
        s.dnd.clone().0.dropped(s, tx);
    });
    assert_eq!(port.pending_reads.borrow().len(), 1);
    assert!(port.finished.borrow().is_empty());

    fx.rt.state.dnd.detach();
    assert_eq!(*port.finished.borrow(), [None]);

    // A second detach and a late read callback must not double-finish or deliver the drop.
    fx.rt.state.dnd.detach();
    if let Some(done) = port.pending_reads.borrow_mut().pop() {
        done(Ok(b"file:///tmp/late\r\n".to_vec()));
    }
    fx.drain();
    assert_eq!(*port.finished.borrow(), [None]);
    assert!(fx.rt.state.drops.is_empty());

    // 2. Detaching while a drag hovers finishes the active drag offer.
    let hover_port = DeferredPort::new();
    let h_in: Rc<dyn InPort> = hover_port.clone();
    fx.run(move |s, _| {
        *s.dnd.0.drag.borrow_mut() = Some(InDrag {
            port: h_in,
            offer: make_offer(&["text/uri-list"]),
            local: None,
            landing: Landing::Nowhere,
            at: (0.0, 0.0),
            peeks: HashSet::new(),
            peek_dirty: false,
        });
    });
    fx.rt.state.dnd.detach();
    assert_eq!(*hover_port.finished.borrow(), [None]);

    // 3. Dropping Dnd/Core without calling detach still finishes pending drop offers.
    let drop_port = DeferredPort::new();
    {
        let mut fx2 = Fx::new(Release::CancelPointer, Mode::Plain);
        let d_in: Rc<dyn InPort> = drop_port.clone();
        fx2.run(move |s, tx| {
            let landing = Landing::Accepting {
                key: "folder".into(),
                action: DragAction::Move,
                accept: "text/uri-list".into(),
            };
            *s.dnd.0.drag.borrow_mut() = Some(InDrag {
                port: d_in,
                offer: make_offer(&["text/uri-list"]),
                local: None,
                landing,
                at: (0.0, 0.0),
                peeks: HashSet::new(),
                peek_dirty: false,
            });
            s.dnd.clone().0.dropped(s, tx);
        });
        assert!(drop_port.finished.borrow().is_empty());
    }
    assert_eq!(*drop_port.finished.borrow(), [None]);
}
