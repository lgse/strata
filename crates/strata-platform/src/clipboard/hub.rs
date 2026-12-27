// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rune::WindowHandle;

use crate::transfer::{
    self, SelectionOffer, SourceId, SourceSpec, Subscription, Transfer, Wants, windows,
};

use super::api::{
    Change, Closed, CopyId, CopyState, Data, Error, HandOff, Limits, Offered, ReadError, Route,
    Selection, Status,
};
use super::book::Book;
use super::files::Files;
#[cfg(any(test, feature = "test-support"))]
use super::handle::TestRoute;
use super::rune_device::{OfferToken, RuneDevice, RuneEvent, RuneHandle};

/// Work for one [`super::Clipboard`], posted from any thread and run on the UI thread.
pub(super) enum Job {
    /// Take in what the platform reported, then deliver this handle's changes.
    Pump,
    /// The bounded MIME API lives on `Tx`, not the synchronous clipboard facade.
    RuneRead {
        mime: String,
        options: rune::ClipboardReadOptions,
        reply: std::sync::mpsc::Sender<Result<Vec<u8>, rune::ClipboardReadError>>,
    },
    /// Read `id` finished.
    Read {
        id: u64,
        result: Result<Out, ReadError>,
    },
}

pub(super) enum Out {
    Data(Data),
    Files(Files),
}

pub(super) type Poster = Arc<dyn Fn(Job) + Send + Sync>;

type Diag = Rc<dyn Fn(&str)>;
type AnswerData = Box<dyn FnOnce(Result<Data, ReadError>) + Send>;
type AnswerFiles = Box<dyn FnOnce(Result<Files, ReadError>) + Send>;

/// A handle, to the hub.
pub(super) trait Sink {
    fn queue(&self, change: Change);
}

type InflightKey = (u64, String, usize, Duration);
type Inflight = Arc<Mutex<HashMap<InflightKey, Vec<Done>>>>;

/// Pushes `change` into `queue`, dropping any earlier undelivered `Offered`/`Emptied`
/// for the same selection that `change` supersedes.
pub(super) fn coalesce_push(queue: &mut VecDeque<Change>, change: Change) {
    let supersedes = match &change {
        Change::Offered { selection, .. }
        | Change::Emptied { selection }
        | Change::Holding { selection, .. } => Some(*selection),
        Change::Lost { .. } => None,
    };
    if let Some(sel) = supersedes {
        queue.retain(|existing| {
            !matches!(
                existing,
                Change::Offered { selection, .. } | Change::Emptied { selection }
                    if *selection == sel
            )
        });
    }
    queue.push_back(change);
}

struct PosterSlot {
    id: u64,
    poster: Poster,
    pending: Arc<AtomicBool>,
}

#[derive(Clone, Default)]
pub(super) struct Posters(Arc<Mutex<Vec<PosterSlot>>>);

impl Posters {
    pub(super) fn set(&self, id: u64, poster: Poster, pending: Arc<AtomicBool>) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|slot| slot.id != id);
        all.push(PosterSlot {
            id,
            poster,
            pending,
        });
    }

    fn remove(&self, id: u64) -> bool {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let before = all.len();
        all.retain(|slot| slot.id != id);
        all.len() != before
    }

    pub(super) fn latest(&self) -> Option<Poster> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .map(|slot| slot.poster.clone())
    }

    pub(super) fn wake_all(&self) {
        let due: Vec<Poster> = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|slot| !slot.pending.swap(true, Ordering::SeqCst))
            .map(|slot| slot.poster.clone())
            .collect();
        for p in due {
            p(Job::Pump);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

struct RuneOfferState {
    serial: u64,
    token: OfferToken,
    mimes: Vec<String>,
}

struct Hub {
    transfer: Transfer,
    sub: Subscription,
    route: Route,
    status: Status,
    book: Book,
    /// Rune's `wl_data_device`, shared on compositors without data-control.
    rune: Option<RuneDevice>,
    rune_offer: Option<RuneOfferState>,
    rune_seed_pending: bool,
    /// The revision at which Rune still serves an offer we gave up (refused or cleared): Rune
    /// keeps reporting it as the selection, so seeds at this revision are ignored until a real
    /// selection change or a new copy.
    rune_stale_rev: Option<Option<u64>>,
    /// Each selection's current offer and monotonic id on the route, to read from.
    offers: HashMap<Selection, (u64, SelectionOffer)>,
    next_offer: u64,
    inflight: Inflight,
    specs: HashMap<CopyId, (SourceSpec, Option<Duration>)>,
    sinks: Vec<(u64, Weak<dyn Sink>)>,
    window_keys: HashMap<u64, String>,
    posters: Posters,
    /// The platform connection failed: nothing more is written.
    failed: bool,
}

thread_local! {
    static HUB: RefCell<Option<Hub>> = const { RefCell::new(None) };
    static LAST_HAND_OFF: Cell<Option<HandOff>> = const { Cell::new(None) };
    static DIAG: RefCell<Option<Diag>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Hub) -> R) -> Option<R> {
    HUB.try_with(|h| h.borrow_mut().as_mut().map(f))
        .ok()
        .flatten()
}

/// Reports what went wrong outside any call that could return it.
pub(super) fn diagnostic(message: &str) {
    let f = DIAG.with(|d| d.borrow().clone());
    match f {
        Some(f) => f(message),
        None => eprintln!("strata-platform clipboard: {message}"),
    }
}

pub(super) fn set_diagnostics(f: Diag) {
    DIAG.with(|d| *d.borrow_mut() = Some(f));
}

/// The route the clipboard takes, best first, and what it can do.
fn route_of(t: &Transfer) -> Result<(Route, Status), Error> {
    let s = t.status();
    let route = if s.data_control.is_some() {
        Route::DataControl
    } else if s.shared {
        Route::DataDevice
    } else if s.backend == "x11" || s.x11 {
        Route::X11
    } else {
        return Err(Error::Unsupported(s.unsupported.as_ref().map_or_else(
            || "no clipboard route".to_owned(),
            ToString::to_string,
        )));
    };
    let status = Status {
        backend: s.backend,
        route,
        hears_unfocused: route != Route::DataDevice,
        primary: route != Route::DataDevice,
        keeps_after_exit: route == Route::X11,
        xwayland: s.x11,
        unsupported: s.unsupported.as_ref().map(ToString::to_string),
    };
    Ok((route, status))
}

pub(super) struct Attach<'a> {
    pub(super) window: &'a WindowHandle,
    pub(super) id: u64,
    pub(super) sink: Weak<dyn Sink>,
    pub(super) poster: Poster,
    pub(super) pump_pending: Arc<AtomicBool>,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) test: TestRoute,
}

fn resolve_route(t: &Transfer, key: &str) -> Result<(Route, Status), Error> {
    match route_of(t) {
        Ok(found) => Ok(found),
        Err(e) => {
            t.detach_for(key, windows::CLIPBOARD);
            Err(e)
        }
    }
}

/// Rune holds the display's `wl_data_device` only where data control is absent, so a test that
/// forces this route on a compositor with data control (headless sway) keeps the shim's own device.
fn use_rune_device(
    route: Route,
    #[cfg(any(test, feature = "test-support"))] test: TestRoute,
) -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if test.as_if_no_data_control {
        return false;
    }
    route == Route::DataDevice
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
        // Where Wayland has no route, X11 selections through Xwayland.
        x11_fallback: true,
        ..Wants::default()
    };
    let (t, _) = Transfer::attach_for(window, wants, windows::CLIPBOARD)?;
    let (route, status) = resolve_route(&t, window.key())?;
    let posters = Posters::default();
    let wake = posters.clone();
    let sub = t.subscribe(move || wake.wake_all());
    t.before_shutdown(Box::new(teardown));
    let rune = use_rune_device(
        route,
        #[cfg(any(test, feature = "test-support"))]
        test,
    )
    .then(|| RuneDevice::start(posters.clone()));
    let mut hub = Hub {
        transfer: t.clone(),
        sub,
        route,
        status,
        book: Book::default(),
        rune,
        rune_offer: None,
        rune_seed_pending: false,
        rune_stale_rev: None,
        offers: HashMap::new(),
        next_offer: 0,
        inflight: Arc::default(),
        specs: HashMap::new(),
        sinks: Vec::new(),
        window_keys: HashMap::new(),
        posters,
        failed: false,
    };
    // What the substrate heard before the subscription: the offers as they are now.
    if hub.rune.is_none() {
        for selection in [Selection::Clipboard, Selection::Primary] {
            if let Some(offer) = t.selection(selection.into(), route.transfer()) {
                let mimes = offer.mimes().to_vec();
                hub.next_offer += 1;
                hub.offers.insert(selection, (hub.next_offer, offer));
                hub.book.selection(selection, Some(mimes), &|_| false);
            }
        }
    }
    Ok(hub)
}

fn initial_changes(book: &Book) -> Vec<Change> {
    [Selection::Clipboard, Selection::Primary]
        .into_iter()
        .filter_map(|selection| {
            let o = book.offered(selection)?;
            Some(match o.ours {
                Some(copy) => Change::Holding { selection, copy },
                None => Change::Offered {
                    selection,
                    mimes: o.mimes.clone(),
                },
            })
        })
        .collect()
}

fn release_replaced_key(hub: &Hub, prev: Option<String>, current: &str) {
    let Some(old) = prev.filter(|old| old != current) else {
        return;
    };
    if !hub.window_keys.values().any(|k| k == &old) {
        hub.transfer.detach_for(&old, windows::CLIPBOARD);
    }
}

fn register_handle(hub: &mut Hub, req: Attach<'_>, fresh: bool) -> (Status, Vec<Change>) {
    let window_key = req.window.key().to_owned();
    prune_dead_sinks(hub);
    let prev = hub.window_keys.insert(req.id, window_key.clone());
    release_replaced_key(hub, prev, &window_key);
    hub.sinks.retain(|(i, _)| *i != req.id);
    hub.sinks.push((req.id, req.sink));
    req.pump_pending.store(false, Ordering::SeqCst);
    hub.posters.set(req.id, req.poster, req.pump_pending);
    if !fresh {
        let _ = Transfer::attach_for(req.window, Wants::default(), windows::CLIPBOARD);
    }
    if hub.rune.is_some() {
        hub.rune_seed_pending = true;
    }
    (hub.status.clone(), initial_changes(&hub.book))
}

pub(super) fn attach(req: Attach<'_>) -> Result<Status, Error> {
    let fresh = HUB.with(|h| h.borrow().is_none());
    if fresh {
        let hub = init_hub(
            req.window,
            #[cfg(any(test, feature = "test-support"))]
            req.test,
        )?;
        let t = hub.transfer.clone();
        HUB.with(|h| *h.borrow_mut() = Some(hub));
        // Events read while binding wait for a dispatch (winit's display).
        let _ = t.dispatch();
    }
    let sink = req.sink.clone();
    let (status, now) = with(|hub| register_handle(hub, req, fresh)).ok_or(Error::NotAttached)?;
    // A handle attached now hears what each selection offers.
    if let Some(sink) = sink.upgrade() {
        for c in now {
            sink.queue(c);
        }
    }
    Ok(status)
}

pub(super) fn detach(id: u64, window_key: Option<&str>) -> bool {
    with(|hub| detach_handle(hub, id, window_key)).unwrap_or(false)
}

fn detach_handle(hub: &mut Hub, id: u64, window_key: Option<&str>) -> bool {
    let before = hub.sinks.len();
    hub.sinks.retain(|(i, _)| *i != id);
    let had_sink = hub.sinks.len() != before;
    let had_poster = hub.posters.remove(id);
    let removed_key = hub.window_keys.remove(&id);
    let key = window_key.or(removed_key.as_deref());
    let mut had_transfer = false;
    if let Some(key) = key
        && !hub.window_keys.values().any(|k| k == key)
    {
        had_transfer = hub.transfer.detach_for(key, windows::CLIPBOARD);
    }
    had_sink || had_poster || had_transfer
}

fn prune_dead_sinks(hub: &mut Hub) {
    let mut dead = Vec::new();
    hub.sinks.retain(|(id, s)| {
        if s.strong_count() > 0 {
            true
        } else {
            dead.push(*id);
            false
        }
    });
    for id in dead {
        detach_handle(hub, id, None);
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn attached_count() -> usize {
    with(|hub| {
        prune_dead_sinks(hub);
        hub.sinks.len()
    })
    .unwrap_or(0)
}

pub(super) fn status() -> Option<Status> {
    with(|hub| hub.status.clone())
}

#[derive(Default)]
struct PumpOut {
    changes: VecDeque<Change>,
    diagnostics: Vec<String>,
}

fn apply_selection_change(
    hub: &mut Hub,
    selection: Selection,
    offer: Option<SelectionOffer>,
    out: &mut PumpOut,
) {
    let mimes = offer.as_ref().map(|o| o.mimes().to_vec());
    match offer {
        Some(o) => {
            hub.next_offer += 1;
            hub.offers.insert(selection, (hub.next_offer, o));
        }
        None => {
            hub.offers.remove(&selection);
        }
    }
    let t = &hub.transfer;
    for change in hub
        .book
        .selection(selection, mimes, &|c| t.owns(SourceId(c.0)))
    {
        coalesce_push(&mut out.changes, change);
    }
}

fn is_duplicate_seed(hub: &Hub, token: OfferToken, mimes: Option<&[String]>) -> bool {
    match (hub.rune_offer.as_ref(), mimes) {
        (None, None) => hub.book.offered(Selection::Clipboard).is_none(),
        (Some(cur), Some(m)) => {
            cur.mimes == m
                && cur.token.revision().is_some()
                && cur.token.revision() == token.revision()
                && hub
                    .book
                    .offered(Selection::Clipboard)
                    .is_some_and(|o| o.ours.is_none())
        }
        _ => false,
    }
}

fn apply_rune_event(hub: &mut Hub, event: RuneEvent, out: &mut PumpOut) {
    let changes = match event {
        RuneEvent::Selection {
            token,
            mimes,
            from_seed,
        } => apply_rune_selection(hub, token, mimes, from_seed),
        RuneEvent::Lost(copy) => {
            if hub.book.state(copy).is_some() {
                hub.rune_stale_rev = None;
            }
            hub.specs.remove(&copy);
            hub.book.cancelled(copy, false)
        }
        RuneEvent::EchoSyncDone(copy) if hub.book.state(copy) == Some(CopyState::Pending) => {
            give_up_rune_copy(hub, copy, true)
        }
        RuneEvent::EchoSyncDone(_) => Vec::new(),
        RuneEvent::Cleared(copy) => give_up_rune_copy(hub, copy, false),
    };
    for change in changes {
        coalesce_push(&mut out.changes, change);
    }
}

/// Whether a selection report repeats what the hub already knows: a seed showing an offer we
/// gave up, or one showing the same offer again (whose fresher token is kept).
fn skips_rune_selection(
    hub: &mut Hub,
    token: OfferToken,
    mimes: Option<&[String]>,
    from_seed: bool,
) -> bool {
    if hub.rune_stale_rev.is_some() {
        if from_seed && hub.rune_stale_rev == Some(token.revision()) {
            return true;
        }
        hub.rune_stale_rev = None;
    }
    if !from_seed || !is_duplicate_seed(hub, token, mimes) {
        return false;
    }
    if let Some(cur) = hub.rune_offer.as_mut() {
        cur.token = token;
    }
    true
}

fn apply_rune_selection(
    hub: &mut Hub,
    token: OfferToken,
    mimes: Option<Vec<String>>,
    from_seed: bool,
) -> Vec<Change> {
    if skips_rune_selection(hub, token, mimes.as_deref(), from_seed) {
        return Vec::new();
    }
    hub.rune_offer = mimes.as_ref().map(|m| {
        hub.next_offer += 1;
        RuneOfferState {
            serial: hub.next_offer,
            token,
            mimes: m.clone(),
        }
    });
    let rune = hub.rune.as_ref();
    hub.book.selection(Selection::Clipboard, mimes, &|c| {
        rune.is_some_and(|r| r.is_owned(c))
    })
}

/// Ends a copy Rune may still report as the selection (a silently refused write, or a clear it
/// has yet to carry out): its writers answer nothing, and the selection it held reads as empty.
fn give_up_rune_copy(hub: &mut Hub, copy: CopyId, refused: bool) -> Vec<Change> {
    hub.specs.remove(&copy);
    if matches!(hub.book.state(copy), None | Some(CopyState::Lost(_))) {
        return Vec::new();
    }
    if let Some(rune) = &hub.rune {
        rune.revoke_owned(copy);
        hub.rune_stale_rev = Some(rune.revision());
    }
    let held = hub
        .book
        .offered(Selection::Clipboard)
        .is_some_and(|o| o.ours == Some(copy));
    let mut changes = hub.book.cancelled(copy, refused);
    if held {
        hub.rune_offer = None;
        changes.extend(hub.book.selection(Selection::Clipboard, None, &|_| false));
    }
    changes
}

fn apply_event(hub: &mut Hub, event: transfer::Event, out: &mut PumpOut) {
    match event {
        transfer::Event::SelectionChanged {
            selection,
            route,
            offer,
        } if hub.rune.is_none() && route == hub.route.transfer() => {
            apply_selection_change(hub, Selection::from(selection), offer, out);
        }
        transfer::Event::SourceCancelled { source } if hub.rune.is_none() => {
            let copy = CopyId(source.get());
            hub.specs.remove(&copy);
            let refused = hub.transfer.write_was_dropped(source);
            for change in hub.book.cancelled(copy, refused) {
                coalesce_push(&mut out.changes, change);
            }
        }
        transfer::Event::Failed { message } => {
            out.diagnostics
                .push(format!("the platform connection failed: {message}"));
            hub.failed = true;
            hub.specs.clear();
            hub.offers.clear();
            hub.rune = None;
            hub.rune_offer = None;
            hub.rune_seed_pending = false;
            hub.rune_stale_rev = None;
            for change in hub.book.failed() {
                coalesce_push(&mut out.changes, change);
            }
        }
        _ => {}
    }
}

fn pump_rune(hub: &mut Hub, out: &mut PumpOut) {
    let Some(rune) = hub.rune.as_ref() else {
        return;
    };
    rune.flush_echo_syncs();
    if std::mem::take(&mut hub.rune_seed_pending) {
        let has_pending = hub
            .book
            .live(Selection::Clipboard)
            .into_iter()
            .any(|c| hub.book.state(c) == Some(CopyState::Pending));
        if !has_pending {
            rune.request_seed();
        }
    }
    for event in rune.drain() {
        apply_rune_event(hub, event, out);
    }
}

pub(super) fn pump() {
    let Some((out, sinks)) = with(|hub| {
        let mut out = PumpOut::default();
        for event in hub.sub.drain() {
            apply_event(hub, event, &mut out);
        }
        pump_rune(hub, &mut out);
        prune_dead_sinks(hub);
        let sinks: Vec<Rc<dyn Sink>> = hub.sinks.iter().filter_map(|(_, s)| s.upgrade()).collect();
        (out, sinks)
    }) else {
        return;
    };
    for message in out.diagnostics {
        diagnostic(&message);
    }
    for sink in sinks {
        for c in &out.changes {
            sink.queue(c.clone());
        }
    }
}

pub(super) fn copy(
    selection: Selection,
    spec: SourceSpec,
    keep: Option<Duration>,
) -> Result<CopyId, Error> {
    if spec.is_empty() {
        return Err(Error::Empty);
    }
    let (t, route, rune) = with(|hub| {
        if hub.failed {
            return Err(Error::Platform("the platform connection failed".into()));
        }
        Ok((
            hub.transfer.clone(),
            hub.route,
            hub.rune.as_ref().map(RuneDevice::handle),
        ))
    })
    .ok_or(Error::NotAttached)??;
    let (copy, mimes, arm_sync) = if let Some(rune) = rune {
        if selection != Selection::Clipboard {
            return Err(Error::Refused("the data device has no primary selection"));
        }
        // The echo check below runs only while focused, so focus events must be in first.
        let _ = t.dispatch();
        let (copy, mimes) = rune.write(&spec)?;
        (copy, mimes, Some(rune))
    } else {
        if route == Route::DataDevice {
            // The key or click that asked for the copy must be in before its serial is read.
            let _ = t.dispatch();
        }
        let copy = CopyId(
            t.set_selection(selection.into(), route.transfer(), spec.clone())?
                .get(),
        );
        let mimes = spec.mimes().map(str::to_owned).collect();
        (copy, mimes, None)
    };
    with(|hub| {
        hub.rune_stale_rev = None;
        hub.book.copied(selection, copy, mimes);
        hub.specs.insert(copy, (spec, keep));
    });
    if let Some(rune) = arm_sync {
        let _ = t.sync_on_focused(Box::new(move || {
            rune.record_echo_sync_done(copy);
        }));
    }
    Ok(copy)
}

pub(super) fn clear(copy: CopyId) -> Result<bool, Error> {
    let target = with(|hub| {
        hub.book.clearing(copy, true).then(|| {
            (
                hub.transfer.clone(),
                hub.rune.as_ref().map(RuneDevice::handle),
            )
        })
    })
    .ok_or(Error::NotAttached)?;
    let Some((t, rune)) = target else {
        return Ok(false);
    };
    let result = match rune {
        Some(rune) => rune.clear(copy),
        None => t.clear_selection(SourceId(copy.0)).map_err(Into::into),
    };
    if result != Ok(true) {
        with(|hub| hub.book.clearing(copy, false));
    }
    result
}

pub(super) fn state(copy: CopyId) -> Option<CopyState> {
    with(|hub| hub.book.state(copy)).flatten()
}

pub(super) fn offered(selection: Selection) -> Option<Offered> {
    with(|hub| hub.book.offered(selection).cloned()).flatten()
}

struct RemoteOffer {
    serial: u64,
    offer: SelectionOffer,
    inflight: Inflight,
}

struct RuneOffer {
    serial: u64,
    token: OfferToken,
    device: RuneHandle,
    mimes: Vec<String>,
    inflight: Inflight,
}

/// Where a read's bytes come from.
enum Src {
    /// Our own copy: its writers, in process.
    Ours(SourceSpec),
    Theirs(RemoteOffer),
    Rune(RuneOffer),
}

impl Src {
    fn mimes(&self) -> Vec<String> {
        match self {
            Src::Ours(spec) => spec.mimes().map(str::to_owned).collect(),
            Src::Theirs(remote) => remote.offer.mimes().to_vec(),
            Src::Rune(remote) => remote.mimes.clone(),
        }
    }
}

type Done = Box<dyn FnOnce(Result<Vec<u8>, ReadError>) + Send>;

fn source_of(selection: Selection) -> Result<Option<Src>, ReadError> {
    with(|hub| {
        if let Some(spec) = hub
            .book
            .serving(selection)
            .and_then(|copy| hub.specs.get(&copy).map(|(spec, _)| spec.clone()))
        {
            return Some(Src::Ours(spec));
        }
        if let Some(rune) = hub.rune.as_ref() {
            if selection != Selection::Clipboard {
                return None;
            }
            return hub.rune_offer.as_ref().map(|offer| {
                Src::Rune(RuneOffer {
                    serial: offer.serial,
                    token: offer.token,
                    device: rune.handle(),
                    mimes: offer.mimes.clone(),
                    inflight: hub.inflight.clone(),
                })
            });
        }
        hub.offers.get(&selection).map(|(serial, offer)| {
            Src::Theirs(RemoteOffer {
                serial: *serial,
                offer: offer.clone(),
                inflight: hub.inflight.clone(),
            })
        })
    })
    .ok_or(ReadError::NotAttached)
}

fn enqueue_inflight(inflight: &Inflight, key: &InflightKey, done: Done) -> bool {
    let mut map = inflight.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(waiters) = map.get_mut(key) {
        waiters.push(done);
        return false;
    }
    map.insert(key.clone(), vec![done]);
    true
}

fn finish_inflight(shared: &Inflight, key: &InflightKey, result: Result<Vec<u8>, ReadError>) {
    let waiters = shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(key)
        .unwrap_or_default();
    let mut iter = waiters.into_iter().peekable();
    while let Some(waiter) = iter.next() {
        if iter.peek().is_some() {
            waiter(result.clone());
        } else {
            waiter(result);
            break;
        }
    }
}

fn read_theirs(remote: &RemoteOffer, mime: &str, limits: Limits, done: Done) {
    let key = (
        remote.serial,
        mime.to_owned(),
        limits.max_bytes,
        limits.idle,
    );
    if !enqueue_inflight(&remote.inflight, &key, done) {
        return;
    }
    let shared = remote.inflight.clone();
    remote.offer.read(mime, limits.into(), move |r| {
        finish_inflight(&shared, &key, r.map_err(Into::into));
    });
}

fn read_rune(remote: &RuneOffer, mime: &str, limits: Limits, done: Done) {
    let key = (
        remote.serial,
        mime.to_owned(),
        limits.max_bytes,
        limits.idle,
    );
    if !enqueue_inflight(&remote.inflight, &key, done) {
        return;
    }
    let shared = remote.inflight.clone();
    let device = remote.device.clone();
    let token = remote.token;
    let mime = mime.to_owned();
    let worker_key = key.clone();
    let spawned = std::thread::Builder::new()
        .name("clipboard-rune-read".into())
        .spawn(move || {
            let result = device.read_offer(token, &mime, limits);
            finish_inflight(&shared, &worker_key, result);
        });
    if let Err(e) = spawned {
        finish_inflight(
            &remote.inflight,
            &key,
            Err(ReadError::Platform(format!("no thread for the read: {e}"))),
        );
    }
}

fn read_one(src: &Src, mime: &str, limits: Limits, done: Done) {
    match src {
        Src::Ours(spec) => {
            let Some(writer) = spec.writer(mime).cloned() else {
                return done(Err(ReadError::NothingOffered));
            };
            let done = Arc::new(Mutex::new(Some(done)));
            let worker = done.clone();
            let take = |d: &Mutex<Option<Done>>| d.lock().ok().and_then(|mut d| d.take());
            let spawned = std::thread::Builder::new()
                .name("clipboard-read".into())
                .spawn(move || {
                    // A lazy writer may run here; it blocks this worker only.
                    let result = match writer.get() {
                        Some(b) if b.len() <= limits.max_bytes => Ok(b.to_vec()),
                        Some(_) => Err(ReadError::TooLarge),
                        None => Err(ReadError::Platform("the copy's writer panicked".into())),
                    };
                    if let Some(done) = take(&worker) {
                        done(result);
                    }
                });
            if let Err(e) = spawned
                && let Some(done) = take(&done)
            {
                done(Err(ReadError::Platform(format!(
                    "no thread for the read: {e}"
                ))));
            }
        }
        Src::Theirs(remote) => read_theirs(remote, mime, limits, done),
        Src::Rune(remote) => read_rune(remote, mime, limits, done),
    }
}

/// Reads the first of `wanted` that `selection` offers.
pub(super) fn read(selection: Selection, wanted: Vec<String>, limits: Limits, answer: AnswerData) {
    let src = match source_of(selection) {
        Ok(Some(src)) => src,
        Ok(None) => return answer(Err(ReadError::NothingOffered)),
        Err(e) => return answer(Err(e)),
    };
    let offered = src.mimes();
    let Some(mime) = wanted.into_iter().find(|w| offered.contains(w)) else {
        return answer(Err(ReadError::NothingOffered));
    };
    let m = mime.clone();
    read_one(
        &src,
        &mime,
        limits,
        Box::new(move |r| answer(r.map(|bytes| Data { mime: m, bytes }))),
    );
}

/// Reads the file-manager formats `selection` offers, all at once, and decodes them.
pub(super) fn read_files(selection: Selection, limits: Limits, answer: AnswerFiles) {
    let src = match source_of(selection) {
        Ok(Some(src)) => src,
        Ok(None) => return answer(Err(ReadError::NothingOffered)),
        Err(e) => return answer(Err(e)),
    };
    let offered = src.mimes();
    if !Files::offered(&offered) {
        return answer(Err(ReadError::NothingOffered));
    }
    let types: Vec<usize> = (0..Files::TYPES.len())
        .filter(|&i| offered.iter().any(|m| m == Files::TYPES[i]))
        .collect();
    struct Join {
        left: usize,
        got: [Option<Result<Vec<u8>, ReadError>>; 3],
        answer: Option<AnswerFiles>,
    }
    let join = Arc::new(Mutex::new(Join {
        left: types.len(),
        got: [None, None, None],
        answer: Some(answer),
    }));
    for i in types {
        let join = join.clone();
        read_one(
            &src,
            Files::TYPES[i],
            limits,
            Box::new(move |r| {
                let finished = {
                    let mut j = join.lock().unwrap_or_else(PoisonError::into_inner);
                    j.got[i] = Some(r);
                    j.left -= 1;
                    if j.left > 0 {
                        return;
                    }
                    let any_gone = j
                        .got
                        .iter()
                        .flatten()
                        .any(|r| matches!(r, Err(ReadError::Gone)));
                    let result = if any_gone {
                        Err(ReadError::Gone)
                    } else {
                        let ok = |k: usize| {
                            j.got[k]
                                .as_ref()
                                .and_then(|r| r.as_ref().ok())
                                .map(Vec::as_slice)
                        };
                        let files = Files::decode(ok(0), ok(1), ok(2));
                        let first_error = j
                            .got
                            .iter()
                            .flatten()
                            .find_map(|r| r.as_ref().err().cloned());
                        files.ok_or(first_error.unwrap_or(ReadError::NothingOffered))
                    };
                    j.answer.take().map(|a| (a, result))
                };
                // Outside the lock: the answer posts a job.
                if let Some((answer, result)) = finished {
                    answer(result);
                }
            }),
        );
    }
}

fn teardown(t: &Transfer) {
    let Some(hub) = HUB.with(|h| h.borrow_mut().take()) else {
        return;
    };
    if hub.route != Route::X11 {
        return;
    }
    let held = hub
        .book
        .live(Selection::Clipboard)
        .into_iter()
        .find(|c| t.owns(SourceId(c.0)));
    let Some(copy) = held else {
        return;
    };
    let result = match hub.specs.get(&copy).and_then(|(_, keep)| *keep) {
        Some(wait) => HandOff::from(t.hand_off_clipboard(wait)),
        None => HandOff::NotHeld,
    };
    if matches!(result, HandOff::TimedOut | HandOff::Refused | HandOff::Gone) {
        diagnostic(&format!(
            "the clipboard manager didn't take the clipboard ({result:?}): it goes with the app"
        ));
    }
    LAST_HAND_OFF.with(|l| l.set(Some(result)));
}

pub(super) fn shutdown() -> Result<Closed, Error> {
    LAST_HAND_OFF.with(|l| l.set(None));
    let bound = Transfer::shutdown()?;
    // Without our hook (never attached), the hub may still be here.
    HUB.with(|h| h.borrow_mut().take());
    Ok(Closed {
        bound,
        hand_off: LAST_HAND_OFF.with(Cell::take),
    })
}

#[cfg(test)]
mod tests;
