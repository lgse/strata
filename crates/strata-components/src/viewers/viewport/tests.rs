// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{
    Cx, DragItem, El, Env, Key, KeyEvent, MagnifyEvent, Mods, Pixels, Runtime, WheelEvent, el,
};
use strata_kit::look::Look;

use super::zoom::{
    Mode, ZoomKey, ZoomLimits, ZoomReport, ctrl_zero_key, magnify_factor, mode_level, wheel_factor,
    zoom_about_scroll, zoom_key,
};
use super::{Interaction, PanDrag, Turn, Viewport, ViewportState, aspect_matches};
use crate::contract::{Dnd, DragSource};

const DT: f64 = 1.0 / 60.0;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 * a.abs().max(b.abs()).max(1.0)
}
fn laid_out(mode: Mode) -> ViewportState {
    let mut st = ViewportState::new(mode);
    st.set_content(Some([1600.0, 1000.0]));
    st.set_frame([400.0, 300.0], 1.0);
    st
}

#[test]
fn zoom_modes_clamping_pan_resize_and_key_mapping() {
    let (frame, content, small) = ([400.0, 300.0], [1600.0, 1000.0], [100.0, 50.0]);
    for (mode, f, c, scale, want) in [
        (Mode::Fit, frame, content, 1.0, 0.25),
        (Mode::Fill, frame, content, 1.0, 0.3),
        (Mode::Fit, frame, content, 2.0, 0.5),
        (Mode::Actual, frame, content, 2.0, 1.0),
        (Mode::ScaleDown, frame, small, 1.0, 1.0),
        (
            Mode::FitMax(2.0),
            [1000.0, 1000.0],
            [200.0, 200.0],
            1.0,
            2.0,
        ),
        (Mode::FitMax(2.0), [300.0, 300.0], [200.0, 200.0], 1.0, 1.5),
    ] {
        assert!(near(mode_level(mode, f, c, scale, 9.0), want), "{mode:?}");
    }

    // FitMax follows frame, supports zoom/pan/reset, and normalizes invalid bounds to Fit.
    let mut st = ViewportState::new(Mode::FitMax(2.0));
    st.set_frame([1000.0, 1000.0], 1.0);
    st.set_content(Some([200.0, 200.0]));
    assert!(Mode::FitMax(2.0).follows_frame() && near(st.level().unwrap(), 2.0));
    st.set_frame([300.0, 300.0], 1.0);
    assert!(near(st.level().unwrap(), 1.5));
    st.zoom_to(6.0, None);
    assert!(st.pan_by([50.0, -40.0]));
    st.reset();
    assert_eq!((st.mode(), st.pan()), (Mode::FitMax(2.0), [0.0, 0.0]));
    for bad in [0.0, -2.0, f32::NAN, f32::INFINITY] {
        assert_eq!(
            ViewportState::new(Mode::FitMax(bad)).default_mode(),
            Mode::Fit
        );
        st.set_default_mode(Mode::FitMax(bad));
        assert_eq!((st.default_mode(), st.mode()), (Mode::Fit, Mode::Fit));
    }

    // Factors, wanted_px cap, and key mapping.
    assert!(
        wheel_factor(40.0) > 1.0
            && near(wheel_factor(40.0) * wheel_factor(-40.0), 1.0)
            && near(magnify_factor(0.2) * magnify_factor(-0.2), 1.0)
            && near(zoom_about_scroll(100.0, 50.0, 2.0), 250.0)
    );
    assert_eq!(
        ZoomReport::new(0.5, Mode::Fit, content).wanted_px(8192),
        [800, 500]
    );
    let [pw, ph] = ZoomReport::new(1.0, Mode::Actual, [42374.0, 10529.0]).wanted_px(8192);
    assert!(pw == 8192 && (ph as f32 - 8192.0 * 10529.0 / 42374.0).abs() <= 1.0);

    let ev = |key, mods| KeyEvent { key, mods };
    let (none, shift, ctrl) = (
        Mods::default(),
        Mods {
            shift: true,
            ..Mods::default()
        },
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
    for (e, want) in [
        (ev(Key::Text("+".into()), shift), Some(ZoomKey::In)),
        (ev(Key::Text("-".into()), none), Some(ZoomKey::Out)),
        (ev(Key::Text("0".into()), none), Some(ZoomKey::Reset)),
        (ev(Key::Right, none), Some(ZoomKey::Pan(1, 0))),
        (ev(Key::Command('='), ctrl), None),
        (ev(Key::Right, ctrl), None),
    ] {
        assert_eq!(zoom_key(&e), want);
    }
    assert_eq!(
        ctrl_zero_key(&ev(Key::Command('0'), ctrl)),
        Some(ZoomKey::Reset)
    );

    // Pointer-anchored zoom, step/limit clamping (including huge/tiny fit bounds), pan clamp, resize, content swap.
    let mut st = ViewportState::default();
    assert_eq!(
        (
            st.level(),
            st.zoom_step(1),
            st.set_content(Some([100.0, 100.0]))
        ),
        (None, None, None)
    );
    assert!(st.set_frame([200.0, 200.0], 1.0).is_some() && st.level() == Some(2.0));

    let mut st = laid_out(Mode::Fit);
    st.zoom_to(1.0, None);
    let p = [130.0, 90.0];
    let before = st.content_at(p).unwrap();
    let r = st.zoom_by(1.5, Some(p)).unwrap();
    let after = st.content_at(p).unwrap();
    assert!(
        near(r.level, 1.5)
            && st.mode() == Mode::Free
            && near(after[0], before[0])
            && near(after[1], before[1])
    );
    assert!(st.pan_by([-5000.0, 5000.0]) && !st.pan_by([-10.0, 10.0]));

    for (dim, step, check_min) in [([40000.0, 10000.0], -1, true), ([8.0, 8.0], 1, false)] {
        let mut s = ViewportState::default();
        s.set_content(Some(dim));
        s.set_frame(frame, 1.0);
        let fit = s.level().unwrap();
        let range = s.range().unwrap();
        assert!(
            s.zoom_step(step).is_none() && near(if check_min { range.min } else { range.max }, fit)
        );
    }

    let mut lim = ViewportState::default().with_limits(ZoomLimits::new(0.25, 2.0));
    lim.set_content(Some(content));
    lim.set_frame(frame, 1.0);
    lim.zoom_by(100.0, None);
    assert!(near(lim.level().unwrap(), 2.0));

    let mut st = laid_out(Mode::Fit);
    st.zoom_to(1.0, None);
    st.pan_by([-1000.0, 0.0]);
    assert!(st.set_frame([1200.0, 600.0], 1.0).is_none() && st.pan() == [-200.0, 0.0]);
    assert_eq!(st.set_content(Some(content)), None);
    let rep = st.set_content(Some([800.0, 800.0])).unwrap();
    assert!(st.mode() == Mode::Fit && st.pan() == [0.0, 0.0] && near(rep.level, 0.75));
    st.set_default_mode(Mode::Free);
    assert_eq!(st.default_mode(), Mode::Fit);
}

thread_local! {
    static VIEWS: Cell<u32> = const { Cell::new(0) };
    static DRAG_OUTS: Cell<u32> = const { Cell::new(0) };
}

struct Cfg {
    mode: Mode,
    content: [f32; 2],
    tex: (u32, u32),
    size: [f32; 2],
    scale: f32,
    interaction: Interaction,
    drag_source: bool,
    transparent: bool,
    in_scroll: bool,
}
impl Default for Cfg {
    fn default() -> Self {
        Self {
            mode: Mode::Fit,
            content: [1600.0, 1000.0],
            tex: (16, 10),
            size: [400.0, 300.0],
            scale: 1.0,
            interaction: Interaction::Full,
            drag_source: false,
            transparent: true,
            in_scroll: false,
        }
    }
}

struct App {
    view: ViewportState,
    pixels: Pixels,
    look: Look,
    cfg: Cfg,
    outer_presses: u32,
    reports: Vec<ZoomReport>,
    outer_wheels: u32,
    outer_pinches: u32,
}

fn mount(edit: impl FnOnce(&mut Cfg)) -> Runtime<App> {
    let mut cfg = Cfg::default();
    edit(&mut cfg);
    let pixels = Pixels::new();
    pixels.set(
        cfg.tex.0,
        cfg.tex.1,
        vec![200; (cfg.tex.0 * cfg.tex.1 * 4) as usize],
    );
    let mut view = ViewportState::new(cfg.mode);
    view.set_content(Some(cfg.content));
    let (size, scale) = (cfg.size, cfg.scale);
    let mut rt = Runtime::new(
        App {
            view,
            pixels,
            look: Look::fallback(false),
            cfg,
            outer_presses: 0,
            reports: Vec::new(),
            outer_wheels: 0,
            outer_pinches: 0,
        },
        |s: &App, cx: &mut Cx<App>| -> El {
            VIEWS.with(|v| v.set(v.get() + 1));
            let mut vp = Viewport::new(&s.view, |s: &mut App| &mut s.view)
                .key("vp")
                .pixels(&s.pixels)
                .label("photo.png")
                .transparent(s.cfg.transparent)
                .interaction(s.cfg.interaction)
                .pan_drag(PanDrag::WhenOverflowing)
                .on_zoom(|s: &mut App, r, _| s.reports.push(r));
            if s.cfg.drag_source {
                let dnd = Dnd::custom(
                    |el, _| el,
                    |el: El, _| {
                        el.drag_out(|_: &App| {
                            DRAG_OUTS.with(|d| d.set(d.get() + 1));
                            Some(DragItem::new().text("photo.png"))
                        })
                    },
                );
                vp = vp.drag_source(dnd, DragSource::new(|_: &App| None));
            }
            let built = vp.build(&s.look, cx);
            if s.cfg.in_scroll {
                return rune::col()
                    .key("root")
                    .size(s.cfg.size[0], s.cfg.size[1])
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(
                        rune::col()
                            .w_full()
                            .child(el().w_full().h(300.0).child(built))
                            .child(el().w_full().h(900.0)),
                    );
            }
            el().key("root")
                .size(s.cfg.size[0], s.cfg.size[1])
                .on_wheel(|s: &mut App, _, _| {
                    s.outer_wheels += 1;
                    true
                })
                .on_magnify(|s: &mut App, _, _| {
                    s.outer_pinches += 1;
                    true
                })
                .child(
                    el().key("around")
                        .size(s.cfg.size[0], s.cfg.size[1])
                        .on_press(|s: &mut App| s.outer_presses += 1)
                        .child(built),
                )
        },
        (size[0], size[1]),
        Env::new(false, scale),
    );
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<App>) {
    for _ in 0..16 {
        rt.frame(DT);
    }
}

fn step_picture_turn(rt: &mut Runtime<App>, secs: f64) {
    rt.frame(secs);
    rt.update(|s, tx| {
        if !s.view.tick_picture_rotation(true, tx) {
            tx.live_only();
        }
    });
}

#[test]
fn picture_turn_stays_clockwise_across_upright_and_settles() {
    let mut rt = mount(|_| {});
    let mut previous = 0.0;
    for _ in 0..4 {
        rt.update(|s, tx| s.view.turn_picture(Turn::Right, true, tx));
        step_picture_turn(&mut rt, 0.03);
        let motion = rt.state.view.picture_motion().unwrap();
        let angle = motion.angle.get();
        assert!(previous < angle && angle < motion.to);
        previous = angle;
    }
    assert!(!rt.state.view.picture_is_rotated());
    step_picture_turn(&mut rt, 0.16);
    assert!(rt.state.view.picture_motion().is_none());
    assert_eq!(rt.state.view.mode(), Mode::Fit);
}

#[test]
fn picture_reset_takes_the_short_way_and_can_snap() {
    let mut rt = mount(|_| {});
    rt.update(|s, tx| s.view.turn_picture(Turn::Left, false, tx));
    assert!(rt.state.view.picture_is_rotated());
    assert!(rt.state.view.picture_motion().is_none());

    let from = rt.state.view.rotation();
    rt.update(|s, tx| s.view.turn_picture(Turn::Reset, true, tx));
    step_picture_turn(&mut rt, 0.04);
    let motion = rt.state.view.picture_motion().unwrap();
    assert!(from < motion.angle.get());
    assert!(near(motion.to - from, std::f32::consts::FRAC_PI_2));
    rt.update(|s, tx| assert!(s.view.tick_picture_rotation(false, tx)));
    assert!(!rt.state.view.picture_is_rotated());
    assert!(rt.state.view.picture_motion().is_none());
}

fn ctrl() -> Mods {
    Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    }
}
fn drag(rt: &mut Runtime<App>, from: (f32, f32), by: (f32, f32)) {
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    for i in 1..=5 {
        let t = i as f32 / 5.0;
        rt.pointer_move(from.0 + by.0 * t, from.1 + by.1 * t);
        rt.frame(DT);
    }
    rt.pointer_up(from.0 + by.0, from.1 + by.1);
    settle(rt);
}
fn key_rect(rt: &Runtime<App>, k: &str) -> Option<[f32; 4]> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(k))
        .map(|e| e.rect)
}

#[test]
fn viewport_live_pan_drag_out_wheel_scale_fixed_and_checkerboard() {
    // First layout reports fit once; idle frames & in-place pixel swaps skip view; wheel/pinch routing.
    let mut rt = mount(|_| {});
    assert!(rt.state.reports.len() == 1 && near(rt.state.reports[0].level, 0.25));
    let v0 = VIEWS.with(Cell::get);
    rt.state.pixels.set(32, 10, vec![10; 32 * 10 * 4]);
    settle(&mut rt);
    assert_eq!(VIEWS.with(Cell::get), v0);

    rt.wheel_event(WheelEvent::new(0.0, -40.0).at(200.0, 150.0));
    rt.wheel_event(WheelEvent::new(0.0, 40.0).at(200.0, 150.0).mods(Mods {
        shift: true,
        ..ctrl()
    }));
    rt.wheel_event(WheelEvent::new(0.0, 40.0).at(200.0, 150.0).mods(ctrl()));
    rt.magnify_event(MagnifyEvent::new(0.2).at(200.0, 150.0));
    settle(&mut rt);
    assert!(
        rt.state.outer_wheels == 2
            && rt.state.outer_pinches == usize::from(!cfg!(target_os = "macos")) as u32
            && near(rt.state.view.level().unwrap(), 0.25 * wheel_factor(40.0))
    );

    // Live-only drag, wheel, and arrow pan commit zero views and zero warnings.
    let mut rt = mount(|_| {});
    rt.check_live_only(false);
    rt.update(|s, _| {
        s.view.zoom_to(1.0, None);
    });
    settle(&mut rt);
    rt.pointer_move(200.0, 150.0);
    rt.pointer_down(200.0, 150.0);
    settle(&mut rt);
    let (v0, live0) = (VIEWS.with(Cell::get), rt.live_only_events());
    for i in 1..=5 {
        rt.pointer_move(200.0 - 12.0 * i as f32, 150.0);
        settle(&mut rt);
    }
    rt.pointer_up(140.0, 150.0);
    rt.wheel_event(WheelEvent::new(-20.0, 0.0).at(200.0, 150.0));
    settle(&mut rt);
    assert!(VIEWS.with(Cell::get) == v0 && rt.live_only_events() > live0);
    rt.check_live_only(true);
    rt.key(KeyEvent {
        key: Key::Left,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert!(rt.state.view.pan() == [-56.0, 0.0] && rt.live_only_warnings().is_empty());

    // Drag at fit drags file out; drag when zoomed pans instead.
    let mut rt = mount(|c| c.drag_source = true);
    DRAG_OUTS.with(|d| d.set(0));
    drag(&mut rt, (200.0, 150.0), (60.0, 0.0));
    assert_eq!(
        (DRAG_OUTS.with(Cell::get), rt.state.view.pan()),
        (1, [0.0, 0.0])
    );
    rt.update(|s, _| {
        s.view.zoom_to(1.0, None);
    });
    settle(&mut rt);
    drag(&mut rt, (200.0, 150.0), (60.0, 0.0));
    assert_eq!(
        (DRAG_OUTS.with(Cell::get), rt.state.view.pan()),
        (1, [60.0, 0.0])
    );

    // Scale resync updates level, a11y, Actual pan clamp, and 1x->2x->1x round trip.
    let mut rt = mount(|_| {});
    rt.set_viewport((400.0, 300.0), 2.0);
    settle(&mut rt);
    assert!(
        rt.state.view.scale() == 2.0
            && near(rt.state.view.level().unwrap(), 0.5)
            && rt.accessibility_json().to_string().contains("\"50%\"")
    );
    rt.update(|s, _| {
        s.view.set_mode(Mode::Actual);
        s.view.pan_by([-5000.0, 5000.0]);
    });
    settle(&mut rt);
    assert_eq!(rt.state.view.pan(), [-200.0, 100.0]);
    rt.set_viewport((400.0, 300.0), 1.0);
    settle(&mut rt);
    assert_eq!(rt.state.view.scale(), 1.0);

    // Fixed mode passes input through; scroll container moves viewport with zero views.
    let mut fixed = mount(|c| c.interaction = Interaction::Fixed);
    fixed.pointer_move(200.0, 150.0);
    fixed.pointer_down(200.0, 150.0);
    fixed.pointer_up(200.0, 150.0);
    fixed.wheel_event(WheelEvent::new(0.0, 40.0).at(200.0, 150.0).mods(ctrl()));
    fixed.magnify_event(MagnifyEvent::new(0.2).at(200.0, 150.0));
    settle(&mut fixed);
    assert_eq!(
        (
            fixed.state.outer_presses,
            fixed.state.outer_wheels,
            fixed.state.outer_pinches
        ),
        (1, 1, 1)
    );

    let mut sc = mount(|c| {
        c.transparent = false;
        c.in_scroll = true;
    });
    sc.check_live_only(false);
    let v0 = VIEWS.with(Cell::get);
    for _ in 0..10 {
        sc.wheel_event(WheelEvent::new(0.0, -20.0).at(200.0, 150.0));
        sc.frame(DT);
    }
    settle(&mut sc);
    assert!(key_rect(&sc, "vp").unwrap()[1] < 0.0 && VIEWS.with(Cell::get) == v0);

    // Checkerboard stays within content at fractional DPI, shrinks on aspect mismatch, and omits when opaque.
    let fit_cfg = |c: &mut Cfg, tex: (u32, u32), scale: f32, transparent: bool| {
        c.mode = Mode::FitMax(2.0);
        c.content = [67.0, 800.0];
        c.tex = tex;
        c.size = [301.0, 620.0];
        c.scale = scale;
        c.transparent = transparent;
    };
    let rt = mount(|c| fit_cfg(c, (67, 800), 1.25, true));
    let (chk, cont) = (
        key_rect(&rt, "vp-checker").unwrap(),
        key_rect(&rt, "vp-content").unwrap(),
    );
    assert!(
        aspect_matches([67.0, 800.0], rt.state.pixels.size().into())
            && chk[0] >= cont[0] - 1e-3
            && chk[1] >= cont[1] - 1e-3
            && chk[0] + chk[2] <= cont[0] + cont[2] + 1e-3
            && chk[1] + chk[3] <= cont[1] + cont[3] + 1e-3
    );
    let mismatch = mount(|c| fit_cfg(c, (100, 100), 1.0, true));
    let chk = key_rect(&mismatch, "vp-checker").unwrap();
    assert!(
        !aspect_matches([67.0, 800.0], mismatch.state.pixels.size().into())
            && (chk[2] - chk[3]).abs() <= 1.0
    );
    let opaque = mount(|c| fit_cfg(c, (67, 800), 1.0, false));
    assert!(key_rect(&opaque, "vp-checker").is_none());
}
