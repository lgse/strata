// SPDX-License-Identifier: MIT

use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};

#[cfg(feature = "x11")]
use rune::raw_window_handle::RawWindowHandle;
use rune::{DragOutcome, Mods, WindowHandle};

use crate::transfer::{self, ReadError, Subscription, Transfer, Wants, windows};

use super::api::{Actions, DragAction, DragItem, Error, Status};
use super::icon::{self, DragImage};
use super::local;
use super::session::Release;
use super::wayland;
#[cfg(feature = "x11")]
use super::x11;

pub(crate) enum Job {
    /// Route what the platform reported, then handle this window's share.
    Pump,
    /// The reads of drop `id` are done.
    Dropped(u64),
    /// A type read while the drag hovers.
    Peeked {
        serial: u64,
        mime: String,
        bytes: Vec<u8>,
    },
    /// The picture of drag `id`, rendered.
    Icon { id: u64, image: Option<DragImage> },
}

pub(crate) type Poster = Arc<dyn Fn(Job) + Send + Sync>;

/// A drag over one of the app's windows, as the platform reports it.
pub(crate) enum InEvent {
    Enter {
        port: Rc<dyn InPort>,
        mimes: Vec<String>,
        actions: Actions,
        x: f64,
        y: f64,
        mods: Option<Mods>,
    },
    /// The source's actions, known after the enter (Wayland).
    Actions(Actions),
    Motion {
        x: f64,
        y: f64,
        mods: Option<Mods>,
    },
    /// Live keyboard modifiers changed while a Wayland drag hovers over this window.
    Modifiers(Mods),
    Leave,
    Drop,
    /// The platform connection failed: the drag is gone.
    Failed,
}

/// What a window hears.
pub(crate) enum Routed {
    In(InEvent),
    /// A drag this window started ended.
    Ended {
        id: u64,
        outcome: DragOutcome,
    },
}

/// The platform side of one drag over a window.
pub(crate) trait InPort {
    /// Whether the platform port reports authoritative live modifiers (X11 `query_pointer`).
    fn tracks_mods(&self) -> bool {
        false
    }
    /// What the target takes at the current point: a type and an action, or nothing.
    fn status(&self, accept: Option<&str>, action: Option<DragAction>);
    /// Reads a type, during the drag or after the drop. `done` runs once, on any thread.
    fn read(&self, mime: &str, done: Box<dyn FnOnce(Result<Vec<u8>, ReadError>) + Send>);
    /// The action the drop took, given what the target chose: on Wayland the compositor's.
    fn dropped_action(&self, chosen: DragAction) -> DragAction;
    /// Ends the drop with `action`, or refuses it.
    fn finish(&self, action: Option<DragAction>);
}

/// A window, to the hub: generic code behind a trait object.
pub(crate) trait Sink {
    fn queue(&self, r: Routed);
    fn post(&self, job: Job);
}

struct Win {
    id: u64,
    key: String,
    handle: WindowHandle,
    sink: Weak<dyn Sink>,
    core: Weak<dyn Any>,
}

/// The drag this process started.
struct Out {
    id: u64,
    win_id: u64,
    token: Option<String>,
    payload: Option<Rc<dyn Any>>,
    actions: Actions,
    mods: Mods,
    x11: bool,
    wl: wayland::OutState,
}

struct PosterSlot {
    id: u64,
    key: String,
    poster: Poster,
}

#[derive(Clone, Default)]
pub(crate) struct Posters(Arc<Mutex<Vec<PosterSlot>>>);

impl Posters {
    pub(crate) fn set(&self, id: u64, key: &str, poster: Poster) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|slot| slot.id != id && slot.key != key);
        all.push(PosterSlot {
            id,
            key: key.to_owned(),
            poster,
        });
    }

    pub(crate) fn remove(&self, id: u64) -> bool {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let before = all.len();
        all.retain(|slot| slot.id != id);
        all.len() != before
    }

    fn all(&self) -> Vec<Poster> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|slot| slot.poster.clone())
            .collect()
    }

    /// The poster of handle `id`: a window attached earlier may be closed, and never polls.
    fn of(&self, id: u64) -> Option<Poster> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .find(|slot| slot.id == id)
            .map(|slot| slot.poster.clone())
    }

    fn wake_all(&self) {
        for p in self.all() {
            p(Job::Pump);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

pub(crate) struct Hub {
    transfer: Transfer,
    sub: Subscription,
    wins: Vec<Win>,
    posters: Posters,
    /// The window a Wayland drag is over, and whether the drag is this process's own.
    wl_in: Option<(String, bool)>,
    out: Option<Out>,
    #[cfg(feature = "x11")]
    x11: Option<x11::Inbox>,
    next: u64,
}

type Diag = Rc<dyn Fn(&str)>;

thread_local! {
    static HUB: RefCell<Option<Hub>> = const { RefCell::new(None) };
    static DIAG: RefCell<Option<Diag>> = const { RefCell::new(None) };
}

/// Reports something that went wrong outside a call that could return it.
pub(crate) fn diagnostic(message: &str) {
    let f = DIAG.with(|d| d.borrow().clone());
    match f {
        Some(f) => f(message),
        None => eprintln!("strata-platform dnd: {message}"),
    }
}

pub(crate) fn set_diagnostics(f: Rc<dyn Fn(&str)>) {
    DIAG.with(|d| *d.borrow_mut() = Some(f));
}

fn with<R>(f: impl FnOnce(&mut Hub) -> R) -> Option<R> {
    HUB.try_with(|h| h.borrow_mut().as_mut().map(f))
        .ok()
        .flatten()
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct TestRoute {
    /// Behave as if winit's shared display handle were unavailable.
    pub as_if_no_shared_display: bool,
    /// Behave as on a compositor with no data control (mutter).
    pub as_if_no_data_control: bool,
}

pub(crate) struct Attach<'a> {
    pub(crate) window: &'a WindowHandle,
    pub(crate) id: u64,
    pub(crate) sink: Weak<dyn Sink>,
    pub(crate) core: Weak<dyn Any>,
    pub(crate) poster: Poster,
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) test: TestRoute,
}

#[cfg(any(test, feature = "x11"))]
fn finish_or_rollback<T>(t: &Transfer, key: &str, result: Result<T, Error>) -> Result<T, Error> {
    if result.is_err() {
        t.detach_for(key, windows::DND);
    }
    result
}

fn init_hub(
    window: &WindowHandle,
    #[cfg(any(test, feature = "test-support"))] test: TestRoute,
) -> Result<Hub, Error> {
    let wants = Wants {
        #[cfg(any(test, feature = "test-support"))]
        as_if_no_shared_display: test.as_if_no_shared_display,
        #[cfg(any(test, feature = "test-support"))]
        as_if_no_data_control: test.as_if_no_data_control,
        ..Wants::default()
    };
    let (t, _) = Transfer::attach_for(window, wants, windows::DND)?;
    let posters = Posters::default();
    let wake = posters.clone();
    let sub = t.subscribe(move || wake.wake_all());
    #[cfg(feature = "x11")]
    let x11 = match t.x11() {
        Some(x) => {
            let wake = posters.clone();
            let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake.wake_all());
            Some(finish_or_rollback(
                &t,
                window.key(),
                x11::install(&t, x, notify),
            )?)
        }
        None => None,
    };
    if let Some(conn) = t.shared_conn() {
        let wake = posters.clone();
        wayland::set_notify(conn, Arc::new(move || wake.wake_all()));
    }
    t.before_shutdown(Box::new(|_| teardown()));
    Ok(Hub {
        transfer: t,
        sub,
        wins: Vec::new(),
        posters,
        wl_in: None,
        out: None,
        #[cfg(feature = "x11")]
        x11,
        next: 1,
    })
}

#[cfg(feature = "x11")]
fn window_xid(window: &WindowHandle) -> Option<u32> {
    window
        .with_raw_handle(|h| match h.as_raw() {
            RawWindowHandle::Xlib(w) => Some(w.window as u32),
            RawWindowHandle::Xcb(w) => Some(w.window.get()),
            _ => None,
        })
        .ok()
        .flatten()
}

#[cfg(not(feature = "x11"))]
fn window_xid(_window: &WindowHandle) -> Option<u32> {
    None
}

fn register_window(hub: &mut Hub, req: Attach<'_>, xid: Option<u32>, fresh: bool) -> Status {
    let key = req.window.key().to_owned();
    prune_dead(hub);
    if hub.wins.iter().any(|w| w.id == req.id && w.key != key) {
        detach_window(hub, req.id, None);
    }
    // Rune recreates a window's native side (a Wayland hide and show): keep one entry.
    hub.wins.retain(|w| w.id != req.id && w.key != key);
    hub.wins.push(Win {
        id: req.id,
        key: key.clone(),
        handle: req.window.clone(),
        sink: req.sink,
        core: req.core,
    });
    hub.posters.set(req.id, &key, req.poster);
    if !fresh {
        let _ = Transfer::attach_for(req.window, Wants::default(), windows::DND);
    }
    #[cfg(feature = "x11")]
    if let (Some(x), Some(xid)) = (hub.transfer.x11(), xid) {
        x11::add_window(x, &key, xid);
    }
    #[cfg(not(feature = "x11"))]
    let _ = xid;
    status(&hub.transfer)
}

pub(crate) fn attach(req: Attach<'_>) -> Result<Status, Error> {
    let fresh = HUB.with(|h| h.borrow().is_none());
    if fresh {
        let hub = init_hub(
            req.window,
            #[cfg(any(test, feature = "test-support"))]
            req.test,
        )?;
        HUB.with(|h| *h.borrow_mut() = Some(hub));
    }
    let xid = window_xid(req.window);
    with(|hub| register_window(hub, req, xid, fresh)).ok_or(Error::NotAttached)
}

pub(crate) fn detach(id: u64, window_key: Option<&str>) -> bool {
    with(|hub| detach_window(hub, id, window_key)).unwrap_or(false)
}

fn take_win(hub: &mut Hub, id: u64) -> Option<String> {
    let pos = hub.wins.iter().position(|w| w.id == id)?;
    Some(hub.wins.remove(pos).key)
}

fn stop_outgoing(transfer: &Transfer, out: &Out) {
    if out.x11 {
        #[cfg(feature = "x11")]
        if let Some(x) = transfer.x11() {
            x11::cancel(x, out.id);
        }
    } else if let Some(conn) = transfer.shared_conn() {
        wayland::end(conn, out.id);
    }
}

fn detach_key_resources(hub: &mut Hub, key: &str) -> bool {
    if hub.wins.iter().any(|w| w.key == key) {
        return false;
    }
    if hub.wl_in.as_ref().is_some_and(|(w, _)| w == key) {
        hub.wl_in = None;
    }
    #[cfg(feature = "x11")]
    if let Some(x) = hub.transfer.x11() {
        x11::remove_window(x, key);
    }
    hub.transfer.detach_for(key, windows::DND)
}

fn detach_window(hub: &mut Hub, id: u64, window_key: Option<&str>) -> bool {
    let removed_key = take_win(hub, id);
    let had_win = removed_key.is_some();
    let had_poster = hub.posters.remove(id);
    let had_out = hub
        .out
        .take_if(|o| o.win_id == id)
        .inspect(|out| stop_outgoing(&hub.transfer, out))
        .is_some();
    let key = removed_key.as_deref().or(window_key);
    let had_transfer = match key {
        Some(k) if had_win || had_poster => detach_key_resources(hub, k),
        _ => false,
    };
    had_win || had_poster || had_out || had_transfer
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn attached_count() -> usize {
    with(|hub| {
        prune_dead(hub);
        hub.wins.len()
    })
    .unwrap_or(0)
}

fn prune_dead(hub: &mut Hub) {
    let dead: Vec<(u64, String)> = hub
        .wins
        .iter()
        .filter(|w| w.sink.strong_count() == 0)
        .map(|w| (w.id, w.key.clone()))
        .collect();
    for (id, key) in dead {
        detach_window(hub, id, Some(&key));
    }
}

fn status(t: &Transfer) -> Status {
    let s = t.status();
    let wl = t.shared_conn().is_some();
    let x11 = s.backend == "x11";
    Status {
        backend: s.backend,
        drag_in: wl || x11,
        drag_out: wl || x11,
        unsupported: (!wl && !x11).then(|| {
            s.unsupported.as_ref().map_or(
                "winit's display isn't reachable".to_owned(),
                ToString::to_string,
            )
        }),
    }
}

/// The core of handle `id`, if it is of state type `C`.
pub(crate) fn core<C: 'static>(id: u64) -> Option<Rc<C>> {
    with(|hub| {
        hub.wins
            .iter()
            .find(|w| w.id == id)
            .and_then(|w| w.core.upgrade())
            .and_then(|c| c.downcast::<C>().ok())
    })
    .flatten()
}

pub(crate) fn current_status() -> Option<Status> {
    with(|hub| status(&hub.transfer))
}

pub(crate) fn next_id() -> u64 {
    with(|hub| {
        hub.next += 1;
        hub.next
    })
    .unwrap_or(0)
}

/// Pixels per point of window `key`, for X11's pixel positions.
#[cfg(feature = "x11")]
fn scale_of(hub: &Hub, key: &str) -> f64 {
    hub.wins
        .iter()
        .find(|w| w.key == key)
        .and_then(|w| w.handle.placement())
        .map_or(1.0, |p| p.scale)
        .max(0.01)
}

enum Recipient<'a> {
    Key(&'a str),
    Id(u64),
}

pub(crate) fn route() {
    let woken = with(|hub| {
        prune_dead(hub);
        let mut woken: Vec<Rc<dyn Sink>> = Vec::new();
        let to = |hub: &Hub, recipient: Recipient<'_>, r: Routed, woken: &mut Vec<Rc<dyn Sink>>| {
            let win = match recipient {
                Recipient::Key(key) => hub.wins.iter().find(|w| w.key == key),
                Recipient::Id(id) => hub.wins.iter().find(|w| w.id == id),
            };
            if let Some(sink) = win.and_then(|w| w.sink.upgrade()) {
                sink.queue(r);
                if !woken.iter().any(|s| Rc::ptr_eq(s, &sink)) {
                    woken.push(sink);
                }
            }
        };
        route_substrate(hub, &mut |hub, recipient, r| {
            to(hub, recipient, r, &mut woken)
        });
        route_wayland_source(hub, &mut |hub, recipient, r| {
            to(hub, recipient, r, &mut woken)
        });
        #[cfg(feature = "x11")]
        route_x11(hub, &mut |hub, recipient, r| {
            to(hub, recipient, r, &mut woken)
        });
        woken
    })
    .unwrap_or_default();
    for sink in woken {
        sink.post(Job::Pump);
    }
}

type To<'a> = dyn FnMut(&Hub, Recipient<'_>, Routed) + 'a;

/// Whether the drag over a window is the one this process started: its token is listed.
fn local_of(hub: &Hub, mimes: &[String]) -> bool {
    let token = local::token_in(mimes);
    token.is_some() && hub.out.as_ref().and_then(|o| o.token.as_deref()) == token
}

fn local_mods(hub: &Hub, local: bool) -> Option<Mods> {
    hub.out.as_ref().filter(|o| local && !o.x11).map(|o| o.mods)
}

fn wayland_mods(hub: &Hub, local: bool) -> Option<Mods> {
    local_mods(hub, local).or_else(|| hub.transfer.wayland_mods())
}

fn local_actions(hub: &Hub, local: bool) -> Actions {
    hub.out
        .as_ref()
        .filter(|o| local && !o.x11)
        .map_or(Actions::NONE, |o| o.actions)
}

fn route_substrate_failed(hub: &mut Hub, message: &str, to: &mut To<'_>) {
    diagnostic(&format!("the platform connection failed: {message}"));
    let ids: Vec<u64> = hub.wins.iter().map(|w| w.id).collect();
    for id in ids {
        to(hub, Recipient::Id(id), Routed::In(InEvent::Failed));
    }
    hub.wl_in = None;
    if let Some(out) = hub.out.take() {
        // No Live entry stays behind; requests on a dead connection go nowhere.
        if let (false, Some(conn)) = (out.x11, hub.transfer.shared_conn()) {
            wayland::end(conn, out.id);
        }
        to(
            hub,
            Recipient::Id(out.win_id),
            Routed::Ended {
                id: out.id,
                outcome: DragOutcome::Cancelled,
            },
        );
    }
}

fn route_substrate(hub: &mut Hub, to: &mut To<'_>) {
    for event in hub.sub.drain() {
        match event {
            transfer::Event::DragEnter {
                window,
                offer,
                x,
                y,
            } => {
                let mimes = offer.mimes().to_vec();
                let local = local_of(hub, &mimes);
                let mods = wayland_mods(hub, local);
                let actions = local_actions(hub, local);
                hub.wl_in = Some((window.clone(), local));
                let port: Rc<dyn InPort> = Rc::new(wayland::WlIn::new(offer));
                to(
                    hub,
                    Recipient::Key(&window),
                    Routed::In(InEvent::Enter {
                        port,
                        mimes,
                        actions,
                        x,
                        y,
                        mods,
                    }),
                );
            }
            transfer::Event::DragActions { source, .. } if !source.is_empty() => {
                if let Some((w, _)) = hub.wl_in.clone() {
                    let actions = source.iter().map(|a| wayland::action_of(*a)).collect();
                    to(
                        hub,
                        Recipient::Key(&w),
                        Routed::In(InEvent::Actions(actions)),
                    );
                }
            }
            transfer::Event::DragMotion { x, y } => {
                if let Some((w, local)) = hub.wl_in.clone() {
                    let mods = local_mods(hub, local);
                    to(
                        hub,
                        Recipient::Key(&w),
                        Routed::In(InEvent::Motion { x, y, mods }),
                    );
                }
            }
            transfer::Event::DragModifiers { mods } => {
                if let Some(out) = hub.out.as_mut().filter(|o| !o.x11) {
                    out.mods = mods;
                }
                if let Some((w, _)) = hub.wl_in.clone() {
                    to(
                        hub,
                        Recipient::Key(&w),
                        Routed::In(InEvent::Modifiers(mods)),
                    );
                }
            }
            transfer::Event::DragLeave => {
                if let Some((w, _)) = hub.wl_in.take() {
                    to(hub, Recipient::Key(&w), Routed::In(InEvent::Leave));
                }
            }
            transfer::Event::Drop => {
                if let Some((w, _)) = hub.wl_in.clone() {
                    to(hub, Recipient::Key(&w), Routed::In(InEvent::Drop));
                }
            }
            transfer::Event::Failed { message } => route_substrate_failed(hub, &message, to),
            _ => {}
        }
    }
}

fn route_wayland_source(hub: &mut Hub, to: &mut To<'_>) {
    let Some(conn) = hub.transfer.shared_conn().cloned() else {
        return;
    };
    for (id, ev) in wayland::drain(&conn) {
        let Some(out) = hub.out.as_mut().filter(|o| o.id == id) else {
            continue;
        };
        if let Some(outcome) = out.wl.on(ev) {
            let out = hub.out.take().expect("matched above");
            wayland::end(&conn, id);
            to(
                hub,
                Recipient::Id(out.win_id),
                Routed::Ended { id, outcome },
            );
        }
    }
}

#[cfg(feature = "x11")]
fn route_x11(hub: &mut Hub, to: &mut To<'_>) {
    let Some(inbox) = hub.x11.clone() else {
        return;
    };
    for note in inbox.drain() {
        match note {
            x11::Note::Enter {
                key,
                port,
                mimes,
                actions,
                x,
                y,
                mods,
            } => {
                let s = scale_of(hub, &key);
                let port: Rc<dyn InPort> = Rc::new(port);
                to(
                    hub,
                    Recipient::Key(&key),
                    Routed::In(InEvent::Enter {
                        port,
                        mimes,
                        actions,
                        x: x / s,
                        y: y / s,
                        mods: Some(mods),
                    }),
                );
            }
            x11::Note::Motion { key, x, y, mods } => {
                let s = scale_of(hub, &key);
                to(
                    hub,
                    Recipient::Key(&key),
                    Routed::In(InEvent::Motion {
                        x: x / s,
                        y: y / s,
                        mods: Some(mods),
                    }),
                );
            }
            x11::Note::Leave { key } => to(hub, Recipient::Key(&key), Routed::In(InEvent::Leave)),
            x11::Note::Drop { key } => to(hub, Recipient::Key(&key), Routed::In(InEvent::Drop)),
            x11::Note::Ended { id, outcome } => {
                if let Some(out) = hub.out.take_if(|o| o.id == id) {
                    to(
                        hub,
                        Recipient::Id(out.win_id),
                        Routed::Ended { id, outcome },
                    );
                }
            }
        }
    }
}

pub(crate) fn local_payload(mimes: &[String]) -> Option<(String, Rc<dyn Any>)> {
    with(|hub| {
        if !local_of(hub, mimes) {
            return None;
        }
        let out = hub.out.as_ref()?;
        Some((out.token.clone()?, out.payload.clone()?))
    })
    .flatten()
}

pub(crate) fn start_drag(win_id: u64, item: DragItem, mods: Mods) -> Result<(u64, Release), Error> {
    if item.is_empty() {
        return Err(Error::Refused("a drag with nothing to carry"));
    }
    let actions = item.actions;
    #[cfg(test)]
    if let Some(release) = tests::FAKE_START.get() {
        tests::LAST_START_ACTIONS.set(Some(actions));
        return Ok((tests::next_id(), release));
    }
    // One drag at a time: an earlier one this process lost track of ends now.
    cancel_drag();
    let id = next_id();
    #[cfg(feature = "x11")]
    let x11 = with(|hub| hub.transfer.x11().is_some()).unwrap_or(false);
    #[cfg(not(feature = "x11"))]
    let x11 = false;
    let token = (!x11 || item.local.is_some()).then(local::new_token);
    let spec = item.spec(token.as_deref());
    let started = with(|hub| -> Result<(bool, Release), Error> {
        let window = hub
            .wins
            .iter()
            .find(|w| w.id == win_id)
            .map(|w| w.handle.clone())
            .ok_or(Error::NotAttached)?;
        #[cfg(feature = "x11")]
        if let Some(x) = hub.transfer.x11() {
            x11::start(x, id, spec, actions)?;
            return Ok((true, Release::RealUp));
        }
        let conn = hub
            .transfer
            .shared_conn()
            .cloned()
            .ok_or_else(|| Error::Unsupported("no route to winit's display".into()))?;
        // The press that started this drag must be in before its serial is read (S2).
        hub.transfer.dispatch()?;
        wayland::start(&conn, &window, id, &spec, actions, item.icon.is_some())?;
        Ok((false, Release::CancelPointer))
    })
    .ok_or(Error::NotAttached)??;
    let (x11, release) = started;
    let wl_actions = actions.intersect(Actions::COPY | Actions::MOVE | Actions::ASK);
    with(|hub| {
        hub.out = Some(Out {
            id,
            win_id,
            token,
            payload: item.local.clone(),
            actions: if x11 { actions } else { wl_actions },
            mods,
            x11,
            wl: wayland::OutState::default(),
        });
    });
    if let Some(icon) = item.icon.clone()
        && let Some(posters) = with(|hub| hub.posters.clone())
    {
        let done = Box::new(move |image| {
            if let Some(p) = posters.of(win_id) {
                p(Job::Icon { id, image });
            }
        });
        if let Err(e) = icon::produce_later(icon, done) {
            diagnostic(&format!("the drag icon: {e}"));
        }
    }
    Ok((id, release))
}

/// The picture of drag `id` is rendered (or failed to be): give it to the platform.
pub(crate) fn icon_ready(id: u64, image: Option<DragImage>) {
    let Some(image) = image else {
        return diagnostic("the drag icon couldn't be drawn");
    };
    with(|hub| {
        if !hub.out.as_ref().is_some_and(|o| o.id == id) {
            return;
        }
        #[cfg(feature = "x11")]
        if hub.transfer.x11().is_some() {
            x11::Handle::new(&hub.transfer).icon(id, Some(image));
            return;
        }
        if let Some(conn) = hub.transfer.shared_conn() {
            wayland::set_icon(conn, id, &image);
        }
    });
}

fn update_mods(hub: &mut Hub, caller_id: u64, mods: Mods) -> Option<Rc<dyn Sink>> {
    if let Some(out) = hub.out.as_mut().filter(|o| !o.x11) {
        out.mods = mods;
    }
    let (key, _) = hub.wl_in.as_ref()?;
    let win = hub
        .wins
        .iter()
        .find(|w| w.key == *key && w.id != caller_id)?;
    let sink = win.sink.upgrade()?;
    sink.queue(Routed::In(InEvent::Modifiers(mods)));
    Some(sink)
}

pub(crate) fn set_mods(caller_id: u64, mods: Mods) {
    if let Some(sink) = with(|hub| update_mods(hub, caller_id, mods)).flatten() {
        sink.post(Job::Pump);
    }
}

pub(crate) fn released() {
    #[cfg(feature = "x11")]
    with(|hub| {
        if let (Some(out), Some(x)) = (hub.out.as_ref().filter(|o| o.x11), hub.transfer.x11()) {
            x11::released(x, out.id);
        }
    });
}

/// Cancels the drag this process started, if any: its window hears `Cancelled`.
pub(crate) fn cancel_drag() {
    let ended = with(|hub| {
        let out = hub.out.take()?;
        stop_outgoing(&hub.transfer, &out);
        let sink = hub
            .wins
            .iter()
            .find(|w| w.id == out.win_id)
            .and_then(|w| w.sink.upgrade())?;
        Some((sink, out.id))
    })
    .flatten();
    if let Some((sink, id)) = ended {
        sink.queue(Routed::Ended {
            id,
            outcome: DragOutcome::Cancelled,
        });
        sink.post(Job::Pump);
    }
}

fn teardown() {
    icon::stop();
    let hub = HUB.with(|h| h.borrow_mut().take());
    if let Some(hub) = hub
        && let (Some(out), Some(conn)) = (&hub.out, hub.transfer.shared_conn())
    {
        wayland::end(conn, out.id);
    }
}

pub(crate) fn shutdown() -> Result<bool, Error> {
    Ok(Transfer::shutdown()?)
}

#[cfg(test)]
pub(crate) mod tests;
