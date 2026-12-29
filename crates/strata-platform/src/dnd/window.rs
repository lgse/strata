// SPDX-License-Identifier: MIT

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rune::{AppHandle, Drag, DragOutcome, El, Mods, Pick, Picked, Tx, WindowHandle};

use super::api::{
    AskReply, DragAction, DragItem, DragSource, DropData, DropOffer, DropPoint, DropTarget, EndFn,
    Error, Hover, NextReadFn, Status,
};
use super::hub::{self, InEvent, InPort, Job, Poster, Routed, Sink};
use super::local;
use super::negotiate;
use super::registry::Registry;
use super::session::{self, Decision, Guard, Landing, Step};
use crate::transfer::{ReadError, mime};

/// Marker attached via [`El::data`] by [`pass_through`] so DnD hit-testing looks through
/// decorative overlays whose [`El::inert`] flag is not filtered by `Pick::new().transparent(true)`.
#[derive(Clone, Copy, Debug)]
struct PassThrough;

/// Marks `el` and its descendants as transparent to [`Dnd`] drop-target hit-testing.
pub fn pass_through(el: El) -> El {
    el.data(PassThrough)
}

/// The topmost element in a `Tx::elements_at_with` stack that is not inside a [`pass_through`]
/// subtree.
pub fn top_target(picked: &[Picked]) -> Option<&Picked> {
    picked.iter().find(|p| p.data::<PassThrough>().is_none())
}

pub struct Dnd<S: 'static>(Rc<Core<S>>);

impl<S: 'static> Clone for Dnd<S> {
    fn clone(&self) -> Self {
        Dnd(self.0.clone())
    }
}

impl<S: 'static> Default for Dnd<S> {
    fn default() -> Self {
        Dnd::new()
    }
}

/// The drag over this window.
struct InDrag {
    port: Rc<dyn InPort>,
    offer: DropOffer,
    local: Option<(String, Rc<dyn Any>)>,
    landing: Landing,
    at: (f32, f32),
    peeks: HashSet<String>,
    peek_dirty: bool,
}

/// Each type a drop read, as the reads finish.
type Results = Arc<Mutex<Vec<(String, Result<Vec<u8>, ReadError>)>>>;

/// Refuses an in-flight drop offer if dropped before being handed over or finished.
struct FinishGuard(Option<Rc<dyn InPort>>);

impl FinishGuard {
    fn new(port: Rc<dyn InPort>) -> Self {
        Self(Some(port))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for FinishGuard {
    fn drop(&mut self) {
        if let Some(port) = self.0.take() {
            port.finish(None);
        }
    }
}

/// A drop whose reads are running.
struct Pending<S> {
    target: DropTarget<S>,
    data: DropData,
    reader: Reader,
    guard: FinishGuard,
}

/// What reads a drop's types: the drag's port, and the reads' results as they come in.
#[derive(Clone)]
struct Reader {
    port: Rc<dyn InPort>,
    results: Results,
}

impl Reader {
    /// Reads `reads` for drop `id`, posting [`Job::Dropped`] to `poster` once they are all in.
    fn start(&self, id: u64, poster: Option<Poster>, reads: Vec<String>) {
        let left = Arc::new(AtomicUsize::new(reads.len()));
        for mime in reads {
            let (results, left, poster, m) = (
                self.results.clone(),
                left.clone(),
                poster.clone(),
                mime.clone(),
            );
            self.port.read(
                &mime,
                Box::new(move |r| {
                    results
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((m, r));
                    if left.fetch_sub(1, Ordering::AcqRel) == 1
                        && let Some(p) = poster
                    {
                        p(Job::Dropped(id));
                    }
                }),
            );
        }
    }

    /// The reads that are in, into `data`, in the order of `preference`.
    fn take_into(&self, data: &mut DropData, preference: &[String]) {
        let mut results =
            std::mem::take(&mut *self.results.lock().unwrap_or_else(PoisonError::into_inner));
        results.sort_by_key(|(m, _)| preference.iter().position(|t| mime::names(t, m)));
        for (mime, r) in results {
            match r {
                Ok(bytes) => data.items.push((mime, bytes)),
                Err(e) => data.failed.push((mime, e)),
            }
        }
    }
}

pub(crate) struct Core<S: 'static> {
    id: u64,
    key: RefCell<Option<String>>,
    poster: RefCell<Option<Poster>>,
    registry: RefCell<Registry<S>>,
    guard: RefCell<Guard>,
    queue: RefCell<VecDeque<Routed>>,
    drag: RefCell<Option<InDrag>>,
    pending: RefCell<HashMap<u64, Pending<S>>>,
    ends: RefCell<HashMap<u64, EndFn<S>>>,
    /// The hit test whose answer counts: older ones are stale.
    seq: Cell<u64>,
    /// The drag started from this window, if any (for headless tests).
    #[cfg(test)]
    out: Cell<Option<u64>>,
    /// Test switches for strata-platform's own tests ([`Dnd::test_route`]).
    #[cfg(any(test, feature = "test-support"))]
    test: Cell<hub::TestRoute>,
}

impl<S: 'static> Drop for Core<S> {
    fn drop(&mut self) {
        self.abandon_incoming();
        let key = self.key.get_mut().take();
        hub::detach(self.id, key.as_deref());
    }
}

impl<S: 'static> Sink for Core<S> {
    fn queue(&self, r: Routed) {
        self.queue.borrow_mut().push_back(r);
    }

    fn post(&self, job: Job) {
        let poster = self.poster.borrow().clone();
        if let Some(p) = poster {
            p(job);
        }
    }
}

/// Runs `job` for handle `id`, on the UI thread, in its update. True if app code ran.
fn run<S: 'static>(id: u64, job: Job, s: &mut S, tx: &mut Tx) -> bool {
    hub::route();
    let Some(core) = hub::core::<Core<S>>(id) else {
        return false;
    };
    core.run_job(job, s, tx)
}

impl<S: 'static> Core<S> {
    /// A job for this window, once routed.
    fn run_job(self: &Rc<Self>, job: Job, s: &mut S, tx: &mut Tx) -> bool {
        let core = self;
        match job {
            Job::Pump => core.drain(s, tx),
            Job::Dropped(id) => core.deliver(id, s, tx),
            Job::Peeked {
                serial,
                mime,
                bytes,
            } => core.peeked(serial, mime, bytes, tx),
            Job::Icon { id, image } => {
                hub::icon_ready(id, image);
                false
            }
        }
    }
}

impl<S: 'static> Dnd<S> {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Dnd(Rc::new(Core {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            key: RefCell::new(None),
            poster: RefCell::new(None),
            registry: RefCell::new(Registry::default()),
            guard: RefCell::new(Guard::default()),
            queue: RefCell::new(VecDeque::new()),
            drag: RefCell::new(None),
            pending: RefCell::new(HashMap::new()),
            ends: RefCell::new(HashMap::new()),
            seq: Cell::new(0),
            #[cfg(test)]
            out: Cell::new(None),
            #[cfg(any(test, feature = "test-support"))]
            test: Cell::new(hub::TestRoute::default()),
        }))
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn test_route(self, route: hub::TestRoute) -> Self {
        self.0.test.set(route);
        self
    }

    pub fn attach(&self, window: &WindowHandle, app: &AppHandle<S>) -> Result<Status, Error> {
        let id = self.0.id;
        let key = window.key().to_owned();
        let handle = app.clone();
        let poster: Poster = Arc::new(move |job: Job| {
            handle.update_if(move |s, tx| run::<S>(id, job, s, tx));
        });
        let sink: Rc<dyn Sink> = self.0.clone();
        let core: Rc<dyn Any> = self.0.clone();
        let status = hub::attach(hub::Attach {
            window,
            id,
            sink: Rc::downgrade(&sink),
            core: Rc::downgrade(&core),
            poster: poster.clone(),
            #[cfg(any(test, feature = "test-support"))]
            test: self.0.test.get(),
        })?;
        *self.0.key.borrow_mut() = Some(key);
        *self.0.poster.borrow_mut() = Some(poster.clone());
        // Anything heard while binding waits for a pump.
        poster(Job::Pump);
        Ok(status)
    }

    /// Detaches this window from the drag-and-drop hub and transfer substrate.
    pub fn detach(&self) -> bool {
        let key = self.0.key.borrow_mut().take();
        *self.0.poster.borrow_mut() = None;
        self.0.abandon_incoming();
        self.0.ends.borrow_mut().clear();
        self.0.registry.borrow_mut().clear();
        hub::detach(self.0.id, key.as_deref())
    }

    /// Forwards the window's focus transition so X11 focus loss doesn't cancel its drag.
    pub fn window_focus(&self, focused: bool) {
        self.0.guard.borrow_mut().window_focus(focused);
    }

    /// What drag and drop can do here, once attached.
    pub fn status(&self) -> Option<Status> {
        hub::current_status()
    }

    pub fn drop_target(&self, el: El, key: &str, target: DropTarget<S>) -> El {
        let rect = self.0.registry.borrow_mut().put(key, target);
        el.key(key).drawn_rect_into(&rect)
    }

    pub fn drop_target_in(&self, el: El, scope: &str, key: &str, target: DropTarget<S>) -> El {
        let id = super::registry::scoped(scope, key);
        let rect = self.0.registry.borrow_mut().put(&id, target);
        el.key(key).drawn_rect_into(&rect)
    }

    pub fn drag_source(&self, el: El, key: &str, source: DragSource<S>) -> El {
        let me = self.clone();
        el.key(key)
            .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                let decision = me.0.guard.borrow_mut().phase(Step::of(d), source.threshold);
                let pass = |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                    if let Some(f) = &source.inner {
                        f(s, d, tx);
                    }
                };
                match decision {
                    Decision::Pass => pass(s, d, tx),
                    Decision::Own => {}
                    Decision::Cancel => hub::cancel_drag(),
                    Decision::Released => hub::released(),
                    Decision::Start => {
                        let item = (source.item)(s, tx.mods());
                        let Some(item) = item.filter(|i| !i.is_empty()) else {
                            return pass(s, d, tx);
                        };
                        let end = source.on_end.clone();
                        match me.begin(tx, item, end) {
                            Ok(()) => {
                                if let Some(f) = &source.on_start {
                                    f(s, tx);
                                }
                            }
                            Err(e) => {
                                hub::diagnostic(&format!("the drag didn't start: {e}"));
                                pass(s, d, tx);
                            }
                        }
                    }
                }
            })
    }

    pub fn start_drag(
        &self,
        tx: &mut Tx,
        item: DragItem,
        on_end: impl Fn(&mut S, DragOutcome, &mut Tx) + 'static,
    ) -> Result<(), Error> {
        self.begin(tx, item, Some(Rc::new(on_end)))
    }

    pub fn owns(&self, drag: &Drag) -> bool {
        let decision = self.0.guard.borrow_mut().owns(Step::of(drag));
        match decision {
            Decision::Pass | Decision::Start => false,
            Decision::Own => true,
            Decision::Cancel => {
                hub::cancel_drag();
                true
            }
            Decision::Released => {
                hub::released();
                true
            }
        }
    }

    pub fn cancel_drag(&self) {
        hub::cancel_drag();
    }

    /// Updates live keyboard modifiers for an active Wayland drag and re-evaluates its target.
    pub fn set_mods(&self, mods: Mods, tx: &mut Tx) {
        hub::set_mods(self.0.id, mods);
        self.0.apply_mods(mods, tx);
    }

    /// Re-evaluates the active drag's drop target and status at its last pointer position.
    pub fn repick(&self, tx: &mut Tx) {
        self.0.pick(tx);
    }

    /// Whether a drag is currently hovering over this window.
    pub fn has_incoming_drag(&self) -> bool {
        self.0.drag.borrow().is_some()
    }

    /// What the drag currently hovering over this window offers, if any.
    pub fn incoming_offer(&self) -> Option<DropOffer> {
        self.0.drag.borrow().as_ref().map(|d| d.offer.clone())
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn enter_for_test(
        &self,
        offer: DropOffer,
        at: (f32, f32),
        s: &mut S,
        tx: &mut Tx,
    ) -> TestStatusLog {
        self.enter_with_payload_for_test(offer, None, at, s, tx)
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn enter_with_payload_for_test(
        &self,
        offer: DropOffer,
        payload: Option<Rc<dyn Any>>,
        at: (f32, f32),
        s: &mut S,
        tx: &mut Tx,
    ) -> TestStatusLog {
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let port = Rc::new(TestStatusPort {
            statuses: statuses.clone(),
            ..Default::default()
        });
        let peeks = offer.peeked.iter().map(|(m, _)| m.clone()).collect();
        let _ = self.0.end_hover(s, tx);
        *self.0.drag.borrow_mut() = Some(InDrag {
            port,
            offer,
            local: payload.map(|payload| (String::new(), payload)),
            landing: Landing::Nowhere,
            at,
            peeks,
            peek_dirty: false,
        });
        self.0.pick(tx);
        statuses
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn drop_for_test(&self, s: &mut S, tx: &mut Tx) -> Rc<Cell<Option<Option<DragAction>>>> {
        let finished = Rc::default();
        if let Some(drag) = self.0.drag.borrow_mut().as_mut() {
            drag.port = Rc::new(TestStatusPort {
                bytes: drag.offer.peeked.clone(),
                finished: Rc::clone(&finished),
                ..Default::default()
            });
        }
        self.0.dropped(s, tx);
        finished
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn deliver_for_test(&self, s: &mut S, tx: &mut Tx) {
        let ids: Vec<_> = self.0.pending.borrow().keys().copied().collect();
        for id in ids {
            self.0.deliver(id, s, tx);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn leave_for_test(&self, s: &mut S, tx: &mut Tx) -> bool {
        self.0.end_hover(s, tx)
    }

    fn begin(&self, tx: &mut Tx, item: DragItem, end: Option<EndFn<S>>) -> Result<(), Error> {
        #[cfg(not(test))]
        if self.0.key.borrow().is_none() {
            return Err(Error::NotAttached);
        }
        let (id, release) = hub::start_drag(self.0.id, item, tx.mods())?;
        if let Some(end) = end {
            self.0.ends.borrow_mut().insert(id, end);
        }
        #[cfg(test)]
        self.0.out.set(Some(id));
        if self.0.guard.borrow_mut().started(release) {
            tx.cancel_pointer();
        }
        Ok(())
    }
}

impl<S: 'static> Core<S> {
    /// Finishes and drops every incoming offer this window still owns (in-flight drops,
    /// active hover, or queued enters) before detaching from the platform substrate.
    fn abandon_incoming(&self) {
        let pending = std::mem::take(&mut *self.pending.borrow_mut());
        let drag = self.drag.borrow_mut().take();
        let queue = std::mem::take(&mut *self.queue.borrow_mut());
        drop(pending);
        if let Some(d) = drag {
            d.port.finish(None);
        }
        for item in queue {
            if let Routed::In(InEvent::Enter { port, .. }) = item {
                port.finish(None);
            }
        }
    }

    /// Handles what was routed to this window. True if app code ran.
    fn drain(self: &Rc<Self>, s: &mut S, tx: &mut Tx) -> bool {
        let mut changed = false;
        loop {
            let next = self.queue.borrow_mut().pop_front();
            let Some(r) = next else {
                break;
            };
            changed |= match r {
                Routed::In(ev) => self.on_in(ev, s, tx),
                Routed::Ended { id, outcome } => {
                    let f = self.ends.borrow_mut().remove(&id);
                    match f {
                        Some(f) => {
                            f(s, outcome, tx);
                            true
                        }
                        None => false,
                    }
                }
            };
        }
        changed
    }

    fn on_in(self: &Rc<Self>, ev: InEvent, s: &mut S, tx: &mut Tx) -> bool {
        match ev {
            InEvent::Enter {
                port,
                mimes,
                actions,
                x,
                y,
                mods,
            } => {
                let changed = self.end_hover(s, tx);
                let local = hub::local_payload(&mimes);
                let offer = DropOffer {
                    mimes: local::visible(&mimes),
                    actions,
                    local: local.is_some(),
                    mods,
                    serial: hub::next_id(),
                    peeked: Vec::new(),
                };
                *self.drag.borrow_mut() = Some(InDrag {
                    port,
                    offer,
                    local,
                    landing: Landing::Nowhere,
                    at: (x as f32, y as f32),
                    peeks: HashSet::new(),
                    peek_dirty: false,
                });
                self.pick(tx);
                changed
            }
            InEvent::Actions(actions) => {
                if let Some(d) = self.drag.borrow_mut().as_mut() {
                    d.offer.actions = actions;
                }
                self.pick(tx);
                false
            }
            InEvent::Motion { x, y, mods } => {
                if let Some(d) = self.drag.borrow_mut().as_mut() {
                    d.at = (x as f32, y as f32);
                    if mods.is_some() {
                        d.offer.mods = mods;
                    }
                }
                self.pick(tx);
                false
            }
            InEvent::Modifiers(mods) => {
                self.apply_mods(mods, tx);
                false
            }
            // After a drop the drag is taken already: the leave that follows it is no news.
            InEvent::Leave | InEvent::Failed => self.end_hover(s, tx),
            InEvent::Drop => self.dropped(s, tx),
        }
    }

    fn apply_mods(self: &Rc<Self>, mods: Mods, tx: &mut Tx) {
        let changed = {
            let mut drag = self.drag.borrow_mut();
            match drag.as_mut() {
                Some(d) if !d.port.tracks_mods() && d.offer.mods != Some(mods) => {
                    d.offer.mods = Some(mods);
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.pick(tx);
        }
    }

    /// Hit-tests the drag's point: the answer lands in [`Core::landed`].
    fn pick(self: &Rc<Self>, tx: &mut Tx) {
        let Some((x, y)) = self.drag.borrow().as_ref().map(|d| d.at) else {
            return;
        };
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        let core = Rc::downgrade(self);
        tx.elements_at_with(
            x,
            y,
            Pick::new().transparent(true),
            move |s: &mut S, picked: Vec<Picked>, tx: &mut Tx| {
                if let Some(core) = core.upgrade() {
                    let path = top_target(&picked).map(Picked::path);
                    core.landed(seq, path, s, tx);
                }
            },
        );
    }

    fn landed(self: &Rc<Self>, seq: u64, path: Option<&str>, s: &mut S, tx: &mut Tx) {
        if seq != self.seq.get() {
            return;
        }
        let (landing, old, peek_dirty, offer, port, at) = {
            let drag = self.drag.borrow();
            let Some(d) = drag.as_ref() else {
                return;
            };
            let registry = self.registry.borrow();
            let local = d.local.as_ref().map(|(t, p)| (t.as_str(), p));
            let landing = session::land_at(
                &registry,
                path,
                s,
                &d.offer,
                local,
                d.offer.mods,
                Some(d.at),
            );
            (
                landing,
                d.landing.clone(),
                d.peek_dirty,
                d.offer.clone(),
                d.port.clone(),
                d.at,
            )
        };
        match &landing {
            Landing::Accepting { action, accept, .. } => port.status(Some(accept), Some(*action)),
            _ => port.status(None, None),
        }
        if old != landing || peek_dirty {
            if let Some(d) = self.drag.borrow_mut().as_mut() {
                d.landing = landing.clone();
                d.peek_dirty = false;
            }
            if old.key() != landing.key()
                && let Some(t) = old.key().and_then(|k| self.target(k))
                && let Some(f) = &t.on_hover
            {
                f(s, Hover::Left, &offer, tx);
            }
            if let Some(t) = landing.key().and_then(|k| self.target(k))
                && let Some(f) = &t.on_hover
            {
                f(s, landing.hover(), &offer, tx);
            }
        }
        if let Landing::Accepting { key, .. } | Landing::Rejecting { key } = &landing
            && let Some(f) = self.target(key).and_then(|t| t.on_move.clone())
        {
            let point = self.point(key, at);
            f(s, point, tx);
        }
        if let Landing::Accepting { key, .. } = &landing {
            self.start_peeks(key);
        }
    }

    fn target(&self, key: &str) -> Option<DropTarget<S>> {
        self.registry.borrow().get(key).map(|e| e.target.clone())
    }

    /// `at` (window points) in the target's own points, from where it was last drawn.
    fn point(&self, key: &str, at: (f32, f32)) -> DropPoint {
        let [rx, ry, ..] = self
            .registry
            .borrow()
            .get(key)
            .map_or([0.0; 4], |e| e.rect.get());
        DropPoint {
            x: at.0 - rx,
            y: at.1 - ry,
            window_x: at.0,
            window_y: at.1,
        }
    }

    fn start_peeks(&self, key: &str) {
        let Some(t) = self.target(key) else {
            return;
        };
        let mut drag = self.drag.borrow_mut();
        let Some(d) = drag.as_mut() else {
            return;
        };
        for mime in &t.peek {
            let Some(offered) = d.offer.offered(mime).map(str::to_owned) else {
                continue;
            };
            if !d.peeks.insert(mime.clone()) {
                continue;
            }
            let (poster, serial, m) = (self.poster.borrow().clone(), d.offer.serial, mime.clone());
            d.port.read(
                &offered,
                Box::new(move |r| match (r, poster) {
                    (Ok(bytes), Some(p)) => p(Job::Peeked {
                        serial,
                        mime: m,
                        bytes,
                    }),
                    (Err(e), _) => hub::diagnostic(&format!("peeking {m}: {e}")),
                    (Ok(_), None) => {}
                }),
            );
        }
    }

    fn peeked(self: &Rc<Self>, serial: u64, mime: String, bytes: Vec<u8>, tx: &mut Tx) -> bool {
        {
            let mut drag = self.drag.borrow_mut();
            let Some(d) = drag.as_mut().filter(|d| d.offer.serial == serial) else {
                return false;
            };
            d.peeks.insert(mime.clone());
            d.offer.peeked.push((mime, bytes));
            d.peek_dirty = true;
        }
        self.pick(tx);
        false
    }

    /// The drag left, ended or failed: its target hears it leave.
    fn end_hover(&self, s: &mut S, tx: &mut Tx) -> bool {
        let Some(d) = self.drag.borrow_mut().take() else {
            return false;
        };
        match d
            .landing
            .key()
            .and_then(|k| self.target(k))
            .and_then(|t| t.on_hover)
        {
            Some(f) => {
                f(s, Hover::Left, &d.offer, tx);
                true
            }
            None => false,
        }
    }

    fn dropped(self: &Rc<Self>, s: &mut S, tx: &mut Tx) -> bool {
        let Some(d) = self.drag.borrow_mut().take() else {
            return false;
        };
        let target = d.landing.key().and_then(|k| self.target(k));
        let mut changed = false;
        if let Some(t) = &target
            && let Some(f) = &t.on_hover
        {
            f(s, Hover::Left, &d.offer, tx);
            changed = true;
        }
        let (key, chosen) = match (&d.landing, target) {
            (Landing::Accepting { key, action, .. }, Some(t)) => ((key.clone(), t), *action),
            (Landing::Rejecting { .. }, Some(t)) => {
                if let Some(f) = &t.on_reject {
                    f(s, &d.offer, tx);
                    changed = true;
                }
                d.port.finish(None);
                return changed;
            }
            _ => {
                d.port.finish(None);
                return changed;
            }
        };
        let (key, target) = key;
        let action = d.port.dropped_action(chosen);
        let point = Some(self.point(&key, d.at));
        let local = d
            .local
            .as_ref()
            .filter(|(_, p)| target.takes_local(Some(p)))
            .map(|(_, p)| p.clone());
        let reads_nothing = local.is_some();
        let mut offer = d.offer.clone();
        offer.mods = offer
            .mods
            .or_else(|| target.fallback_mods.map(|held| held(s)));
        let data = DropData {
            offer,
            items: Vec::new(),
            failed: Vec::new(),
            action,
            point,
            local,
        };
        let reads = match &target.next {
            _ if reads_nothing => Vec::new(),
            Some(next) => next_read(next, &data).into_iter().collect(),
            None => target.reads(&d.offer),
        };
        let id = hub::next_id();
        let reader = Reader {
            port: d.port.clone(),
            results: Arc::default(),
        };
        let pending = Pending {
            target,
            data,
            reader: reader.clone(),
            guard: FinishGuard::new(d.port),
        };
        self.pending.borrow_mut().insert(id, pending);
        if reads.is_empty() {
            return self.deliver(id, s, tx) || changed;
        }
        reader.start(id, self.poster.borrow().clone(), reads);
        changed
    }

    fn deliver(&self, id: u64, s: &mut S, tx: &mut Tx) -> bool {
        let Some(mut p) = self.pending.borrow_mut().remove(&id) else {
            return false;
        };
        p.reader.take_into(&mut p.data, &p.target.mimes);
        let next = p.target.next.as_ref();
        if let Some(mime) = next.and_then(|next| next_read(next, &p.data)) {
            let reader = p.reader.clone();
            self.pending.borrow_mut().insert(id, p);
            reader.start(id, self.poster.borrow().clone(), vec![mime]);
            return false;
        }
        Self::hand_over(p, s, tx)
    }

    /// The target hears drop `p`, every read in, and the source its end.
    fn hand_over(p: Pending<S>, s: &mut S, tx: &mut Tx) -> bool {
        let Pending {
            target,
            mut data,
            reader,
            mut guard,
        } = p;
        let port = &reader.port;
        if data.action == DragAction::Ask {
            if let Some(f) = &target.on_ask {
                let port = port.clone();
                let reply = AskReply(Some(Box::new(move |a| port.finish(a))));
                guard.disarm();
                f(s, data, reply, tx);
                return true;
            }
            // No one to ask: the rule's action.
            match negotiate::drop_action(None, session::allowed(&data.offer), data.offer.mods) {
                Some(a) => data.action = a,
                None => {
                    drop(guard);
                    return false;
                }
            }
        }
        let port = port.clone();
        let reply = AskReply(Some(Box::new(move |a| port.finish(a))));
        guard.disarm();
        (target.on_drop)(s, data, reply, tx);
        true
    }
}

fn next_read(next: &NextReadFn, data: &DropData) -> Option<String> {
    let mime = next(data)?;
    let read = data.items.iter().map(|(m, _)| m);
    let failed = data.failed.iter().map(|(m, _)| m);
    let unread = !read.chain(failed).any(|m| *m == mime);
    (unread && data.offer.mimes.contains(&mime)).then_some(mime)
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub type TestStatusLog = Arc<Mutex<Vec<(Option<String>, Option<DragAction>)>>>;

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct TestStatusPort {
    bytes: Vec<(String, Vec<u8>)>,
    finished: Rc<Cell<Option<Option<DragAction>>>>,
    statuses: TestStatusLog,
}

#[cfg(any(test, feature = "test-support"))]
impl InPort for TestStatusPort {
    fn status(&self, accept: Option<&str>, action: Option<DragAction>) {
        self.statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((accept.map(str::to_owned), action));
    }

    fn read(&self, mime: &str, done: Box<dyn FnOnce(Result<Vec<u8>, ReadError>) + Send>) {
        done(
            self.bytes
                .iter()
                .find(|(m, _)| m == mime)
                .map(|(_, bytes)| bytes.clone())
                .ok_or(ReadError::NotOffered),
        );
    }

    fn dropped_action(&self, chosen: DragAction) -> DragAction {
        chosen
    }

    fn finish(&self, action: Option<DragAction>) {
        self.finished.set(Some(action));
    }
}

#[cfg(test)]
mod tests;
