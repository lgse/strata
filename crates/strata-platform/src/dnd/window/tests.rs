// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use rune::{Cx, El, Env, Mods, Runtime, Tx, col, el};

use super::super::api::{Actions, DragAction, DropData, DropOffer, DropTarget, Hover};
use super::super::hub::{self, InEvent, InPort, Job, Poster, Routed};
use super::super::session::Landing;
use super::{Dnd, InDrag, pass_through};
use crate::transfer::ReadError;

pub(crate) struct TestDrop {
    pub(crate) port: Rc<dyn InPort>,
    pub(crate) mimes: Vec<String>,
    pub(crate) key: String,
}

impl<S: 'static> Dnd<S> {
    /// For the headless tests: `r` is routed to this window, as the hub would.
    pub(crate) fn route_for_test(&self, r: Routed, s: &mut S, tx: &mut Tx) {
        self.0.queue.borrow_mut().push_back(r);
        self.0.drain(s, tx);
    }

    pub(crate) fn set_poster_for_test(&self, poster: Poster) {
        *self.0.poster.borrow_mut() = Some(poster);
    }

    /// For the headless tests: runs a posted job, as the window's update would.
    pub(crate) fn run_job_for_test(&self, job: Job, s: &mut S, tx: &mut Tx) -> bool {
        self.0.run_job(job, s, tx)
    }

    pub(crate) fn drop_on_for_test(&self, drop: TestDrop, s: &mut S, tx: &mut Tx) -> bool {
        let TestDrop { port, mimes, key } = drop;
        let offer = DropOffer {
            mimes,
            actions: Actions::COPY,
            local: false,
            mods: None,
            serial: hub::next_id(),
            peeked: Vec::new(),
        };
        *self.0.drag.borrow_mut() = Some(InDrag {
            port,
            offer,
            local: None,
            landing: Landing::Accepting {
                key,
                action: DragAction::Copy,
                accept: String::new(),
            },
            at: (0.0, 0.0),
            peeks: HashSet::new(),
            peek_dirty: false,
        });
        self.0.dropped(s, tx)
    }

    /// For the headless tests: the drag this window started, if any.
    pub(crate) fn drag_id_for_test(&self) -> Option<u64> {
        self.0.out.get()
    }
}

#[test]
fn failed_attach_leaves_dnd_handle_fields_untouched() {
    let app = rune::App::new(rune::AppSpec::new(
        "dnd-attach-fail",
        (80.0, 60.0),
        || (),
        |_, _| rune::el(),
    ));
    let app_handle = app.handle();
    let window = rune::open_window(rune::WindowSpec::from_app("dnd-closed", app));
    let dnd = Dnd::<()>::new();

    assert!(dnd.attach(&window, &app_handle).is_err());
    assert!(dnd.0.key.borrow().is_none());
    assert!(dnd.0.poster.borrow().is_none());

    let existing_poster: Poster = Arc::new(|_: Job| {});
    *dnd.0.key.borrow_mut() = Some("dnd-existing".into());
    *dnd.0.poster.borrow_mut() = Some(existing_poster.clone());

    assert!(dnd.attach(&window, &app_handle).is_err());
    assert_eq!(dnd.0.key.borrow().as_deref(), Some("dnd-existing"));
    assert!(
        dnd.0
            .poster
            .borrow()
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, &existing_poster))
    );
}

type StatusLog = Arc<Mutex<Vec<(Option<String>, Option<DragAction>)>>>;
type ReadLog = Arc<Mutex<Vec<String>>>;
type FinishLog = Arc<Mutex<Vec<Option<DragAction>>>>;
type JobLog = Arc<Mutex<Vec<Job>>>;

struct MockPort {
    tracks_mods: bool,
    read_bytes: Vec<u8>,
    statuses: StatusLog,
    reads: ReadLog,
    finished: FinishLog,
}

impl MockPort {
    fn new(tracks_mods: bool) -> (Rc<Self>, StatusLog) {
        let (port, statuses, _, _) = Self::with_read(tracks_mods, b"file:///tmp/demo.txt\r\n");
        (port, statuses)
    }

    fn with_read(tracks_mods: bool, bytes: &[u8]) -> (Rc<Self>, StatusLog, ReadLog, FinishLog) {
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let reads = Arc::new(Mutex::new(Vec::new()));
        let finished = Arc::new(Mutex::new(Vec::new()));
        let port = Rc::new(Self {
            tracks_mods,
            read_bytes: bytes.to_vec(),
            statuses: statuses.clone(),
            reads: reads.clone(),
            finished: finished.clone(),
        });
        (port, statuses, reads, finished)
    }
}

impl InPort for MockPort {
    fn tracks_mods(&self) -> bool {
        self.tracks_mods
    }

    fn status(&self, accept: Option<&str>, action: Option<DragAction>) {
        self.statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((accept.map(str::to_owned), action));
    }

    fn read(&self, mime: &str, done: Box<dyn FnOnce(Result<Vec<u8>, ReadError>) + Send>) {
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(mime.to_owned());
        done(Ok(self.read_bytes.clone()));
    }

    fn dropped_action(&self, chosen: DragAction) -> DragAction {
        chosen
    }

    fn finish(&self, action: Option<DragAction>) {
        self.finished
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(action);
    }
}

struct ModState {
    dnd: Dnd<ModState>,
    hovers: Vec<Hover>,
    drops: Vec<DropData>,
}

fn mod_view(s: &ModState, _: &mut Cx<ModState>) -> El {
    // Same-volume file-manager policy: Move by default, Copy on Ctrl, Move on Shift.
    let target = DropTarget::new(|s: &mut ModState, data, _| s.drops.push(data))
        .on_hover(|s: &mut ModState, hover, _, _| s.hovers.push(hover))
        .action(|_: &ModState, _, mods| {
            let m = mods.unwrap_or_default();
            if m.ctrl {
                Some(DragAction::Copy)
            } else {
                Some(DragAction::Move)
            }
        });
    col()
        .w_full()
        .h_full()
        .child(s.dnd.drop_target(el().size(200.0, 120.0), "folder", target))
}

fn mod_runtime() -> (Runtime<ModState>, JobLog, (f32, f32)) {
    let jobs: JobLog = Arc::default();
    let sink = jobs.clone();
    let st = ModState {
        dnd: Dnd::new(),
        hovers: Vec::new(),
        drops: Vec::new(),
    };
    st.dnd.set_poster_for_test(Arc::new(move |job| {
        sink.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(job);
    }));
    let mut rt = Runtime::new(st, mod_view, (240.0, 160.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let at = rt.find("folder").expect("folder zone");
    (rt, jobs, at)
}

fn route_in(rt: &mut Runtime<ModState>, ev: InEvent) {
    let cell = std::cell::Cell::new(Some(ev));
    rt.update_if(move |s, tx| {
        if let Some(ev) = cell.take() {
            s.dnd.clone().route_for_test(Routed::In(ev), s, tx);
        }
        true
    });
    rt.frame(0.0);
}

fn drain_jobs(rt: &mut Runtime<ModState>, jobs: &JobLog) {
    let pending: Vec<Job> =
        std::mem::take(&mut *jobs.lock().unwrap_or_else(PoisonError::into_inner));
    for job in pending {
        let cell = std::cell::Cell::new(Some(job));
        rt.update_if(move |s, tx| match cell.take() {
            Some(job) => s.dnd.clone().run_job_for_test(job, s, tx),
            None => false,
        });
        rt.frame(0.0);
    }
}

fn ctrl_mods() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn shift_mods() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

#[test]
fn set_mods_repicks_wayland_drag_immediately_and_delivers_live_drop_mods() {
    let (mut rt, jobs, (x, y)) = mod_runtime();
    let (port, statuses) = MockPort::new(false);

    route_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(x),
            y: f64::from(y),
            mods: Some(Mods::default()),
        },
    );
    assert_eq!(
        statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a),
        Some(DragAction::Move),
        "plain drag defaults to Move"
    );

    // Mid-drag Ctrl press without pointer motion switches negotiated action to Copy immediately.
    rt.update_if(|s, tx| {
        s.dnd.clone().set_mods(ctrl_mods(), tx);
        true
    });
    rt.frame(0.0);
    assert_eq!(
        statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a),
        Some(DragAction::Copy),
        "pressing Ctrl mid-drag must update status to Copy without pointer motion"
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&Hover::Accepting(DragAction::Copy))
    );

    // Releasing Ctrl without pointer motion reverts negotiated action to Move.
    rt.update_if(|s, tx| {
        s.dnd.clone().set_mods(Mods::default(), tx);
        true
    });
    rt.frame(0.0);
    assert_eq!(
        statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a),
        Some(DragAction::Move),
        "releasing Ctrl mid-drag must revert status to Move"
    );

    // Pressing Ctrl again before drop delivers live drop-time Ctrl mods and Copy action.
    rt.update_if(|s, tx| {
        s.dnd.clone().set_mods(ctrl_mods(), tx);
        true
    });
    rt.frame(0.0);
    route_in(&mut rt, InEvent::Drop);
    drain_jobs(&mut rt, &jobs);

    assert_eq!(rt.state.drops.len(), 1);
    assert_eq!(rt.state.drops[0].action, DragAction::Copy);
    assert_eq!(rt.state.drops[0].offer.mods, Some(ctrl_mods()));
}

#[test]
fn external_wayland_drag_applies_live_modifiers_and_preserves_them_across_motion() {
    let (mut rt, jobs, (x, y)) = mod_runtime();
    let (port, statuses) = MockPort::new(false);

    // External drag enters with mods: None.
    route_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(x),
            y: f64::from(y),
            mods: None,
        },
    );
    assert_eq!(
        statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a),
        Some(DragAction::Move)
    );

    // Compositor wl_keyboard::Event::Modifiers (via InEvent::Modifiers) overrides to Copy.
    route_in(&mut rt, InEvent::Modifiers(ctrl_mods()));
    assert_eq!(
        statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a),
        Some(DragAction::Copy)
    );

    // Subsequent Wayland motion carries mods: None for external drags and must not wipe live mods.
    route_in(
        &mut rt,
        InEvent::Motion {
            x: f64::from(x + 2.0),
            y: f64::from(y + 2.0),
            mods: None,
        },
    );
    assert_eq!(
        statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a),
        Some(DragAction::Copy)
    );

    // Switching to Shift via set_mods updates to Move before drop.
    rt.update_if(|s, tx| {
        s.dnd.clone().set_mods(shift_mods(), tx);
        true
    });
    rt.frame(0.0);
    route_in(&mut rt, InEvent::Drop);
    drain_jobs(&mut rt, &jobs);

    assert_eq!(rt.state.drops.len(), 1);
    assert_eq!(rt.state.drops[0].action, DragAction::Move);
    assert_eq!(rt.state.drops[0].offer.mods, Some(shift_mods()));
}

#[test]
fn set_mods_does_not_clobber_x11_port_modifiers() {
    let (mut rt, jobs, (x, y)) = mod_runtime();
    let (port, statuses) = MockPort::new(true);

    route_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(x),
            y: f64::from(y),
            mods: Some(ctrl_mods()),
        },
    );
    assert_eq!(
        statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a),
        Some(DragAction::Copy)
    );

    // Focus-loss Mods::default() from Rune must not overwrite X11's query_pointer Ctrl state.
    rt.update_if(|s, tx| {
        s.dnd.clone().set_mods(Mods::default(), tx);
        true
    });
    rt.frame(0.0);
    route_in(&mut rt, InEvent::Drop);
    drain_jobs(&mut rt, &jobs);

    assert_eq!(rt.state.drops.len(), 1);
    assert_eq!(rt.state.drops[0].action, DragAction::Copy);
    assert_eq!(rt.state.drops[0].offer.mods, Some(ctrl_mods()));
}

struct PeekState {
    dnd: Dnd<PeekState>,
    hovers: Vec<(&'static str, Hover, Option<Vec<u8>>)>,
    drops: Vec<DropData>,
    rejects: usize,
    policy: Option<DragAction>,
}

fn peek_view(s: &PeekState, _: &mut Cx<PeekState>) -> El {
    let trash = DropTarget::new(|s: &mut PeekState, data, _| s.drops.push(data))
        .peek(&["text/uri-list"])
        .on_hover(|s: &mut PeekState, hover, offer, _| {
            s.hovers.push((
                "trash",
                hover,
                offer.peeked("text/uri-list").map(<[u8]>::to_vec),
            ));
        })
        .on_reject(|s: &mut PeekState, _, _| s.rejects += 1)
        .action(
            |_: &PeekState, offer, _| match offer.peeked("text/uri-list") {
                None => Some(DragAction::Move),
                Some(bytes) if bytes.starts_with(b"file://") => Some(DragAction::Move),
                Some(_) => None,
            },
        );
    let local_only = DropTarget::new(|s: &mut PeekState, data, _| s.drops.push(data))
        .peek(&["text/uri-list"])
        .on_hover(|s: &mut PeekState, hover, offer, _| {
            s.hovers.push((
                "local-only",
                hover,
                offer.peeked("text/uri-list").map(<[u8]>::to_vec),
            ));
        })
        .on_reject(|s: &mut PeekState, _, _| s.rejects += 1)
        .action(|_: &PeekState, offer, _| {
            offer
                .peeked("text/uri-list")
                .is_some_and(|bytes| bytes.starts_with(b"file://"))
                .then_some(DragAction::Copy)
        });
    let dynamic = DropTarget::new(|s: &mut PeekState, data, _| s.drops.push(data))
        .on_hover(|s: &mut PeekState, hover, _, _| s.hovers.push(("dynamic", hover, None)))
        .on_reject(|s: &mut PeekState, _, _| s.rejects += 1)
        .action(|s: &PeekState, _, _| s.policy);
    col()
        .w_full()
        .h_full()
        .child(s.dnd.drop_target(el().size(200.0, 50.0), "trash", trash))
        .child(
            s.dnd
                .drop_target(el().size(200.0, 50.0), "local-only", local_only),
        )
        .child(
            s.dnd
                .drop_target(el().size(200.0, 50.0), "dynamic", dynamic),
        )
}

fn peek_runtime() -> (Runtime<PeekState>, JobLog) {
    let jobs: JobLog = Arc::default();
    let sink = jobs.clone();
    let st = PeekState {
        dnd: Dnd::new(),
        hovers: Vec::new(),
        drops: Vec::new(),
        rejects: 0,
        policy: Some(DragAction::Copy),
    };
    st.dnd.set_poster_for_test(Arc::new(move |job| {
        sink.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(job);
    }));
    let mut rt = Runtime::new(st, peek_view, (240.0, 180.0), Env::new(true, 1.0));
    rt.frame(0.0);
    (rt, jobs)
}

fn route_peek_in(rt: &mut Runtime<PeekState>, ev: InEvent) {
    let cell = std::cell::Cell::new(Some(ev));
    rt.update_if(move |s, tx| {
        if let Some(ev) = cell.take() {
            s.dnd.clone().route_for_test(Routed::In(ev), s, tx);
        }
        true
    });
    rt.frame(0.0);
}

fn drain_peek_jobs(rt: &mut Runtime<PeekState>, jobs: &JobLog) {
    let pending: Vec<Job> =
        std::mem::take(&mut *jobs.lock().unwrap_or_else(PoisonError::into_inner));
    for job in pending {
        let cell = std::cell::Cell::new(Some(job));
        rt.update_if(move |s, tx| match cell.take() {
            Some(job) => s.dnd.clone().run_job_for_test(job, s, tx),
            None => false,
        });
        rt.frame(0.0);
    }
}

fn last_status(statuses: &StatusLog) -> Option<(Option<String>, Option<DragAction>)> {
    statuses
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .last()
        .cloned()
}

#[test]
fn peeked_repicks_and_updates_status_and_hover_without_rerequesting_mime() {
    let (mut rt, jobs) = peek_runtime();
    let (tx, ty) = rt.find("trash").expect("trash zone");
    let (lx, ly) = rt.find("local-only").expect("local-only zone");

    // 1. Accepting -> Rejecting (e.g. web URL over Trash): status, hover, and drop landing update.
    let web_uri = b"https://example.com\r\n";
    let (port, statuses, reads, finished) = MockPort::with_read(false, web_uri);
    route_peek_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(tx),
            y: f64::from(ty),
            mods: None,
        },
    );
    assert_eq!(
        last_status(&statuses),
        Some((Some("text/uri-list".to_owned()), Some(DragAction::Move)))
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&("trash", Hover::Accepting(DragAction::Move), None))
    );
    assert_eq!(
        *reads.lock().unwrap_or_else(PoisonError::into_inner),
        vec!["text/uri-list"]
    );

    drain_peek_jobs(&mut rt, &jobs);
    assert_eq!(
        last_status(&statuses),
        Some((None, None)),
        "peeked web URL over Trash must immediately clear port.status"
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&("trash", Hover::Rejecting, Some(web_uri.to_vec()))),
        "peeked web URL over Trash must immediately notify on_hover with Hover::Rejecting"
    );
    assert_eq!(
        *reads.lock().unwrap_or_else(PoisonError::into_inner),
        vec!["text/uri-list"],
        "re-picking after peek must not re-request the already-peeked MIME"
    );
    route_peek_in(&mut rt, InEvent::Drop);
    drain_peek_jobs(&mut rt, &jobs);
    assert_eq!(rt.state.rejects, 1);
    assert!(rt.state.drops.is_empty());
    assert_eq!(
        *finished.lock().unwrap_or_else(PoisonError::into_inner),
        vec![None]
    );

    // 2. Accepting -> Accepting: on_hover receives peeked bytes and MIME is not re-requested.
    let file_uri = b"file:///tmp/folder\r\n";
    let (port, statuses, reads, _) = MockPort::with_read(false, file_uri);
    route_peek_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(tx),
            y: f64::from(ty),
            mods: None,
        },
    );
    drain_peek_jobs(&mut rt, &jobs);
    assert_eq!(
        last_status(&statuses),
        Some((Some("text/uri-list".to_owned()), Some(DragAction::Move)))
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&(
            "trash",
            Hover::Accepting(DragAction::Move),
            Some(file_uri.to_vec())
        ))
    );
    assert_eq!(
        *reads.lock().unwrap_or_else(PoisonError::into_inner),
        vec!["text/uri-list"],
        "Accepting -> Accepting re-pick must not re-request the already-peeked MIME"
    );
    route_peek_in(&mut rt, InEvent::Leave);

    // 3. Rejecting -> Accepting: peek completes after moving onto a target waiting for peeked URIs.
    let (port, statuses, reads, _) = MockPort::with_read(false, file_uri);
    route_peek_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(tx),
            y: f64::from(ty),
            mods: None,
        },
    );
    route_peek_in(
        &mut rt,
        InEvent::Motion {
            x: f64::from(lx),
            y: f64::from(ly),
            mods: None,
        },
    );
    assert_eq!(last_status(&statuses), Some((None, None)));
    assert_eq!(
        rt.state.hovers.last(),
        Some(&("local-only", Hover::Rejecting, None))
    );

    drain_peek_jobs(&mut rt, &jobs);
    assert_eq!(
        last_status(&statuses),
        Some((Some("text/uri-list".to_owned()), Some(DragAction::Copy))),
        "peeked file URI must flip Rejecting target to Accepting and update port.status"
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&(
            "local-only",
            Hover::Accepting(DragAction::Copy),
            Some(file_uri.to_vec())
        ))
    );
    assert_eq!(
        *reads.lock().unwrap_or_else(PoisonError::into_inner),
        vec!["text/uri-list"]
    );
}

#[test]
fn repick_reevaluates_active_drag_without_pointer_motion() {
    let (mut rt, _jobs) = peek_runtime();
    let (dx, dy) = rt.find("dynamic").expect("dynamic zone");

    // Calling repick with no active drag is a safe no-op.
    rt.update_if(|s, tx| {
        s.dnd.clone().repick(tx);
        true
    });
    rt.frame(0.0);
    assert!(rt.state.hovers.is_empty());

    let (port, statuses) = MockPort::new(false);
    route_peek_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(dx),
            y: f64::from(dy),
            mods: None,
        },
    );
    assert_eq!(
        last_status(&statuses),
        Some((Some("text/uri-list".to_owned()), Some(DragAction::Copy)))
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&("dynamic", Hover::Accepting(DragAction::Copy), None))
    );

    // Async state flips action Copy -> Move without pointer motion.
    rt.update_if(|s, tx| {
        s.policy = Some(DragAction::Move);
        s.dnd.clone().repick(tx);
        true
    });
    rt.frame(0.0);
    assert_eq!(
        last_status(&statuses),
        Some((Some("text/uri-list".to_owned()), Some(DragAction::Move)))
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&("dynamic", Hover::Accepting(DragAction::Move), None))
    );

    // Async state flips acceptance Accepting -> Rejecting without pointer motion.
    rt.update_if(|s, tx| {
        s.policy = None;
        s.dnd.clone().repick(tx);
        true
    });
    rt.frame(0.0);
    assert_eq!(last_status(&statuses), Some((None, None)));
    assert_eq!(
        rt.state.hovers.last(),
        Some(&("dynamic", Hover::Rejecting, None))
    );
}

#[test]
fn incoming_drag_state_tracks_enter_peek_leave_and_drop() {
    let (mut rt, jobs) = peek_runtime();
    let (tx, ty) = rt.find("trash").expect("trash zone");
    assert!(!rt.state.dnd.has_incoming_drag());
    assert!(rt.state.dnd.incoming_offer().is_none());

    let uri_bytes = b"file:///tmp/demo.txt\r\n";
    let (port, _, _, _) = MockPort::with_read(false, uri_bytes);
    route_peek_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(tx),
            y: f64::from(ty),
            mods: None,
        },
    );
    assert!(rt.state.dnd.has_incoming_drag());
    let first_offer = rt.state.dnd.incoming_offer().expect("incoming offer");
    assert_eq!(first_offer.mimes, vec!["text/uri-list"]);
    assert_eq!(first_offer.actions, Actions::COPY | Actions::MOVE);

    drain_peek_jobs(&mut rt, &jobs);
    let peeked_offer = rt.state.dnd.incoming_offer().expect("peeked offer");
    assert_eq!(peeked_offer.peeked("text/uri-list"), Some(&uri_bytes[..]));

    route_peek_in(&mut rt, InEvent::Leave);
    assert!(!rt.state.dnd.has_incoming_drag());
    assert!(rt.state.dnd.incoming_offer().is_none());

    let (port, _, _, _) = MockPort::with_read(false, uri_bytes);
    route_peek_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["image/png".to_owned()],
            actions: Actions::COPY,
            x: f64::from(tx),
            y: f64::from(ty),
            mods: None,
        },
    );
    let second_offer = rt.state.dnd.incoming_offer().expect("second offer");
    assert_eq!(second_offer.mimes, vec!["image/png"]);
    assert_eq!(second_offer.actions, Actions::COPY);

    route_peek_in(&mut rt, InEvent::Drop);
    assert!(!rt.state.dnd.has_incoming_drag());
    assert!(rt.state.dnd.incoming_offer().is_none());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayKind {
    PassThrough,
    Opaque,
}

struct OverlayState {
    dnd: Dnd<OverlayState>,
    overlay: OverlayKind,
    hovers: Vec<Hover>,
    drops: usize,
}

fn overlay_view(s: &OverlayState, _: &mut Cx<OverlayState>) -> El {
    let target = DropTarget::new(|s: &mut OverlayState, _, _| s.drops += 1)
        .on_hover(|s: &mut OverlayState, hover, _, _| s.hovers.push(hover));
    let mut root =
        col()
            .w_full()
            .h_full()
            .child(s.dnd.drop_target(el().size(200.0, 120.0), "folder", target));
    match s.overlay {
        OverlayKind::PassThrough => {
            let layer = el()
                .key("motion-overlay")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .inert()
                .child(
                    el().key("motion-fragment")
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
                );
            root = root.child(pass_through(layer));
        }
        OverlayKind::Opaque => {
            root = root.child(el().key("modal-overlay").pin(
                Some(0.0),
                Some(0.0),
                Some(0.0),
                Some(0.0),
            ));
        }
    }
    root
}

fn route_overlay_in(rt: &mut Runtime<OverlayState>, ev: InEvent) {
    let cell = std::cell::Cell::new(Some(ev));
    rt.update_if(move |s, tx| {
        if let Some(ev) = cell.take() {
            s.dnd.clone().route_for_test(Routed::In(ev), s, tx);
        }
        true
    });
    rt.frame(0.0);
}

#[test]
fn pass_through_overlay_lets_drop_hit_testing_reach_target_while_opaque_overlay_blocks_it() {
    let jobs: JobLog = Arc::default();
    let sink = jobs.clone();
    let st = OverlayState {
        dnd: Dnd::new(),
        overlay: OverlayKind::PassThrough,
        hovers: Vec::new(),
        drops: 0,
    };
    st.dnd.set_poster_for_test(Arc::new(move |job| {
        sink.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(job);
    }));
    let mut rt = Runtime::new(st, overlay_view, (240.0, 160.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let (x, y) = rt.find("folder").expect("folder zone");

    // 1. A full-window pass_through overlay (including nested fragments) must not occlude drops.
    let (port, statuses) = MockPort::new(false);
    route_overlay_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(x),
            y: f64::from(y),
            mods: None,
        },
    );
    assert_eq!(
        last_status(&statuses),
        Some((Some("text/uri-list".to_owned()), Some(DragAction::Copy))),
        "pass_through overlay must not block drop-target hit-testing"
    );
    assert_eq!(
        rt.state.hovers.last(),
        Some(&Hover::Accepting(DragAction::Copy))
    );
    route_overlay_in(&mut rt, InEvent::Drop);
    for job in std::mem::take(&mut *jobs.lock().unwrap_or_else(PoisonError::into_inner)) {
        let cell = std::cell::Cell::new(Some(job));
        rt.update_if(move |s, tx| match cell.take() {
            Some(job) => s.dnd.clone().run_job_for_test(job, s, tx),
            None => false,
        });
        rt.frame(0.0);
    }
    assert_eq!(
        rt.state.drops, 1,
        "drop delivered beneath pass_through layer"
    );

    // 2. A non-pass-through overlay (e.g. modal backdrop) covering the same point still blocks it.
    rt.update(|s, _| s.overlay = OverlayKind::Opaque);
    rt.frame(0.0);
    assert!(
        rt.find("modal-overlay").is_some(),
        "opaque overlay mounted above drop target"
    );
    let (port, statuses) = MockPort::new(false);
    route_overlay_in(
        &mut rt,
        InEvent::Enter {
            port,
            mimes: vec!["text/uri-list".to_owned()],
            actions: Actions::COPY | Actions::MOVE,
            x: f64::from(x),
            y: f64::from(y),
            mods: None,
        },
    );
    assert_eq!(
        last_status(&statuses),
        Some((None, None)),
        "opaque overlay without pass_through must still block drop targets underneath"
    );
    route_overlay_in(&mut rt, InEvent::Drop);
    assert_eq!(
        rt.state.drops, 1,
        "no drop delivered beneath opaque overlay"
    );
}
