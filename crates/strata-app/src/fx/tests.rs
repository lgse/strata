// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use rune::{
    App as RuneApp, AppSpec, CpuFirst, Cx, El, Tx,
    color::hex,
    compose::{Compositor, CpuFrame, Frame},
    effect, el,
    render::{Instance, KIND_EFFECT, NO_CLIP},
};
use rune_fx::{ElectricStyle, FireStyle, Fx};

use super::*;

fn inst(mark: u32, rect: [f32; 4], radius: f32, scale: f32, uv: [f32; 4]) -> Instance {
    Instance {
        rect,
        radii: [radius; 4],
        fill: [0.0, 0.0, 0.0, 1.0],
        border: [
            (mark & 0xFFFF) as f32,
            ((mark >> 16) & 0xFFFF) as f32,
            0.0,
            0.0,
        ],
        params: [0.0, KIND_EFFECT, 0.0, scale],
        uv,
        clip: NO_CLIP,
        fade: [0; 4],
    }
}

fn dec(mark: u32, rect: [f32; 4], rad: f32, uv: [f32; 4]) -> Option<FxLayer> {
    decode_layer(mark, &inst(mark, rect, rad, 1.0, uv), None)
}

#[test]
fn decode_layer_validation_marks_hidpi_contrast_and_theme_colors() {
    let mut regular = inst(0, [0.0, 0.0, 100.0, 100.0], 0.0, 1.0, [0.5, 1.0, 1.0, 1.0]);
    regular.params[1] = 0.0;
    let unknown = inst(
        0xDEAD_BEEF,
        [0.0, 0.0, 100.0, 100.0],
        8.0,
        1.0,
        [0.5, 1.0, 1.0, 1.0],
    );
    assert!(collect_slots(&[regular, unknown], &[0, 0xDEAD_BEEF], None).is_empty());

    let (r, uv) = ([0.0, 0.0, 640.0, 480.0], [0.5, 1.0, 1.0, 3.0]);
    for (rect, rad, s, u) in [
        (r, 8.0, 1.0, [0.5, 1.0, 0.0, 1.0]),
        (r, f32::NAN, 1.0, uv),
        ([0.0, 0.0, 0.0, 480.0], 8.0, 1.0, uv),
        (r, 8.0, 0.0, uv),
    ] {
        assert!(
            decode_layer(
                MARK_ELECTRIC_BORDER,
                &inst(MARK_ELECTRIC_BORDER, rect, rad, s, u),
                None
            )
            .is_none()
        );
    }

    let (d, b) = ([0.55, 1.0, 0.9, 11.0], [390.0, 150.0, 500.0, 500.0]);
    let plasma = dec(MARK_PLASMA_BORDER, b, 0.0, d).unwrap();
    assert!(
        plasma.is_animating()
            && matches!(plasma.fx, Fx::Fire(p) if p.style == FireStyle::Border && p.swirl > 0.0)
    );
    let border = dec(MARK_ELECTRIC_BORDER, b, 14.0, d).unwrap();
    assert!(
        matches!(border.fx, Fx::Electric(p) if p.style == ElectricStyle::Border && p.forks > 0.0)
    );
    assert!(
        matches!(dec(MARK_ELECTRIC_CHARGED, r, 10.0, d).unwrap().fx, Fx::Electric(p) if p.style == ElectricStyle::Charged)
    );

    // Arc quadrants and HiDPI scale = 2.0 round-trip to point-space shapes.
    let (from, to) = ([400.0_f32, 160.0], [20.0_f32, 20.0]);
    assert_eq!(electric_arc_mark(from, to), MARK_ELECTRIC_ARC_NW);
    let ar = [20.0, 20.0, 380.0, 140.0];
    let slots = collect_slots(
        &[inst(MARK_ELECTRIC_ARC_NW, ar.map(|v| v * 2.0), 0.0, 2.0, d)],
        &[MARK_ELECTRIC_ARC_NW],
        None,
    );
    assert!(
        matches!(slots[0].layer.fx, Fx::Electric(p) if p.style == ElectricStyle::Arc { a: from, b: to })
    );
    let hidpi = collect_slots(
        &[inst(MARK_ELECTRIC_BORDER, b.map(|v| v * 2.0), 28.0, 2.0, d)],
        &[MARK_ELECTRIC_BORDER],
        None,
    );
    assert_eq!(hidpi[0].layer.shape, border.shape);

    // Light-theme negative seed boosts occlusion; Look accent shifts electric color.
    let light = dec(MARK_ELECTRIC_BORDER, b, 14.0, [0.55, 1.0, 0.9, -11.0]).unwrap();
    assert!(
        light.seed == border.seed
            && matches!((border.fx, light.fx), (Fx::Electric(dk), Fx::Electric(lt)) if lt.occlusion > dk.occlusion)
    );

    let sample = inst(
        MARK_ELECTRIC_BORDER,
        [100.0, 100.0, 400.0, 400.0],
        12.0,
        1.0,
        [0.5, 1.0, 1.0, 7.0],
    );
    let color_for = |a, f| {
        let mut l = Look::fallback(true);
        (l.kit.c.bg_accent, l.kit.c.border_focus) = (hex(a).unwrap(), hex(f).unwrap());
        let Fx::Electric(p) = decode_layer(MARK_ELECTRIC_BORDER, &sample, Some(&l))
            .unwrap()
            .fx
        else {
            panic!()
        };
        p.color.0
    };
    let (warm, cool) = (
        color_for("#ff6600", "#ffaa00"),
        color_for("#0088ff", "#00ddff"),
    );
    assert!(warm[0] > warm[2] && cool[2] > cool[0]);
}

#[derive(Debug, PartialEq)]
enum Paint {
    Cpu,
    Gpu { active: bool, animating: bool },
}

struct Spy<S> {
    inner: FxCompositor<S>,
    hist: Arc<Mutex<Vec<Paint>>>,
}

impl<S: 'static> Compositor<S> for Spy<S> {
    fn render(&mut self, f: &mut Frame<'_, S>) {
        self.inner.render(f);
        self.hist.lock().unwrap().push(Paint::Gpu {
            active: self.draws_own(),
            animating: self.animating(),
        });
    }
    fn supports_cpu(&self) -> bool {
        self.inner.supports_cpu()
    }
    fn render_cpu(&mut self, f: &mut CpuFrame<'_, S>) {
        self.inner.render_cpu(f);
        self.hist.lock().unwrap().push(Paint::Cpu);
    }
    fn animating(&self) -> bool {
        <FxCompositor<S> as Compositor<S>>::animating(&self.inner)
    }
    fn draws_own(&self) -> bool {
        <FxCompositor<S> as Compositor<S>>::draws_own(&self.inner)
    }
}

fn toggle_poll(state: &mut (bool, u32), _: f64, _: &mut Tx) -> bool {
    state.1 += 1;
    let drop_fx = state.1 >= 2 && state.0;
    if drop_fx {
        state.0 = false;
    }
    drop_fx
}

fn toggle_scene(state: &(bool, u32), _: &mut Cx<(bool, u32)>) -> El {
    let mut root = el().size(240.0, 180.0).fill(hex("#14141a").unwrap());
    if state.0 {
        let d = [0.45, 1.0, 1.0, 5.0];
        root = root
            .child(
                effect(MARK_PLASMA_BORDER)
                    .absolute(70.0, 40.0)
                    .size(100.0, 100.0)
                    .radius(12.0)
                    .effect_bleed(64.0)
                    .effect_data(d),
            )
            .child(
                effect(MARK_ELECTRIC_BORDER)
                    .absolute(70.0, 40.0)
                    .size(100.0, 100.0)
                    .radius(12.0)
                    .effect_bleed(64.0)
                    .effect_data(d),
            );
    }
    root
}

fn render_transition(mode: CpuFirst) -> Vec<Paint> {
    let dir = tempfile::tempdir().unwrap();
    let hist = Arc::new(Mutex::new(Vec::new()));
    let out = dir.path().join("frames").to_string_lossy().into_owned();
    RuneApp::new(AppSpec {
        poll: Some(toggle_poll),
        ..AppSpec::new("fx-transition", (240.0, 180.0), || (true, 0), toggle_scene)
    })
    .cpu_first(mode)
    .compositor(Spy {
        inner: FxCompositor::new(),
        hist: Arc::clone(&hist),
    })
    .args([
        "--frames".into(),
        "3".into(),
        "--out".into(),
        out,
        "--scale".into(),
        "1".into(),
    ])
    .run();

    std::mem::take(&mut *hist.lock().unwrap())
}

#[test]
fn headless_gpu_compositor_renders_effects_and_flushes_to_idle() {
    let rec = render_transition(CpuFirst::Off);
    assert_eq!(
        rec.first(),
        Some(&Paint::Gpu {
            active: true,
            animating: true
        })
    );
    let idle = Paint::Gpu {
        active: false,
        animating: false,
    };
    assert!(
        rec.len() >= 3 && rec[1..].iter().all(|p| *p == idle),
        "{rec:?}"
    );
}

#[test]
fn cpu_only_paints_through_effect_transitions_without_starting_vulkan() {
    let rec = render_transition(CpuFirst::Only);
    assert!(
        rec.len() >= 3 && rec.iter().all(|p| *p == Paint::Cpu),
        "{rec:?}"
    );
}
