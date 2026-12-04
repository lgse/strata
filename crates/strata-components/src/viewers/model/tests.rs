// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::f32::consts::{FRAC_PI_2, TAU};

use rune::{Cx, DragItem, El, Env, Pixels, Runtime};
use strata_kit::look::Look;

use super::{CameraView, Encoding, Mesh, ModelFile, ModelKind, ModelState, ModelView, Stage};
use crate::contract::{Dnd, DragSource};
use crate::viewers::viewport::Mode;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}
fn stl() -> ModelFile {
    ModelFile {
        name: "bracket.stl".into(),
        extension: "stl".into(),
        position: None,
        kind: ModelKind::Mesh,
    }
}
fn mesh(view: CameraView) -> Mesh {
    Mesh {
        view,
        encoding: Encoding::BinaryStl,
        triangles: 12_480,
    }
}
fn loaded() -> ModelState {
    let mut st = ModelState::default();
    st.open(stl());
    st.image([512.0, 512.0], Some(mesh(CameraView::FrontLeft)));
    st
}

#[test]
fn camera_stepping_blocking_failure_rollback_and_reopen_lifecycle() {
    use CameraView::*;

    let mut v = FrontLeft;
    let seen: Vec<_> = (0..4)
        .map(|_| {
            v = v.step(1);
            v
        })
        .collect();
    assert_eq!(
        (seen, FrontLeft.step(-1)),
        (vec![BackLeft, BackRight, FrontRight, FrontLeft], FrontRight)
    );
    for (view, sx, sy) in [
        (FrontLeft, -1.0, 1.0),
        (BackRight, 1.0, -1.0),
        (FrontRight, 1.0, 1.0),
        (BackLeft, -1.0, -1.0),
    ] {
        assert!(view.angle().cos() * sx > 0.0 && view.angle().sin() * sy > 0.0);
    }

    // Shortest turn and unwrapped full lap.
    let mut st = loaded();
    let start = st.angle();
    st.step(-1).unwrap();
    assert!(near(st.angle() - start, -FRAC_PI_2));
    st.image([512.0, 512.0], Some(mesh(st.camera())));
    let start = st.angle();
    for _ in 0..4 {
        st.step(1).unwrap();
        st.image([512.0, 512.0], Some(mesh(st.camera())));
    }
    assert!(near(st.angle() - start, TAU));

    // Ignored before first image or while rendering; failure keeps image, rolls back camera, retries cleanly.
    let mut fresh = ModelState::default();
    fresh.open(stl());
    assert_eq!(fresh.step(1), None);
    fresh.progress(Stage::Rendering { triangles: 1 });
    assert_eq!(fresh.triangle_badge().as_deref(), Some("1 triangle"));
    fresh.image([512.0, 512.0], Some(mesh(FrontLeft)));
    assert_eq!(
        (fresh.step(1), fresh.rendering(), fresh.step(1)),
        (Some(BackLeft), true, None)
    );
    fresh.view_failed("sandbox failed");
    assert!(
        fresh.has_image()
            && !fresh.rendering()
            && fresh.camera() == FrontLeft
            && fresh.error() == Some("sandbox failed")
    );
    assert_eq!((fresh.step(1), fresh.error()), (Some(BackLeft), None));

    // Reopen resets state; embedded thumbnail becomes plain.
    fresh.open(ModelFile {
        name: "benchy.bgcode".into(),
        extension: "bgcode".into(),
        position: None,
        kind: ModelKind::Embedded,
    });
    assert!(
        fresh.camera() == FrontLeft && near(fresh.angle(), FrontLeft.angle()) && !fresh.plain()
    );
    fresh.image([300.0, 300.0], None);
    assert!(fresh.plain() && fresh.busy().is_none());
}

#[test]
fn element_drag_out_1x_gcode_cap_and_busy_a11y() {
    thread_local! { static DRAG_OUTS: Cell<u32> = const { Cell::new(0) }; }
    struct App {
        model: ModelState,
        pixels: Pixels,
        look: Look,
    }
    let mount = |model: ModelState, tex: Option<(u32, u32)>, size: (f32, f32)| {
        let pixels = Pixels::new();
        if let Some((w, h)) = tex {
            pixels.set(w, h, vec![200; (w * h * 4) as usize]);
        }
        let mut rt = Runtime::new(
            App {
                model,
                pixels,
                look: Look::fallback(false),
            },
            |s: &App, cx: &mut Cx<App>| -> El {
                let dnd = Dnd::custom(
                    |el, _| el,
                    |el: El, _| {
                        el.drag_out(|_: &App| {
                            DRAG_OUTS.with(|d| d.set(d.get() + 1));
                            Some(DragItem::new().text("bracket.stl"))
                        })
                    },
                );
                ModelView::new(
                    &s.model,
                    |s: &mut App| &mut s.model,
                    |s: &mut App| &mut s.model.viewport,
                )
                .pixels(&s.pixels)
                .drag_source(dnd, DragSource::new(|_: &App| None))
                .build(&s.look, cx)
            },
            size,
            Env::new(false, 1.0),
        );
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        rt
    };

    // Drag starts file drag-out without turning camera.
    DRAG_OUTS.with(|d| d.set(0));
    let mut rt = mount(loaded(), Some((8, 8)), (420.0, 640.0));
    let r = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("model-picture"))
        .unwrap()
        .rect;
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for i in 1..=6 {
        rt.pointer_move(x + 15.0 * i as f32, y);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + 90.0, y);
    rt.frame(1.0 / 60.0);
    assert!(DRAG_OUTS.with(Cell::get) > 0 && rt.state.model.camera() == CameraView::FrontLeft);

    // Embedded gcode thumbnail stays capped at 1:1 in large viewport.
    let mut gcode = ModelState::default();
    gcode.open(ModelFile {
        name: "benchy.gcode".into(),
        extension: "gcode".into(),
        position: None,
        kind: ModelKind::Embedded,
    });
    gcode.image([200.0, 200.0], None);
    let rt = mount(gcode, Some((8, 8)), (1000.0, 1000.0));
    assert!(
        rt.state.model.viewport.mode() == Mode::ScaleDown
            && near(rt.state.model.viewport.level().unwrap(), 1.0)
    );

    // aria-busy tracks initial load and camera re-render.
    let mut loading = ModelState::default();
    loading.open(stl());
    let mut rt = mount(loading, None, (420.0, 640.0));
    let is_busy = |rt: &Runtime<App>| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == rune::accesskit::Role::Image && n.label() == Some("Model preview")
            })
            .unwrap()
            .1
            .is_busy()
    };
    assert!(is_busy(&rt));
    rt.update(|s, _| {
        s.pixels.set(8, 8, vec![200; 8 * 8 * 4]);
        s.model
            .image([512.0, 512.0], Some(mesh(CameraView::FrontLeft)));
    });
    rt.frame(1.0 / 60.0);
    assert!(!is_busy(&rt));
    rt.update(|s, _| assert_eq!(s.model.step(1), Some(CameraView::BackLeft)));
    rt.frame(1.0 / 60.0);
    assert!(is_busy(&rt));
}
