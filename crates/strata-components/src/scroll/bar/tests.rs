// SPDX-License-Identifier: MIT

use rune::ScrollPos;
use strata_kit::look::Look;
use strata_kit::shape::LookParams;
use strata_kit::tokens::{self, Value};

use super::{Bar, BarLook, BarMode, offset_at, thumb};

fn built() -> Bar {
    let bar = Bar::new();
    let _ = bar.build::<()>("bar", "viewport", BarLook::list(&Look::fallback(false)));
    bar
}

fn pos(w: f32, offset: f32, max: f32, h: f32) -> ScrollPos {
    let mut p = ScrollPos::default();
    p.offset = [0.0, offset];
    p.max = [0.0, max];
    p.viewport = [w, h];
    p.drawn = p.viewport;
    p
}

#[test]
fn thumb_mapping_reaches_ends_roundtrips_and_clamps() {
    let (top, len) = thumb(0.0, 1000.0, 500.0, 500.0, 32.0);
    assert_eq!(top, 0.0);
    assert_eq!(thumb(1000.0, 1000.0, 500.0, 500.0, 32.0).0 + len, 500.0);

    for offset in [0.0, 250.0, 9_999.0, 50_000.0] {
        let (t, _) = thumb(offset, 50_000.0, 600.0, 600.0, 32.0);
        let back = offset_at(t, 50_000.0, 600.0, 600.0, 32.0);
        assert!((back - offset).abs() < 0.5, "{offset} -> {t} -> {back}");
    }
    assert_eq!(offset_at(-50.0, 1000.0, 600.0, 600.0, 32.0), 0.0);
    assert_eq!(offset_at(5_000.0, 1000.0, 600.0, 600.0, 32.0), 1000.0);
}

#[test]
fn bar_visibility_modes_unbuilt_and_non_overflowing_guards() {
    // Never built shows nothing.
    let unbuilt = Bar::new();
    unbuilt.set_mode(BarMode::Always);
    unbuilt.follow(pos(800.0, 0.0, 5000.0, 600.0));
    assert!(!unbuilt.overflows() && unbuilt.0.opacity.get() == 0.0);
    assert_eq!(unbuilt.0.thumb.get(), [0.0; 4]);

    // Always bar hides when content fits and shows when it overflows.
    let bar = built();
    bar.set_mode(BarMode::Always);
    bar.follow(pos(800.0, 0.0, 0.0, 600.0));
    assert!(!bar.overflows() && bar.0.opacity.get() == 0.0);
    bar.follow(pos(800.0, 0.0, 5000.0, 600.0));
    assert!(bar.overflows() && bar.0.opacity.get() == 1.0);

    // Overlay bar stays hidden at rest.
    let overlay = built();
    overlay.follow(pos(800.0, 0.0, 5000.0, 600.0));
    overlay.follow(pos(800.0, 0.0, 5000.0, 601.0));
    assert_eq!(overlay.0.opacity.get(), 0.0);

    // Non-overflowing expandable bars have zero hit length on both axes.
    let mut look = Look::fallback(false);
    look.slots.scroll.hover_width = Some(16.0);
    let v = Bar::new();
    let _ = v.build::<()>("vbar", "viewport", BarLook::app(&look));
    v.follow(pos(300.0, 0.0, 0.0, 200.0));
    assert!(!v.overflows());
    assert_eq!(
        (
            v.0.band.get()[3],
            v.0.backdrop.get()[3],
            v.0.trough.get()[3]
        ),
        (0.0, 0.0, 0.0)
    );

    let h = Bar::new();
    let _ = h.build::<()>("hbar", "viewport", BarLook::strip(&look));
    h.follow(pos(800.0, 0.0, 0.0, 400.0));
    assert!(!h.overflows());
    assert_eq!(
        (
            h.0.band.get()[2],
            h.0.backdrop.get()[2],
            h.0.trough.get()[2]
        ),
        (0.0, 0.0, 0.0)
    );
}

#[test]
fn runtime_drag_keeps_expanded_width_until_release_and_overrides_grab_cursor() {
    struct Host {
        bar: Bar,
        look: Look,
    }
    let spans = |bar: &Bar| {
        let (b, t) = (bar.0.band.get(), bar.0.trough.get());
        ((b[0], b[2]), (b[0] + t[0], t[2], bar.0.thumb.get()[2]))
    };
    let mut look = Look::fallback(false);
    look.animations = false;
    look.slots.scroll.hover_width = Some(16.0);
    let bar = Bar::new();
    bar.set_mode(BarMode::Always);
    let mut rt = rune::Runtime::new(
        Host { bar, look },
        |h: &Host, _| {
            let vp = rune::col()
                .key("vp")
                .w_full()
                .h_full()
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(h.bar.watch())
                .child(rune::col().w_full().h(2000.0));
            let b = h.bar.build::<Host>("bar", "vp", BarLook::app(&h.look));
            rune::col()
                .w_full()
                .h_full()
                .hit()
                .cursor(rune::Cursor::Grab)
                .child(super::overlay(vp, [b]))
        },
        (300.0, 200.0),
        rune::Env::default(),
    );
    for _ in 0..4 {
        rt.frame(0.016);
    }
    assert_eq!(spans(&rt.state.bar), ((284.0, 16.0), (296.0, 4.0, 4.0)));

    rt.pointer_move(100.0, 100.0);
    rt.frame(0.016);
    assert_eq!(rt.cursor(), rune::Cursor::Grab);

    rt.pointer_move(286.0, 20.0);
    rt.frame(0.016);
    assert_eq!(spans(&rt.state.bar), ((284.0, 16.0), (284.0, 16.0, 16.0)));
    assert_eq!(rt.cursor(), rune::Cursor::Default);

    rt.pointer_down(286.0, 20.0);
    rt.frame(0.016);
    rt.pointer_move(100.0, 100.0);
    rt.frame(0.016);
    assert!(rt.state.bar.is_dragging());
    assert_eq!(spans(&rt.state.bar), ((284.0, 16.0), (284.0, 16.0, 16.0)));

    rt.pointer_up(100.0, 100.0);
    rt.frame(0.016);
    assert!(!rt.state.bar.is_dragging());
    assert_eq!(spans(&rt.state.bar), ((284.0, 16.0), (296.0, 4.0, 4.0)));
}

#[test]
fn every_bar_follows_corner_roundness_until_a_theme_sets_its_radius() {
    let radii = |look: &Look| {
        [
            BarLook::app(look),
            BarLook::listing(look),
            BarLook::list(look),
            BarLook::column(look),
            BarLook::strip(look),
        ]
        .map(|bar| (bar.thumb_radius, bar.trough_radius))
    };
    for (roundness, radius) in [(0, 0.0), (60, 1.2), (200, 4.0)] {
        let mut look = Look::fallback(false).with_params(&LookParams {
            roundness,
            ..LookParams::default()
        });
        assert_eq!(radii(&look), [(radius, radius); 5], "{roundness} %");

        tokens::set(&mut look, "scroll.thumb.radius", Value::Length(3.0)).unwrap();
        tokens::set(&mut look, "scroll.trough.radius", Value::Length(1.0)).unwrap();
        assert_eq!(radii(&look), [(3.0, 1.0); 5], "{roundness} % overridden");
    }
}
