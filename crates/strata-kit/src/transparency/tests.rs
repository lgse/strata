// SPDX-License-Identifier: MIT

use super::*;
use crate::look::{Look, LookParams};

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}

fn check_resolve(p: TransparencyParams, want: [f32; 4]) {
    let t = Transparency::resolve(p, true);
    for (a, b) in [
        t.background_alpha,
        t.raised_alpha,
        t.overlay_alpha,
        t.backdrop_blur,
    ]
    .into_iter()
    .zip(want)
    {
        approx(a, b);
    }
}

#[test]
fn transparency_resolve_apply_idempotence_and_frosted_border() {
    let mk = |enabled, bg, raised, frosted_glass, unfocused_multiplier, window_active| {
        TransparencyParams {
            enabled,
            background_percent: bg,
            raised_percent: raised,
            frosted_glass,
            unfocused_multiplier,
            window_active,
        }
    };
    check_resolve(mk(false, 80, 60, true, 1.5, false), [1.0, 1.0, 1.0, 0.0]);
    check_resolve(
        mk(true, 30, 60, true, 1.0, true),
        [0.70, 0.40, OVERLAY_ALPHA_FLOOR_FROSTED, FROSTED_BLUR_SIGMA],
    );
    check_resolve(
        mk(true, 50, 50, false, 1.0, true),
        [0.50, 0.50, OVERLAY_ALPHA_FLOOR_PLAIN, 0.0],
    );
    check_resolve(
        mk(true, 5, 5, true, 1.0, true),
        [0.95, 0.95, 0.95, FROSTED_BLUR_SIGMA],
    );
    check_resolve(
        mk(true, 20, 10, true, 1.5, false),
        [0.70, 0.85, 0.85, FROSTED_BLUR_SIGMA],
    );
    check_resolve(
        mk(true, 80, 70, false, 2.0, false),
        [0.0, 0.0, OVERLAY_ALPHA_FLOOR_PLAIN, 0.0],
    );

    let base = crate::theme::bundled_theme("catppuccin-mocha")
        .unwrap()
        .look();
    let mut look = base.clone();
    let apply = |l: &mut Look, bg, raised| {
        l.apply_params(&LookParams {
            transparency: mk(true, bg, raised, true, 1.0, true),
            ..LookParams::default()
        });
    };
    apply(&mut look, 100, 100);
    approx(look.kit.c.bg_base.a, 0.0);
    apply(&mut look, 30, 60);
    let snap = (look.kit.c.bg_base, look.kit.c.bg_deep, look.kit.c.layer_01);
    apply(&mut look, 30, 60);
    assert_eq!(
        (look.kit.c.bg_base, look.kit.c.bg_deep, look.kit.c.layer_01),
        snap
    );
    approx(look.kit.c.bg_base.a, 0.70);
    approx(look.kit.c.bg_deep.a, 0.40);
    approx(look.kit.c.layer_01.a, OVERLAY_ALPHA_FLOOR_FROSTED);
    assert_eq!(look.kit.c.text_base, base.kit.c.text_base);
    let [l0, a0, b0, _] = base.kit.c.border_base.to_oklab();
    let [l1, a1, b1, _] = look
        .transparency
        .frosted_border(base.kit.c.border_base)
        .to_oklab();
    assert!(l1 > l0 && l1 <= l0 + 0.08 && (a1 - a0).abs() < 0.01 && (b1 - b0).abs() < 0.01);
    look.apply_params(&LookParams::default());
    assert_eq!(
        (look.kit.c.bg_base, look.kit.c.bg_deep, look.kit.c.layer_01),
        (base.kit.c.bg_base, base.kit.c.bg_deep, base.kit.c.layer_01)
    );
}
