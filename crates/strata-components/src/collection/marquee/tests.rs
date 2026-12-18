// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::Mods;

use super::*;
use crate::collection::selection::{BandMode, Changed, CursorGone, Selection, SyncRule};
use crate::contract::{
    CollectionGeometry, EntryId, EntryKind, EntrySource, ListEntry, ListSource, Point, Rect,
    UniformRows,
};

const ROW: f32 = 28.0;
const WIDTH: f32 = 400.0;
const VIEW: f32 = 560.0;
const DT: f64 = 1.0 / 60.0;

fn mods(ctrl: bool, shift: bool) -> Mods {
    Mods {
        ctrl,
        shift,
        ..Mods::default()
    }
}

struct Fake {
    source: ListSource,
    geo: Box<dyn CollectionGeometry>,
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
        &*self.geo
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
            self.geo.rect_of(self.source.len() - 1).bottom()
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
        let ch = op(&mut self.sel, &self.source);
        if ch.any() {
            self.applied.push((self.now, ch));
        }
        ch
    }
    fn emit(&mut self, o: Outcome) {
        self.out.push(o);
    }
}

fn entry(raw: u64) -> ListEntry {
    ListEntry::new(EntryId::new(raw), format!("e{raw}"), EntryKind::File, "")
}
fn fake(n: u64) -> Fake {
    Fake {
        source: ListSource::new((0..n).map(entry).collect()),
        geo: Box::new(UniformRows::new(n as usize, ROW, WIDTH).viewport_height(VIEW)),
        len: n as usize,
        visible: Rect::new(0.0, 0.0, WIDTH, VIEW),
        now: 0.0,
        sel: Selection::new(),
        out: Vec::new(),
        applied: Vec::new(),
        settings: MarqueeSettings::default(),
    }
}
fn at_row(r: usize) -> Point {
    Point::new(300.0, r as f32 * ROW + ROW / 2.0)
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

fn step_glide(f: &mut Fake, m: &mut MarqueeMachine, aim: &mut Option<f32>, jumps: bool) {
    f.now += DT;
    m.tick(f);
    let max = f.len as f32 * ROW - VIEW;
    for o in std::mem::take(&mut f.out) {
        match o {
            Outcome::Glide { y, .. } | Outcome::StopGlide { y, .. } if jumps => {
                f.visible.y = y.clamp(0.0, max)
            }
            Outcome::Glide { y, .. } | Outcome::StopGlide { y, .. } => {
                *aim = Some(y.clamp(0.0, max))
            }
            Outcome::StopScroll => *aim = None,
            _ => {}
        }
    }
    if !jumps && let Some(to) = *aim {
        f.visible.y += (to - f.visible.y) * 0.25;
    }
}

#[test]
fn band_modes_direction_grid_cancel_and_mid_band_updates() {
    let (mut f, mut m) = (fake(10_000), MarqueeMachine::new());
    m.begin(at_row(0), Mods::default(), &mut f);
    m.moved(at_view(&f, 300.0), &mut f);
    assert_eq!(selected(&f), (0..=10).collect::<Vec<_>>());
    f.visible.y = 10_000.0 * ROW - VIEW;
    m.moved(at_view(&f, VIEW - 1.0), &mut f);
    m.end(&mut f);
    assert!(f.sel.len() == 10_000 && !m.is_active() && !m.moved(at_row(12), &mut f));

    for (pre, md, start, mid, end, want) in [
        (
            &[1usize, 12][..],
            mods(false, false),
            5,
            8,
            6,
            &[5u64, 6][..],
        ),
        (&[5, 6, 15], mods(true, false), 4, 7, 5, &[4, 6, 15]),
        (&[1, 5], mods(false, true), 4, 6, 4, &[1, 4, 5]),
    ] {
        let mut f = fake(20);
        for &i in pre {
            f.sel.toggle(&f.source, i);
        }
        m.begin(at_row(start), md, &mut f);
        m.moved(at_row(mid), &mut f);
        m.moved(at_row(end), &mut f);
        m.end(&mut f);
        assert_eq!(selected(&f), want);
    }
    assert_eq!(
        (
            mode_for(Mods {
                alt: true,
                ..Mods::default()
            }),
            mode_for(Mods {
                alt: true,
                ctrl: true,
                ..Mods::default()
            })
        ),
        (BandMode::Replace, BandMode::Toggle)
    );

    // Cursor/anchor hold mid-band, align on release, cancel restore, external abort, mid-band re-sort.
    let mut f = fake(20);
    f.sel.select_only(&f.source, 2);
    let before = (f.sel.cursor(), f.sel.anchor());
    m.begin(at_row(4), mods(true, false), &mut f);
    m.moved(at_row(9), &mut f);
    assert!(
        (f.sel.cursor(), f.sel.anchor()) == before
            && f.applied.iter().all(|(_, c)| !c.cursor && !c.anchor)
    );
    m.end(&mut f);
    assert_eq!(
        (f.sel.anchor(), f.sel.cursor()),
        (Some(EntryId::new(4)), Some(EntryId::new(9)))
    );

    f.sel.select_only(&f.source, 1);
    f.sel.toggle(&f.source, 2);
    m.begin(at_row(0), mods(true, false), &mut f);
    m.moved(at_row(5), &mut f);
    assert!(m.cancel(&mut f) && selected(&f) == [1, 2] && !m.cancel(&mut f));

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

    // 4-col grid directions.
    let center =
        |i: usize| Point::new((i % 4) as f32 * 100.0 + 50.0, (i / 4) as f32 * 100.0 + 50.0);
    for (from, to) in [(0, 5), (5, 0)] {
        let mut gf = fake(12);
        gf.geo = Box::new(crate::icons_grid::IconsGeometry {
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
        assert_eq!(
            (gf.sel.anchor(), gf.sel.cursor()),
            (
                Some(EntryId::new(from as u64)),
                Some(EntryId::new(to as u64))
            )
        );
    }
}

#[test]
fn edge_scroll_throttling_stop_dead_animations_off_and_adapter() {
    let e = EdgeScroll::STRATA;
    assert!(
        edge_speed(VIEW / 2.0, VIEW, e) == 0.0
            && edge_speed(VIEW + 200.0, VIEW, e) == e.max_speed
            && edge_speed(-50.0, VIEW, e) == -e.max_speed
            && edge_speed(f32::NAN, VIEW, e) == 0.0
    );

    // Bottom edge glides, throttles applies (>= 0.1s), stops dead on end; leaving edge issues StopGlide.
    let (mut f, mut m, mut aim) = (fake(100_000), MarqueeMachine::new(), None);
    m.begin(at_row(1), Mods::default(), &mut f);
    m.moved(at_view(&f, VIEW - 2.0), &mut f);
    assert!(f.out.contains(&Outcome::WakeAfter(Duration::ZERO)));
    for _ in 0..90 {
        step_glide(&mut f, &mut m, &mut aim, false);
    }
    let during: Vec<f64> = f
        .applied
        .iter()
        .map(|(t, _)| *t)
        .filter(|t| *t > 0.0)
        .collect();
    assert!(f.visible.y > 800.0 && during.windows(2).all(|w| w[1] - w[0] >= 0.1 - 1e-9));
    let ptr_row = ((f.visible.y + VIEW - 2.0) / ROW) as usize;
    m.end(&mut f);
    assert!(
        f.sel.len() == ptr_row
            && f.out.contains(&Outcome::StopScroll)
            && f.out
                .iter()
                .all(|o| !matches!(o, Outcome::Glide { .. } | Outcome::StopGlide { .. }))
    );

    // Animations off holds curve speed & stops at offset.
    let (mut f, mut m, mut aim) = (fake(100_000), MarqueeMachine::new(), None);
    f.settings.animations = false;
    m.begin(at_row(1), Mods::default(), &mut f);
    m.moved(at_view(&f, VIEW), &mut f);
    let speeds: Vec<f32> = (0..20)
        .map(|_| {
            let b = f.visible.y;
            step_glide(&mut f, &mut m, &mut aim, true);
            (f.visible.y - b) / DT as f32
        })
        .collect();
    assert!(
        speeds[1..]
            .iter()
            .all(|v| (v - e.max_speed).abs() < 0.02 * e.max_speed)
    );
    m.moved(at_view(&f, VIEW / 2.0), &mut f);
    assert!(
        f.out
            .iter()
            .any(|o| matches!(o, Outcome::StopGlide { y, .. } if *y == f.visible.y))
    );

    // Adapter: settings, overlay, yield_scroll, cancel StopScroll, offscreen clip.
    use crate::collection::element::{Ctx, Effect, MarqueeController, Settings};
    let src = ListSource::new((0..1_000).map(entry).collect());
    let geo = UniformRows::new(1_000, ROW, WIDTH).viewport_height(VIEW);
    let run = |sel: &mut Selection,
               s: Option<MarqueeSettings>,
               now: f64,
               top: f32,
               f: &mut dyn FnMut(&mut Ctx<'_>) -> bool| {
        let mut vals = Settings::default();
        if let Some(s) = s {
            vals.insert(s);
        }
        let mut cx = Ctx::new(&src, &geo, Rect::new(0.0, top, WIDTH, VIEW), now, sel)
            .with_settings(std::rc::Rc::new(vals));
        (f(&mut cx), cx.effects().to_vec())
    };
    let has_glide = |e: &[Effect]| e.iter().any(|e| matches!(e, Effect::Glide { .. }));
    let wide = MarqueeSettings {
        edge: EdgeScroll {
            edge: 200.0,
            max_speed: 1000.0,
        },
        ..MarqueeSettings::default()
    };
    for (s, exp) in [(None, false), (Some(wide), true)] {
        let (mut sel, mut m) = (Selection::new(), Marquee::new());
        run(&mut sel, s, 0.0, 0.0, &mut |cx| {
            m.begin(at_row(1), Mods::default(), cx);
            m.moved(Point::new(300.0, VIEW - 160.0), cx);
            false
        });
        assert_eq!(
            has_glide(
                &run(&mut sel, s, DT, 0.0, &mut |cx| {
                    m.tick(cx);
                    false
                })
                .1
            ),
            exp
        );
    }
    let (look, mut sel, mut m) = (
        strata_kit::look::Look::fallback(false),
        Selection::new(),
        Marquee::new(),
    );
    assert!(m.overlay(&look).is_none());
    run(&mut sel, None, 0.0, 0.0, &mut |cx| {
        m.begin(at_row(2), Mods::default(), cx);
        m.moved(Point::new(300.0, VIEW - 1.0), cx);
        false
    });
    assert!(
        m.active()
            && m.overlay(&look).is_some()
            && has_glide(
                &run(&mut sel, None, DT, 0.0, &mut |cx| {
                    m.tick(cx);
                    false
                })
                .1
            )
            && m.yield_scroll()
            && !has_glide(
                &run(&mut sel, None, 2.0 * DT, 0.0, &mut |cx| {
                    m.tick(cx);
                    false
                })
                .1
            )
    );
    run(&mut sel, None, 2.5 * DT, 0.0, &mut |cx| {
        m.moved(Point::new(300.0, VIEW - 2.0), cx);
        m.tick(cx);
        false
    });
    let (taken, eff) = run(&mut sel, None, 3.0 * DT, 0.0, &mut |cx| m.cancel(cx));
    assert!(
        taken
            && eff.iter().any(|e| matches!(e, Effect::StopScroll))
            && sel.is_empty()
            && !m.active()
    );

    run(&mut sel, None, 0.0, 0.0, &mut |cx| {
        m.begin(Point::new(100.0, 13.0), Mods::default(), cx);
        m.moved(at_row(10), cx);
        false
    });
    let [_, _, w1, h1] = m.drawn_rect();
    run(&mut sel, None, DT, 20_000.0, &mut |cx| {
        m.moved(Point::new(300.0, 20_000.0 - 2.0 * VIEW), cx);
        false
    });
    let [_, _, w2, h2] = m.drawn_rect();
    assert!(w1 * h1 > 0.0 && m.band().is_some() && w2 * h2 == 0.0);
}

#[test]
fn cancelling_a_replacement_band_restores_committed_marks() {
    let mut f = fake(20);
    let mut m = MarqueeMachine::new();
    f.sel.toggle(&f.source, 2);
    f.sel.toggle(&f.source, 9);
    let before = f.sel.position(&f.source);
    m.begin(at_row(4), Mods::default(), &mut f);
    m.moved(at_row(7), &mut f);
    assert_eq!(selected(&f), [4, 5, 6, 7]);
    assert!(m.cancel(&mut f));
    assert_eq!(f.sel.position(&f.source), before);
    assert!(f.applied.last().unwrap().1.selection);
}

#[test]
fn additive_and_toggle_bands_discard_provisional_cursor() {
    for md in [mods(true, false), mods(false, true)] {
        let mut f = fake(20);
        let mut m = MarqueeMachine::new();
        f.sel.auto_select(&f.source, 0);
        assert!(f.sel.is_provisional());
        m.begin(at_row(4), md, &mut f);
        m.moved(at_row(6), &mut f);
        m.end(&mut f);
        assert!(!f.sel.is_provisional());
        assert_eq!(selected(&f), [4, 5, 6]);
    }
}
