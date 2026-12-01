// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Mods, Spring};

use super::*;
use crate::collection::selection::{BandMode, Changed, CursorGone, Selection, SyncRule};
use crate::contract::{
    CollectionGeometry, EntryId, EntryKind, EntrySource, ListEntry, ListSource, Point, Rect,
    UniformRows,
};

const ROW: f32 = 28.0;
const WIDTH: f32 = 400.0;
const VIEW: f32 = 560.0;
const FRAME: f64 = 1.0 / 60.0;
const CTRL: Mods = Mods {
    ctrl: true,
    cmd: false,
    shift: false,
    alt: false,
    logo: false,
};
const SHIFT: Mods = Mods {
    shift: true,
    cmd: false,
    ctrl: false,
    alt: false,
    logo: false,
};

struct Fake {
    source: ListSource,
    geometry: Box<dyn CollectionGeometry>,
    len: usize,
    visible: Rect,
    now: f64,
    sel: Selection,
    out: Vec<Outcome>,
    applied: Vec<(f64, Changed)>,
    settings: MarqueeSettings,
}

impl Surface for Fake {
    fn source(&self) -> &dyn EntrySource {
        &self.source
    }
    fn geometry(&self) -> &dyn CollectionGeometry {
        &*self.geometry
    }
    fn visible(&self) -> Rect {
        self.visible
    }
    fn now(&self) -> f64 {
        self.now
    }
    fn content_extent(&self) -> f32 {
        if self.source.is_empty() {
            0.0
        } else {
            self.geometry.rect_of(self.source.len() - 1).bottom()
        }
    }
    fn settings(&self) -> MarqueeSettings {
        self.settings
    }
    fn selection(&self) -> &Selection {
        &self.sel
    }
    fn apply(
        &mut self,
        op: &mut dyn FnMut(&mut Selection, &dyn EntrySource) -> Changed,
    ) -> Changed {
        let changed = op(&mut self.sel, &self.source);
        if changed.any() {
            self.applied.push((self.now, changed));
        }
        changed
    }
    fn emit(&mut self, outcome: Outcome) {
        self.out.push(outcome);
    }
}

fn entry(raw: u64) -> ListEntry {
    ListEntry::new(EntryId::new(raw), format!("e{raw}"), EntryKind::File, "")
}

fn fake(n: u64) -> Fake {
    Fake {
        source: ListSource::new((0..n).map(entry).collect()),
        geometry: Box::new(UniformRows::new(n as usize, ROW, WIDTH).viewport_height(VIEW)),
        len: n as usize,
        visible: Rect::new(0.0, 0.0, WIDTH, VIEW),
        now: 0.0,
        sel: Selection::new(),
        out: Vec::new(),
        applied: Vec::new(),
        settings: MarqueeSettings::default(),
    }
}

fn at_row(row: usize) -> Point {
    Point::new(300.0, row as f32 * ROW + ROW / 2.0)
}
fn at_view(f: &Fake, y: f32) -> Point {
    Point::new(300.0, f.visible.y + y)
}
fn selected(f: &Fake) -> Vec<u64> {
    f.sel
        .selected_ids(&f.source)
        .into_iter()
        .map(EntryId::get)
        .collect()
}
fn glides(out: &[Outcome]) -> usize {
    out.iter()
        .filter(|o| matches!(o, Outcome::Glide { .. }))
        .count()
}
fn stops(out: &[Outcome]) -> usize {
    out.iter()
        .filter(|o| matches!(o, Outcome::StopGlide { .. }))
        .count()
}

#[derive(Default)]
struct Glide {
    v: f32,
    to: Option<f32>,
}

impl Glide {
    fn aim(&mut self, spring: Spring, offset: f32, to: f32) {
        let d = offset - to;
        let most = spring.omega() * d.abs();
        if self.v * d < 0.0 && self.v.abs() > most {
            self.v = -d.signum() * most;
        }
        self.to = Some(to);
    }
    fn step(&mut self, spring: Spring, offset: f32, max: f32, dt: f32) -> f32 {
        let Some(to) = self.to else { return offset };
        let to = to.clamp(0.0, max);
        let (d, v) = spring.sample(offset - to, self.v, 0.0, dt);
        self.v = v;
        if d.abs() < 0.1 && v.abs() < 4.0 {
            (self.to, self.v) = (None, 0.0);
            return to;
        }
        to + d
    }
}

fn scroll(f: &mut Fake, glide: &mut Glide, jumps: bool) {
    let (spring, max) = (f.settings.glide, f.len as f32 * ROW - VIEW);
    for o in std::mem::take(&mut f.out) {
        match o {
            Outcome::Glide { y, .. } | Outcome::StopGlide { y, .. } if jumps => {
                f.visible.y = y.clamp(0.0, max)
            }
            Outcome::Glide { y, .. } | Outcome::StopGlide { y, .. } => {
                glide.aim(spring, f.visible.y, y)
            }
            Outcome::StopScroll => *glide = Glide::default(),
            _ => {}
        }
    }
}

fn frame_of(f: &mut Fake, m: &mut MarqueeMachine, glide: &mut Glide, dt: f64) -> bool {
    f.now += dt;
    let changed = m.tick(f);
    scroll(f, glide, false);
    let max = f.len as f32 * ROW - VIEW;
    f.visible.y = glide.step(f.settings.glide, f.visible.y, max, dt as f32);
    changed
}

#[test]
fn band_modes_direction_grid_cancel_and_mid_band_updates() {
    let mut f = fake(10_000);
    let mut m = MarqueeMachine::new();
    m.begin(at_row(0), Mods::default(), &mut f);
    m.moved(at_view(&f, 300.0), &mut f);
    assert_eq!(selected(&f), (0..=10).collect::<Vec<_>>());
    f.visible.y = 10_000.0 * ROW - VIEW;
    m.moved(at_view(&f, VIEW - 1.0), &mut f);
    m.end(&mut f);
    assert!(
        f.sel.len() == 10_000 && !m.is_active() && !m.moved(at_row(12), &mut f) && !m.tick(&mut f)
    );

    // Replace/shrink, Ctrl / Ctrl+Shift toggle, Shift add, Alt mode mapping.
    let mut f = fake(20);
    f.sel.select_only(&f.source, 1);
    f.sel.toggle(&f.source, 12);
    m.begin(at_row(5), Mods::default(), &mut f);
    m.moved(at_row(8), &mut f);
    assert_eq!(selected(&f), [5, 6, 7, 8]);
    m.moved(at_row(6), &mut f);
    m.end(&mut f);
    assert_eq!(selected(&f), [5, 6]);

    for mods in [
        CTRL,
        Mods {
            shift: true,
            ..CTRL
        },
    ] {
        let mut f = fake(20);
        for i in [5, 6, 15] {
            f.sel.toggle(&f.source, i);
        }
        m.begin(at_row(4), mods, &mut f);
        m.moved(at_row(7), &mut f);
        assert_eq!(selected(&f), [4, 7, 15]);
        m.moved(at_row(5), &mut f);
        m.end(&mut f);
        assert_eq!(selected(&f), [4, 6, 15]);
    }
    let mut f = fake(20);
    for i in [1, 5] {
        f.sel.toggle(&f.source, i);
    }
    m.begin(at_row(4), SHIFT, &mut f);
    m.moved(at_row(6), &mut f);
    m.moved(at_row(4), &mut f);
    m.end(&mut f);
    assert_eq!(selected(&f), [1, 4, 5]);
    assert_eq!(
        mode_for(Mods {
            alt: true,
            ..Mods::default()
        }),
        BandMode::Replace
    );
    assert_eq!(mode_for(Mods { alt: true, ..CTRL }), BandMode::Toggle);

    // Cursor/anchor hold mid-band, align on release (downward, upward, shift), restore on cancel.
    let mut f = fake(20);
    f.sel.select_only(&f.source, 2);
    let before = (f.sel.cursor(), f.sel.anchor());
    m.begin(at_row(4), CTRL, &mut f);
    m.moved(at_row(9), &mut f);
    assert_eq!((f.sel.cursor(), f.sel.anchor()), before);
    assert!(f.applied.iter().all(|(_, c)| !c.cursor && !c.anchor));
    m.end(&mut f);
    assert_eq!(f.sel.anchor(), Some(EntryId::new(4)));
    assert_eq!(f.sel.cursor(), Some(EntryId::new(9)));

    m.begin(
        Point::new(300.0, 20.0 * ROW + 40.0),
        Mods::default(),
        &mut f,
    );
    m.moved(at_row(18), &mut f);
    m.end(&mut f);
    assert_eq!(selected(&f), [18, 19]);
    assert_eq!(f.sel.anchor(), Some(EntryId::new(19)));
    assert_eq!(f.sel.cursor(), Some(EntryId::new(18)));

    f.sel.select_only(&f.source, 1);
    f.sel.toggle(&f.source, 2);
    m.begin(at_row(0), CTRL, &mut f);
    m.moved(at_row(5), &mut f);
    assert!(m.cancel(&mut f) && selected(&f) == [1, 2] && !m.cancel(&mut f));

    // External selection ends band; mid-band re-sort re-applies band over new order; 4-col grid directions.
    m.begin(at_row(2), Mods::default(), &mut f);
    m.moved(at_row(4), &mut f);
    f.out.clear();
    f.sel.select_all(&f.source);
    assert!(m.tick(&mut f) && !m.is_active() && f.out == [Outcome::Repaint]);

    m.begin(at_row(2), Mods::default(), &mut f);
    m.moved(at_row(5), &mut f);
    f.source.sort_by(|a, b| b.id.cmp(&a.id));
    f.sel
        .sync(&f.source, SyncRule::complete(CursorGone::Neighbor));
    m.tick(&mut f);
    assert_eq!(selected(&f), [17, 16, 15, 14]);
    m.end(&mut f);

    let center =
        |i: usize| Point::new((i % 4) as f32 * 100.0 + 50.0, (i / 4) as f32 * 100.0 + 50.0);
    for (from, to, a, c) in [(1, 3, 1, 3), (3, 1, 3, 1), (0, 5, 0, 5), (5, 0, 5, 0)] {
        let mut gf = fake(12);
        gf.geometry = Box::new(crate::icons_grid::IconsGeometry {
            len: 12,
            per: 4,
            cell_w: 100.0,
            row_h: 100.0,
            pad: 0.0,
            viewport_h: 400.0,
        });
        gf.visible = Rect::new(0.0, 0.0, 400.0, 400.0);
        m.begin(center(from), Mods::default(), &mut gf);
        m.moved(center(to), &mut gf);
        m.end(&mut gf);
        assert_eq!(gf.sel.anchor(), Some(EntryId::new(a)));
        assert_eq!(gf.sel.cursor(), Some(EntryId::new(c)));
    }
}

#[test]
fn edge_speed_curve_autoscroll_wheel_and_bounds() {
    let e = EdgeScroll::STRATA;
    assert_eq!(edge_speed(VIEW / 2.0, VIEW, e), 0.0);
    assert_eq!(edge_speed(e.edge, VIEW, e), 0.0);
    let (half, full) = (
        edge_speed(VIEW - e.edge / 2.0, VIEW, e),
        edge_speed(VIEW, VIEW, e),
    );
    assert!(half > 0.0 && (full - 2.0 * half).abs() < 1e-3 && full == e.max_speed);
    assert_eq!(edge_speed(VIEW + 200.0, VIEW, e), e.max_speed);
    assert_eq!(edge_speed(-50.0, VIEW, e), -e.max_speed);
    assert_eq!(edge_speed(5.0, 2.0 * e.edge, e), 0.0);
    assert_eq!(edge_speed(f32::NAN, VIEW, e), 0.0);

    let (spring, step) = (rune::tok::motion::GLIDE, Duration::from_secs_f64(FRAME));
    for speed in [100.0, 1500.0] {
        let (mut glide, mut y, mut at_1s) = (Glide::default(), 0.0, 0.0);
        for i in 0..120 {
            glide.aim(spring, y, y + glide_lead(speed, spring, step));
            y = glide.step(spring, y, f32::MAX, FRAME as f32);
            if i == 59 {
                at_1s = y;
            }
        }
        assert!(((y - at_1s) - speed).abs() < 0.01 * speed);
        let target = y + stop_lead(speed, spring);
        glide.aim(spring, y, target);
        let mut furthest = y;
        for _ in 0..60 {
            y = glide.step(spring, y, f32::MAX, FRAME as f32);
            furthest = furthest.max(y);
        }
        assert!(furthest <= target + 0.01 && (y - target).abs() < 0.5);
    }

    // Bottom edge glides, throttles applies (>= 0.1s), snaps on end; leaving edge or bounds stops glide.
    let mut f = fake(100_000);
    let (mut m, mut glide) = (MarqueeMachine::new(), Glide::default());
    m.begin(at_row(1), Mods::default(), &mut f);
    m.moved(at_view(&f, VIEW - 2.0), &mut f);
    assert!(f.out.contains(&Outcome::WakeAfter(Duration::ZERO)));
    for _ in 0..90 {
        frame_of(&mut f, &mut m, &mut glide, FRAME);
    }
    assert!(f.visible.y > 800.0);
    let during: Vec<f64> = f
        .applied
        .iter()
        .map(|(t, _)| *t)
        .filter(|t| *t > 0.0)
        .collect();
    assert!(during.windows(2).all(|w| w[1] - w[0] >= 0.1 - 1e-9));
    let pointer_row = ((f.visible.y + VIEW - 2.0) / ROW) as usize;
    m.end(&mut f);
    assert!(f.sel.len() == pointer_row && f.out.contains(&Outcome::StopScroll));

    let mut f = fake(1_000);
    let (mut m, mut glide) = (MarqueeMachine::new(), Glide::default());
    m.begin(at_row(1), Mods::default(), &mut f);
    m.moved(at_view(&f, VIEW), &mut f);
    for _ in 0..10 {
        frame_of(&mut f, &mut m, &mut glide, FRAME);
    }
    f.out.clear();
    m.moved(at_view(&f, VIEW / 2.0), &mut f);
    assert_eq!(stops(&f.out), 1);
    for _ in 0..30 {
        frame_of(&mut f, &mut m, &mut glide, FRAME);
    }
    f.out.clear();
    frame_of(&mut f, &mut m, &mut glide, FRAME);
    assert_eq!(glides(&f.out), 0);

    // Top bound & idle band ask no frames; wheel scrolling during band extends from anchor & reverses cleanly.
    let mut f = fake(1_000);
    let mut m = MarqueeMachine::new();
    m.begin(at_row(10), Mods::default(), &mut f);
    m.moved(at_view(&f, 0.0), &mut f);
    frame_of(&mut f, &mut m, &mut Glide::default(), FRAME);
    assert_eq!(glides(&f.out), 0);
    m.moved(at_view(&f, 300.0), &mut f);
    for _ in 0..4 {
        f.now += FRAME;
        f.visible.y += 250.0;
        m.tick(&mut f);
    }
    f.now += FRAME;
    m.tick(&mut f);
    assert_eq!(
        selected(&f),
        (10..=((1000.0 + 300.0) / ROW) as u64).collect::<Vec<_>>()
    );
    f.visible.y = 0.0;
    m.moved(at_row(4), &mut f);
    f.now += 1.0;
    m.tick(&mut f);
    assert_eq!(selected(&f), (4..=10).collect::<Vec<_>>());
}

#[test]
fn stop_dead_animations_off_throttling_and_adapter() {
    for (end_band, leave_first) in [(true, false), (false, false), (true, true)] {
        let mut f = fake(10_000);
        let (mut m, mut glide) = (MarqueeMachine::new(), Glide::default());
        m.begin(at_row(1), Mods::default(), &mut f);
        m.moved(at_view(&f, VIEW - 2.0), &mut f);
        for _ in 0..40 {
            frame_of(&mut f, &mut m, &mut glide, FRAME);
        }
        if leave_first {
            m.moved(at_view(&f, VIEW - 40.0), &mut f);
            frame_of(&mut f, &mut m, &mut glide, FRAME);
        }
        let at = f.visible.y;
        if end_band {
            m.end(&mut f);
        } else {
            assert!(m.cancel(&mut f));
        }
        assert!(f.out.contains(&Outcome::StopScroll) && glides(&f.out) == 0 && stops(&f.out) == 0);
        for _ in 0..40 {
            frame_of(&mut f, &mut m, &mut glide, FRAME);
        }
        assert!((f.visible.y - at).abs() < 1.0);
    }

    // Animations off holds curve speed & stops at offset; 30 Hz throttles by frame interval.
    let mut f = fake(100_000);
    f.settings.animations = false;
    let (mut m, mut glide) = (MarqueeMachine::new(), Glide::default());
    m.begin(at_row(1), Mods::default(), &mut f);
    m.moved(at_view(&f, VIEW), &mut f);
    let speeds: Vec<f32> = (0..30)
        .map(|_| {
            f.now += FRAME;
            m.tick(&mut f);
            let before = f.visible.y;
            scroll(&mut f, &mut glide, true);
            (f.visible.y - before) / FRAME as f32
        })
        .collect();
    let most = EdgeScroll::STRATA.max_speed;
    assert!(speeds[1..].iter().all(|v| (v - most).abs() < 0.02 * most));
    m.moved(at_view(&f, VIEW / 2.0), &mut f);
    assert!(
        f.out
            .iter()
            .any(|o| matches!(o, Outcome::StopGlide { y, .. } if *y == f.visible.y))
    );

    let mut f = fake(100_000);
    let (mut m, mut glide) = (MarqueeMachine::new(), Glide::default());
    m.begin(at_row(1), Mods::default(), &mut f);
    m.moved(at_view(&f, VIEW - 2.0), &mut f);
    let start = f.applied.len();
    for _ in 0..60 {
        frame_of(&mut f, &mut m, &mut glide, 1.0 / 30.0);
    }
    let times: Vec<f64> = f.applied[start..].iter().map(|(t, _)| *t).collect();
    assert!(times.len() >= 5 && times.windows(2).all(|w| w[1] - w[0] >= 6.0 / 30.0 - 1e-9));

    // Adapter: reads settings, overlay visibility, yield_scroll, cancel StopScroll, offscreen clipping.
    use crate::collection::element::{Ctx, Effect, MarqueeController, Settings};
    let run_cx = |sel: &mut Selection,
                  s: Option<MarqueeSettings>,
                  now: f64,
                  top: f32,
                  f: &mut dyn FnMut(&mut Ctx<'_>) -> bool| {
        let src = ListSource::new((0..1_000).map(entry).collect());
        let geo = UniformRows::new(1_000, ROW, WIDTH).viewport_height(VIEW);
        let mut vals = Settings::default();
        if let Some(s) = s {
            vals.insert(s);
        }
        let mut cx = Ctx::new(&src, &geo, Rect::new(0.0, top, WIDTH, VIEW), now, sel)
            .with_settings(std::rc::Rc::new(vals));
        (f(&mut cx), cx.effects().to_vec())
    };
    let n_glides = |e: &[Effect]| {
        e.iter()
            .filter(|e| matches!(e, Effect::Glide { .. }))
            .count()
    };

    let wide = MarqueeSettings {
        edge: EdgeScroll {
            edge: 200.0,
            max_speed: 1000.0,
        },
        ..MarqueeSettings::default()
    };
    for (s, exp) in [(None, false), (Some(wide), true)] {
        let (mut sel, mut m) = (Selection::new(), Marquee::new());
        run_cx(&mut sel, s, 0.0, 0.0, &mut |cx| {
            m.begin(at_row(1), Mods::default(), cx);
            m.moved(Point::new(300.0, VIEW - 160.0), cx);
            false
        });
        let (_, eff) = run_cx(&mut sel, s, FRAME, 0.0, &mut |cx| {
            m.tick(cx);
            false
        });
        assert_eq!(n_glides(&eff) > 0, exp);
    }

    let look = strata_kit::look::Look::fallback(false);
    let (mut sel, mut m) = (Selection::new(), Marquee::new());
    assert!(m.overlay(&look).is_none());
    run_cx(&mut sel, None, 0.0, 0.0, &mut |cx| {
        m.begin(at_row(2), Mods::default(), cx);
        m.moved(Point::new(300.0, VIEW - 1.0), cx);
        false
    });
    assert!(m.active() && m.overlay(&look).is_some());
    let (_, e1) = run_cx(&mut sel, None, FRAME, 0.0, &mut |cx| {
        m.tick(cx);
        false
    });
    assert_eq!(n_glides(&e1), 1);
    assert!(m.yield_scroll());
    let (_, e2) = run_cx(&mut sel, None, 2.0 * FRAME, 0.0, &mut |cx| {
        m.tick(cx);
        false
    });
    assert_eq!(n_glides(&e2), 0);
    run_cx(&mut sel, None, 3.0 * FRAME, 0.0, &mut |cx| {
        m.moved(Point::new(300.0, VIEW - 2.0), cx);
        false
    });
    let (_, e3) = run_cx(&mut sel, None, 4.0 * FRAME, 0.0, &mut |cx| {
        m.tick(cx);
        false
    });
    assert_eq!(n_glides(&e3), 1);
    let (taken, eff) = run_cx(&mut sel, None, 5.0 * FRAME, 0.0, &mut |cx| m.cancel(cx));
    assert!(
        taken
            && eff.iter().any(|e| matches!(e, Effect::StopScroll))
            && sel.is_empty()
            && !m.active()
    );

    run_cx(&mut sel, None, 0.0, 0.0, &mut |cx| {
        m.begin(Point::new(100.0, 13.0), Mods::default(), cx);
        m.moved(at_row(10), cx);
        false
    });
    let [_, _, w, h] = m.drawn_rect();
    assert!(w * h > 0.0);
    run_cx(&mut sel, None, FRAME, 20_000.0, &mut |cx| {
        m.moved(Point::new(300.0, 20_000.0 - 2.0 * VIEW), cx);
        false
    });
    let [_, _, w, h] = m.drawn_rect();
    assert!(m.band().is_some() && w * h == 0.0);
}
