// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, PointerButton, Runtime, ScrollPos, Spring, Tx, col};
use strata_kit::look::Look;

use super::machine::{Machine, Out};
use super::{Autoscroll, AutoscrollPointer, AutoscrollSettings, Start, Target, speed};
use crate::collection::element::{
    Ctx, Effect, Flow, Hit, PointerController, PointerInput, PointerPhase, Region, Settings,
};
use crate::contract::{
    EntryId, EntryKind, EntrySource as _, ListEntry, ListSource, Point, Rect, UniformRows,
};
use crate::scroll::ScrollFeed;

const S: AutoscrollSettings = AutoscrollSettings::STRATA;

#[derive(Debug, PartialEq)]
enum Req {
    Glide(String, f32, f32),
    Jump(String, f32, f32),
    Stop(String),
    Wake,
}

#[derive(Default)]
struct Rec(Vec<Req>);

impl Out for Rec {
    fn glide(&mut self, p: &str, x: f32, y: f32, _: Spring) {
        self.0.push(Req::Glide(p.into(), x, y));
    }
    fn jump(&mut self, p: &str, x: f32, y: f32) {
        self.0.push(Req::Jump(p.into(), x, y));
    }
    fn stop(&mut self, p: &str) {
        self.0.push(Req::Stop(p.into()));
    }
    fn wake(&mut self) {
        self.0.push(Req::Wake);
    }
}

fn feed(offset: [f32; 2], max: [f32; 2]) -> ScrollFeed {
    let f = ScrollFeed::new();
    let mut p = ScrollPos::default();
    (p.offset, p.max, p.viewport, p.drawn) = (offset, max, [800.0, 600.0], [800.0, 600.0]);
    f.set(p);
    f
}

fn start(m: &mut Machine, targets: Vec<Target>) -> bool {
    let s = Start {
        owner: "list".into(),
        anchor: Point::new(400.0, 300.0),
        viewport: Rect::new(0.0, 0.0, 800.0, 600.0),
        targets,
    };
    m.start(s, S)
}

fn running(y: f32) -> (Machine, ScrollFeed) {
    let f = feed([0.0, y], [0.0, 10_000.0]);
    let mut m = Machine::default();
    assert!(start(
        &mut m,
        vec![Target::vertical("list/viewport", f.clone())]
    ));
    (m, f)
}

#[test]
fn speed_curve_and_machine_motion_axes_and_stops() {
    assert!(speed(12.0, &S) == 0.0 && speed(-12.0, &S) == 0.0);
    assert!(speed(12.5, &S) > 0.0 && speed(-12.5, &S) < 0.0);
    assert!((speed(232.0, &S) * 0.016 - 32.0).abs() < 1e-3);
    assert!((speed(600.0, &S) * 0.016 - 32.0).abs() < 1e-3);
    assert!(speed(50.0, &S) < speed(120.0, &S) && speed(120.0, &S) < speed(200.0, &S));

    // Fits viewport guard & single owner guard.
    let mut m = Machine::default();
    assert!(!start(
        &mut m,
        vec![Target::vertical(
            "list/viewport",
            feed([0.0, 0.0], [0.0, 0.0])
        )]
    ));
    let (mut m, f) = running(1000.0);
    assert!(!start(&mut m, vec![Target::vertical("other", f)]) && m.owner() == Some("list"));

    // Dead zone, glide down/up, animations-off jump, return-to-dead-zone stop, end-of-scroll sleep.
    let mut out = Rec::default();
    assert!(!m.track(Point::new(400.0, 310.0)) && !m.step(0.0, true, &mut out) && out.0.is_empty());
    assert!(m.track(Point::new(400.0, 450.0)));
    m.step(0.0, true, &mut out);
    assert!(
        matches!(&out.0[..], [Req::Glide(p, _, y), Req::Wake] if p == "list/viewport" && *y > 1000.0)
    );
    assert!(!m.track(Point::new(400.0, 460.0)));
    out.0.clear();
    m.track(Point::new(400.0, 150.0));
    m.step(1.0 / 60.0, true, &mut out);
    assert!(matches!(out.0[0], Req::Glide(_, _, y) if y < 1000.0));

    let (mut m, f) = running(1000.0);
    m.track(Point::new(400.0, 532.0));
    out.0.clear();
    m.step(0.0, false, &mut out);
    assert!(matches!(out.0[0], Req::Jump(_, _, y) if (y - (1000.0 + 2000.0 / 60.0)).abs() < 0.01));
    let mut p = f.get();
    p.offset[1] = 1040.0;
    f.set(p);
    m.track(Point::new(400.0, 305.0));
    out.0.clear();
    m.step(1.0 / 60.0, true, &mut out);
    assert_eq!(out.0, [Req::Stop("list/viewport".into())]);

    let (mut m, _) = running(10_000.0);
    assert!(!m.track(Point::new(400.0, 500.0)) && m.track(Point::new(400.0, 100.0)));

    // Multi-axis targets + partial stop when one target hits its end.
    let mut m = Machine::default();
    assert!(start(
        &mut m,
        vec![Target::both("grid", feed([500.0, 500.0], [2000.0, 2000.0]))]
    ));
    m.track(Point::new(250.0, 450.0));
    out.0.clear();
    m.step(0.0, true, &mut out);
    assert!(matches!(out.0[0], Req::Glide(_, x, y) if x < 500.0 && y > 500.0));

    let down = feed([0.0, 0.0], [0.0, 10_000.0]);
    let side = feed([0.0, 0.0], [900.0, 0.0]);
    let mut m = Machine::default();
    assert!(start(
        &mut m,
        vec![
            Target::vertical("v", down),
            Target::horizontal("h", side.clone())
        ]
    ));
    m.track(Point::new(700.0, 600.0));
    m.step(0.0, true, &mut Rec::default());
    side.set(feed([900.0, 0.0], [900.0, 0.0]).get());
    out.0.clear();
    m.step(1.0 / 60.0, true, &mut out);
    assert!(out.0.contains(&Req::Stop("h".into())));
    out.0.clear();
    m.step(2.0 / 60.0, true, &mut out);
    assert!(!out.0.contains(&Req::Stop("h".into())));
    assert!(
        out.0
            .iter()
            .any(|q| matches!(q, Req::Glide(p, ..) if p == "v"))
    );

    // Stop lifecycle: stop_now, request_stop (moving vs dead zone), stop_gone.
    let (mut m, _) = running(1000.0);
    m.track(Point::new(400.0, 500.0));
    m.step(0.0, true, &mut Rec::default());
    out.0.clear();
    assert!(m.stop_now(&mut out) && out.0 == [Req::Stop("list/viewport".into())] && !m.active());
    assert!(!m.step(0.1, true, &mut out));

    let (mut m, _) = running(1000.0);
    m.track(Point::new(400.0, 500.0));
    m.step(0.0, true, &mut Rec::default());
    m.request_stop();
    out.0.clear();
    assert!(
        m.active()
            && m.step(1.0 / 60.0, true, &mut out)
            && matches!(out.0[..], [Req::Stop(..)])
            && !m.active()
    );

    let (mut m, _) = running(1000.0);
    m.request_stop();
    assert!(!m.active());

    let (mut m, _) = running(0.0);
    assert!(!m.stop_gone(Some("other")) && m.stop_gone(Some("list")) && !m.active());
}

struct Inner(Rc<RefCell<Vec<PointerButton>>>);
impl PointerController for Inner {
    fn pointer(&mut self, i: &PointerInput, _: &mut Ctx<'_>) -> Flow {
        if i.phase == PointerPhase::Down {
            self.0.borrow_mut().push(i.button);
        }
        Flow::Handled
    }
}

struct Rig {
    source: ListSource,
    geometry: UniformRows,
    selection: crate::collection::selection::Selection,
    heard: Rc<RefCell<Vec<PointerButton>>>,
    auto: Autoscroll,
    pointer: AutoscrollPointer,
}

impl Rig {
    fn with(len: usize, sideways: Option<Target>) -> Self {
        let entries = (0..len as u64)
            .map(|i| {
                ListEntry::new(
                    EntryId::new(i + 1),
                    format!("f{i}"),
                    EntryKind::File,
                    "file",
                )
            })
            .collect();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let auto = Autoscroll::new();
        let f = feed([0.0, 0.0], [0.0, (len as f32 * 28.0 - 600.0).max(0.0)]);
        let mut pointer = AutoscrollPointer::new(
            Some(Box::new(Inner(heard.clone()))),
            auto.clone(),
            "list",
            f,
        );
        if let Some(t) = sideways {
            pointer = pointer.sideways(t);
        }
        Self {
            source: ListSource::new(entries),
            geometry: UniformRows::new(len, 28.0, 800.0).viewport_height(600.0),
            selection: crate::collection::selection::Selection::new(),
            heard,
            auto,
            pointer,
        }
    }
    fn press(&mut self, button: PointerButton, x: f32, y: f32) -> (Flow, Vec<Effect>) {
        let index = (y / 28.0) as usize;
        let hit = Hit {
            index: (index < self.source.len()).then_some(index),
            region: Region::Gutter,
        };
        let mut input = PointerInput::new(PointerPhase::Down, button, Point::new(x, y), hit);
        input.window = Point::new(x, y + 40.0);
        let mut settings = Settings::default();
        settings.insert(S);
        let mut cx = Ctx::new(
            &self.source,
            &self.geometry,
            Rect::new(0.0, 0.0, 800.0, 600.0),
            0.0,
            &mut self.selection,
        )
        .window_origin(Point::new(0.0, 40.0))
        .with_settings(Rc::new(settings));
        let flow = self.pointer.pointer(&input, &mut cx);
        (flow, cx.effects().to_vec())
    }
}

#[test]
fn decorator_routing_sideways_multi_stop_and_shield_escape() {
    // Non-overflowing: background & row pass through; margin swallows without starting.
    let mut r = Rig::with(10, None);
    r.press(PointerButton::Middle, 400.0, 500.0);
    assert!(!r.auto.active() && *r.heard.borrow() == [PointerButton::Middle]);
    r.heard.borrow_mut().clear();
    r.press(PointerButton::Middle, 2.0, 100.0);
    assert!(!r.auto.active() && r.heard.borrow().is_empty());

    // Overflowing: row passes to inner; margin starts; click stops & swallows; reset clears.
    let mut r = Rig::with(1000, None);
    r.press(PointerButton::Middle, 300.0, 300.0);
    assert!(!r.auto.active() && *r.heard.borrow() == [PointerButton::Middle]);
    r.heard.borrow_mut().clear();
    r.press(PointerButton::Middle, 2.0, 300.0);
    assert!(r.auto.active() && r.heard.borrow().is_empty());
    assert_eq!(
        r.auto.shown(),
        Some((Point::new(2.0, 340.0), Rect::new(0.0, 40.0, 800.0, 600.0)))
    );
    let (flow, effects) = r.press(PointerButton::Primary, 300.0, 100.0);
    assert!(flow == Flow::Handled && !r.auto.active() && r.heard.borrow().is_empty());
    assert!(!effects.iter().any(|e| matches!(e, Effect::ScrollTo { .. })));
    r.press(PointerButton::Middle, 2.0, 300.0);
    r.pointer.reset();
    assert!(!r.auto.active() && r.auto.shown().is_none());

    // Sideways-only & multi-target stop.
    let mut r = Rig::with(
        10,
        Some(Target::horizontal(
            "list-scroll",
            feed([0.0, 0.0], [900.0, 0.0]),
        )),
    );
    r.press(PointerButton::Middle, 2.0, 100.0);
    r.auto.track(Point::new(300.0, 640.0));
    let mut rec = Rec::default();
    r.auto.0.borrow_mut().step(0.0, true, &mut rec);
    assert!(
        matches!(&rec.0[..], [Req::Glide(p, x, y), ..] if p == "list-scroll" && *x > 0.0 && *y == 0.0)
    );

    let mut r = Rig::with(
        1000,
        Some(Target::horizontal(
            "list-scroll",
            feed([0.0, 0.0], [900.0, 0.0]),
        )),
    );
    r.press(PointerButton::Middle, 2.0, 300.0);
    r.auto.track(Point::new(300.0, 640.0));
    r.auto.0.borrow_mut().step(0.0, true, &mut Rec::default());
    r.press(PointerButton::Primary, 300.0, 100.0);
    rec.0.clear();
    r.auto.0.borrow_mut().step(1.0 / 60.0, true, &mut rec);
    assert!(
        !r.auto.active()
            && rec.0
                == [
                    Req::Stop("list/viewport".into()),
                    Req::Stop("list-scroll".into())
                ]
    );

    // Shield stops on Escape routed through modal key-preview Ctrl+[ alias.
    struct Host {
        auto: Autoscroll,
        look: Look,
        stops: Vec<super::Stop>,
    }
    fn preview(_: &mut Host, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.mods.ctrl && ev.key == Key::Command('[') {
            tx.send_key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            return true;
        }
        false
    }
    fn view(s: &Host, _: &mut Cx<Host>) -> El {
        let mut root = col().size(800.0, 600.0).on_key_preview(preview).child(
            col()
                .key("list/viewport")
                .size(800.0, 600.0)
                .scroll_xy()
                .child(col().size(800.0, 4_000.0)),
        );
        if let Some(sh) = crate::key_preview::with_modal_key_preview(preview, || {
            super::Shield::new(|h: &Host| &h.auto, |h: &Host| &h.look)
                .on_stop(|h: &mut Host, r| h.stops.push(r))
                .build(s)
        }) {
            root = root.child(sh);
        }
        root
    }
    let auto = Autoscroll::new();
    let targets = vec![Target::vertical(
        "list/viewport",
        feed([0.0, 500.0], [0.0, 3_400.0]),
    )];
    assert!(auto.start(
        Start {
            owner: "list".into(),
            anchor: Point::new(400.0, 300.0),
            viewport: Rect::new(0.0, 0.0, 800.0, 600.0),
            targets
        },
        S
    ));
    auto.track(Point::new(400.0, 520.0));
    let mut rt = Runtime::new(
        Host {
            auto,
            look: Look::fallback(false),
            stops: Vec::new(),
        },
        view,
        (800.0, 600.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.pointer_move(400.0, 300.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), rune::Cursor::AllScroll);
    rt.update(|s, tx| {
        s.auto.drive(0.0, true, tx);
    });
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Command('['),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.auto.active() && rt.state.stops == [super::Stop::Escape]);
}
