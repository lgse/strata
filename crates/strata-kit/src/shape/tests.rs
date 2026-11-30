// SPDX-License-Identifier: MIT

use super::*;
use crate::look::{Look, RowHeights};

/// Every token K2 writes, for comparing two looks.
#[derive(Debug, PartialEq)]
struct K2Tokens {
    radius: [f32; 5],
    roundness: f32,
    ty: Vec<rune::TextStyle>,
    ramp: crate::look::Ramp,
    icon_size: crate::look::IconSizes,
    frame: crate::look::Frame,
    content: crate::look::Content,
    row: RowHeights,
    button_metrics: Option<BySize<ButtonMetrics>>,
    icon_button_metrics: Option<BySize<IconButtonMetrics>>,
    popup_row_metrics: Option<PopupRowMetrics>,
    font: Option<Families>,
    glow_on: bool,
    animations: bool,
}

fn tokens(look: &Look) -> K2Tokens {
    let r = look.kit.radius;
    K2Tokens {
        radius: [r.xs, r.sm, r.md, r.lg, r.xl],
        roundness: look.roundness,
        ty: {
            let t = look.kit.ty;
            vec![
                t.ui,
                t.ui_medium,
                t.ui_compact,
                t.small,
                t.small_medium,
                t.body,
                t.body_medium,
                t.text_small,
                t.text_small_medium,
                t.text_xsmall,
                t.text_xsmall_medium,
                t.mono,
            ]
        },
        ramp: look.ty,
        icon_size: look.icon_size,
        frame: look.frame,
        content: look.content,
        row: look.row,
        button_metrics: look.kit.metrics.button,
        icon_button_metrics: look.kit.metrics.icon_button,
        popup_row_metrics: look.kit.metrics.popup_row,
        font: look.font.clone(),
        glow_on: look.glow.on,
        animations: look.animations,
    }
}

/// Parameter sets at Strata's defaults and at the ends of every range.
fn samples() -> Vec<LookParams> {
    let d = LookParams::default();
    vec![
        d.clone(),
        LookParams {
            roundness: 0,
            frame_density: 0,
            content_density: 0,
            text_size: 8,
            ..d.clone()
        },
        LookParams {
            roundness: 200,
            frame_density: 12,
            content_density: 16,
            text_size: 48,
            text_scale: 1.25,
            font: Some("DejaVu Sans".into()),
            element_glow: false,
            animations: false,
            ..d.clone()
        },
        LookParams {
            text_size: 10,
            text_scale: 1.1818,
            frame_density: 5,
            content_density: 9,
            roundness: 40,
            ..d
        },
    ]
}

#[test]
fn applying_the_same_params_twice_changes_nothing() {
    for p in samples() {
        let once = Look::fallback(false).with_params(&p);
        let twice = once.clone().with_params(&p);
        assert_eq!(tokens(&once), tokens(&twice), "{p:?}");
    }
}

#[test]
fn new_params_replace_old_ones_completely() {
    for old in samples() {
        for new in samples() {
            let fresh = Look::fallback(true).with_params(&new);
            let over = Look::fallback(true).with_params(&old).with_params(&new);
            assert_eq!(tokens(&fresh), tokens(&over), "{old:?} then {new:?}");
        }
    }
}

/// A host rebuilds the look from each new theme's kit; the user's switches must survive that.
#[test]
fn a_look_rebuilt_from_another_kit_keeps_the_glow_and_animation_switches() {
    let off = LookParams {
        element_glow: false,
        animations: false,
        ..LookParams::default()
    };
    let before = Look::fallback(false).with_params(&off);
    let rebuilt = Look::from_kit(rune_kit::Kit::neutral(true)).with_params(&off);
    for look in [before, rebuilt] {
        assert!(!look.glow.on);
        assert!(!look.animations);
    }
    let on = Look::fallback(false)
        .with_params(&off)
        .with_params(&LookParams::default());
    assert!(on.glow.on && on.animations);
}

#[test]
fn roundness_outside_its_range_is_clamped() {
    assert_eq!(factor(250), factor(ROUNDNESS.max));
    assert_eq!(ROUNDNESS.stepped(ROUNDNESS.max, 1), ROUNDNESS.max);
    assert_eq!(ROUNDNESS.stepped(ROUNDNESS.min, -1), ROUNDNESS.min);
    assert_eq!(ROUNDNESS.stepped(195, 0), ROUNDNESS.clamp(195));
    assert_eq!(ROUNDNESS.stepped(60, -2), 40);
}

#[test]
fn params_leave_spacing_ladders_and_the_glow_look_alone() {
    let fallback = Look::fallback(false);
    for p in samples() {
        let look = fallback.clone().with_params(&p);
        assert_eq!(look.space, fallback.space, "{p:?}");
        assert_eq!(look.tiles, fallback.tiles, "{p:?}");
        assert_eq!(look.thumbnails, fallback.thumbnails, "{p:?}");
        // The params own only the switch; the theme owns the glow's colour and reach.
        let glow = crate::look::Glow {
            on: fallback.glow.on,
            ..look.glow
        };
        assert_eq!(glow, fallback.glow, "{p:?}");
    }
}

#[test]
fn button_metrics_scale_with_text_size_and_follow_radius_overrides() {
    let base = Look::fallback(false);
    assert!(
        base.kit.metrics.button.is_none(),
        "default base text size keeps built-in button metrics"
    );
    assert!(
        base.kit.metrics.icon_button.is_none(),
        "default base text size keeps built-in icon button metrics"
    );

    let mut prev_h = 24.0;
    let mut prev_icon_side = 24.0;
    for text_size in [14u16, 24, 32, 48] {
        let mut look = Look::fallback(false).with_params(&LookParams {
            text_size,
            ..LookParams::default()
        });
        let m = look
            .kit
            .metrics
            .button
            .expect("non-base text_size populates scaled button metrics");
        let ib = look
            .kit
            .metrics
            .icon_button
            .expect("non-base text_size populates scaled icon button metrics");
        let line = typography::line_of(look.kit.ty.ui_medium);
        assert!(
            m.regular.height >= line && m.regular.height > prev_h,
            "text_size={text_size}: regular height {} must exceed {prev_h} and cover line {line}",
            m.regular.height
        );
        if text_size >= 24 {
            assert!(
                m.regular.height > line + 8.0,
                "text_size={text_size}: regular height {} must exceed line {line} + 8.0",
                m.regular.height
            );
        }
        assert!(
            m.mini.height < m.small.height
                && m.small.height < m.regular.height
                && m.regular.height < m.large.height
                && m.large.height < m.extra_large.height,
            "text_size={text_size}: button size ladder must stay strictly ordered: {m:?}"
        );
        assert_eq!(m.regular.radius, look.kit.radius.md);
        assert!(
            ib.regular.size > prev_icon_side && ib.regular.size == look.frame.control,
            "text_size={text_size}: icon button size {} must exceed {prev_icon_side} and track frame.control {}",
            ib.regular.size,
            look.frame.control
        );
        assert_eq!(ib.regular.radius, look.kit.radius.md);

        crate::tokens::set(&mut look, "radius.md", crate::tokens::Value::Length(4.0))
            .expect("radius.md override");
        assert_eq!(
            look.kit.metrics.button.expect("scaled").regular.radius,
            4.0,
            "radius token overrides propagate into scaled button metrics"
        );
        assert_eq!(
            look.kit.metrics.icon_button.expect("scaled").regular.radius,
            4.0,
            "radius token overrides propagate into scaled icon button metrics"
        );
        prev_h = m.regular.height;
        prev_icon_side = ib.regular.size;
    }
}

#[test]
fn popup_row_metrics_scale_with_text_size_and_follow_radius_overrides() {
    let base = Look::fallback(false);
    assert!(
        base.kit.metrics.popup_row.is_none(),
        "default base text size keeps built-in popup row metrics"
    );

    let mut prev_h = 28.0;
    for text_size in [14u16, 24, 32, 48] {
        let mut look = Look::fallback(false).with_params(&LookParams {
            text_size,
            ..LookParams::default()
        });
        let m = look
            .kit
            .metrics
            .popup_row
            .expect("non-base text_size populates scaled popup row metrics");
        let line = typography::line_of(look.kit.ty.ui_compact);
        assert!(
            m.height > line && m.height > prev_h,
            "text_size={text_size}: popup_row height {} must exceed {prev_h} and cover line {line}",
            m.height
        );
        assert_eq!(m.radius, look.kit.radius.sm);

        crate::tokens::set(&mut look, "radius.sm", crate::tokens::Value::Length(3.0))
            .expect("radius.sm override");
        assert_eq!(
            look.kit.metrics.popup_row.expect("scaled").radius,
            3.0,
            "radius.sm token overrides propagate into scaled popup row metrics"
        );
        prev_h = m.height;
    }
}
