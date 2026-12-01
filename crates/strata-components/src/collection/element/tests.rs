// SPDX-License-Identifier: MIT

mod fixture;
mod hooks;
mod x2;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rune::runtime::ElementInfo;
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use self::fixture::FastSource;
use super::*;
use crate::collection::selection::{CursorGone, Listing, SyncRule};
use crate::contract::CollectionGeometry;

const W: f32 = 500.0;
const H: f32 = 400.0;
const SCOPE: &str = "list";
const DT: f64 = 1.0 / 60.0;

#[derive(Default)]
struct Log {
    pointer: Vec<PointerInput>,
    marquee: Vec<&'static str>,
    flags: Vec<(Option<u32>, bool, bool)>,
    keys_seen: usize,
}

type FollowerLog = Rc<RefCell<Vec<(&'static str, f32)>>>;

struct Host {
    src: FastSource,
    coll: CollectionState,
    look: Look,
    version: u64,
    cursors: Vec<Option<EntryId>>,
    selections: usize,
    intents: Vec<String>,
    last_intent: Option<Intent>,
    built: Rc<Cell<usize>>,
    per_line: usize,
    app_keys: usize,
    parts: bool,
    read_only: bool,
    row_h: Option<f32>,
    tile: Option<f32>,
    width: f32,
    roles: Option<Roles>,
    drops: bool,
    dropped: Vec<Option<EntryId>>,
    refuse: bool,
    order: Rc<RefCell<Vec<String>>>,
    over: Option<Rc<RefCell<Vec<Option<Point>>>>>,
    defer: bool,
    rest: bool,
    anchor: Option<EntryId>,
    rests: Vec<RestReport>,
    views: Vec<RestView>,
    t: f64,
    vanished: Vec<EntryId>,
    followers: Option<FollowerLog>,
    host_takes_keys: Option<bool>,
    single: bool,
}

impl Host {
    fn new(n: usize) -> Self {
        Self {
            src: FastSource::new(n),
            coll: CollectionState::new(),
            look: Look::fallback(false),
            version: 1,
            cursors: Vec::new(),
            selections: 0,
            intents: Vec::new(),
            last_intent: None,
            built: Rc::new(Cell::new(0)),
            per_line: 1,
            app_keys: 0,
            parts: false,
            read_only: false,
            row_h: None,
            tile: None,
            width: W,
            roles: None,
            drops: false,
            dropped: Vec::new(),
            refuse: false,
            order: Rc::default(),
            over: None,
            defer: false,
            rest: false,
            anchor: None,
            rests: Vec::new(),
            views: Vec::new(),
            t: 0.0,
            vanished: Vec::new(),
            followers: None,
            host_takes_keys: None,
            single: false,
        }
    }
}

struct PerLine(usize);
impl Lines for PerLine {
    fn per_line(&self, _: f32) -> usize {
        self.0
    }
    fn geometry(&self, len: usize, h: f32, w: f32, vh: f32) -> Box<dyn CollectionGeometry> {
        Box::new(Grid(len, self.0, h, w, vh))
    }
}

struct Grid(usize, usize, f32, f32, f32);
impl CollectionGeometry for Grid {
    fn rect_of(&self, i: usize) -> Rect {
        let cw = self.3 / self.1 as f32;
        Rect::new(
            (i % self.1) as f32 * cw,
            (i / self.1) as f32 * self.2,
            cw,
            self.2,
        )
    }
    fn index_at(&self, p: Point) -> Option<usize> {
        if p.x < 0.0 || p.y < 0.0 || p.x >= self.3 {
            return None;
        }
        let i = (p.y / self.2) as usize * self.1 + (p.x / (self.3 / self.1 as f32)) as usize;
        (i < self.0).then_some(i)
    }
    fn range_in(&self, _: Rect) -> crate::contract::IndexRanges {
        crate::contract::IndexRanges::new()
    }
    fn neighbor(&self, _: usize, _: crate::contract::Direction) -> Option<usize> {
        None
    }
    fn page_step(&self) -> usize {
        ((self.4 / self.2) as usize).max(1) * self.1
    }
}

struct Tiles(f32);
impl Lines for Tiles {
    fn per_line(&self, w: f32) -> usize {
        ((w / self.0) as usize).max(1)
    }
    fn geometry(&self, len: usize, h: f32, w: f32, vh: f32) -> Box<dyn CollectionGeometry> {
        PerLine(self.per_line(w)).geometry(len, h, w, vh)
    }
}

fn collection(s: &Host) -> Collection<Host> {
    let built = s.built.clone();
    let mut c = Collection::new(
        SCOPE,
        |s: &Host| (&s.src, &s.coll),
        |s: &mut Host| (&s.src, &mut s.coll),
        |s: &Host| &s.look,
        |s: &Host| s.version,
    )
    .name("Files")
    .announce(|_: &Host, a| {
        if a.selected > 1 {
            format!("{} items selected", a.selected)
        } else {
            String::new()
        }
    })
    .label(Slot::pure(move |_: &Host, rcx| {
        built.set(built.get() + 1);
        rune::text(rcx.entry.name.to_owned())
    }))
    .on_cursor(|s: &mut Host, id, _| s.cursors.push(id))
    .on_selection(|s: &mut Host, _| s.selections += 1)
    .on_press(|s: &mut Host, i, _| {
        s.order
            .borrow_mut()
            .push(format!("press {:?} {:?}", i.button, i.hit.index));
    })
    .on_intent(|s: &mut Host, intent, _| {
        s.intents.push(format!("{intent:?}"));
        s.last_intent = Some(intent);
    });
    if s.per_line > 1 {
        c = c.lines(PerLine(s.per_line)).roles(Roles::GRID_CELLS);
    }
    if let Some(tile) = s.tile {
        c = c.lines(Tiles(tile)).roles(Roles::GRID_CELLS);
    }
    if s.row_h.is_some() {
        c = c.row_height(|s: &Host, l: &Look| s.row_h.unwrap_or(l.row.list));
    }
    if s.parts {
        c = c
            .header(|_: &Host| {
                Some(
                    rune::row().key("head").w_full().h(40.0).child(
                        rune::el()
                            .key("head-button")
                            .w(60.0)
                            .h(40.0)
                            .on_press(|s: &mut Host| s.app_keys += 1),
                    ),
                )
            })
            .overlay(|_: &Host| Some(rune::el().key("band").w_full().h_full()));
    }
    if s.read_only {
        c = c.read_only().rename(
            |_: &Host| Some(EntryId::new(2)),
            Slot::pure(|_: &Host, _| rune::el().key("editor")),
        );
    }
    if let Some(roles) = s.roles {
        c = c.roles(roles);
    }
    if s.drops {
        c = c.on_drop(|s: &mut Host, target, _, _| s.dropped.push(target));
        if s.refuse {
            c = c.drop_action(|_: &Host, _, _, _| None);
        }
    }
    if s.defer {
        c = c.header_defers_press(
            crate::collection::pointer::PointerSettings::default().drag_threshold,
        );
    }
    if let Some(log) = &s.over {
        let log = log.clone();
        c = c.on_drag_over(move |_: &mut Host, at, _| {
            log.borrow_mut().push(at);
            false
        });
    }
    if s.rest {
        c = c.rest(
            Rest::new(
                |_: &Host, rcx| {
                    rcx.entry.kind.is_folder_like().then_some((
                        std::time::Duration::from_millis(500),
                        std::time::Duration::from_millis(80),
                    ))
                },
                |s: &mut Host, report, _| s.rests.push(report),
            )
            .on_view(|s: &mut Host, view| {
                s.views.push(view);
                false
            })
            .part(
                |s: &Host, rcx| u64::from(s.anchor == Some(rcx.entry.id)),
                |s: &Host, rcx| {
                    (s.anchor == Some(rcx.entry.id)).then(|| {
                        rune::el()
                            .key("anchor")
                            .pin(Some(10.0), Some(0.0), None, Some(0.0))
                            .w(0.0)
                    })
                },
            ),
        );
    }
    if !s.vanished.is_empty() {
        c = c.marks(|s: &Host, e| RowMarks {
            vanished: s.vanished.contains(&e),
            ..RowMarks::default()
        });
    }
    if let Some(log) = &s.followers {
        for name in ["first", "second"] {
            let log = log.clone();
            c = c
                .on_scroll(move |p| log.borrow_mut().push((name, p.offset[1])))
                .edge(move |_: &Host| Some(rune::el().key(format!("edge-{name}")).size(4.0, 4.0)));
        }
    }
    if let Some(takes) = s.host_takes_keys {
        c = c.before_keys(move |_: &mut Host, _, _| takes);
    }
    c.settings(7u32)
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    rune::row()
        .size(W, H)
        .child(col().w(s.width).h_full().child(collection(s).build(s)))
}

fn runtime(host: Host) -> Runtime<Host> {
    let mut rt = Runtime::new(host, view, (W, H), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(DT);
    rt
}

fn settle(rt: &mut Runtime<Host>) {
    for _ in 0..40 {
        rt.frame(DT);
    }
}

fn element(rt: &Runtime<Host>, key: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn element_in<S: 'static>(rt: &Runtime<S>, scope: &str, key: &str) -> Option<ElementInfo> {
    let tag = format!("/{scope}/");
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key) && e.path.contains(&tag))
}

fn a11y_node<S: 'static>(rt: &Runtime<S>, key: &str) -> Option<String> {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(mut v) = stack.pop() {
        if let Some(c) = v["children"].as_array() {
            stack.extend(c.iter().cloned());
        }
        if v["key"] == key {
            v["children"].take();
            return Some(v.to_string());
        }
    }
    None
}

fn centre_of(rt: &Runtime<Host>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = element(rt, key).expect("element").visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click(rt: &mut Runtime<Host>, key: &str) {
    let (x, y) = centre_of(rt, key);
    click_at(rt, x, y);
}

fn click_label(rt: &mut Runtime<Host>, key: &str) {
    let [x, y, _, h] = element(rt, key).expect("element").visible;
    click_at(rt, x + 40.0, y + h / 2.0);
}

fn click_at(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn move_to(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.frame(DT);
}

fn shift_down(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
}

fn press(rt: &mut Runtime<Host>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(DT);
}

fn wheel_down(rt: &mut Runtime<Host>, x: f32, n: usize, delta: f32) {
    for _ in 0..n {
        rt.wheel(x, H / 2.0, delta);
        rt.frame(DT);
    }
    settle(rt);
}

fn sync_complete(rt: &mut Runtime<Host>) {
    rt.update(|s, tx| {
        s.coll
            .sync(SCOPE, &s.src, SyncRule::complete(CursorGone::Neighbor), tx);
    });
}

fn enter_complete(rt: &mut Runtime<Host>, pos: Option<crate::collection::selection::Position>) {
    rt.update(move |s, tx| {
        s.coll
            .enter(SCOPE, &s.src, pos.as_ref(), Listing::Complete, tx);
    });
}

fn id(i: u64) -> EntryId {
    EntryId::new(i)
}
fn row_h(rt: &Runtime<Host>) -> f32 {
    rt.state.look.row.list
}
fn vis(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    element(rt, key).unwrap().visible
}
fn sel(rt: &Runtime<Host>) -> Vec<EntryId> {
    rt.state.coll.selection.selected_ids(&rt.state.src)
}
fn cur(rt: &Runtime<Host>) -> Option<EntryId> {
    rt.state.coll.selection.cursor()
}
fn off(rt: &Runtime<Host>) -> f32 {
    rt.state.coll.scroll_offset()
}
fn rows(rt: &Runtime<Host>) -> Vec<ElementInfo> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.role == "option")
        .collect()
}
fn scroll_to(rt: &mut Runtime<Host>, y: f32) {
    rt.update(move |_, tx| tx.scroll_to_instant(keys::viewport_path(SCOPE), 0.0, y));
    settle(rt);
}
fn reload_sync(rt: &mut Runtime<Host>, n: usize) {
    rt.update(move |s, tx| {
        s.src = FastSource::new(n);
        s.version += 1;
        s.coll.sync(SCOPE, &s.src, SyncRule::default(), tx);
    });
}

#[derive(Default)]
struct Pointer {
    log: Rc<RefCell<Log>>,
    order: Option<Rc<RefCell<Vec<String>>>>,
    on_move: Option<fn(&PointerInput, &mut Ctx<'_>)>,
    moved: bool,
}

impl PointerController for Pointer {
    fn pointer(&mut self, i: &PointerInput, cx: &mut Ctx<'_>) -> Flow {
        self.log.borrow_mut().pointer.push(*i);
        if i.phase == PointerPhase::Down {
            self.moved = false;
            self.log.borrow_mut().flags.push((
                cx.settings::<u32>().copied(),
                cx.animations(),
                cx.read_only(),
            ));
            if let Some(o) = &self.order {
                o.borrow_mut().push("controller".into());
                return Flow::Handled;
            }
            if let Some(idx) = i.hit.index {
                if i.button == rune::PointerButton::Secondary {
                    cx.emit(Effect::Intent(Intent::ContextMenu {
                        target: Some(cx.source.id_at(idx)),
                        anchor: Rect::new(i.window.x, i.window.y, 0.0, 0.0),
                    }));
                } else if i.mods.shift {
                    cx.emit(Effect::BeginMarquee {
                        at: i.point,
                        mods: i.mods,
                    });
                } else if self.on_move.is_none() {
                    cx.apply(|sel, src| sel.toggle(src, idx));
                    cx.emit(Effect::Intent(Intent::Activate {
                        id: cx.source.id_at(idx),
                        how: Activation::Click,
                    }));
                }
            }
        } else if i.phase == PointerPhase::Move
            && !self.moved
            && let Some(f) = self.on_move
        {
            self.moved = true;
            f(i, cx);
        }
        Flow::Handled
    }
    fn key_seen(&mut self, _: &KeyInput<'_>) {
        self.log.borrow_mut().keys_seen += 1;
    }
}

#[derive(Default)]
struct Band {
    log: Rc<RefCell<Log>>,
    on: bool,
    selecting: bool,
    glide: bool,
}

impl MarqueeController for Band {
    fn begin(&mut self, _: Point, _: Mods, cx: &mut Ctx<'_>) {
        self.on = true;
        self.log.borrow_mut().marquee.push("begin");
        if self.selecting {
            cx.apply(|sel, _| sel.begin_band(crate::collection::selection::BandMode::Replace));
        }
        if self.glide {
            cx.repaint();
        }
    }
    fn moved(&mut self, at: Point, cx: &mut Ctx<'_>) {
        self.log.borrow_mut().marquee.push("moved");
        if self.selecting {
            let crossed = cx.geometry.range_in(Rect::new(0.0, 0.0, 10.0, at.y));
            cx.apply(|sel, src| sel.band(src, &crossed));
        }
    }
    fn end(&mut self, cx: &mut Ctx<'_>) {
        self.on = false;
        self.log.borrow_mut().marquee.push("end");
        if self.selecting {
            cx.apply(|sel, src| {
                sel.end_band(src, crate::collection::selection::BandDirection::Forward)
            });
        }
        if self.glide {
            cx.repaint();
        }
    }
    fn cancel(&mut self, _: &mut Ctx<'_>) -> bool {
        let was = std::mem::replace(&mut self.on, false);
        if was {
            self.log.borrow_mut().marquee.push("cancel");
        }
        was
    }
    fn active(&self) -> bool {
        self.on
    }
    fn band(&self) -> Option<Rect> {
        None
    }
    fn reset(&mut self) {
        self.on = false;
    }
    fn overlay(&self, _: &Look) -> Option<El> {
        (self.on && !self.glide).then(|| {
            rune::el()
                .key("drawn-band")
                .absolute(0.0, 100.0)
                .size(60.0, 60.0)
        })
    }
    fn tick(&mut self, cx: &mut Ctx<'_>) -> Flow {
        if self.on && self.glide {
            cx.emit(Effect::Glide {
                y: cx.visible.y + 40.0,
                spring: rune::Spring::new(0.3, 0.0),
            });
            cx.emit(Effect::WakeAfter(std::time::Duration::ZERO));
        }
        Flow::Pass
    }
}

fn with_controllers(n: usize) -> (Runtime<Host>, Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut host = Host::new(n);
    host.coll.controllers.pointer = Some(Box::new(Pointer {
        log: log.clone(),
        ..Pointer::default()
    }));
    host.coll.controllers.keyboard = Some(Box::new(Nav::default()));
    host.coll.controllers.marquee = Some(Box::new(Band {
        log: log.clone(),
        ..Band::default()
    }));
    (runtime(host), log)
}

#[derive(Default)]
struct Nav {
    pointers: Rc<Cell<usize>>,
    queued: Rc<Cell<Option<usize>>>,
}

impl KeyController for Nav {
    fn key(&mut self, input: &KeyInput<'_>, cx: &mut Ctx<'_>) -> Flow {
        if input.matches(&rune::Chord::parse("mod+a").unwrap()) {
            cx.apply(|sel, src| sel.select_all(src));
            return Flow::Handled;
        }
        match input.event.key {
            Key::End => {
                let last = cx.source.len() - 1;
                cx.apply(|sel, src| sel.select_only(src, last));
                Flow::Handled
            }
            Key::Function(3) => Flow::Handled,
            Key::Function(4) => {
                cx.apply(|sel, src| sel.select_only(src, 0));
                cx.emit(Effect::KeyboardMode(false));
                Flow::Handled
            }
            _ => Flow::Pass,
        }
    }
    fn tick(&mut self, cx: &mut Ctx<'_>) -> Flow {
        let Some(i) = self.queued.take() else {
            return Flow::Pass;
        };
        cx.apply(|sel, src| sel.select_only(src, i));
        cx.emit(Effect::KeyboardMode(true));
        Flow::Handled
    }
    fn pointer_seen(&mut self, _: &PointerInput) {
        self.pointers.set(self.pointers.get() + 1);
    }
}

// 1. Default pointer, scroll followers, vanished rows, and accessibility.

#[test]
fn default_pointer_scroll_vanished_rows_and_a11y() {
    let mut rt = runtime(Host::new(5));
    click(&mut rt, "row-1");
    click(&mut rt, "row-3");
    assert!(sel(&rt) == [id(3)] && rt.state.cursors == [Some(id(1)), Some(id(3))]);
    click_at(&mut rt, W / 2.0, H - 10.0);
    assert!(sel(&rt).is_empty() && cur(&rt) == Some(id(3)) && rt.state.selections == 3);

    // Multiple on_scroll followers & edge parts.
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut host = Host::new(1_000);
    host.followers = Some(log.clone());
    let mut rt = runtime(host);
    assert!(element(&rt, "edge-first").is_some() && element(&rt, "edge-second").is_some());
    log.borrow_mut().clear();
    rt.wheel(W / 2.0, H / 2.0, -120.0);
    rt.frame(DT);
    let at = off(&rt);
    assert!(
        at > 0.0 && log.borrow().contains(&("first", at)) && log.borrow().contains(&("second", at))
    );

    // Deep scroll hit-testing ignores Rune's rebased on_drag y.
    let mut rt = runtime(Host::new(10_000));
    wheel_down(&mut rt, W / 2.0, 80, -300.0);
    assert!(off(&rt) > 10_000.0);
    let key = rows(&rt)
        .into_iter()
        .find(|e| e.visible[1] > 100.0 && e.visible[1] < H - 60.0 && e.visible[3] > 20.0)
        .unwrap()
        .key
        .unwrap();
    click(&mut rt, &key);
    assert_eq!(row_key(cur(&rt).unwrap()), key);

    // Vanished row keeps slot geometry, drops from a11y/activeDescendant, and treats presses as empty space.
    let mut rt = runtime(Host::new(5));
    let row3_before = vis(&rt, "row-3");
    click(&mut rt, "row-2");
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains(r#""activeDescendant":"row-2""#)
    );
    rt.state.vanished = vec![id(2)];
    rt.invalidate();
    settle(&mut rt);
    assert!(vis(&rt, "row-2")[3] > 0.0 && vis(&rt, "row-3") == row3_before);
    assert!(a11y_node(&rt, "row-2").is_none() && a11y_node(&rt, "row-3").is_some());
    let tree = rt.accessibility_tree();
    assert!(
        tree.nodes
            .iter()
            .filter_map(|(_, n)| n.active_descendant())
            .all(|a| tree.nodes.iter().any(|(nid, _)| *nid == a))
    );
    click(&mut rt, "row-1");
    click(&mut rt, "row-2");
    assert!(sel(&rt).is_empty() && cur(&rt) == Some(id(1)));

    // A11y click selects & focuses collection; row Describe follows version; grid packs roles.
    let mut rt = runtime(Host::new(20));
    assert!(rt.accessibility_action("row-3", rune::accesskit::Action::Click, None));
    rt.frame(DT);
    assert!(
        cur(&rt) == Some(id(3))
            && rt
                .elements()
                .iter()
                .any(|e| e.focused && e.key.as_deref() == Some(SCOPE))
            && rows(&rt)
                .iter()
                .any(|e| e.item_selected && e.key.as_deref() == Some("row-3"))
    );

    let mut rt = Runtime::new(
        Host::new(5),
        |s: &Host, _| {
            collection(s)
                .description("Files")
                .describe(Describe::new(
                    |s: &Host, _| s.version,
                    |s: &Host, r| {
                        (!r.entry.kind.is_folder_like()).then(|| format!("{} kB", s.version))
                    },
                ))
                .build(s)
        },
        (400.0, 300.0),
        Env::new(false, 1.0),
    );
    for _ in 0..3 {
        rt.frame(DT);
    }
    assert!(
        a11y_node(&rt, "row-1")
            .unwrap()
            .contains(r#""description":"1 kB""#)
    );
    assert!(
        !a11y_node(&rt, "row-0")
            .unwrap()
            .contains(r#""description":"#)
    );
    assert!(
        a11y_node(&rt, SCOPE)
            .unwrap()
            .contains(r#""description":"Files""#)
    );
    rt.update(|s, _| s.version = 2);
    rt.frame(DT);
    assert!(
        a11y_node(&rt, "row-1")
            .unwrap()
            .contains(r#""description":"2 kB""#)
    );

    // Band from outside viewport selects only when multi-select is allowed.
    fn orig(s: &Host) -> Collection<Host> {
        let c = collection(s);
        if s.single {
            c.settings(crate::collection::pointer::PointerSettings::default().multiple(false))
        } else {
            c
        }
    }
    for single in [false, true] {
        let mut host = Host::new(20);
        host.single = single;
        host.coll.controllers.pointer =
            Some(Box::new(crate::collection::pointer::PointerIntent::new()));
        host.coll.controllers.marquee = Some(Box::new(crate::collection::marquee::Marquee::new()));
        let mut rt = Runtime::new(
            host,
            |s: &Host, _| {
                let strip =
                    rune::el()
                        .key("origin")
                        .w(60.0)
                        .h_full()
                        .on_drag(|s: &mut Host, d, tx| {
                            orig(s).origin_drag(s, (d, true), tx);
                        });
                rune::row()
                    .size(W, H)
                    .child(strip)
                    .child(col().w(W - 60.0).h_full().child(orig(s).build(s)))
            },
            (W, H),
            Env::new(false, 1.0),
        );
        settle(&mut rt);
        rt.state.coll.selection.select_only(&rt.state.src, 5);
        let rh = row_h(&rt);
        rt.pointer_down(30.0, 2.0);
        rt.frame(DT);
        for k in 1..=6 {
            move_to(&mut rt, 30.0 + 20.0 * k as f32, 2.0 + rh * 0.5 * k as f32);
        }
        rt.pointer_up(120.0, 2.0 + rh * 2.5);
        settle(&mut rt);
        assert_eq!(
            sel(&rt),
            if single {
                vec![]
            } else {
                vec![id(0), id(1), id(2)]
            }
        );
    }

    let mut host = Host::new(10);
    host.per_line = 4;
    let mut rt = runtime(host);
    settle(&mut rt);
    let all = rt.elements();
    assert!(
        all.iter().filter(|e| e.role == "gridcell").count() == 10
            && all.iter().filter(|e| e.role == "row").count() == 3
            && all.iter().any(|e| e.role == "grid")
    );
}

#[test]
fn controllers_pointer_marquee_keys_settings_and_read_only() {
    let (mut rt, log) = with_controllers(40);
    let [x, y, w, h] = vis(&rt, "row-3");
    let look = Look::fallback(false);
    let icon_mid =
        strata_kit::slots::collection::row_inset(&look) + look.space.xs + look.icon_size.md / 2.0;
    for px in [x + icon_mid, x + 40.0, x + w - 30.0] {
        click_at(&mut rt, px, y + h / 2.0);
    }
    let regions: Vec<_> = log
        .borrow()
        .pointer
        .iter()
        .filter(|p| p.phase == PointerPhase::Down)
        .map(|p| p.hit.region)
        .collect();
    assert_eq!(regions, [Region::Content, Region::Name, Region::Gutter]);
    let (sx, sy) = centre_of(&rt, "row-5");
    rt.secondary_down(sx, sy);
    rt.secondary_up(sx, sy);
    rt.frame(DT);
    assert!(
        rt.state
            .intents
            .last()
            .unwrap()
            .starts_with("ContextMenu { target: Some(EntryId(5))")
    );
    press(&mut rt, Key::End);
    press(&mut rt, Key::Function(2));
    assert_eq!(log.borrow().keys_seen, 2);

    // Marquee gesture + Escape cancel + begin-on-move + drag window point.
    let [ex, ey, _, eh] = vis(&rt, "row-2");
    let (mx, my) = (ex + 30.0, ey + eh / 2.0);
    shift_down(&mut rt, mx, my);
    for k in 1..4 {
        move_to(&mut rt, mx, my + 30.0 * k as f32);
    }
    rt.pointer_up(mx, my + 90.0);
    rt.frame(DT);
    assert_eq!(
        log.borrow().marquee,
        ["begin", "moved", "moved", "moved", "end"]
    );
    assert!(
        log.borrow()
            .pointer
            .iter()
            .all(|p| p.phase != PointerPhase::Move)
    );
    shift_down(&mut rt, mx, my);
    press(&mut rt, Key::Escape);
    assert_eq!(log.borrow().marquee.last(), Some(&"cancel"));
    rt.pointer_up(mx, my);
    rt.frame(DT);

    // BeginDrag carries window-space point; plain click vs drag intent on drop-enabled list.
    let log = Rc::new(RefCell::new(Log::default()));
    let mut host = Host::new(40);
    host.coll.controllers.pointer = Some(Box::new(Pointer {
        log,
        on_move: Some(|i, cx| {
            if let Some(idx) = i.hit.index {
                cx.emit(Effect::Intent(Intent::BeginDrag {
                    ids: vec![cx.source.id_at(idx)],
                    window: i.window,
                }));
            }
        }),
        ..Pointer::default()
    }));
    let mut rt = runtime(host);
    let [x, y, _, h] = vis(&rt, "row-5");
    let (dx, dy) = (x + 40.0, y + h / 2.0);
    rt.pointer_down(dx, dy);
    rt.frame(DT);
    move_to(&mut rt, dx + 12.0, dy + 3.0);
    rt.pointer_up(dx + 12.0, dy + 3.0);
    rt.frame(DT);
    assert!(matches!(
        &rt.state.last_intent,
        Some(Intent::BeginDrag { ids, window }) if ids == &[id(5)] && *window == Point::new(dx + 12.0, dy + 3.0)
    ));

    let mut host = Host::new(20);
    host.drops = true;
    let mut rt = runtime(host);
    click(&mut rt, "row-10");
    assert!(
        cur(&rt) == Some(id(10))
            && matches!(rt.state.last_intent, Some(Intent::Clicked { id }) if id == EntryId::new(10))
    );
    rt.state.last_intent = None;
    let (cx, cy) = centre_of(&rt, "row-6");
    rt.pointer_down(cx, cy);
    rt.frame(DT);
    move_to(&mut rt, cx, cy + 20.0);
    rt.pointer_up(cx, cy + 20.0);
    rt.frame(DT);
    assert!(rt.state.last_intent.is_none());

    // Keys reveal cursor, keyboard_mode rules, app fallthrough, pointer_seen & tick.
    let nav = Nav::default();
    let (pointers, queued) = (nav.pointers.clone(), nav.queued.clone());
    let mut host = Host::new(5_000);
    host.coll.controllers.keyboard = Some(Box::new(nav));
    let mut rt = runtime(host);
    rt.on_key = Some(|s: &mut Host, _, _| {
        s.app_keys += 1;
        false
    });
    click(&mut rt, "row-1");
    press(&mut rt, Key::Function(5));
    press(&mut rt, Key::Function(3));
    assert!(rt.state.app_keys == 1 && !rt.state.coll.keyboard_mode());
    press(&mut rt, Key::Function(4));
    assert!(cur(&rt) == Some(id(0)) && !rt.state.coll.keyboard_mode() && pointers.get() == 2);
    press(&mut rt, Key::End);
    settle(&mut rt);
    assert!(
        rt.state.app_keys == 1
            && cur(&rt) == Some(id(4_999))
            && rt.state.coll.keyboard_mode()
            && vis(&rt, "row-4999")[3] > 20.0
    );
    queued.set(Some(450));
    rt.update(|s, tx| {
        collection(s).tick(s, tx);
    });
    settle(&mut rt);
    assert!(cur(&rt) == Some(id(450)) && vis(&rt, "row-450")[3] > 20.0);

    // on_press before controllers, settings override, animations(), read_only (no rename/drops), role switch.
    let log = Rc::new(RefCell::new(Log::default()));
    let mut host = Host::new(10);
    host.parts = true;
    host.read_only = true;
    host.coll.controllers.pointer = Some(Box::new(Pointer {
        log: log.clone(),
        order: Some(host.order.clone()),
        ..Pointer::default()
    }));
    let mut rt = Runtime::new(
        host,
        |s: &Host, _| {
            col()
                .size(W, H)
                .child(collection(s).settings(99u32).build(s))
        },
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(DT);
    assert!(element(&rt, "editor").is_none());
    click(&mut rt, "row-2");
    rt.update(|s, _| s.look.animations = false);
    settle(&mut rt);
    let (rx, ry) = centre_of(&rt, "row-2");
    rt.secondary_down(rx, ry);
    rt.secondary_up(rx, ry);
    rt.frame(DT);
    click(&mut rt, "head-button");
    assert_eq!(
        *rt.state.order.borrow(),
        [
            "press Primary Some(2)",
            "controller",
            "press Secondary Some(2)",
            "controller"
        ]
    );
    assert_eq!(
        log.borrow().flags[..2],
        [(Some(99), true, true), (Some(99), false, true)]
    );

    let mut host = Host::new(20);
    host.drops = true;
    let mut rt = runtime(host);
    assert_eq!(element(&rt, "row-3").unwrap().role, "option");
    rt.update(|s, _| s.roles = Some(Roles::GRID_ROWS));
    settle(&mut rt);
    assert_eq!(element(&rt, "row-3").unwrap().role, "row");
    let at = centre_of(&rt, "row-0");
    rt.drag_files(vec!["/tmp/a.txt".into()], Some(at));
    rt.frame(DT);
    assert_eq!(rt.state.coll.drop_over(), Some(DropOver::Row(id(0))));
    rt.drag_files_leave();
    rt.update(|s, _| {
        s.read_only = true;
        s.coll.set_drop_over(None);
    });
    settle(&mut rt);
    rt.drag_files(vec!["/tmp/a.txt".into()], Some(at));
    rt.frame(DT);
    assert_eq!(rt.state.coll.drop_over(), None);
}

#[test]
fn incremental_rebuilds_virtualization_and_live_drag() {
    let mut rt = runtime(Host::new(200));
    settle(&mut rt);
    click(&mut rt, "row-3");
    settle(&mut rt);
    let before = rt.state.built.get();
    click(&mut rt, "row-6");
    settle(&mut rt);
    assert_eq!(rt.state.built.get() - before, 2);
    let before = rt.state.built.get();
    rt.invalidate();
    rt.frame(DT);
    assert_eq!(rt.state.built.get(), before);
    assert!((5..200).contains(&rows(&runtime(Host::new(100_000))).len()));

    thread_local! { static VIEWS: Cell<usize> = const { Cell::new(0) }; }
    fn counted(s: &Host, cx: &mut Cx<Host>) -> El {
        VIEWS.with(|v| v.set(v.get() + 1));
        view(s, cx)
    }

    let mut rt = Runtime::new(Host::new(20_000), counted, (W, H), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(DT);
    let before = VIEWS.with(Cell::get);
    for _ in 0..80 {
        rt.wheel(W / 2.0, H / 2.0, -60.0);
        rt.frame(DT);
    }
    assert!(off(&rt) > 1_000.0 && VIEWS.with(Cell::get) == before);

    for check in [true, false] {
        let mut rt = Runtime::new(Host::new(50), counted, (W, H), Env::new(false, 1.0));
        rt.check_live_only(check);
        rt.frame(0.0);
        settle(&mut rt);
        let (x, y) = centre_of(&rt, "row-3");
        rt.pointer_down(x, y);
        rt.frame(DT);
        let before = VIEWS.with(Cell::get);
        for k in 1..=15 {
            move_to(&mut rt, x, y + k as f32 * 3.0);
        }
        let after = VIEWS.with(Cell::get);
        rt.pointer_up(x, y + 45.0);
        rt.frame(DT);
        assert!(rt.live_only_warnings().is_empty() && (check || after == before));
    }

    for check in [true, false] {
        let log = Rc::new(RefCell::new(Log::default()));
        let mut host = Host::new(100_000);
        host.coll.controllers.pointer = Some(Box::new(Pointer {
            log: log.clone(),
            ..Pointer::default()
        }));
        host.coll.controllers.marquee = Some(Box::new(Band {
            log,
            glide: true,
            ..Band::default()
        }));
        let mut rt = Runtime::new(host, counted, (W, H), Env::new(false, 1.0));
        rt.check_live_only(check);
        rt.poll = Some(|s: &mut Host, _, tx| collection(s).tick(s, tx));
        rt.frame(0.0);
        settle(&mut rt);
        let [x, y, _, h] = vis(&rt, "row-2");
        shift_down(&mut rt, x + 30.0, y + h / 2.0);
        let before = VIEWS.with(Cell::get);
        for k in 1..=20 {
            move_to(&mut rt, x + 30.0, y + h / 2.0 + k as f32 * 2.0);
        }
        let after_moves = VIEWS.with(Cell::get);
        let from = off(&rt);
        for _ in 0..40 {
            rt.frame(DT);
        }
        let after_ticks = VIEWS.with(Cell::get);
        assert!(off(&rt) > from + 100.0 && rt.live_only_warnings().is_empty());
        assert!(check || (after_moves == before && after_ticks == after_moves));
        rt.pointer_up(x + 30.0, y + 200.0);
        rt.frame(DT);
        assert!(VIEWS.with(Cell::get) > after_ticks);
    }
}

#[test]
fn sync_refresh_restore_reflow_and_enter_lifecycle() {
    let mut rt = runtime(Host::new(3_000));
    wheel_down(&mut rt, W / 2.0, 20, -200.0);
    let target = rows(&rt)
        .into_iter()
        .find(|e| e.visible[1] > 150.0)
        .unwrap()
        .key
        .unwrap();
    click(&mut rt, &target);
    let shown = vis(&rt, &target);
    rt.state.src.insert_top(25);
    sync_complete(&mut rt);
    settle(&mut rt);
    assert_eq!(vis(&rt, &target), shown);

    let mut host = Host::new(4_000);
    host.per_line = 4;
    let mut rt = runtime(host);
    settle(&mut rt);
    wheel_down(&mut rt, W / 2.0, 20, -200.0);
    let target = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.role == "gridcell" && e.visible[1] > 200.0 && e.visible[3] > 20.0)
        .unwrap()
        .key
        .unwrap();
    click_label(&mut rt, &target);
    let shown = vis(&rt, &target);
    let first = rt.state.coll.visible_range().start + 4;
    rt.state.src.remove(first..first + 4);
    sync_complete(&mut rt);
    settle(&mut rt);
    assert_eq!(vis(&rt, &target), shown);

    // Position restore (same layout keeps scroll, different layout reveals cursor) & waiting restore cancel.
    let mut rt = runtime(Host::new(3_000));
    rt.update(|s, tx| {
        s.coll.selection.select_only(&s.src, 2_000);
        s.coll.reveal(SCOPE, &s.src, 2_000, tx);
    });
    settle(&mut rt);
    let offset = off(&rt);
    let pos = rt.state.coll.position(&rt.state.src);
    enter_complete(&mut rt, None);
    settle(&mut rt);
    assert_eq!(off(&rt), 0.0);
    enter_complete(&mut rt, Some(pos.clone()));
    settle(&mut rt);
    assert!(off(&rt) == offset && cur(&rt) == Some(id(2_000)));
    enter_complete(&mut rt, None);
    rt.state.coll.set_layout_key(7);
    settle(&mut rt);
    enter_complete(&mut rt, Some(pos));
    settle(&mut rt);
    assert!(vis(&rt, "row-2000")[3] > 20.0);

    for cancel in ["press", "scroll", "layout"] {
        let mut rt = runtime(Host::new(3_000));
        rt.state.coll.selection.select_only(&rt.state.src, 7);
        let pos = rt.state.coll.position(&rt.state.src);
        rt.update(move |s, tx| {
            s.coll.selection.clear();
            s.coll
                .enter(SCOPE, &s.src, Some(&pos), Listing::Loading, tx);
        });
        rt.frame(DT);
        assert!(rt.state.coll.restore_pending());
        match cancel {
            "press" => {
                click(&mut rt, "row-2");
                assert!(!rt.state.coll.restore_pending());
                sync_complete(&mut rt);
                rt.frame(DT);
                assert_eq!(cur(&rt), Some(id(2)));
            }
            "scroll" => {
                for _ in 0..5 {
                    rt.wheel(W / 2.0, H / 2.0, -200.0);
                    rt.frame(DT);
                }
                assert!(!rt.state.coll.restore_pending());
            }
            _ => {
                rt.state.coll.set_layout_key(9);
                assert!(!rt.state.coll.restore_pending());
            }
        }
    }

    // Re-sort shows new order; enter ends marquee, keyboard_mode, and active glide; marquee rides scroll.
    let mut rt = runtime(Host::new(30));
    rt.update(|s, _| {
        s.src.reverse();
        s.version += 1;
    });
    settle(&mut rt);
    let first = rows(&rt)
        .into_iter()
        .min_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))
        .and_then(|e| e.key);
    assert_eq!(first.as_deref(), Some("row-29"));

    let (mut rt, _) = with_controllers(200);
    let vp_y = element(&rt, VIEWPORT).unwrap().rect[1];
    scroll_to(&mut rt, 40.0);
    rt.update(|s, _| s.coll.keyboard_moved());
    let [x, y, _, h] = rows(&rt)
        .into_iter()
        .find(|e| e.visible[1] > 60.0 && e.visible[3] > 20.0)
        .unwrap()
        .visible;
    shift_down(&mut rt, x + 30.0, y + h / 2.0);
    rt.frame(DT);
    assert_eq!(element(&rt, "drawn-band").unwrap().rect[1], vp_y + 60.0);
    enter_complete(&mut rt, None);
    rt.frame(DT);
    assert!(
        !rt.state.coll.controllers.marquee.as_ref().unwrap().active()
            && !rt.state.coll.keyboard_mode()
    );
    rt.pointer_up(x + 30.0, y + h / 2.0);
    rt.frame(DT);

    let mut rt = runtime(Host::new(3_000));
    rt.update(|_, tx| {
        tx.scroll_to_with(
            viewport_path(SCOPE),
            0.0,
            30_000.0,
            rune::Spring::new(1.0, 0.0),
        )
    });
    for _ in 0..5 {
        rt.frame(DT);
    }
    assert!(off(&rt) > 0.0);
    enter_complete(&mut rt, None);
    settle(&mut rt);
    assert!(off(&rt) < 400.0);

    // Dynamic row_height, tile reflow (width/tile), and scoped reveal.
    let mut host = Host::new(50);
    host.row_h = Some(26.0);
    let mut rt = runtime(host);
    settle(&mut rt);
    rt.update(|s, _| s.row_h = Some(40.0));
    settle(&mut rt);
    click(&mut rt, "row-8");
    assert_eq!(cur(&rt), Some(id(8)));

    for mode in ["width", "tile"] {
        let mut host = Host::new(4_000);
        host.tile = Some(100.0);
        let mut rt = runtime(host);
        settle(&mut rt);
        wheel_down(&mut rt, W / 4.0, 20, -200.0);
        let key = rt
            .elements()
            .into_iter()
            .find(|e| {
                !e.exiting && e.role == "gridcell" && e.visible[1] > 150.0 && e.visible[3] > 20.0
            })
            .unwrap()
            .key
            .unwrap();
        click_label(&mut rt, &key);
        if mode == "width" {
            rt.update(|s, _| s.width = 250.0);
        } else {
            rt.update(|s, tx| {
                s.tile = Some(250.0);
                collection(s).reflow(s, tx);
            });
        }
        settle(&mut rt);
        assert!(vis(&rt, &key)[3] > 20.0, "{mode}");
    }

    let mut rt = Runtime::new(
        Host::new(200),
        |s: &Host, _| {
            col().size(W, H).child(
                col().key("strip").w_full().h_full().scroll_x().child(
                    rune::row()
                        .h_full()
                        .child(col().key("spacer").w(400.0).h_full())
                        .child(col().w(300.0).h_full().child(collection(s).build(s))),
                ),
            )
        },
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    settle(&mut rt);
    rt.update(|s, tx| s.coll.reveal(SCOPE, &s.src, 50, tx));
    rt.frame(DT);
    assert_eq!(element(&rt, "spacer").unwrap().rect[0], 0.0);
    assert!(element(&rt, "row-50").is_some_and(|r| r.visible[3] >= r.rect[3] - 0.5));
}

#[test]
fn multi_pane_host_keys_header_and_status_announcements() {
    struct Panes {
        src: FastSource,
        colls: Vec<CollectionState>,
        look: Look,
        hk: bool,
    }
    fn pane(i: usize, hk: bool) -> Collection<Panes> {
        let c = Collection::new(
            ["a", "b"][i],
            move |s: &Panes| (&s.src, &s.colls[i]),
            move |s: &mut Panes| (&s.src, &mut s.colls[i]),
            |s: &Panes| &s.look,
            |_: &Panes| 1,
        );
        if hk { c.keys_by_host() } else { c }
    }
    let panes_rt = |n: usize, hk: bool| {
        let mut colls = vec![CollectionState::new(), CollectionState::new()];
        if hk {
            colls
                .iter_mut()
                .for_each(|c| c.controllers.keyboard = Some(Box::new(Nav::default())));
        }
        let mut rt = Runtime::new(
            Panes {
                src: FastSource::new(n),
                colls,
                look: Look::fallback(false),
                hk,
            },
            |s: &Panes, _| {
                let mut row = rune::row()
                    .key("strip")
                    .size(W, H)
                    .child(col().w(W / 2.0).h_full().child(pane(0, s.hk).build(s)))
                    .child(col().w(W / 2.0).h_full().child(pane(1, s.hk).build(s)));
                if s.hk {
                    row = row
                        .role("group")
                        .focusable(true)
                        .on_key(|s: &mut Panes, e, tx| pane(1, true).key(s, e, tx));
                    if let Some(p) = pane(1, true).cursor_path(s) {
                        row = row.active_descendant(p);
                    }
                }
                row
            },
            (W, H),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        for _ in 0..20 {
            rt.frame(DT);
        }
        rt
    };

    // Captured accessors isolate pane state & activeDescendant.
    let mut rt = panes_rt(3_000, false);
    let [x, y, w, h] = element_in(&rt, "b", "row-3").unwrap().visible;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(DT);
    assert!(
        rt.state.colls[0].selection.cursor().is_none()
            && rt.state.colls[1].selection.cursor() == Some(id(3))
    );
    rt.update(|s, tx| {
        s.colls[0].selection.select_only(&s.src, 2_000);
        s.colls[1].selection.select_only(&s.src, 2_000);
        s.colls[1].reveal("b", &s.src, 2_000, tx);
    });
    for _ in 0..40 {
        rt.frame(DT);
    }
    assert!(!a11y_node(&rt, "a").unwrap().contains("activeDescendant"));
    assert!(
        a11y_node(&rt, "b")
            .unwrap()
            .contains(r#""activeDescendant":"row-2000""#)
    );

    // Host-keyed strip routing & before_keys hooks.
    let mut rt = panes_rt(20, true);
    assert!(
        rt.elements()
            .iter()
            .filter(|e| e.role == "listbox")
            .all(|e| !e.focusable)
    );
    let [x, y, w, h] = element_in(&rt, "a", "row-3").unwrap().visible;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    rt.frame(DT);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.focused && e.key.as_deref() == Some("strip"))
    );
    rt.key(KeyEvent {
        key: Key::End,
        mods: Mods::default(),
    });
    rt.frame(DT);
    assert_eq!(rt.state.colls[1].selection.cursor(), Some(id(19)));
    assert!(
        a11y_node(&rt, "strip")
            .unwrap()
            .contains(r#""activeDescendant":"row-19""#)
    );
    assert!(!a11y_node(&rt, "a").unwrap().contains("activeDescendant"));
    let mut host = Host::new(20);
    host.host_takes_keys = Some(true);
    host.coll.controllers.keyboard = Some(Box::new(Nav::default()));
    let mut rt = runtime(host);
    click(&mut rt, "row-1");
    press(&mut rt, Key::End);
    assert_eq!(cur(&rt), Some(id(1)));

    // Header button, blank space (primary/middle/deferred drag), header removal.
    let mut host = Host::new(20);
    host.parts = true;
    host.defer = true;
    host.coll.controllers.pointer =
        Some(Box::new(crate::collection::pointer::PointerIntent::new()));
    host.coll.controllers.marquee = Some(Box::new(crate::collection::marquee::Marquee::new()));
    let mut rt = runtime(host);
    click(&mut rt, "head-button");
    assert_eq!(rt.state.app_keys, 1);
    click_label(&mut rt, "row-5");
    assert_eq!(cur(&rt), Some(id(5)));

    let [hx, hy, hw, hh] = vis(&rt, "head");
    let bx = hx + hw - 40.0;
    rt.state.order.borrow_mut().clear();
    rt.button_down(bx, hy + hh / 2.0, rune::PointerButton::Middle);
    rt.button_up(bx, hy + hh / 2.0, rune::PointerButton::Middle);
    rt.frame(DT);
    assert!(rt.state.order.borrow().is_empty());

    click_at(&mut rt, bx, hy + hh / 2.0);
    assert!(sel(&rt) == [id(5)] && rt.state.order.borrow().len() == 1);
    let rh = row_h(&rt);
    rt.pointer_down(bx, hy + hh / 2.0);
    rt.frame(DT);
    for k in 1..=5 {
        move_to(&mut rt, bx - 5.0 * k as f32, hy + hh + rh * 0.5 * k as f32);
    }
    rt.pointer_up(bx - 25.0, hy + hh + rh * 2.5);
    settle(&mut rt);
    assert_eq!(sel(&rt), [id(0), id(1), id(2)]);
    rt.update(|s, _| s.parts = false);
    settle(&mut rt);
    assert_eq!(rt.state.coll.header.get(), Rect::default());

    // on_drag_over replaces built-in edge scroll.
    let over_log = Rc::new(RefCell::new(Vec::new()));
    let mut host = Host::new(2_000);
    host.drops = true;
    host.over = Some(over_log.clone());
    let mut rt = runtime(host);
    let (x, y) = centre_of(&rt, "row-0");
    rt.drag_files(vec!["/tmp/a.txt".into()], Some((x, y)));
    rt.frame(DT);
    for i in 0..20 {
        rt.drag_files_to(Some((x, H - 4.0 - (i % 2) as f32)));
        rt.frame(DT);
    }
    settle(&mut rt);
    rt.drag_files_leave();
    rt.frame(DT);
    assert!(off(&rt) == 0.0 && over_log.borrow().last() == Some(&None));

    // Status line: polite a11y, silent on sync / open band & mid-band sync.
    let status = |rt: &Runtime<Host>| element(rt, STATUS).and_then(|e| e.text).unwrap_or_default();
    let a11y_status = |rt: &Runtime<Host>| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some(STATUS))
            .map(|(_, n)| (n.role(), n.label().map(str::to_owned), n.live()))
    };
    let mut host = Host::new(20);
    host.coll.controllers.keyboard = Some(Box::new(Nav::default()));
    let mut rt = runtime(host);
    assert!(a11y_status(&rt).is_none());
    click(&mut rt, "row-1");
    assert!(a11y_status(&rt).is_none());
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    });
    rt.frame(DT);
    assert_eq!(
        a11y_status(&rt),
        Some((
            rune::accesskit::Role::Status,
            Some("20 items selected".into()),
            Some(rune::accesskit::Live::Polite)
        ))
    );
    rt.state.src.insert_top(5);
    sync_complete(&mut rt);
    rt.frame(DT);
    assert_eq!(status(&rt), "20 items selected");
    click(&mut rt, "row-1");
    assert!(a11y_status(&rt).is_none());

    let log = Rc::new(RefCell::new(Log::default()));
    let mut host = Host::new(40);
    host.coll.controllers.pointer = Some(Box::new(Pointer {
        log: log.clone(),
        ..Pointer::default()
    }));
    host.coll.controllers.marquee = Some(Box::new(Band {
        log,
        selecting: true,
        ..Band::default()
    }));
    let mut rt = runtime(host);
    let [x, y, _, h] = vis(&rt, "row-1");
    shift_down(&mut rt, x + 30.0, y + h / 2.0);
    for k in 1..=4 {
        move_to(&mut rt, x + 30.0, y + h / 2.0 + k as f32 * 26.0);
        assert_eq!(status(&rt), "");
    }
    rt.state.src.insert_top(2);
    sync_complete(&mut rt);
    rt.frame(DT);
    assert_eq!(status(&rt), "");
    rt.pointer_up(x + 30.0, y + h / 2.0 + 4.0 * 26.0);
    rt.frame(DT);
    assert_eq!(
        status(&rt),
        format!("{} items selected", rt.state.coll.selection.len())
    );
}

fn groups_of(n: usize, size: usize, label: &str) -> Groups {
    Groups::new(
        (0..n.div_ceil(size))
            .map(|g| Group::new(g as u64, format!("{label} {g}"), size.min(n - g * size))),
    )
}

fn grouped(n: usize, size: usize) -> Host {
    let mut host = Host::new(n);
    host.coll.set_groups(groups_of(n, size, "Group"));
    host
}

fn stuck(rt: &Runtime<Host>) -> (Option<String>, [f32; 4]) {
    let els = rt.elements();
    let part = els
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(STUCK))
        .expect("stuck");
    let label = els
        .iter()
        .find(|e| e.path.ends_with(&format!("{STUCK}/{LABEL}")))
        .and_then(|e| e.text.clone());
    (label, part.visible)
}

#[test]
fn grouped_lines_stuck_header_regroup_and_drops() {
    let mut rt = runtime(grouped(100, 10));
    click(&mut rt, "row-12");
    let head = a11y_node(&rt, &header_key(1)).unwrap();
    assert!(
        head.contains(r#""role":"heading""#)
            && head.contains(r#""name":"Group 1""#)
            && a11y_node(&rt, "row-12")
                .unwrap()
                .contains(r#""position":13"#)
            && a11y_node(&rt, ROWS).unwrap().contains(r#""setSize":100"#)
            && a11y_node(&rt, STUCK).is_none()
    );

    click(&mut rt, &header_key(1));
    assert!(sel(&rt).is_empty());
    let h = row_h(&rt);
    scroll_to(&mut rt, 5.0 * h);
    click(&mut rt, "row-6");
    let vp = rt.state.coll.viewport();
    click_at(&mut rt, vp.x + 40.0, vp.y + h / 2.0);
    assert!(sel(&rt).is_empty());
    click_at(&mut rt, vp.x + 40.0, vp.y + h + h / 2.0);
    assert_eq!(cur(&rt), Some(id(5)));

    // Reveal & Up key stay clear of stuck header.
    let mut host = grouped(1_000, 10);
    host.coll.controllers.keyboard =
        Some(Box::new(crate::collection::keyboard::Keyboard::default()));
    let mut rt = runtime(host);
    let (h, vh) = (row_h(&rt), rt.state.coll.viewport().h);
    let line_of = |i: usize| (i + i / 10 + 1) as f32;
    let reveal = |rt: &mut Runtime<Host>, i: usize| {
        rt.update(move |s, tx| s.coll.reveal(SCOPE, &s.src, i, tx));
        settle(rt);
        off(rt)
    };
    scroll_to(&mut rt, 900.0 * h);
    assert_eq!(reveal(&mut rt, 500), (line_of(500) - 1.0) * h);
    assert_eq!(reveal(&mut rt, 0), 0.0);
    assert_eq!(reveal(&mut rt, 80) + vh, (line_of(80) + 1.0) * h);

    scroll_to(&mut rt, line_of(504) * h);
    let vp = rt.state.coll.viewport();
    click_at(&mut rt, vp.x + 40.0, vp.y + h + h / 2.0);
    press(&mut rt, Key::Up);
    settle(&mut rt);
    let shown = vis(&rt, "row-504");
    assert!(cur(&rt) == Some(id(504)) && shown[1] >= vp.y + h - 0.5 && shown[3] > h - 0.5);

    // Stuck header follows top group, pushes out, and runs 1 view per group crossed.
    thread_local! { static GROUP_VIEWS: Cell<usize> = const { Cell::new(0) }; }
    fn counted(s: &Host, cx: &mut Cx<Host>) -> El {
        GROUP_VIEWS.with(|v| v.set(v.get() + 1));
        view(s, cx)
    }
    let mut rt = Runtime::new(grouped(1_000, 10), counted, (W, H), Env::new(false, 1.0));
    rt.frame(0.0);
    settle(&mut rt);
    let (h, vp) = (row_h(&rt), rt.state.coll.viewport());
    let views = GROUP_VIEWS.with(Cell::get);
    let (mut pushed, mut hidden, mut groups) = (0, 0, std::collections::BTreeSet::new());
    for _ in 0..200 {
        rt.wheel(W / 2.0, H / 2.0, -7.0);
        rt.frame(DT);
        let offset = off(&rt);
        let top = (offset / h) as usize / 11;
        let extent = (((top + 1) * 11) as f32 * h - offset).clamp(0.0, h);
        let (label, rect) = stuck(&rt);
        groups.insert(top);
        if rect[3] < 0.5 {
            hidden += 1;
            continue;
        }
        assert!(
            label == Some(format!("Group {top}"))
                && (rect[1] + rect[3] - (vp.y + extent)).abs() < 0.6
        );
        pushed += usize::from(extent < h - 0.5);
    }
    let crossed = groups.len() - 1;
    assert!(
        crossed >= 3
            && pushed > 0
            && hidden <= crossed
            && GROUP_VIEWS.with(Cell::get) - views == crossed
    );

    // Regroup rekeys.
    let mut rt = runtime(grouped(100, 10));
    rt.update(|s, _| {
        s.coll.set_groups(Groups::new((0..10).map(|g| {
            Group::new(g, format!("Big {g}"), if g % 2 == 0 { 5 } else { 15 })
        })));
    });
    settle(&mut rt);
    let dy = vis(&rt, &header_key(1))[1] - vis(&rt, &header_key(0))[1];
    assert!(stuck(&rt).0.as_deref() == Some("Big 0") && (dy - 6.0 * row_h(&rt)).abs() < 0.5);

    // Drop over stuck header goes to background; drop over folder row below goes to folder.
    let mut host = grouped(100, 10);
    host.drops = true;
    let mut rt = runtime(host);
    let h = row_h(&rt);
    scroll_to(&mut rt, h);
    let vp = rt.state.coll.viewport();
    let drop_at = |rt: &mut Runtime<Host>, at: (f32, f32)| {
        rt.drag_files(vec!["/tmp/a.txt".into()], Some(at));
        rt.frame(DT);
        rt.drag_files_to(Some((at.0 + 1.0, at.1)));
        rt.frame(DT);
        let over = rt.state.coll.drop_over();
        rt.drop_files(vec!["/tmp/a.txt".into()], Some((at.0 + 1.0, at.1)));
        rt.frame(DT);
        over
    };
    assert_eq!(
        drop_at(&mut rt, (vp.x + 60.0, vp.y + h / 2.0)),
        Some(DropOver::Background)
    );
    let folder = centre_of(&rt, "row-10");
    drop_at(&mut rt, folder);
    assert_eq!(rt.state.dropped, [None, Some(id(10))]);

    // Restore completing into groups places cursor whole in view.
    let mut host = Host::new(30);
    host.coll.set_layout_key(7);
    host.coll.selection.select_only(&host.src, 12);
    let pos12 = host.coll.position(&host.src);
    let mut rt = runtime(Host::new(0));
    rt.update(move |s, tx| {
        s.src = FastSource::new(13);
        s.coll
            .enter(SCOPE, &s.src, Some(&pos12), Listing::Loading, tx);
    });
    settle(&mut rt);
    rt.update(|s, tx| {
        s.src = FastSource::new(30);
        s.coll.set_groups(groups_of(30, 2, "Pair"));
        s.coll
            .sync(SCOPE, &s.src, SyncRule::complete(CursorGone::Neighbor), tx);
    });
    settle(&mut rt);
    let vp = rt.state.coll.viewport();
    let shown = vis(&rt, "row-12");
    assert!(
        cur(&rt) == Some(id(12))
            && shown[3] > row_h(&rt) - 0.5
            && shown[1] + shown[3] <= vp.y + vp.h + 0.5
    );
}

fn wake_until(rt: &mut Runtime<Host>, limit: f64, done: impl Fn(&Host) -> bool) -> f64 {
    let mut t = 0.0;
    for _ in 0..200 {
        if t > limit || done(&rt.state) {
            break;
        }
        if rt.has_pending_input() {
            rt.frame(DT);
            t += DT;
            continue;
        }
        let Some(deadline) = rt.wake_deadline() else {
            break;
        };
        let dt = (deadline - rt.state.t).max(0.001);
        if t + dt > limit {
            break;
        }
        rt.frame(dt);
        t += dt;
    }
    t
}

fn rest_rt(n: usize, tick: bool, width: f32, parts: bool) -> Runtime<Host> {
    let mut host = Host::new(n);
    host.rest = true;
    host.width = width;
    host.parts = parts;
    let mut rt = Runtime::new(host, view, (W, H), Env::new(false, 1.0));
    rt.poll = Some(if tick {
        |s: &mut Host, t, tx| {
            s.t = t;
            s.coll.needs_tick() && collection(s).tick(s, tx)
        }
    } else {
        |s: &mut Host, t, _| {
            s.t = t;
            false
        }
    });
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

fn rested(rt: &Runtime<Host>) -> Vec<EntryId> {
    rt.state
        .rests
        .iter()
        .filter(|r| r.inside)
        .map(|r| r.id)
        .collect()
}

fn rest_on(rt: &mut Runtime<Host>, key: &str, dt: f64) -> (f32, f32) {
    let (x, y) = centre_of(rt, key);
    rt.pointer_move(x, y);
    rt.frame(dt);
    wake_until(rt, 1.0, |s| !s.rests.is_empty());
    (x, y)
}

fn start_reload_prune(rt: &mut Runtime<Host>, dt: f64, anchor: Option<EntryId>) {
    rt.update(move |s, tx| {
        if let Some(a) = anchor {
            s.anchor = Some(a);
        }
        let pos = s.coll.position(&s.src);
        s.coll
            .enter(SCOPE, &s.src, Some(&pos), Listing::Loading, tx);
        s.src = FastSource::new(0);
        s.version += 1;
    });
    rt.frame(dt);
    rt.frame(dt);
}

#[test]
fn rest_hover_delays_parts_and_suppression_rules() {
    let mut rt = rest_rt(30, false, W, false);
    let (x, y) = centre_of(&rt, "row-10");
    move_to(&mut rt, x, y);
    let enter_t = wake_until(&mut rt, 2.0, |s| !s.rests.is_empty());
    let r = &rt.state.rests[0];
    assert!(
        (0.48..0.52).contains(&enter_t)
            && r.inside
            && r.id == id(10)
            && &*r.collection == SCOPE
            && r.viewport == rt.state.coll.viewport()
    );
    let (fx, fy) = centre_of(&rt, "row-11");
    move_to(&mut rt, fx, fy);
    let leave_t = wake_until(&mut rt, 2.0, |s| s.rests.len() > 1);
    assert!((0.06..0.1).contains(&leave_t) && !rt.state.rests[1].inside);
    wake_until(&mut rt, 1.0, |_| false);
    assert_eq!(rt.state.rests.len(), 2);

    rt.update(|s, _| s.anchor = Some(id(3)));
    rt.frame(DT);
    let anchor = element(&rt, "anchor").unwrap();
    assert!(
        anchor.path.ends_with("row-3/anchor")
            && anchor.inert
            && !format!("{:?}", rt.accessibility_tree()).contains("anchor")
    );
    rt.pointer_move(x, y);
    rt.frame(0.2);
    move_to(&mut rt, fx, fy);
    wake_until(&mut rt, 1.0, |_| false);
    assert!(rt.state.rests.len() == 2 && rt.wake_deadline().is_none());

    // on_view tracks visible entries; parked scroll reports nothing; pruned rested row leaves immediately.
    let mut rt = rest_rt(300, false, W, false);
    assert_eq!(rt.state.views.last().unwrap().visible.first(), Some(&id(0)));
    let (px, py) = centre_of(&rt, "row-5");
    move_to(&mut rt, px, py);
    let h = element(&rt, "row-5").unwrap().rect[3];
    rt.update(|_, tx| tx.scroll_to_instant(viewport_path(SCOPE), 0.0, 5.0 * h));
    rt.frame(DT);
    rt.frame(DT);
    wake_until(&mut rt, 1.5, |_| false);
    assert!(rested(&rt).is_empty());
    rt.update(|_, tx| tx.scroll_to_instant(viewport_path(SCOPE), 0.0, 100.0 * h));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(
        rt.state.views.last().unwrap().visible.first(),
        Some(&id(100))
    );

    let mut rt = rest_rt(30, false, W, false);
    rest_on(&mut rt, "row-10", DT);
    rt.update(|s, _| {
        s.src = FastSource::new(5);
        s.version += 1;
    });
    rt.frame(DT);
    rt.frame(DT);
    let last = rt.state.rests.last().unwrap();
    assert!(last.id == id(10) && !last.inside && last.row == Rect::default());

    // Keyboard navigation and drag-end suppress pending rest until pointer moves onto another folder.
    for by_drag in [false, true] {
        let mut rt = rest_rt(30, false, W, false);
        if by_drag {
            let (x, y) = centre_of(&rt, "row-5");
            let (_, to) = centre_of(&rt, "row-10");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            for i in 1..=8 {
                move_to(&mut rt, x, y + (to - y) * i as f32 / 8.0);
            }
            rt.pointer_up(x, to);
            rt.frame(DT);
        } else {
            let (x, y) = centre_of(&rt, "row-10");
            move_to(&mut rt, x, y);
            rt.update(|s, _| s.coll.keyboard_moved());
        }
        wake_until(&mut rt, 1.0, |_| false);
        assert!(rested(&rt).is_empty());
        let (x0, y0) = centre_of(&rt, "row-0");
        move_to(&mut rt, x0, y0);
        wake_until(&mut rt, 1.0, |s| s.rests.iter().any(|r| r.inside));
        assert_eq!(rested(&rt), [id(0)]);
    }

    // hold_rest blocks inside-row move & immediate leave/reenter; waiting > leave delay re-arms arrival.
    for wait_outside in [false, true] {
        let mut rt = rest_rt(30, false, W, false);
        let (x, y) = centre_of(&rt, "row-10");
        move_to(&mut rt, x, y);
        rt.update(|s, _| s.coll.hold_rest());
        rt.pointer_leave();
        rt.frame(DT);
        if wait_outside {
            wake_until(&mut rt, 0.3, |_| false);
        }
        move_to(&mut rt, x, y);
        wake_until(&mut rt, 1.0, |s| s.rests.iter().any(|r| r.inside));
        assert_eq!(
            rested(&rt),
            if wait_outside { vec![id(10)] } else { vec![] }
        );
    }
}

fn assert_left(rt: &Runtime<Host>, target: EntryId) {
    let last = rt.state.rests.last().expect("leave");
    assert!(last.id == target && !last.inside);
}

#[test]
fn rest_reload_deferral_cancellation_and_system_drops() {
    // Scrolled stationary reload keeps rest with needs_tick cleared; pointer exit still leaves.
    let mut rt = rest_rt(300, true, W, false);
    let h = element(&rt, "row-0").unwrap().rect[3];
    rt.update(|_, tx| tx.scroll_to_instant(viewport_path(SCOPE), 0.0, 95.0 * h));
    for _ in 0..8 {
        rt.frame(DT);
    }
    rest_on(&mut rt, "row-100", DT);
    start_reload_prune(&mut rt, DT, None);
    assert!(!rt.state.coll.row_hover() && rt.state.rests.iter().all(|r| r.inside));
    reload_sync(&mut rt, 300);
    for _ in 0..10 {
        rt.frame(DT);
    }
    assert!(rt.state.rests.len() == 1 && rt.state.rests[0].inside && !rt.state.coll.needs_tick());
    let (fx, fy) = centre_of(&rt, "row-101");
    move_to(&mut rt, fx, fy);
    wake_until(&mut rt, 0.5, |s| s.rests.iter().any(|r| !r.inside));
    assert_left(&rt, id(100));

    // Shifted row flushes deferred leave; moving onto another folder during reload flushes & re-arms.
    let mut rt = rest_rt(30, true, W, false);
    rest_on(&mut rt, "row-10", DT);
    start_reload_prune(&mut rt, DT, Some(id(10)));
    rt.update(|s, tx| {
        let mut src = FastSource::new(30);
        src.insert_top(2);
        s.src = src;
        s.version += 1;
        s.coll.sync(SCOPE, &s.src, SyncRule::default(), tx);
    });
    rt.frame(DT);
    wake_until(&mut rt, 0.2, |s| s.rests.iter().any(|r| !r.inside));
    assert_left(&rt, id(10));

    let mut rt = rest_rt(30, true, W, false);
    let (x0, y0) = centre_of(&rt, "row-0");
    rest_on(&mut rt, "row-10", DT);
    start_reload_prune(&mut rt, DT, Some(id(10)));
    move_to(&mut rt, x0, y0);
    reload_sync(&mut rt, 30);
    rt.frame(DT);
    wake_until(&mut rt, 0.2, |s| {
        s.rests.iter().any(|r| r.id == id(10) && !r.inside)
    });
    wake_until(&mut rt, 1.0, |s| {
        s.rests.iter().any(|r| r.id == id(0) && r.inside)
    });
    assert!(
        rt.state.rests.iter().any(|r| r.id == id(10) && !r.inside)
            && rt.state.rests.iter().any(|r| r.id == id(0) && r.inside)
    );

    // Cancellation via cancel_restore, set_layout_key, pointer_down, enter flushes leave and stops ticking.
    for cancel in ["restore", "layout", "pointer", "enter"] {
        let mut rt = rest_rt(30, true, W, false);
        let (x, y) = rest_on(&mut rt, "row-10", DT);
        start_reload_prune(&mut rt, DT, None);
        match cancel {
            "restore" => rt.update(|s, _| s.coll.cancel_restore()),
            "layout" => rt.update(|s, _| s.coll.set_layout_key(99)),
            "pointer" => click_at(&mut rt, x, y),
            _ => rt.update(|s, tx| {
                s.src = FastSource::new(30);
                s.version += 1;
                s.coll.enter(SCOPE, &s.src, None, Listing::Complete, tx);
            }),
        }
        rt.frame(DT);
        wake_until(&mut rt, 0.2, |s| s.rests.iter().any(|r| !r.inside));
        assert_left(&rt, id(10));
        assert!(!rt.state.coll.needs_tick(), "{cancel}");
    }

    // System drag-drop suppression (refused + blurred accepted) drops arrival until moving onto another folder.
    for (blur, refuse) in [(false, true), (true, false)] {
        let mut rt = rest_rt(30, false, W, false);
        rt.update(move |s, _| {
            s.drops = true;
            s.refuse = refuse;
        });
        settle(&mut rt);
        let (x, y) = centre_of(&rt, "row-10");
        if blur {
            move_to(&mut rt, x, y);
            rt.window_focus(false);
            rt.frame(DT);
        }
        rt.drag_files(vec!["/tmp/a.txt".into()], Some((x, y)));
        rt.frame(DT);
        rt.drop_files(vec!["/tmp/a.txt".into()], Some((x, y)));
        rt.frame(DT);
        rt.update(|s, _| s.coll.hold_rest());
        assert_eq!(rt.state.dropped.is_empty(), refuse);
        if blur {
            rt.window_focus(true);
            rt.frame(DT);
        }
        move_to(&mut rt, x + 3.0, y);
        wake_until(&mut rt, 1.0, |_| false);
        assert!(rested(&rt).is_empty());
        if blur {
            let (x0, y0) = centre_of(&rt, "row-0");
            move_to(&mut rt, x0, y0);
            wake_until(&mut rt, 1.0, |s| s.rests.iter().any(|r| r.inside));
            assert_eq!(rested(&rt), [id(0)]);
        }
    }
}
