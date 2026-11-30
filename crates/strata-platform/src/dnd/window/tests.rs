// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use rune::{Cx, El, Env, Mods, Runtime, Tx, col, el};

use super::super::api::{Actions, DragAction, DropData, DropOffer, DropTarget, Hover};
use super::super::hub::{self, InEvent, InPort, Job, Poster, Routed};
use super::super::session::Landing;
use super::{Dnd, InDrag};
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
type JobLog = Arc<Mutex<Vec<Job>>>;

struct MockPort {
    tracks_mods: bool,
    statuses: StatusLog,
    finished: Arc<Mutex<Vec<Option<DragAction>>>>,
}

impl MockPort {
    fn new(tracks_mods: bool) -> (Rc<Self>, StatusLog) {
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let port = Rc::new(Self {
            tracks_mods,
            statuses: statuses.clone(),
            finished: Arc::new(Mutex::new(Vec::new())),
        });
        (port, statuses)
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

    fn read(&self, _mime: &str, done: Box<dyn FnOnce(Result<Vec<u8>, ReadError>) + Send>) {
        done(Ok(b"file:///tmp/demo.txt\r\n".to_vec()));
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
