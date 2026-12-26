// SPDX-License-Identifier: MIT

use super::*;
use crate::look::Look;

#[test]
fn params_replace_cleanly_clamp_roundness_and_scale_controls() {
    let custom = LookParams {
        roundness: 200,
        frame_density: 12,
        content_density: 16,
        text_size: 48,
        text_scale: 1.25,
        font: Some("DejaVu Sans".into()),
        element_glow: false,
        animations: false,
        ..LookParams::default()
    };
    let fallback = Look::fallback(false);
    let applied = fallback.clone().with_params(&custom);
    assert_eq!(
        (applied.space, &applied.tiles, &applied.thumbnails),
        (fallback.space, &fallback.tiles, &fallback.thumbnails)
    );

    // Applying default params over customized Look matches a fresh fallback.
    let (fresh, reset) = (
        Look::fallback(true).with_params(&LookParams::default()),
        Look::fallback(true)
            .with_params(&custom)
            .with_params(&LookParams::default()),
    );
    assert_eq!(
        (
            fresh.roundness,
            fresh.row,
            fresh.frame,
            fresh.content,
            fresh.glow.on,
            fresh.animations,
            &fresh.font
        ),
        (
            reset.roundness,
            reset.row,
            reset.frame,
            reset.content,
            reset.glow.on,
            reset.animations,
            &reset.font
        )
    );
    assert!(
        fresh.kit.radius.md == reset.kit.radius.md
            && fresh.kit.ty.ui == reset.kit.ty.ui
            && fresh.kit.metrics == reset.kit.metrics
    );

    assert_eq!(factor(250), factor(ROUNDNESS.max));
    assert_eq!(
        (
            ROUNDNESS.stepped(ROUNDNESS.max, 1),
            ROUNDNESS.stepped(ROUNDNESS.min, -1),
            ROUNDNESS.stepped(60, -2)
        ),
        (ROUNDNESS.max, ROUNDNESS.min, 40)
    );

    let (mut pb, mut pib, mut ppop) = (24.0, 24.0, 28.0);
    for text_size in [14u16, 24, 48] {
        let mut look = Look::fallback(false).with_params(&LookParams {
            text_size,
            ..LookParams::default()
        });
        let (b, ib, pop) = (
            look.kit.metrics.button.unwrap(),
            look.kit.metrics.icon_button.unwrap(),
            look.kit.metrics.popup_row.unwrap(),
        );
        assert!(
            b.regular.height >= typography::line_of(look.kit.ty.ui_medium) && b.regular.height > pb
        );
        assert!(
            b.mini.height < b.small.height
                && b.small.height < b.regular.height
                && b.regular.height < b.large.height
                && b.large.height < b.extra_large.height
        );
        assert!(
            ib.regular.size > pib && ib.regular.size == look.frame.control && pop.height > ppop
        );
        crate::tokens::set(&mut look, "radius.md", crate::tokens::Value::Length(4.0)).unwrap();
        crate::tokens::set(&mut look, "radius.sm", crate::tokens::Value::Length(3.0)).unwrap();
        assert!(
            look.kit.metrics.button.unwrap().regular.radius == 4.0
                && look.kit.metrics.icon_button.unwrap().regular.radius == 4.0
                && look.kit.metrics.popup_row.unwrap().radius == 3.0
        );
        (pb, pib, ppop) = (b.regular.height, ib.regular.size, pop.height);
    }
}

#[test]
fn menus_take_the_radius_of_the_windows_around_them() {
    for (px, percent, menu) in [(0, 0, 0.0), (6, 67, 6.0), (9, 100, 9.0), (40, 200, 18.0)] {
        assert_eq!(percent_for_menu_radius(px), percent);
        let radius = scale_radius(BASE_RADIUS.lg, factor(percent));
        assert!((radius - menu).abs() < 0.05, "{px} gives menus {radius}");
    }
}
