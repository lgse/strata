// SPDX-License-Identifier: MIT

mod fixture;
mod hooks;
mod x2;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use rune::runtime::ElementInfo;
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, TouchPhase, col, el, row};
use strata_kit::look::Look;

use self::fixture::FastSource;
use super::*;
use crate::collection::keyboard::Keyboard;
use crate::collection::marquee::Marquee;
use crate::collection::pointer::{PointerIntent, PointerSettings};
use crate::collection::selection::{CursorGone, Listing, SyncRule};
use crate::icons_grid::{GridLines, TileMetrics};

const W: f32 = 500.0;
const H: f32 = 400.0;
const SCOPE: &str = "list";
const DT: f64 = 1.0 / 60.0;

#[derive(Default)]
struct Opts {
    built: Rc<Cell<usize>>,
    parts: bool,
    read_only: bool,
    tile: Option<f32>,
    roles: Option<Roles>,
    drops: bool,
    dropped: Vec<Option<EntryId>>,
    rest: bool,
    anchor: Option<EntryId>,
    rests: Vec<RestReport>,
    t: f64,
    vanished: Vec<EntryId>,
    scrolled: Option<Rc<Cell<f32>>>,
    host_takes_keys: bool,
    single: bool,
    head_clicks: usize,
}

struct Host {
    src: FastSource,
    coll: CollectionState,
    look: Look,
    version: u64,
    width: f32,
    o: Opts,
}
impl Host {
    fn new(n: usize) -> Self {
        Self {
            src: FastSource::new(n),
            coll: CollectionState::new(),
            look: Look::fallback(false),
            version: 1,
            width: W,
            o: Opts::default(),
        }
    }
}

fn collection(s: &Host) -> Collection<Host> {
    let built = s.o.built.clone();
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
    }));
    if let Some(tile) = s.o.tile {
        c = c
            .lines(GridLines::new(TileMetrics::new(&s.look, tile, 2, false)))
            .roles(Roles::GRID_CELLS);
    }
    if s.o.parts {
        c = c
            .header(|_: &Host| {
                Some(
                    row().key("head").w_full().h(40.0).child(
                        el().key("head-btn")
                            .size(60.0, 40.0)
                            .on_press(|s: &mut Host| s.o.head_clicks += 1),
                    ),
                )
            })
            .header_defers_press(PointerSettings::default().drag_threshold)
            .overlay(|_: &Host| Some(el().key("band").w_full().h_full()));
    }
    if s.o.read_only {
        c = c.read_only().rename(
            |_: &Host| Some(id(2)),
            Slot::pure(|_: &Host, _| el().key("editor")),
        );
    }
    if let Some(roles) = s.o.roles {
        c = c.roles(roles);
    }
    if s.o.drops {
        c = c.on_drop(|s: &mut Host, t, _, _| s.o.dropped.push(t));
    }
    if s.o.rest {
        c = c.rest(
            Rest::new(
                |_: &Host, rcx| {
                    rcx.entry
                        .kind
                        .is_folder_like()
                        .then_some((Duration::from_millis(500), Duration::from_millis(80)))
                },
                |s: &mut Host, r, _| s.o.rests.push(r),
            )
            .part(
                |s: &Host, rcx| u64::from(s.o.anchor == Some(rcx.entry.id)),
                |s: &Host, rcx| {
                    (s.o.anchor == Some(rcx.entry.id)).then(|| {
                        el().key("anchor")
                            .pin(Some(10.0), Some(0.0), None, Some(0.0))
                            .w(0.0)
                    })
                },
            ),
        );
    }
    if !s.o.vanished.is_empty() {
        c = c.marks(|s: &Host, e| RowMarks {
            vanished: s.o.vanished.contains(&e),
            ..RowMarks::default()
        });
    }
    if let Some(sc) = &s.o.scrolled {
        let sc = sc.clone();
        c = c.on_scroll(move |p| sc.set(p.offset[1]));
    }
    if s.o.host_takes_keys {
        c = c.before_keys(|_: &mut Host, _, _| true);
    }
    c
}

fn id(i: u64) -> EntryId {
    EntryId::new(i)
}
fn view(s: &Host, _: &mut Cx<Host>) -> El {
    row()
        .size(W, H)
        .child(col().w(s.width).h_full().child(collection(s).build(s)))
}
fn mount(n: usize, f: impl FnOnce(&mut Host)) -> Runtime<Host> {
    let mut h = Host::new(n);
    f(&mut h);
    let mut rt = Runtime::new(h, view, (W, H), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(DT);
    rt
}
fn frames<S: 'static>(rt: &mut Runtime<S>, n: usize) {
    for _ in 0..n {
        rt.frame(DT);
    }
}
fn el_of<S: 'static>(rt: &Runtime<S>, k: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
}
fn a11y_contains<S: 'static>(rt: &Runtime<S>, ancestor: &str, descendant: &str) -> bool {
    let update = rt.accessibility_tree();
    let by_id: std::collections::HashMap<_, _> =
        update.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let Some((root_id, _)) = update
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(ancestor))
    else {
        return false;
    };
    let mut stack = vec![*root_id];
    while let Some(id) = stack.pop() {
        let Some(node) = by_id.get(&id) else { continue };
        for &child in node.children() {
            if by_id
                .get(&child)
                .is_some_and(|n| n.author_id() == Some(descendant))
            {
                return true;
            }
            stack.push(child);
        }
    }
    false
}
fn a11y<S: 'static>(rt: &Runtime<S>, k: &str) -> Option<String> {
    let mut st = vec![rt.accessibility_json()];
    while let Some(mut v) = st.pop() {
        st.extend(v["children"].as_array().into_iter().flatten().cloned());
        if v["key"] == k {
            v["children"].take();
            return Some(v.to_string());
        }
    }
    None
}
fn vis(rt: &Runtime<Host>, k: &str) -> [f32; 4] {
    el_of(rt, k).unwrap().visible
}
fn mid(rt: &Runtime<Host>, k: &str) -> (f32, f32) {
    let [x, y, w, h] = vis(rt, k);
    (x + w / 2.0, y + h / 2.0)
}
fn click_at<S: 'static>(rt: &mut Runtime<S>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}
fn click(rt: &mut Runtime<Host>, k: &str) {
    let (x, y) = mid(rt, k);
    click_at(rt, x, y);
}
fn drag(rt: &mut Runtime<Host>, a: (f32, f32), b: (f32, f32), steps: usize) {
    rt.pointer_down(a.0, a.1);
    rt.frame(DT);
    for k in 1..=steps {
        let t = k as f32 / steps as f32;
        rt.pointer_move(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        rt.frame(DT);
    }
    rt.pointer_up(b.0, b.1);
    rt.frame(DT);
}
fn press<S: 'static>(rt: &mut Runtime<S>, key: Key) {
    rt.key(KeyEvent::from(key));
    rt.frame(DT);
}
fn wheel(rt: &mut Runtime<Host>, x: f32, n: usize, d: f32) {
    for _ in 0..n {
        rt.wheel(x, H / 2.0, d);
        rt.frame(DT);
    }
    frames(rt, 30);
}
fn sync_now(rt: &mut Runtime<Host>) {
    rt.update(|s, tx| {
        s.coll
            .sync(SCOPE, &s.src, SyncRule::complete(CursorGone::Neighbor), tx);
    });
}
fn enter_now(rt: &mut Runtime<Host>, pos: Option<crate::collection::selection::Position>) {
    rt.update(move |s, tx| {
        s.coll
            .enter(SCOPE, &s.src, pos.as_ref(), Listing::Complete, tx);
    });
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

#[derive(Default)]
struct GlideSpy(bool);
impl PointerController for GlideSpy {
    fn pointer(&mut self, i: &PointerInput, cx: &mut Ctx<'_>) -> Flow {
        if i.phase == PointerPhase::Down && i.mods.shift {
            cx.emit(Effect::BeginMarquee {
                at: i.point,
                mods: i.mods,
            });
        }
        Flow::Handled
    }
}
impl MarqueeController for GlideSpy {
    fn begin(&mut self, _: Point, _: Mods, cx: &mut Ctx<'_>) {
        self.0 = true;
        cx.repaint();
    }
    fn moved(&mut self, _: Point, _: &mut Ctx<'_>) {}
    fn end(&mut self, cx: &mut Ctx<'_>) {
        self.0 = false;
        cx.repaint();
    }
    fn cancel(&mut self, _: &mut Ctx<'_>) -> bool {
        std::mem::replace(&mut self.0, false)
    }
    fn active(&self) -> bool {
        self.0
    }
    fn band(&self) -> Option<Rect> {
        None
    }
    fn reset(&mut self) {
        self.0 = false;
    }
    fn tick(&mut self, cx: &mut Ctx<'_>) -> Flow {
        if self.0 {
            cx.emit(Effect::Glide {
                y: cx.visible.y + 40.0,
                spring: rune::Spring::new(0.3, 0.0),
            });
            cx.emit(Effect::WakeAfter(Duration::ZERO));
        }
        Flow::Pass
    }
}

#[test]
fn pointer_vanished_scroll_a11y_and_single_selection_origin_drag() {
    let mut rt = mount(5, |_| {});
    click(&mut rt, "row-2");
    assert!(
        sel(&rt) == [id(2)]
            && rt
                .accessibility_json()
                .to_string()
                .contains(r#""activeDescendant":"row-2""#)
    );
    rt.state.o.vanished = vec![id(2)];
    rt.invalidate();
    frames(&mut rt, 5);
    let tree = rt.accessibility_tree();
    assert!(
        vis(&rt, "row-2")[3] > 0.0
            && a11y(&rt, "row-2").is_none()
            && a11y(&rt, "row-3").is_some()
            && tree
                .nodes
                .iter()
                .filter_map(|(_, n)| n.active_descendant())
                .all(|a| tree.nodes.iter().any(|(n, _)| *n == a))
    );
    click(&mut rt, "row-1");
    click(&mut rt, "row-2");
    assert!(sel(&rt).is_empty() && cur(&rt) == Some(id(1)));

    // AT Click selects & focuses; Describe follows version.
    let mut rt = Runtime::new(
        Host::new(20),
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
    frames(&mut rt, 3);
    assert!(rt.accessibility_action("row-3", rune::rune_a11y::Action::Click, None));
    rt.frame(DT);
    assert!(
        cur(&rt) == Some(id(3))
            && rt
                .elements()
                .iter()
                .any(|e| e.focused && e.key.as_deref() == Some(SCOPE))
            && a11y(&rt, "row-1")
                .unwrap()
                .contains(r#""description":"1 kB""#)
            && !a11y(&rt, "row-0").unwrap().contains(r#""description":"#)
    );
    rt.update(|s, _| s.version = 2);
    rt.frame(DT);
    assert!(
        a11y(&rt, "row-1")
            .unwrap()
            .contains(r#""description":"2 kB""#)
    );

    // Band from outside viewport selects only when multi-select is allowed (`multiple(false)`).
    fn orig(s: &Host) -> Collection<Host> {
        let c = collection(s);
        if s.o.single {
            c.settings(PointerSettings::default().multiple(false))
        } else {
            c
        }
    }
    for single in [false, true] {
        let mut h = Host::new(20);
        h.o.single = single;
        h.coll.controllers.pointer = Some(Box::new(PointerIntent::new()));
        h.coll.controllers.marquee = Some(Box::new(Marquee::new()));
        let mut rt = Runtime::new(
            h,
            |s: &Host, _| {
                row()
                    .size(W, H)
                    .child(
                        el().key("origin")
                            .w(60.0)
                            .h_full()
                            .on_drag(|s: &mut Host, d, tx| orig(s).origin_drag(s, (d, true), tx)),
                    )
                    .child(col().w(W - 60.0).h_full().child(orig(s).build(s)))
            },
            (W, H),
            Env::new(false, 1.0),
        );
        frames(&mut rt, 10);
        rt.state.coll.selection.select_only(&rt.state.src, 5);
        let rh = rt.state.look.row.list;
        drag(&mut rt, (30.0, 2.0), (120.0, 2.0 + rh * 2.5), 6);
        frames(&mut rt, 10);
        assert_eq!(
            sel(&rt),
            if single {
                vec![]
            } else {
                vec![id(0), id(1), id(2)]
            }
        );
    }
}

#[test]
fn read_only_incremental_rebuilds_and_100k_live_drag() {
    let mut rt = mount(5_000, |h| {
        h.o.drops = true;
        h.coll.controllers.keyboard = Some(Box::new(Keyboard::default()));
    });
    let at = mid(&rt, "row-0");
    rt.drag_files(vec!["/tmp/a.txt".into()], Some(at));
    rt.frame(DT);
    assert_eq!(rt.state.coll.drop_over(), Some(DropOver::Row(id(0))));
    rt.drag_files_leave();
    rt.update(|s, _| {
        s.o.read_only = true;
        s.o.roles = Some(Roles::GRID_ROWS);
        s.coll.set_drop_over(None);
    });
    frames(&mut rt, 5);
    assert!(el_of(&rt, "editor").is_none() && el_of(&rt, "row-3").unwrap().role == "row");
    rt.drag_files(vec!["/tmp/a.txt".into()], Some(at));
    rt.frame(DT);
    assert_eq!(rt.state.coll.drop_over(), None);
    click(&mut rt, "row-1");
    press(&mut rt, Key::End);
    frames(&mut rt, 30);
    assert!(
        cur(&rt) == Some(id(4_999))
            && rt.state.coll.keyboard_mode()
            && vis(&rt, "row-4999")[3] > 20.0
    );
    rt.state.o.host_takes_keys = true;
    rt.invalidate();
    rt.frame(DT);
    press(&mut rt, Key::Home);
    assert_eq!(cur(&rt), Some(id(4_999)));

    // Incremental 2-row rebuilds, 100k virtualization, zero-view scroll & live-only marquee glide.
    let mut rt = mount(200, |_| {});
    frames(&mut rt, 15);
    click(&mut rt, "row-3");
    frames(&mut rt, 5);
    let b0 = rt.state.o.built.get();
    click(&mut rt, "row-6");
    frames(&mut rt, 5);
    assert_eq!(rt.state.o.built.get() - b0, 2);

    thread_local! { static VIEWS: Cell<usize> = const { Cell::new(0) }; }
    fn counted(s: &Host, cx: &mut Cx<Host>) -> El {
        VIEWS.with(|v| v.set(v.get() + 1));
        view(s, cx)
    }
    let mut h = Host::new(100_000);
    let sc = Rc::new(Cell::new(0.0));
    h.o.scrolled = Some(sc.clone());
    h.coll.controllers.pointer = Some(Box::new(GlideSpy::default()));
    h.coll.controllers.marquee = Some(Box::new(GlideSpy::default()));
    let mut rt = Runtime::new(h, counted, (W, H), Env::new(false, 1.0));
    rt.check_live_only(false);
    rt.poll = Some(|s: &mut Host, _, tx| collection(s).tick(s, tx));
    rt.frame(0.0);
    frames(&mut rt, 10);
    assert!((5..200).contains(&rows(&rt).len()));
    let v0 = VIEWS.with(Cell::get);
    for _ in 0..40 {
        rt.wheel(W / 2.0, H / 2.0, -60.0);
        rt.frame(DT);
    }
    assert!(off(&rt) > 600.0 && (sc.get() - off(&rt)).abs() < 1.0 && VIEWS.with(Cell::get) == v0);
    let [x, y, _, rh] = rows(&rt)
        .into_iter()
        .find(|e| e.visible[1] > 40.0)
        .unwrap()
        .visible;
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    rt.pointer_down(x + 30.0, y + rh / 2.0);
    rt.frame(DT);
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
    let before = VIEWS.with(Cell::get);
    for k in 1..=8 {
        rt.pointer_move(x + 30.0, y + rh / 2.0 + k as f32 * 3.0);
        rt.frame(DT);
    }
    let from = off(&rt);
    frames(&mut rt, 25);
    let after = VIEWS.with(Cell::get);
    assert!(off(&rt) > from + 80.0 && rt.live_only_warnings().is_empty() && after == before);
    rt.pointer_up(x + 30.0, y + 200.0);
    rt.frame(DT);
    assert!(VIEWS.with(Cell::get) > after);
}

#[test]
fn sync_restore_reflow_header_status_and_grouped_rest() {
    let mut rt = mount(3_000, |_| {});
    wheel(&mut rt, W / 2.0, 20, -200.0);
    let target = rows(&rt)
        .into_iter()
        .find(|e| e.visible[1] > 150.0)
        .unwrap()
        .key
        .unwrap();
    click(&mut rt, &target);
    let shown = vis(&rt, &target);
    rt.state.src.insert_top(25);
    sync_now(&mut rt);
    frames(&mut rt, 15);
    assert_eq!(vis(&rt, &target), shown);

    // Position restore (same layout keeps scroll, different layout reveals cursor), reverse(), pending cancel.
    rt.update(|s, tx| {
        s.coll.selection.select_only(&s.src, 2_000);
        s.coll.reveal(SCOPE, &s.src, 2_000, tx);
    });
    frames(&mut rt, 30);
    let (offset, pos) = (off(&rt), rt.state.coll.position(&rt.state.src));
    enter_now(&mut rt, None);
    frames(&mut rt, 10);
    assert_eq!(off(&rt), 0.0);
    enter_now(&mut rt, Some(pos.clone()));
    frames(&mut rt, 15);
    assert!(off(&rt) == offset && cur(&rt) == Some(id(1_975)));
    enter_now(&mut rt, None);
    rt.state.coll.set_layout_key(7);
    frames(&mut rt, 10);
    enter_now(&mut rt, Some(pos.clone()));
    frames(&mut rt, 30);
    assert!(vis(&rt, "row-1975")[3] > 20.0);
    rt.state.src.reverse();
    sync_now(&mut rt);
    rt.frame(DT);
    assert_eq!(cur(&rt), Some(id(1_975)));

    // Grid roles, sync remove, and width tile reflow.
    let mut rt = mount(4_000, |h| h.o.tile = Some(80.0));
    frames(&mut rt, 5);
    assert!(
        rt.elements().iter().any(|e| e.role == "grid")
            && rt.elements().iter().any(|e| e.role == "gridcell")
    );
    wheel(&mut rt, W / 4.0, 20, -200.0);
    let key = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.role == "gridcell" && e.visible[1] > 180.0)
        .unwrap()
        .key
        .unwrap();
    let [x, y, _, h] = vis(&rt, &key);
    click_at(&mut rt, x + 20.0, y + h / 2.0);
    let shown = vis(&rt, &key);
    let (per, first) = (
        rt.state.coll.per_line(),
        rt.state.coll.visible_range().start + rt.state.coll.per_line(),
    );
    rt.state.src.remove(first..first + per);
    sync_now(&mut rt);
    frames(&mut rt, 20);
    assert_eq!(vis(&rt, &key), shown);
    rt.update(|s, _| s.width = 250.0);
    frames(&mut rt, 20);
    assert!(vis(&rt, &key)[3] > 20.0);

    // Header button, deferred blank drag marquee, status a11y announcement.
    let mut rt = mount(200, |h| {
        h.o.parts = true;
        h.coll.controllers.keyboard = Some(Box::new(Keyboard::default()));
        h.coll.controllers.pointer = Some(Box::new(PointerIntent::new()));
        h.coll.controllers.marquee = Some(Box::new(Marquee::new()));
    });
    click(&mut rt, "head-btn");
    assert_eq!(rt.state.o.head_clicks, 1);
    let ([hx, hy, hw, hh], rh) = (vis(&rt, "head"), vis(&rt, "row-0")[3]);
    drag(
        &mut rt,
        (hx + hw - 40.0, hy + hh / 2.0),
        (hx + hw - 65.0, hy + hh + rh * 2.5),
        5,
    );
    frames(&mut rt, 10);
    assert_eq!(sel(&rt), [id(0), id(1), id(2)]);
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    });
    rt.frame(DT);
    let st = rt
        .accessibility_tree()
        .nodes
        .into_iter()
        .find(|(_, n)| n.author_id() == Some(STATUS))
        .map(|(_, n)| (n.role(), n.label().map(str::to_owned), n.live()));
    assert_eq!(
        st,
        Some((
            rune::rune_a11y::Role::Status,
            Some("200 items selected".into()),
            Some(rune::rune_a11y::Live::Polite)
        ))
    );
    assert!(
        !a11y_contains(&rt, SCOPE, "head")
            && !a11y_contains(&rt, SCOPE, "head-btn")
            && !a11y_contains(&rt, SCOPE, STATUS)
            && a11y_contains(&rt, SCOPE, "row-0")
    );

    // Grouped stuck header, drops, regroup, and rest hover delays + reload deferral.
    let mut rt = mount(100, |h| {
        h.coll.set_groups(Groups::new(
            (0..10).map(|g| Group::new(g, format!("Group {g}"), 10)),
        ));
        h.o.drops = true;
        h.coll.controllers.keyboard = Some(Box::new(Keyboard::default()));
    });
    click(&mut rt, "row-12");
    assert!(
        a11y(&rt, &header_key(1))
            .unwrap()
            .contains(r#""role":"heading""#)
            && a11y(&rt, STUCK).is_none()
    );
    let h = rt.state.look.row.list;
    rt.update(move |_, tx| tx.scroll_to_instant(keys::viewport_path(SCOPE), 0.0, 5.0 * h));
    frames(&mut rt, 10);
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
    let folder = mid(&rt, "row-10");
    drop_at(&mut rt, folder);
    assert_eq!(rt.state.o.dropped, [None, Some(id(10))]);
    click_at(&mut rt, vp.x + 40.0, vp.y + h + h / 2.0);
    press(&mut rt, Key::Up);
    frames(&mut rt, 10);
    assert!(vis(&rt, &row_key(cur(&rt).unwrap()))[1] >= vp.y + h - 0.5);

    rt.update(|s, tx| {
        tx.scroll_to_instant(keys::viewport_path(SCOPE), 0.0, 0.0);
        s.coll.set_groups(Groups::new((0..10).map(|g| {
            Group::new(g, format!("Big {g}"), if g % 2 == 0 { 5 } else { 15 })
        })));
    });
    frames(&mut rt, 10);
    assert!((vis(&rt, &header_key(1))[1] - vis(&rt, &header_key(0))[1] - 6.0 * h).abs() < 0.5);

    let wake_until = |rt: &mut Runtime<Host>, limit: f64, done: &dyn Fn(&Host) -> bool| -> f64 {
        let mut t = 0.0;
        for _ in 0..200 {
            if t > limit || done(&rt.state) {
                break;
            }
            let dt = if rt.has_pending_input() {
                DT
            } else {
                let Some(due) = rt.wake_deadline() else { break };
                (due - rt.state.o.t).max(0.001)
            };
            if t + dt > limit {
                break;
            }
            rt.frame(dt);
            t += dt;
        }
        t
    };
    let rest_rt = |n: usize| {
        let mut h = Host::new(n);
        h.o.rest = true;
        let mut rt = Runtime::new(h, view, (W, H), Env::new(false, 1.0));
        rt.poll = Some(|s: &mut Host, t, tx| {
            s.o.t = t;
            s.coll.needs_tick() && collection(s).tick(s, tx)
        });
        rt.frame(0.0);
        frames(&mut rt, 10);
        rt
    };
    let mut rt = rest_rt(300);
    let (x, y) = mid(&rt, "row-10");
    rt.pointer_move(x, y);
    rt.frame(DT);
    let t = wake_until(&mut rt, 2.0, &|s| !s.o.rests.is_empty());
    assert!(
        (0.48..0.52).contains(&t) && rt.state.o.rests[0].inside && rt.state.o.rests[0].id == id(10)
    );
    let (fx, fy) = mid(&rt, "row-11");
    rt.pointer_move(fx, fy);
    rt.frame(DT);
    let lt = wake_until(&mut rt, 2.0, &|s| s.o.rests.len() > 1);
    assert!((0.06..0.1).contains(&lt) && !rt.state.o.rests[1].inside);
    rt.update(|s, _| s.o.anchor = Some(id(3)));
    rt.frame(DT);
    let anchor = el_of(&rt, "anchor").unwrap();
    assert!(anchor.path.ends_with("row-3/anchor") && anchor.inert);

    // Keyboard suppression + shifted reload flushes leave.
    let mut rt = rest_rt(30);
    let (x, y) = mid(&rt, "row-0");
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.update(|s, _| s.coll.keyboard_moved());
    wake_until(&mut rt, 0.7, &|_| false);
    assert!(rt.state.o.rests.is_empty());
    let (fx, fy) = mid(&rt, "row-10");
    rt.pointer_move(fx, fy);
    rt.frame(DT);
    wake_until(&mut rt, 1.0, &|s| s.o.rests.iter().any(|r| r.inside));
    rt.update(|s, tx| {
        s.o.anchor = Some(id(10));
        let pos = s.coll.position(&s.src);
        s.coll
            .enter(SCOPE, &s.src, Some(&pos), Listing::Loading, tx);
        s.src = FastSource::new(0);
        s.version += 1;
    });
    frames(&mut rt, 2);
    rt.update(|s, tx| {
        let mut src = FastSource::new(30);
        src.insert_top(2);
        s.src = src;
        s.version += 1;
        s.coll.sync(SCOPE, &s.src, SyncRule::default(), tx);
    });
    rt.frame(DT);
    wake_until(&mut rt, 0.2, &|s| {
        s.o.rests.iter().any(|r| r.id == id(10) && !r.inside)
    });
    assert!(rt.state.o.rests.iter().any(|r| r.id == id(10) && !r.inside));
}

#[test]
fn touch_tap_selects_swipe_scrolls_without_selecting() {
    let mut rt = mount(40, |h| {
        h.coll.controllers.pointer = Some(Box::new(PointerIntent::new()));
    });
    let (x, y) = mid(&rt, "row-2");
    assert_eq!(off(&rt), 0.0);

    rt.touch(1, TouchPhase::Started, x, y, 0.0);
    for i in 1..=6 {
        rt.touch(
            1,
            TouchPhase::Moved,
            x + i as f32,
            y - 20.0 * i as f32,
            i as f64 * 0.01,
        );
    }
    rt.touch(1, TouchPhase::Ended, x + 6.0, y - 120.0, 0.07);
    rt.frame(DT);
    let panned = off(&rt);
    assert!(
        panned >= 80.0,
        "vertical touch swipe must pan the listing, got {panned}"
    );
    assert!(sel(&rt).is_empty(), "swiped touch must not select a row");

    let mut rt = mount(40, |h| {
        h.o.parts = true;
        h.coll.controllers.pointer = Some(Box::new(PointerIntent::new()));
    });
    let (x, y) = mid(&rt, "row-5");
    rt.touch(2, TouchPhase::Started, x, y, 1.0);
    rt.touch(2, TouchPhase::Moved, x + 50.0, y + 4.0, 1.02);
    rt.touch(2, TouchPhase::Ended, x + 50.0, y + 4.0, 1.04);
    rt.frame(DT);
    assert!(
        sel(&rt).is_empty(),
        "horizontal touch swipe must not select (scroll only): {:?}",
        sel(&rt)
    );

    let (x, y) = mid(&rt, "row-8");
    rt.touch(3, TouchPhase::Started, x, y, 2.0);
    rt.touch(3, TouchPhase::Moved, x + 1.0, y + 1.0, 2.01);
    rt.touch(3, TouchPhase::Ended, x + 1.0, y + 1.0, 2.02);
    rt.frame(DT);
    assert_eq!(sel(&rt), [id(8)], "touch tap within slop must still select");

    let [hx, hy, hw, hh] = vis(&rt, "head");
    let (x, y) = (hx + hw - 40.0, hy + hh / 2.0);
    rt.touch(4, TouchPhase::Started, x, y, 3.0);
    rt.touch(4, TouchPhase::Ended, x, y, 3.02);
    rt.frame(DT);
    assert_eq!(
        sel(&rt),
        [id(8)],
        "a header tap is a header click, not a blank press"
    );
}

#[test]
fn entry_dim_opacity_combines_hidden_and_dimmed_without_multiplying_and_respects_floor() {
    let mut look = Look::fallback(false);
    fn make_rcx(look: &Look, hidden: bool, dimmed: bool) -> RowCx<'_> {
        RowCx {
            index: 0,
            entry: crate::contract::Entry {
                id: id(1),
                name: ".env",
                display_name: None,
                kind: crate::contract::EntryKind::File,
                icon: "",
                thumbnail: None,
                glyph: None,
                color: None,
                hidden,
            },
            state: RowState {
                marks: RowMarks {
                    dimmed,
                    ..RowMarks::default()
                },
                ..RowState::default()
            },
            look,
            scope: "list",
            hover_live: false,
        }
    }

    let hidden_default = strata_kit::slots::collection::hidden_opacity(&look);
    let dimmed_default = strata_kit::slots::collection::dimmed_opacity(&look);
    assert_eq!(entry_dim_opacity(&make_rcx(&look, false, false)), 1.0);
    assert_eq!(
        entry_dim_opacity(&make_rcx(&look, true, false)),
        hidden_default
    );
    assert_eq!(
        entry_dim_opacity(&make_rcx(&look, false, true)),
        dimmed_default
    );
    assert_eq!(
        entry_dim_opacity(&make_rcx(&look, true, true)),
        hidden_default.min(dimmed_default).max(0.45)
    );

    // Low overrides still clamp combined hidden+dimmed at the 0.45 readability floor.
    strata_kit::tokens::set(
        &mut look,
        "collection.hidden.opacity",
        strata_kit::tokens::Value::Number(0.30),
    )
    .unwrap();
    strata_kit::tokens::set(
        &mut look,
        "collection.dimmed.opacity",
        strata_kit::tokens::Value::Number(0.35),
    )
    .unwrap();
    assert!((entry_dim_opacity(&make_rcx(&look, true, false)) - 0.30).abs() < 1e-6);
    assert!((entry_dim_opacity(&make_rcx(&look, false, true)) - 0.35).abs() < 1e-6);
    assert!((entry_dim_opacity(&make_rcx(&look, true, true)) - 0.45).abs() < 1e-6);
}

#[test]
fn name_color_tints_labels_across_selection_and_active_path_and_preserves_matches() {
    use crate::contract::{EntryKind, ListEntry, ListSource};

    struct TintHost {
        src: ListSource,
        coll: CollectionState,
        look: Look,
        active_path: Option<EntryId>,
        tint_version: u64,
        tint_active: bool,
    }

    let entries = vec![
        ListEntry::new(id(1), "modified.rs", EntryKind::File, ""),
        ListEntry::new(id(2), "selected.rs", EntryKind::File, ""),
        ListEntry::new(id(3), "active_dir", EntryKind::Folder, ""),
    ];
    let mut coll = CollectionState::new();
    let src = ListSource::new(entries);
    coll.selection.select_only(&src, 1);
    let host = TintHost {
        src,
        coll,
        look: Look::fallback(false),
        active_path: Some(id(3)),
        tint_version: 1,
        tint_active: true,
    };
    let mut rt = Runtime::new(
        host,
        |s: &TintHost, _: &mut Cx<TintHost>| {
            Collection::new(
                "tint",
                |s: &TintHost| (&s.src, &s.coll),
                |s: &mut TintHost| (&s.src, &mut s.coll),
                |s: &TintHost| &s.look,
                |_: &TintHost| 1,
            )
            .marks(|s: &TintHost, entry_id| RowMarks {
                active_path: s.active_path == Some(entry_id),
                name_matches: NameMatches::new(std::iter::once(0..3)),
                ..RowMarks::default()
            })
            .name_color(NameColorSlot::new(
                |s: &TintHost, _| s.tint_version,
                |s: &TintHost, rcx| s.tint_active.then_some(rcx.look.kit.c.warning.fg),
            ))
            .build(s)
        },
        (400.0, 200.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(DT);

    let glyph_colors_in = |rt: &Runtime<TintHost>, row_id: u64| -> Vec<[f32; 4]> {
        let needle = format!("/row-{row_id}/");
        let label = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(LABEL) && e.path.contains(&needle))
            .expect("label");
        let [x, y, w, h] = label.rect;
        rt.instances
            .iter()
            .filter(|i| {
                i.params[1] == rune::render::KIND_GLYPH
                    && i.rect[0] >= x - 1.0
                    && i.rect[0] <= x + w + 1.0
                    && i.rect[1] >= y - 1.0
                    && i.rect[1] <= y + h + 1.0
            })
            .map(|i| i.fill)
            .collect()
    };
    let to_srgb = |c: f32| {
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    };
    let matches_color = |got: [f32; 4], want: rune::Color| {
        (got[0] - to_srgb(want.r)).abs() < 0.02
            && (got[1] - to_srgb(want.g)).abs() < 0.02
            && (got[2] - to_srgb(want.b)).abs() < 0.02
    };

    let warn = rt.state.look.kit.c.warning.fg;
    let base = rt.state.look.kit.c.text_base;
    let match_ink = rt
        .state
        .look
        .transparency
        .opaque(rt.state.look.kit.c.bg_base);

    // Unselected row 1: carries BOTH name_matches highlighted span and warning.fg tint.
    let c1 = glyph_colors_in(&rt, 1);
    assert!(
        c1.iter().any(|&c| matches_color(c, warn))
            && c1.iter().any(|&c| matches_color(c, match_ink)),
        "unselected row must preserve match highlight alongside semantic name tint; got={c1:?} warn={warn:?} match_ink={match_ink:?}"
    );
    // Selected row 2 and active_path row 3: keep semantic warning tint on Strata's translucent
    // selection wash alongside match highlights.
    for row_id in [2, 3] {
        let cs = glyph_colors_in(&rt, row_id);
        assert!(
            cs.iter().any(|&c| matches_color(c, warn))
                && cs.iter().any(|&c| matches_color(c, match_ink)),
            "row {row_id} must preserve semantic name tint alongside match highlight; got={cs:?}"
        );
    }

    // Bumping name_color version invalidates row memo and restores base text color.
    rt.update(|s, tx| {
        tx.instant();
        s.tint_active = false;
        s.tint_version += 1;
    });
    rt.frame(DT);
    let c1_after = glyph_colors_in(&rt, 1);
    assert!(
        c1_after.iter().any(|&c| matches_color(c, base))
            && !c1_after.iter().any(|&c| matches_color(c, warn))
    );
}
