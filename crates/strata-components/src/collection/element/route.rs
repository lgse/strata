// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Drag, KeyEvent, KeyPlatform, Mods, Phase, PointerButton, PointerEvent, Tx};

use super::lines::{GroupedRows, LineMap};
use super::seam::{
    Ctx, Effect, Flow, Hit, Intent, KeyInput, PointerInput, PointerPhase, Region, default_pointer,
};
use super::state::ReloadRestStage;
use super::{Config, keys};
use crate::collection::selection::{Changed, Position};
use crate::contract::{CollectionGeometry, EntrySource, Point, Rect};

/// Where an input came from, for what the element does after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Source {
    /// A pointer input; for a move, its content point, which a marquee begun by it hears.
    Pointer(Option<Point>),
    Key,
    Tick,
}

pub(super) fn line_map<S: 'static>(cfg: &Config<S>, s: &S) -> LineMap {
    let (src, st) = (cfg.get)(s);
    LineMap::new(st.per_line.get(), Some(&st.groups), src.len())
}

/// Where `s`'s entries sit, mounted or not: the grouped rows, or the lines' own geometry.
pub(super) fn geometry<S: 'static>(cfg: &Config<S>, s: &S) -> Box<dyn CollectionGeometry> {
    let row_height = cfg.row_height_of(s);
    let (src, st) = (cfg.get)(s);
    match line_map(cfg, s) {
        LineMap::Grouped(groups) => Box::new(
            GroupedRows::new(groups, row_height, st.viewport.w)
                .inset_y(cfg.row_gap_y)
                .viewport_height(st.viewport.h),
        ),
        LineMap::Packed(1) if cfg.row_gap_y > 0.0 || cfg.top_pad > 0.0 => Box::new(
            crate::contract::UniformRows::new(src.len(), row_height, st.viewport.w)
                .top(cfg.top_pad)
                .inset_y(cfg.row_gap_y)
                .viewport_height(st.viewport.h),
        ),
        LineMap::Packed(_) => {
            cfg.lines
                .geometry(src.len(), row_height, st.viewport.w, st.viewport.h)
        }
    }
}

fn in_stuck_header<S: 'static>(cfg: &Config<S>, s: &S, p: Point) -> bool {
    let st = (cfg.get)(s).1;
    let offset = st.scroll.get();
    let h = cfg.row_height_of(s);
    let map = line_map(cfg, s);
    let Some(shown) = st.stuck_shown.get() else {
        return false;
    };
    let dy = map.stuck_shift(offset, h, shown);
    p.y >= offset + dy.max(0.0) && p.y < offset + dy + h
}

/// Whether the window point of a drag is under the stuck group header.
pub(super) fn under_stuck_header<S: 'static>(cfg: &Config<S>, s: &S, e: PointerEvent) -> bool {
    let p = (cfg.get)(s)
        .1
        .content_point(Point::new(e.window_x, e.window_y));
    in_stuck_header(cfg, s, p)
}

pub(super) fn dispatch<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    tx: &mut Tx,
    from: Source,
    f: impl FnOnce(&mut super::Controllers, &mut Ctx<'_>) -> Flow,
) -> (Flow, bool) {
    let now = tx.clock();
    let animations = (cfg.look)(s).animations;
    let geometry = geometry(cfg, s);
    let (src, st) = (cfg.get_mut)(s);
    let visible = st.visible_content();
    let origin = Point::new(st.viewport.x, st.viewport.y);
    let before = st.selection.cursor();
    let super::CollectionState {
        selection,
        controllers,
        ..
    } = &mut *st;
    let mut cx = Ctx::new(src, &*geometry, visible, now, selection)
        .read_only_mode(cfg.read_only)
        .with_animations(animations)
        .window_origin(origin)
        .with_settings(cfg.settings.clone());
    let flow = f(controllers, &mut cx);
    let (changed, effects, repaint) = cx.finish();
    let moved = before != st.selection.cursor();
    let mode_was = (st.keyboard, st.hover_live);
    let key_suppresses = from == Source::Key && flow == Flow::Handled;
    if key_suppresses {
        st.hover_live = false;
    }
    let mode = effects.iter().fold(mode_was, |mode, e| match e {
        Effect::KeyboardMode(on) => (*on, !*on),
        _ => mode,
    });
    let mode = if key_suppresses {
        (mode.0, false)
    } else {
        mode
    };
    let shows = changed.any()
        || repaint
        || mode != mode_was
        || effects
            .iter()
            .any(|e| matches!(e, Effect::BeginMarquee { .. } | Effect::Intent(_)));
    after(cfg, s, tx, from, changed, moved, effects);
    (flow, shows)
}

/// What the element does once a controller handled an input.
fn after<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    tx: &mut Tx,
    from: Source,
    changed: Changed,
    moved: bool,
    effects: Vec<Effect>,
) {
    let instant = from == Source::Key && moved && {
        let st = (cfg.get_mut)(s).1;
        st.controllers
            .marquee
            .as_mut()
            .is_some_and(|m| m.yield_scroll())
    };
    let reveal = |s: &mut S, index: usize, tx: &mut Tx| {
        let (src, st) = (cfg.get_mut)(s);
        if instant {
            st.reveal_instant(&cfg.key, src, index, tx);
        } else {
            st.reveal(&cfg.key, src, index, tx);
        }
    };
    let mut intents = Vec::new();
    let mut revealed = false;
    let mut mode_set = false;
    for effect in effects {
        match effect {
            Effect::Reveal(index) => {
                reveal(s, index, tx);
                revealed = true;
            }
            Effect::BeginMarquee { at, mods } => {
                // A band begun by a move also takes that move, so it doesn't lag one behind.
                let then = match from {
                    Source::Pointer(moved_to) => moved_to,
                    _ => None,
                };
                begin_marquee(cfg, s, tx, at, mods, then);
            }
            Effect::ScrollTo { y, glide } => {
                let key = keys::viewport_path(&cfg.key);
                if glide {
                    tx.scroll_to(key, 0.0, y);
                } else {
                    tx.scroll_to_instant(key, 0.0, y);
                }
            }
            Effect::Glide { y, spring } => {
                tx.scroll_to_with(keys::viewport_path(&cfg.key), 0.0, y, spring);
            }
            Effect::StopScroll => tx.stop_scroll(keys::viewport_path(&cfg.key)),
            Effect::KeyboardMode(on) => {
                let st = (cfg.get_mut)(s).1;
                st.keyboard = on;
                st.hover_live = !on;
                mode_set = true;
            }
            Effect::WakeAfter(d) => tx.wake_after(d),
            Effect::Intent(intent) => intents.push(intent),
        }
    }
    let key_move = from == Source::Key && moved;
    if key_move && !mode_set {
        let st = (cfg.get_mut)(s).1;
        st.keyboard = true;
        st.hover_live = false;
    }
    let unrevealed_move = moved && !revealed;
    if unrevealed_move && !matches!(from, Source::Pointer(_)) {
        let index = {
            let (src, st) = (cfg.get)(s);
            st.selection.cursor_index(src)
        };
        if let Some(index) = index {
            reveal(s, index, tx);
        }
    }
    let (menus, intents): (Vec<_>, Vec<_>) = intents.into_iter().partition(opens_menu);
    deliver(cfg, s, tx, menus);
    // The status line reads a band's count once its gesture ends, not at every step.
    {
        let (src, st) = (cfg.get_mut)(s);
        let banding = st.controllers.marquee.as_ref().is_some_and(|m| m.active());
        if !banding {
            st.note_selection(src);
        }
    }
    if changed.cursor
        && let Some(f) = &cfg.on_cursor
    {
        let cursor = (cfg.get)(s).1.selection.cursor();
        f(s, cursor, tx);
    }
    if changed.selection
        && let Some(f) = &cfg.on_selection
    {
        f(s, tx);
    }
    deliver(cfg, s, tx, intents);
}

/// A context menu is handed over before the selection its press made, so the host can tell the
/// menu's target from a pick to follow.
fn opens_menu(intent: &Intent) -> bool {
    matches!(intent, Intent::ContextMenu { .. })
}

fn deliver<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, tx: &mut Tx, intents: Vec<Intent>) {
    if let Some(f) = &cfg.on_intent {
        for intent in intents {
            f(s, intent, tx);
        }
    }
}

pub(super) fn begin_marquee<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    tx: &mut Tx,
    at: Point,
    mods: Mods,
    then: Option<Point>,
) {
    let has = (cfg.get)(s).1.controllers.marquee.is_some();
    if !has {
        return;
    }
    dispatch(cfg, s, tx, Source::Pointer(None), |c, cx| {
        if let Some(m) = c.marquee.as_mut() {
            m.begin(at, mods, cx);
            if let Some(p) = then {
                m.moved(p, cx);
            }
        }
        Flow::Handled
    });
}

fn hit<S: 'static>(cfg: &Rc<Config<S>>, s: &S, p: Point, press: Option<Hit>) -> Hit {
    let src = (cfg.get)(s).0;
    let geometry = geometry(cfg, s);
    // A vanished row (`RowMarks::vanished`) takes no input: a press there is on empty space.
    let vanished = |i: usize| {
        cfg.marks
            .as_ref()
            .is_some_and(|f| f(s, src.id_at(i)).vanished)
    };
    let index = geometry
        .index_at(p)
        .filter(|&i| !in_stuck_header(cfg, s, p) && !vanished(i));
    let Some(index) = index else {
        return Hit {
            index: None,
            region: Region::Gutter,
        };
    };
    let region = match press {
        Some(press) if press.index == Some(index) => press.region,
        Some(_) => Region::Gutter,
        None => {
            let rect = geometry.rect_of(index);
            let local = Point::new(p.x - rect.x, p.y - rect.y);
            match &cfg.regions {
                Some(f) => f(s, index, local),
                None => default_region(cfg, s, src, index, local),
            }
        }
    };
    Hit {
        index: Some(index),
        region,
    }
}

fn default_region<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &S,
    src: &dyn EntrySource,
    index: usize,
    local: Point,
) -> Region {
    let look = (cfg.look)(s);
    let entry = src.entry(index);
    let (label_w, _) = rune::text::measure(entry.shown_name(), &[], look.kit.ty.ui_compact, None);
    let left = strata_kit::slots::collection::row_inset(look) + look.space.xs;
    let name = left + look.icon_size.md + look.space.sm;
    if local.x >= name && local.x < name + label_w {
        Region::Name
    } else if local.x >= left && local.x < name {
        Region::Content
    } else {
        Region::Gutter
    }
}

/// Handles assistive-technology actions (such as AT-SPI / AccessKit `Action::Click`) bubbled
/// from composite option/row descendants that intentionally carry no per-row pointer handlers.
pub(super) fn on_a11y_action<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    key: &str,
    action: rune::accesskit::Action,
    tx: &mut Tx,
) -> bool {
    if action != rune::accesskit::Action::Click {
        return false;
    }
    let Some(id) = keys::parse_row_key(key) else {
        return false;
    };
    let index = {
        let (src, _) = (cfg.get)(s);
        src.index_of(id)
    };
    let Some(index) = index else {
        return false;
    };
    let (point, window) = {
        let g = geometry(cfg, s);
        let r = g.rect_of(index);
        let point = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        let st = (cfg.get)(s).1;
        let window = Point::new(
            st.viewport.x + point.x,
            st.viewport.y + point.y - st.scroll.get(),
        );
        (point, window)
    };
    let base = PointerInput {
        phase: PointerPhase::Down,
        button: PointerButton::Primary,
        point,
        window,
        travel: Point::new(0.0, 0.0),
        hit: Hit {
            index: Some(index),
            region: Region::Content,
        },
        mods: Mods::default(),
        clicks: 1,
        cancelled: false,
        now: tx.clock(),
    };
    let _ = route_pointer(cfg, s, tx, &base);
    let up = PointerInput {
        phase: PointerPhase::Up,
        ..base
    };
    let _ = route_pointer(cfg, s, tx, &up);
    if !cfg.keys_by_host {
        tx.focus(&*cfg.key, true);
    }
    true
}

/// `on_drag` on the container.
pub(super) fn on_drag<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, d: &mut Drag, tx: &mut Tx) {
    // A host's system drag owns the phases after it starts (`Collection::on_drag_phase`).
    let taken = cfg
        .on_drag_phase
        .as_ref()
        .is_some_and(|f| f(s, d, &cfg.key, tx));
    if taken && d.phase != Phase::Up {
        tx.live_only();
        return;
    }
    let [wx, wy] = d.window_point();
    let window = Point::new(wx, wy);
    let phase = match d.phase {
        Phase::Down => PointerPhase::Down,
        Phase::Move => PointerPhase::Move,
        Phase::Up => PointerPhase::Up,
    };
    if phase == PointerPhase::Up && cfg.rest.is_some() {
        (cfg.get_mut)(s).1.hold_rest();
    }
    let st = (cfg.get)(s).1;
    let press = st.gesture;
    let on_header = phase == PointerPhase::Down
        && tx.button() == PointerButton::Primary
        && !st.viewport.contains(window)
        && st.header.get().contains(window);
    match phase {
        PointerPhase::Down if !st.viewport.contains(window) && !on_header => {
            let st = (cfg.get_mut)(s).1;
            st.gesture = None;
            st.clear_touch_gesture();
            tx.live_only();
            return;
        }
        PointerPhase::Move | PointerPhase::Up if press.is_none() => {
            tx.live_only();
            return;
        }
        _ => {}
    }
    let point = if on_header {
        Point::new(window.x - st.viewport.x, st.scroll.get())
    } else {
        st.content_point(window)
    };
    let hover_was_live = st.hover_live;
    let hit = if on_header {
        Hit {
            index: None,
            region: Region::Gutter,
        }
    } else {
        hit(
            cfg,
            s,
            point,
            (phase == PointerPhase::Move).then_some(press).flatten(),
        )
    };
    {
        let st = (cfg.get_mut)(s).1;
        match phase {
            PointerPhase::Down => {
                st.clear_pending_restore(tx);
                st.keyboard = false;
                st.gesture = Some(hit);
            }
            PointerPhase::Up => {
                st.gesture = None;
            }
            PointerPhase::Move => {}
        }
        st.hover_live = true;
    }
    let input = PointerInput {
        phase,
        button: tx.button(),
        point,
        window,
        travel: Point::new(d.dx, d.dy),
        hit,
        mods: tx.mods(),
        clicks: d.clicks,
        // A release the system drag took ends the press as a cancelled one.
        cancelled: d.cancelled() || taken,
        now: tx.clock(),
    };
    if let Some(shows) = handle_deferred_touch(cfg, s, tx, d, &input) {
        if phase == PointerPhase::Move && !shows && hover_was_live {
            tx.live_only();
        }
        return;
    }
    if phase == PointerPhase::Down
        && let Some(f) = &cfg.on_press
    {
        f(s, &input, tx);
    }
    let Some(released) = handle_deferred_header(cfg, s, tx, (&input, on_header)) else {
        return;
    };
    let shows = route_pointer(cfg, s, tx, &input) || released;
    if phase == PointerPhase::Move && !shows && hover_was_live {
        tx.live_only();
    }
}

/// Touch primary: tap selects; any travel past Rune's touch slop scrolls and never selects.
///
/// Rune's `on_drag` would otherwise claim the finger and race selection against pan. Vertical
/// leading swipes still yield to the viewport via `touch_drag_axis` (cancelled `Up`, no `Move`);
/// when Rune delivers `Move` instead, this pans the listing by finger travel without routing a
/// press into the pointer machine. Moves inside the slop stay a tap candidate.
///
/// Returns `Some(shows)` when handled as touch, `None` for the mouse / already-claimed path.
fn handle_deferred_touch<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    tx: &mut Tx,
    d: &Drag,
    input: &PointerInput,
) -> Option<bool> {
    if !d.touch() || input.button != PointerButton::Primary {
        (cfg.get_mut)(s).1.clear_touch_gesture();
        return None;
    }
    match input.phase {
        PointerPhase::Down => {
            let st = (cfg.get_mut)(s).1;
            st.touch_pending = Some(*input);
            st.touch_pan_from = Some(st.scroll.get());
            st.touch_scrolling = false;
            tx.live_only();
            Some(false)
        }
        PointerPhase::Move => {
            let past_slop = input.travel.x.hypot(input.travel.y) > TOUCH_SLOP;
            let start_pan = {
                let st = (cfg.get_mut)(s).1;
                if st.touch_pending.is_none() && !st.touch_scrolling {
                    return None;
                }
                if !past_slop && !st.touch_scrolling {
                    false
                } else {
                    let _ = st.touch_pending.take();
                    st.touch_scrolling = true;
                    true
                }
            };
            if !start_pan {
                tx.live_only();
                return Some(false);
            }
            pan_touch(cfg, s, tx, input.travel.y);
            Some(false)
        }
        PointerPhase::Up => {
            let (scrolling, pending) = {
                let st = (cfg.get_mut)(s).1;
                let scrolling = st.touch_scrolling;
                let pending = st.touch_pending.take();
                st.clear_touch_gesture();
                (scrolling, pending)
            };
            if scrolling {
                if !input.cancelled {
                    fling_touch(cfg, s, tx, d);
                }
                tx.live_only();
                return Some(false);
            }
            let Some(down) = pending else {
                tx.live_only();
                return Some(false);
            };
            if input.cancelled {
                tx.live_only();
                return Some(false);
            }
            deliver_press(cfg, s, tx, &down);
            Some(route_pointer(cfg, s, tx, input))
        }
    }
}

/// Matches Rune's touch machine: travel within this radius is still a tap.
const TOUCH_SLOP: f32 = 8.0;

fn pan_touch<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, tx: &mut Tx, travel_y: f32) {
    let st = (cfg.get)(s).1;
    let from = st.touch_pan_from.unwrap_or_else(|| st.scroll.get());
    let y = (from - travel_y).max(0.0);
    tx.scroll_to_instant(keys::viewport_path(&cfg.key), 0.0, y);
}

fn fling_touch<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, tx: &mut Tx, d: &Drag) {
    let [_, vy] = d.velocity();
    if vy.abs() < 80.0 {
        return;
    }
    let y = ((cfg.get)(s).1.scroll.get() - vy * 0.22).max(0.0);
    tx.scroll_to_with_hand(
        keys::viewport_path(&cfg.key),
        0.0,
        y,
        rune::tok::motion::GLIDE,
    );
}

fn deliver_press<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, tx: &mut Tx, down: &PointerInput) {
    if let Some(f) = &cfg.on_press {
        f(s, down, tx);
    }
    let _ = route_pointer(cfg, s, tx, down);
}

/// Holds a header press back until it crosses `header_defer` or releases (`None` ends `on_drag`).
fn handle_deferred_header<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    tx: &mut Tx,
    (input, on_header): (&PointerInput, bool),
) -> Option<bool> {
    let Some(threshold) = cfg.header_defer else {
        if on_header && !cfg.keys_by_host {
            tx.focus(&*cfg.key, false);
        }
        return Some(false);
    };
    let st = (cfg.get_mut)(s).1;
    match input.phase {
        PointerPhase::Down if on_header => {
            st.deferred = Some(*input);
            tx.live_only();
            None
        }
        PointerPhase::Down => {
            st.deferred = None;
            Some(false)
        }
        PointerPhase::Move if st.deferred.is_some() => {
            if !is_past_threshold(input, threshold) || input.cancelled {
                tx.live_only();
                return None;
            }
            let down = st.deferred.take().expect("checked");
            if !cfg.keys_by_host {
                tx.focus(&*cfg.key, false);
            }
            Some(route_pointer(cfg, s, tx, &down))
        }
        PointerPhase::Up if st.deferred.is_some() => {
            let down = st.deferred.take().expect("checked");
            finish_deferred_click(cfg, s, tx, (&down, input.cancelled));
            None
        }
        _ => Some(false),
    }
}

fn is_past_threshold(input: &PointerInput, threshold: f32) -> bool {
    input.travel.x.abs() > threshold || input.travel.y.abs() > threshold
}

fn finish_deferred_click<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    tx: &mut Tx,
    (down, cancelled): (&PointerInput, bool),
) {
    if !cancelled && let Some(f) = &cfg.on_header_click {
        f(s, down, tx);
    } else {
        tx.live_only();
    }
}

/// `on_secondary_press_local` on the container.
pub(super) fn on_secondary<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    e: PointerEvent,
    tx: &mut Tx,
) {
    let window = Point::new(e.window_x, e.window_y);
    let st = (cfg.get)(s).1;
    if !st.viewport.contains(window) {
        tx.live_only();
        return;
    }
    let point = st.content_point(window);
    (cfg.get_mut)(s).1.clear_pending_restore(tx);
    let input = PointerInput {
        phase: PointerPhase::Down,
        button: PointerButton::Secondary,
        point,
        window,
        travel: Point::default(),
        hit: hit(cfg, s, point, None),
        mods: tx.mods(),
        clicks: 1,
        cancelled: false,
        now: tx.clock(),
    };
    if let Some(f) = &cfg.on_press {
        f(s, &input, tx);
    }
    route_pointer(cfg, s, tx, &input);
}

fn route_pointer<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    tx: &mut Tx,
    input: &PointerInput,
) -> bool {
    let input = *input;
    let moved_to = (input.phase == PointerPhase::Move).then_some(input.point);
    let (_, shows) = dispatch(cfg, s, tx, Source::Pointer(moved_to), move |c, cx| {
        if let Some(k) = c.keyboard.as_mut() {
            k.pointer_seen(&input);
        }
        if let Some(m) = c.marquee.as_mut()
            && m.active()
        {
            match input.phase {
                PointerPhase::Move => m.moved(input.point, cx),
                PointerPhase::Up if input.cancelled => {
                    m.cancel(cx);
                }
                PointerPhase::Up => m.end(cx),
                PointerPhase::Down => {}
            }
            if input.phase != PointerPhase::Down {
                return Flow::Handled;
            }
        }
        match c.pointer.as_mut() {
            Some(p) => p.pointer(&input, cx),
            None => default_pointer(&input, cx),
        }
    });
    shows
}

/// Who took a key the collection was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyTaken {
    /// Nobody: the key goes on.
    No,
    ByHost,
    ByController,
}

/// `on_focus_change` on a self-focusable container.
pub(super) fn on_focus_change<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    focused: bool,
    tx: &mut Tx,
) {
    let st = (cfg.get_mut)(s).1;
    if st.focused == focused {
        tx.live_only();
    } else {
        st.focused = focused;
    }
}

/// `on_key` on the container: the host's hook, then the controllers.
pub(super) fn on_key<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    event: &KeyEvent,
    tx: &mut Tx,
) -> KeyTaken {
    if let Some(before) = &cfg.before_keys
        && before(s, event, tx)
    {
        (cfg.get_mut)(s).1.suppress_hover();
        return KeyTaken::ByHost;
    }
    let keys = tx.clone();
    let waiting = (cfg.get)(s).1.pending.clone();
    let input = KeyInput {
        event,
        physical: tx.physical_key(),
        base: tx.key_base(),
        repeat: tx.key_repeat(),
        platform: KeyPlatform::current(),
        now: tx.clock(),
        tx: Some(&keys),
    };
    let (flow, _) = dispatch(cfg, s, tx, Source::Key, |c, cx| {
        if let Some(p) = c.pointer.as_mut() {
            p.key_seen(&input);
        }
        if event.key == rune::Key::Escape
            && let Some(m) = c.marquee.as_mut()
            && m.cancel(cx)
        {
            return Flow::Handled;
        }
        match c.keyboard.as_mut() {
            Some(k) => k.key(&input, cx),
            None => Flow::Pass,
        }
    });
    if flow == Flow::Handled {
        drop_waiting_restore(cfg, s, waiting, tx);
        KeyTaken::ByController
    } else {
        KeyTaken::No
    }
}

fn drop_waiting_restore<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    waiting: Option<Position>,
    tx: &mut Tx,
) {
    let st = (cfg.get_mut)(s).1;
    if waiting.is_some() && st.pending == waiting {
        st.clear_pending_restore(tx);
    }
}

fn entry_at_window<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &S,
    window: Point,
) -> Option<crate::contract::EntryId> {
    let (src, st) = (cfg.get)(s);
    if !st.viewport.contains(window) {
        return None;
    }
    geometry(cfg, s)
        .index_at(st.content_point(window))
        .filter(|&i| i < src.len())
        .map(|i| src.id_at(i))
}

fn report_rest<S: 'static>(
    cfg: &Rc<Config<S>>,
    rest: &super::Rest<S>,
    s: &mut S,
    id: crate::contract::EntryId,
    inside: bool,
    index: Option<usize>,
    tx: &mut Tx,
) {
    let st = (cfg.get)(s).1;
    let row = index.map_or_else(Rect::default, |i| {
        st.content_to_window(geometry(cfg, s).rect_of(i))
    });
    let report = super::RestReport {
        collection: cfg.key.clone(),
        id,
        inside,
        row,
        viewport: st.viewport(),
    };
    (rest.report)(s, report, tx);
}

fn hold_reload_prune<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    id: crate::contract::EntryId,
    tx: &mut Tx,
) -> bool {
    let st = (cfg.get_mut)(s).1;
    if st.rest_reload_pruned.get() != Some(id) {
        return false;
    }
    st.rest_reload_pruned.set(None);
    if st.rest_pointer.is_none() {
        return false;
    }
    st.rest_reload_held = Some(id);
    st.rest_reload_stage.set(ReloadRestStage::Waiting);
    if st.pending.is_none() {
        tx.wake_after(std::time::Duration::ZERO);
    } else {
        tx.live_only();
    }
    true
}

pub(super) fn on_rest<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    id: crate::contract::EntryId,
    inside: bool,
    tx: &mut Tx,
) {
    let Some(rest) = &cfg.rest else {
        tx.live_only();
        return;
    };
    if inside {
        let st = (cfg.get_mut)(s).1;
        if st.rest_reload_held == Some(id) {
            st.rest_reload_held = None;
            st.rest_moved_in_pending = false;
            st.rest_reload_stage.set(ReloadRestStage::Waiting);
            st.rest_under = Some(id);
            if st.hover_live {
                st.rest_entered = Some(id);
            }
            // Return without `tx.live_only()` so the row memo drops its zero-delay reload
            // override, and without re-emitting a duplicate enter report for the open rest.
            return;
        }
    } else if hold_reload_prune(cfg, s, id, tx) {
        return;
    }
    let (src, st) = (cfg.get)(s);
    if inside && (!st.hover_live || st.rest_entered != Some(id)) {
        tx.live_only();
        return;
    }
    let index = src.index_of(id);
    if inside && index.is_none() {
        tx.live_only();
        return;
    }
    report_rest(cfg, rest, s, id, inside, index, tx);
}

pub(super) fn dropped_on_row<S: 'static>(cfg: &Config<S>, s: &mut S, id: crate::contract::EntryId) {
    if cfg.rest.is_some() {
        let st = (cfg.get_mut)(s).1;
        st.rest_under = Some(id);
        st.rest_entered = None;
    }
}

pub(super) fn on_hover<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, inside: bool, tx: &mut Tx) {
    if !inside {
        let held = {
            let st = (cfg.get_mut)(s).1;
            st.rest_under = None;
            st.rest_pointer = None;
            st.rest_moved_in_pending = false;
            st.rest_reload_pruned.set(None);
            st.rest_reload_stage.set(ReloadRestStage::Waiting);
            st.rest_reload_held.take()
        };
        if let (Some(id), Some(rest)) = (held, &cfg.rest) {
            let index = (cfg.get)(s).0.index_of(id);
            report_rest(cfg, rest, s, id, false, index, tx);
            return;
        }
    }
    tx.live_only();
}

fn update_rest_pointer<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    window: Point,
) -> Option<crate::contract::EntryId> {
    cfg.rest.as_ref()?;
    let (in_viewport, pending) = {
        let st = (cfg.get)(s).1;
        (st.viewport.contains(window), st.pending.is_some())
    };
    if !in_viewport {
        let st = (cfg.get_mut)(s).1;
        st.rest_pointer = None;
        st.rest_under = None;
        st.rest_entered = None;
        st.rest_moved_in_pending = false;
        st.rest_reload_pruned.set(None);
        st.rest_reload_stage.set(ReloadRestStage::Waiting);
        return st.rest_reload_held.take();
    }
    let under = entry_at_window(cfg, s, window);
    let st = (cfg.get_mut)(s).1;
    st.rest_pointer = Some(window);
    if pending {
        st.rest_moved_in_pending = true;
        return None;
    }
    if under != st.rest_under {
        st.rest_under = under;
        st.rest_entered = under;
    }
    if st.rest_reload_held.is_some_and(|id| under != Some(id)) {
        st.rest_reload_stage.set(ReloadRestStage::Waiting);
        return st.rest_reload_held.take();
    }
    None
}

pub(super) fn on_pointer_move<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    p: rune::PointerEvent,
    tx: &mut Tx,
) {
    let left_held = update_rest_pointer(cfg, s, Point::new(p.window_x, p.window_y));
    if let (Some(id), Some(rest)) = (left_held, &cfg.rest) {
        let index = (cfg.get)(s).0.index_of(id);
        report_rest(cfg, rest, s, id, false, index, tx);
    }
    let st = (cfg.get_mut)(s).1;
    if st.hover_live {
        if left_held.is_none() {
            tx.live_only();
        }
    } else {
        st.hover_live = true;
    }
}

pub(super) fn on_layout<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, r: [f32; 4], tx: &mut Tx) {
    let per = cfg.lines.per_line(r[2]).max(1);
    let row_height = cfg.row_height_of(s);
    let (src, st) = (cfg.get_mut)(s);
    st.viewport = Rect::from(r);
    st.row_height = row_height;
    st.top_pad = cfg.top_pad;
    let viewport = st.viewport;
    if r[2] <= 0.0 {
        let changed = cfg
            .rest
            .as_ref()
            .and_then(|r| r.on_viewport.as_ref())
            .is_some_and(|on_viewport| on_viewport(s, viewport, tx));
        if !changed {
            tx.live_only();
        }
        return;
    }
    let mut changed = if st.laid_out {
        st.reflow_to(&cfg.key, src, per, tx)
    } else {
        st.laid_out = true;
        let changed = per != st.per_line.get();
        st.per_line.set(per);
        changed
    };
    // A reveal asked for while the viewport had no width, keyed by the lines as they are now.
    if let Some(id) = st.reveal_after_layout.take()
        && let Some(index) = src.index_of(id)
    {
        st.reveal(&cfg.key, src, index, tx);
    }
    if let Some(bar) = cfg.vertical_bar {
        let map = line_map(cfg, s);
        let lines = map.count((cfg.get)(s).0.len());
        let content_h = lines as f32 * row_height + map.top_pad(cfg.top_pad);
        let shown = super::vertical_bar_shown(content_h, viewport.h, bar);
        changed |= (cfg.get)(s).1.v_bar_shown.replace(shown) != shown;
    }
    if let Some(on_viewport) = cfg.rest.as_ref().and_then(|r| r.on_viewport.as_ref()) {
        changed |= on_viewport(s, viewport, tx);
    }
    let st = (cfg.get)(s).1;
    if st.pending.is_none() && (st.rest_reload_held.is_some() || st.rest_moved_in_pending) {
        tx.wake_after(std::time::Duration::ZERO);
    } else if !changed {
        tx.live_only();
    }
}

pub(super) fn on_visible<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    lines: std::ops::Range<usize>,
    map: &LineMap,
    shown: Option<usize>,
) -> bool {
    let restick = map.groups().is_some() && map.group_at_line(lines.start) != shown;
    (cfg.get)(s).1.top_line.set(Some(lines.start));
    let (src, st) = (cfg.get_mut)(s);
    let range = map.entries_in(lines, src.len());
    st.visible = range.clone();
    let mut reload_cancelled = false;
    if st.pending.is_some() && (st.scroll.get() - st.pending_offset).abs() > 0.5 {
        st.pending = None;
        st.rest_reload_stage.set(ReloadRestStage::Waiting);
        reload_cancelled = st.rest_reload_held.is_some() || st.rest_moved_in_pending;
    }
    let rest = match cfg.rest.as_ref().and_then(|r| {
        let f = r.view.as_ref()?;
        Some((r.view_active.as_ref(), f))
    }) {
        Some((active, f)) if active.is_none_or(|check| check(s)) => {
            let src = (cfg.get)(s).0;
            let visible = range.clone().map(|i| src.id_at(i)).collect();
            let view = super::RestView {
                collection: cfg.key.clone(),
                visible,
            };
            f(s, view)
        }
        _ => false,
    };
    let host = match &cfg.on_visible {
        Some(f) => f(s, range),
        None => false,
    };
    host || restick || rest || reload_cancelled
}

/// Strictly longer than Rune's `scroll_nudge::NUDGE_HOLD` (`2.0 / 60.0` ≈ 33.33 ms) so a
/// scrolled reload's `scroll_to_instant` finishes holding hover before any deferred rest leave
/// flushes, while still finishing well inside `REENTER` (100 ms).
const RELOAD_REENTER_GRACE: f64 = 0.045;

fn advance_reload_stage<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    stage: ReloadRestStage,
    held: Option<crate::contract::EntryId>,
    tx: &mut Tx,
) -> Option<bool> {
    match stage {
        ReloadRestStage::Waiting => {
            (cfg.get)(s)
                .1
                .rest_reload_stage
                .set(ReloadRestStage::WaitingForBuild);
            tx.wake_after(std::time::Duration::ZERO);
            Some(true)
        }
        ReloadRestStage::WaitingForBuild => Some(false),
        ReloadRestStage::Built { until } if held.is_some() => {
            let now = tx.clock();
            let due = until.unwrap_or(now + RELOAD_REENTER_GRACE);
            if now + 1e-6 < due {
                (cfg.get)(s)
                    .1
                    .rest_reload_stage
                    .set(ReloadRestStage::Built { until: Some(due) });
                tx.wake_after(std::time::Duration::from_secs_f64((due - now).max(0.0)));
                return Some(false);
            }
            (cfg.get)(s)
                .1
                .rest_reload_stage
                .set(ReloadRestStage::ReadyToFlush);
            tx.wake_after(std::time::Duration::ZERO);
            Some(false)
        }
        ReloadRestStage::Built { .. } | ReloadRestStage::ReadyToFlush => None,
    }
}

fn settle_reload_rest<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, tx: &mut Tx) -> bool {
    let (stage, held, moved) = {
        let st = (cfg.get)(s).1;
        if st.pending.is_some() || (st.rest_reload_held.is_none() && !st.rest_moved_in_pending) {
            return false;
        }
        (
            st.rest_reload_stage.get(),
            st.rest_reload_held,
            st.rest_moved_in_pending,
        )
    };
    if let Some(commit) = advance_reload_stage(cfg, s, stage, held, tx) {
        return commit;
    }
    let under = (cfg.get)(s)
        .1
        .rest_pointer
        .and_then(|window| entry_at_window(cfg, s, window));
    let flush = {
        let st = (cfg.get_mut)(s).1;
        st.rest_reload_stage.set(ReloadRestStage::Waiting);
        st.rest_moved_in_pending = false;
        if moved {
            st.rest_under = under;
            if st.hover_live {
                st.rest_entered = under;
            }
        } else if st.rest_reload_held.is_some() {
            // The rested row did not re-enter under the pointer: clear cached rest entry so
            // stationary items stay quiet while any later pointer arrival arms cleanly.
            st.rest_under = None;
            st.rest_entered = None;
        }
        st.rest_reload_held.take()
    };
    let Some(id) = flush else {
        return false;
    };
    let Some(rest) = &cfg.rest else {
        return false;
    };
    let index = (cfg.get)(s).0.index_of(id);
    report_rest(cfg, rest, s, id, false, index, tx);
    true
}

/// The controllers' timeouts and queued commands, from the host's poll.
pub(super) fn tick<S: 'static>(cfg: &Rc<Config<S>>, s: &mut S, tx: &mut Tx) -> bool {
    let reload_leave = settle_reload_rest(cfg, s, tx);
    let (_, shows) = dispatch(cfg, s, tx, Source::Tick, |c, cx| {
        for p in c.pointer.iter_mut() {
            p.tick(cx);
        }
        for k in c.keyboard.iter_mut() {
            k.tick(cx);
        }
        for m in c.marquee.iter_mut() {
            m.tick(cx);
        }
        Flow::Pass
    });
    shows || reload_leave
}

pub(super) fn drop_edge_scroll<S: 'static>(
    cfg: &Rc<Config<S>>,
    s: &mut S,
    point: PointerEvent,
    changed: bool,
    tx: &mut Tx,
) {
    let row_height = cfg.row_height_of(s);
    let st = (cfg.get)(s).1;
    let y = point.window_y - st.viewport.y;
    let offset = st.scroll_offset();
    let to = if y < row_height {
        (offset - row_height).max(0.0)
    } else if y > st.viewport.h - row_height {
        offset + row_height
    } else {
        if !changed {
            tx.live_only();
        }
        return;
    };
    tx.scroll_to(keys::viewport_path(&cfg.key), 0.0, to);
}
