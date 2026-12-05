// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::time::Duration;

use rune::{El, Tx};
use strata_components::collection::element::RowMarks;
use strata_components::contract::EntryId;
use strata_components::motion::{
    Dissolve, EffectId, Effects, Event, Flight, MotionLayer, dress_target,
};
use strata_components::progress_dock::IMMEDIATE_ITEMS;
use strata_core::model::{FileEntry, Location};
use strata_fs::services::OperationRequestId;

use crate::{
    App, shell, sidebar,
    slots::{Frame, Part, Place, Scope, Setup, TabKey},
};

mod capture;
mod ghost;
#[cfg(test)]
mod tests;

use crate::events::Change;
use capture::CapturedSource;
use ghost::{DissolveGhost, GhostCell};

type OpKey = (TabKey, OperationRequestId);

/// How long an outbound restore waits for an unmonitored folder refresh to insert restored rows.
const OUTBOUND_WAIT_SECS: f64 = 0.5;

enum PendingKind {
    Dissolve(CapturedSource),
    InboundFlight(CapturedSource),
    ReleaseFlight(CapturedSource),
    OutboundFlight { locations: Vec<Location> },
}

struct PendingAnimation {
    tab: TabKey,
    kind: PendingKind,
    pending_reads: usize,
    ready_to_play: bool,
}

impl PendingAnimation {
    fn captured_mut(&mut self) -> Option<&mut CapturedSource> {
        match &mut self.kind {
            PendingKind::Dissolve(src)
            | PendingKind::InboundFlight(src)
            | PendingKind::ReleaseFlight(src) => Some(src),
            PendingKind::OutboundFlight { .. } => None,
        }
    }

    fn defers_empty_at(&self, tab: TabKey, depth: Option<usize>) -> bool {
        self.tab == tab && matches!(&self.kind, PendingKind::Dissolve(src) if src.depth == depth)
    }

    fn has_captured_rects(&self) -> bool {
        matches!(
            self.kind,
            PendingKind::Dissolve(_)
                | PendingKind::InboundFlight(_)
                | PendingKind::ReleaseFlight(_)
        )
    }
}

struct ActiveDissolve {
    effect: EffectId,
    tab: TabKey,
    depth: Option<usize>,
    ghosts: HashMap<u64, DissolveGhost>,
}

struct AwaitingOutbound {
    tab: TabKey,
    locations: Vec<Location>,
    expires_at: f64,
}

/// Window-scoped host for permanent-delete dissolve and Trash flight overlays.
pub(crate) struct Motion {
    fx: Effects,
    pending: HashMap<OpKey, PendingAnimation>,
    next_token: u64,
    active_dissolve: Option<ActiveDissolve>,
    /// Restored rows kept hidden (`RowMarks::vanished`) until their outbound flight lands.
    vanished: Vec<(EffectId, TabKey, Vec<EntryId>)>,
    /// Outbound restore waiting briefly for an unmonitored folder refresh to list the rows.
    awaiting_outbound: Option<AwaitingOutbound>,
    /// Listing changes withheld while a dissolve is pending or playing, so other rows stay put.
    held: Vec<Held>,
}

struct Held {
    apply: ApplyChange,
    change: Change,
}

type ApplyChange = fn(&mut App, Change, &mut Tx) -> bool;

impl Motion {
    fn new() -> Self {
        Self {
            fx: Effects::new(),
            pending: HashMap::new(),
            next_token: 0,
            active_dissolve: None,
            vanished: Vec::new(),
            awaiting_outbound: None,
            held: Vec::new(),
        }
    }

    fn next_token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token
    }

    pub(in crate::motion) fn ghost(&self, token: u64) -> Option<&DissolveGhost> {
        self.active_dissolve
            .as_ref()
            .and_then(|active| active.ghosts.get(&token))
    }

    #[cfg(test)]
    pub(crate) fn is_playing(&self) -> bool {
        self.fx.playing()
    }

    #[cfg(test)]
    pub(crate) fn is_dissolving(&self) -> bool {
        self.fx.dissolving()
    }

    #[cfg(test)]
    pub(crate) fn pending_count(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub(crate) fn vanished_count(&self) -> usize {
        self.vanished.iter().map(|(_, _, ids)| ids.len()).sum()
    }
}

impl Part for Motion {
    const SCOPE: Scope = Scope::Window;
    const PLACE: Place<App> = Place::Ambient(build);

    fn new(_: &Setup<'_>) -> Self {
        Self::new()
    }

    fn tab_hidden(app: &mut App, _tx: &mut Tx) {
        settle_active(app);
        app.motion.awaiting_outbound = None;
    }

    fn switched(app: &mut App, _tx: &mut Tx) {
        settle_active(app);
        let tab = shell::tabs::shown_tab(app);
        app.motion
            .pending
            .retain(|&(owner, _), pending| owner != tab || !pending.has_captured_rects());
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        if !app.look.animations {
            let cleared = clear_when_disabled(app);
            return release_held(app, tx) | cleared;
        }
        let mut changed = false;
        let events = app.motion.fx.tick(clock, tx);
        for event in events {
            handle_event(app, event);
            changed = true;
        }
        changed |= poll_awaiting_outbound(app, clock, tx);
        changed | release_held(app, tx)
    }
}

/// Whether the shown tab's listing is frozen for a pending or playing dissolve.
fn holds_listing(app: &App) -> bool {
    let tab = shell::tabs::shown_tab(app);
    app.motion
        .active_dissolve
        .as_ref()
        .is_some_and(|active| active.tab == tab)
        || app
            .motion
            .pending
            .values()
            .any(|pending| pending.tab == tab && matches!(pending.kind, PendingKind::Dissolve(_)))
}

/// Applies a listing change, or withholds it while a dissolve keeps the rows where they were.
pub(crate) fn apply_or_hold(
    app: &mut App,
    change: Change,
    tx: &mut Tx,
    apply: ApplyChange,
) -> bool {
    let structural = matches!(
        change,
        Change::Reset
            | Change::Truncated { .. }
            | Change::Added(_)
            | Change::Relocated { .. }
            | Change::Moved { .. }
    );
    if !structural && holds_listing(app) {
        app.motion.held.push(Held { apply, change });
        return false;
    }
    let released = release_held(app, tx);
    apply(app, change, tx) | released
}

/// Replays the withheld changes, in order, once no dissolve holds the listing.
fn release_held(app: &mut App, tx: &mut Tx) -> bool {
    if app.motion.held.is_empty() || holds_listing(app) {
        return false;
    }
    for held in std::mem::take(&mut app.motion.held) {
        (held.apply)(app, held.change, tx);
    }
    true
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    if !app.motion.fx.playing() {
        return None;
    }
    let mut layer = MotionLayer::new(|app: &App| &app.motion.fx)
        .ghost(ghost::build)
        .bounds_of("kit-root");
    if let Some((w, h)) = app.window_size() {
        layer = layer.window_size([w as f32, h as f32]);
    }
    if let Some(el) = layer.build(app, &app.look, frame.cx) {
        frame.layer.push(strata_platform::dnd::pass_through(el));
    }
    None
}

/// Wraps the sidebar's Trash icon so inbound, outbound, and release flights can pulse it.
pub(crate) fn dress_trash_icon(app: &App, icon: El) -> El {
    let target = sidebar::trash_target();
    dress_target(&app.motion.fx, &target, icon)
}

/// Marks rows that are hidden while an outbound Trash restore icon flies onto them.
pub(crate) fn with_marks(app: &App, id: EntryId, mut marks: RowMarks) -> RowMarks {
    let tab = shell::tabs::shown_tab(app);
    if app
        .motion
        .vanished
        .iter()
        .any(|(_, owner, ids)| *owner == tab && ids.contains(&id))
    {
        marks.vanished = true;
    }
    marks
}

/// Whether `"This directory is empty"` should wait for a pending or active permanent-delete dissolve.
pub(crate) fn defers_empty_state(app: &App, depth: Option<usize>) -> bool {
    let tab = shell::tabs::shown_tab(app);
    if let Some(active) = &app.motion.active_dissolve
        && active.tab == tab
        && active.depth == depth
    {
        return true;
    }
    app.motion
        .pending
        .values()
        .any(|pending| pending.defers_empty_at(tab, depth))
}

/// Prepares an inbound flight to the sidebar Trash button for a Move to Trash operation.
pub(crate) fn prepare_trash_flight(
    app: &mut App,
    request_id: OperationRequestId,
    entries: &[FileEntry],
    tx: &mut Tx,
) {
    if !eligible(app, entries.len()) {
        return;
    }
    let Some(captured) = capture::capture_source(app, entries, true) else {
        return;
    };
    register_captured(app, request_id, PendingKind::InboundFlight(captured), tx);
}

/// Prepares a 560 ms fragment dissolve for a confirmed permanent deletion.
pub(crate) fn prepare_delete_dissolve(
    app: &mut App,
    request_id: OperationRequestId,
    entries: &[FileEntry],
    tx: &mut Tx,
) {
    if !eligible(app, entries.len()) {
        return;
    }
    let Some(captured) = capture::capture_source(app, entries, false) else {
        return;
    };
    register_captured(app, request_id, PendingKind::Dissolve(captured), tx);
}

/// Prepares a release burst (or outbound flight) for a confirmed manual Restore from Trash.
pub(crate) fn prepare_restore_flight(
    app: &mut App,
    request_id: OperationRequestId,
    entries: &[FileEntry],
    tx: &mut Tx,
) {
    if !eligible(app, entries.len()) {
        return;
    }
    if capture::all_in_trash(entries) {
        let Some(captured) = capture::capture_source(app, entries, true) else {
            return;
        };
        register_captured(app, request_id, PendingKind::ReleaseFlight(captured), tx);
        return;
    }
    let locations: Vec<Location> = entries.iter().map(|entry| entry.location.clone()).collect();
    register_outbound(app, request_id, locations);
}

/// Prepares a release burst (when viewing Trash) or outbound flight (in a folder) for Trash undo.
pub(crate) fn prepare_undo_trash_flight(
    app: &mut App,
    request_id: OperationRequestId,
    locations: &[Location],
    tx: &mut Tx,
) {
    if !eligible(app, locations.len()) {
        return;
    }
    if let Some(trash_entries) = capture::trash_entries_for_undo(app, locations) {
        if let Some(captured) = capture::capture_source(app, &trash_entries, true) {
            register_captured(app, request_id, PendingKind::ReleaseFlight(captured), tx);
        }
        return;
    }
    register_outbound(app, request_id, locations.to_vec());
}

/// Starts or discards a prepared animation when its delete/restore operation finishes.
/// Returns `true` when the view needs a rebuild (an effect started, an outbound wait armed,
/// or a pending dissolve's empty-state deferral was cleared).
pub(crate) fn on_removal_finished(
    app: &mut App,
    tab: TabKey,
    request_id: Option<OperationRequestId>,
    succeeded: bool,
    revealed: bool,
    tx: &mut Tx,
) -> bool {
    let Some(id) = request_id else {
        return false;
    };
    let key = (tab, id);
    let playable =
        succeeded && !revealed && tab == shell::tabs::shown_tab(app) && app.look.animations;
    if !playable {
        return discard_for_op(app, tab, Some(id));
    }
    if app
        .motion
        .pending
        .get(&key)
        .is_some_and(|pending| pending.pending_reads > 0)
    {
        if let Some(pending) = app.motion.pending.get_mut(&key) {
            pending.ready_to_play = true;
        }
        return false;
    }
    if let Some(pending) = app.motion.pending.remove(&key) {
        let was_dissolve = matches!(pending.kind, PendingKind::Dissolve(_));
        return play_pending(app, pending, tx) || was_dissolve;
    }
    false
}

/// Discards a prepared animation when its progress card/dialog reveals, or it fails or cancels.
/// Returns `true` when removing it cleared an active empty-state deferral on the shown tab.
pub(crate) fn discard_for_op(
    app: &mut App,
    tab: TabKey,
    request_id: Option<OperationRequestId>,
) -> bool {
    let Some(id) = request_id else {
        return false;
    };
    let removed = app.motion.pending.remove(&(tab, id));
    let shown = shell::tabs::shown_tab(app);
    removed.is_some_and(|pending| {
        pending.tab == shown && matches!(pending.kind, PendingKind::Dissolve(_))
    })
}

/// Drops all pending and active motion state owned by a closing tab.
pub(crate) fn on_tab_closed(app: &mut App, tab: TabKey) {
    app.motion.pending.retain(|&(owner, _), _| owner != tab);
    if app
        .motion
        .awaiting_outbound
        .as_ref()
        .is_some_and(|awaiting| awaiting.tab == tab)
    {
        app.motion.awaiting_outbound = None;
    }
    if app
        .motion
        .active_dissolve
        .as_ref()
        .is_some_and(|active| active.tab == tab)
    {
        settle_active(app);
    }
}

fn eligible(app: &App, count: usize) -> bool {
    app.look.animations && count > 0 && count < IMMEDIATE_ITEMS
}

fn register_outbound(app: &mut App, request_id: OperationRequestId, locations: Vec<Location>) {
    let tab = shell::tabs::shown_tab(app);
    app.motion.pending.insert(
        (tab, request_id),
        PendingAnimation {
            tab,
            kind: PendingKind::OutboundFlight { locations },
            pending_reads: 0,
            ready_to_play: false,
        },
    );
}

fn register_captured(
    app: &mut App,
    request_id: OperationRequestId,
    kind: PendingKind,
    tx: &mut Tx,
) {
    let tab = shell::tabs::shown_tab(app);
    let key = (tab, request_id);
    let (viewport_key, row_keys) = match &kind {
        PendingKind::Dissolve(src)
        | PendingKind::InboundFlight(src)
        | PendingKind::ReleaseFlight(src) => (
            src.viewport_key.clone(),
            src.rows
                .iter()
                .enumerate()
                .flat_map(|(r, row)| {
                    std::iter::once(((r, None), row.key.clone())).chain(
                        row.cells
                            .iter()
                            .enumerate()
                            .map(move |(c, cell)| ((r, Some(c)), cell.key.clone())),
                    )
                })
                .collect::<Vec<_>>(),
        ),
        PendingKind::OutboundFlight { .. } => return,
    };
    let pending_reads = 1 + row_keys.len();
    app.motion.pending.insert(
        key,
        PendingAnimation {
            tab,
            kind,
            pending_reads,
            ready_to_play: false,
        },
    );
    tx.read_layout(viewport_key, move |app: &mut App, rect, tx| {
        finish_read(app, key, None, rect, tx);
    });
    for (index, row_key) in row_keys {
        tx.read_layout(row_key, move |app: &mut App, rect, tx| {
            finish_read(app, key, Some(index), rect, tx);
        });
    }
}

fn finish_read(
    app: &mut App,
    key: OpKey,
    row_index: Option<(usize, Option<usize>)>,
    rect: Option<[f32; 4]>,
    tx: &mut Tx,
) {
    let Some(pending) = app.motion.pending.get_mut(&key) else {
        return;
    };
    if let Some(captured) = pending.captured_mut() {
        match row_index {
            None => captured.viewport_rect = rect,
            Some((index, cell)) => {
                if let Some(row) = captured.rows.get_mut(index) {
                    match cell {
                        None => row.rect = rect,
                        Some(c) => {
                            if let Some(cell) = row.cells.get_mut(c) {
                                cell.rect = rect;
                            }
                        }
                    }
                }
            }
        }
    }
    pending.pending_reads = pending.pending_reads.saturating_sub(1);
    if pending.pending_reads == 0
        && pending.ready_to_play
        && let Some(pending) = app.motion.pending.remove(&key)
    {
        let _ = play_pending(app, pending, tx);
    }
}

fn play_pending(app: &mut App, pending: PendingAnimation, tx: &mut Tx) -> bool {
    if !app.look.animations || pending.tab != shell::tabs::shown_tab(app) {
        return false;
    }
    match pending.kind {
        PendingKind::Dissolve(captured) => start_dissolve(app, pending.tab, captured, tx),
        PendingKind::InboundFlight(captured) => start_captured_flight(app, captured, false, tx),
        PendingKind::ReleaseFlight(captured) => start_captured_flight(app, captured, true, tx),
        PendingKind::OutboundFlight { locations } => {
            if !try_play_outbound(app, pending.tab, &locations, tx) {
                let expires_at = tx.clock() + OUTBOUND_WAIT_SECS;
                app.motion.awaiting_outbound = Some(AwaitingOutbound {
                    tab: pending.tab,
                    locations,
                    expires_at,
                });
                tx.wake_after(Duration::from_secs_f64(OUTBOUND_WAIT_SECS));
            }
            true
        }
    }
}

fn start_dissolve(app: &mut App, tab: TabKey, captured: CapturedSource, tx: &mut Tx) -> bool {
    let mut rects = Vec::new();
    let mut ghosts = HashMap::new();
    let mut hidden = Vec::new();
    for row in captured.rows {
        let Some(rect) = row.rect else {
            continue;
        };
        hidden.push(row.id);
        let token = app.motion.next_token();
        rects.push((rect, token));
        let cells = row
            .cells
            .into_iter()
            .filter_map(|cell| {
                let [x, _, w, _] = cell.rect?;
                Some(GhostCell {
                    x: x - rect[0],
                    width: w,
                    text: cell.text,
                })
            })
            .collect();
        ghosts.insert(
            token,
            DissolveGhost {
                name: row.name,
                icon: row.icon,
                tile: row.tile,
                height: rect[3],
                cells,
            },
        );
    }
    if rects.is_empty() {
        return false;
    }
    let mut dissolve = Dissolve::rects(rects);
    dissolve = match captured.viewport_rect {
        Some(clip) => dissolve.clip(clip),
        None => dissolve.within(captured.viewport_key),
    };
    if let Some(effect) = app.motion.fx.dissolve(dissolve, &app.look, tx) {
        app.motion.vanished.push((effect, tab, hidden));
        app.motion.active_dissolve = Some(ActiveDissolve {
            effect,
            tab,
            depth: captured.depth,
            ghosts,
        });
        return true;
    }
    false
}

fn start_captured_flight(
    app: &mut App,
    captured: CapturedSource,
    release: bool,
    tx: &mut Tx,
) -> bool {
    let look = &app.look;
    let legs: Vec<([f32; 4], &'static rune::Icon)> = captured
        .rows
        .iter()
        .filter_map(|row| Some((row.rect?, capture::resolve_icon(look, row.icon))))
        .collect();
    if legs.is_empty() {
        return false;
    }
    let target = sidebar::trash_target();
    let mut flight = if release {
        Flight::release_from_rects(target, legs)
    } else {
        Flight::into_target_from_rects(target, legs)
    }
    .target_in(sidebar::scroll_viewport());
    flight = match captured.viewport_rect {
        Some(clip) => flight.rows_clip(clip),
        None => flight.rows_in(captured.viewport_key),
    };
    app.motion.fx.fly(flight, &app.look, tx).is_some()
}

fn try_play_outbound(app: &mut App, tab: TabKey, locations: &[Location], tx: &mut Tx) -> bool {
    let Some(targets) = capture::resolve_outbound(app, locations, &app.look) else {
        return false;
    };
    let ids: Vec<EntryId> = targets.legs.iter().map(|leg| leg.id).collect();
    let legs = targets
        .legs
        .into_iter()
        .map(|leg| (leg.key, leg.icon))
        .collect::<Vec<_>>();
    let flight = Flight::out_of_target(sidebar::trash_target(), legs)
        .target_in(sidebar::scroll_viewport())
        .rows_in(targets.viewport);
    if let Some(effect) = app.motion.fx.fly(flight, &app.look, tx) {
        app.motion.vanished.push((effect, tab, ids));
    }
    true
}

fn poll_awaiting_outbound(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(awaiting) = app.motion.awaiting_outbound.as_ref() else {
        return false;
    };
    if awaiting.tab != shell::tabs::shown_tab(app) || clock >= awaiting.expires_at {
        app.motion.awaiting_outbound = None;
        return false;
    }
    let tab = awaiting.tab;
    let locations = awaiting.locations.clone();
    if try_play_outbound(app, tab, &locations, tx) {
        app.motion.awaiting_outbound = None;
        return true;
    }
    false
}

fn handle_event(app: &mut App, event: Event) {
    match event {
        Event::Launched(_) => {}
        Event::Landed(id) => {
            app.motion.vanished.retain(|(effect, _, _)| *effect != id);
        }
        Event::Done(id) => {
            app.motion.vanished.retain(|(effect, _, _)| *effect != id);
            if app
                .motion
                .active_dissolve
                .as_ref()
                .is_some_and(|active| active.effect == id)
            {
                app.motion.active_dissolve = None;
            }
        }
    }
}

fn settle_active(app: &mut App) {
    let events = app.motion.fx.settle();
    for event in events {
        handle_event(app, event);
    }
    app.motion.vanished.clear();
    app.motion.active_dissolve = None;
}

fn clear_when_disabled(app: &mut App) -> bool {
    let had_state = app.motion.fx.playing()
        || !app.motion.pending.is_empty()
        || !app.motion.vanished.is_empty()
        || app.motion.active_dissolve.is_some()
        || app.motion.awaiting_outbound.is_some();
    if !had_state {
        return false;
    }
    settle_active(app);
    app.motion.pending.clear();
    app.motion.awaiting_outbound = None;
    true
}
