// SPDX-License-Identifier: MIT

use crate::look::Look;
use crate::shape::LookParams;
use crate::theme::{Rgba8, bundled};
use crate::tokens::{self, Value};

fn length(look: &Look, name: &str) -> f32 {
    match tokens::get(look, name) {
        Ok(Value::Length(x)) => x,
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn slot_inheritance_scaling_overrides_and_active_path_fills() {
    for (slot, source) in [
        ("collection.row.radius", "radius.md"),
        ("list.row.height", "row.list"),
        ("tabs.tab.height", "frame.bar"),
    ] {
        let mut look = Look::fallback(false);
        let before = length(&look, slot);
        let raised = length(&look, source) + 5.0;
        tokens::set(&mut look, source, Value::Length(raised)).unwrap();
        assert_eq!(length(&look, slot), before + 5.0);
        tokens::set(&mut look, slot, Value::Length(50.0)).unwrap();
        tokens::set(&mut look, source, Value::Length(10.0)).unwrap();
        assert_eq!(length(&look, slot), 50.0);
    }
    assert!(super::TOKENS.iter().all(|(id, ts)| {
        ts.iter()
            .all(|t| t.name().split('.').count() == 3 && t.name().starts_with(&format!("{id}.")))
    }));

    let mut look = Look::fallback(false);
    assert_eq!(super::scroll::hover_width(&look), None);
    tokens::set(&mut look, "scroll.bar.hover_width", Value::Length(14.0)).unwrap();
    assert_eq!(super::scroll::hover_width(&look), Some(14.0));
    tokens::set(&mut look, "scroll.bar.hover_width", Value::Length(0.0)).unwrap();
    assert_eq!(super::scroll::hover_width(&look), None);

    let mut prev_rail = 0.0;
    for text_size in [8, 13, 25, 48] {
        let l = Look::fallback(false).with_params(&LookParams {
            text_size,
            ..LookParams::default()
        });
        let (b, rail) = (super::sidebar::icon_box(&l), super::sidebar::rail_width(&l));
        assert!(b >= l.icon_size.md && b <= super::sidebar::row_height(&l) && rail > prev_rail);
        prev_rail = rail;
    }
    tokens::set(&mut look, "sidebar.row.height", Value::Length(12.0)).unwrap();
    assert_eq!(super::sidebar::icon_box(&look), 12.0);
    tokens::set(&mut look, "sidebar.rail.width", Value::Length(44.0)).unwrap();
    look.apply_params(&LookParams {
        text_size: 38,
        ..LookParams::default()
    });
    assert_eq!(super::sidebar::rail_width(&look), 44.0);

    use super::collection::{
        active_parent_fill, active_path_fill, active_path_pulse_fill, active_path_unfocused_fill,
    };
    for t in bundled().iter().step_by(7) {
        let l = t.look();
        let (unf, act, par, pulse) = (
            active_path_unfocused_fill(&l),
            active_path_fill(&l),
            active_parent_fill(&l),
            active_path_pulse_fill(&l),
        );
        assert!(
            unf.a < act.a
                && act.a < par.a
                && (pulse.a + par.a * (1.0 - pulse.a) - l.kit.c.bg_accent.a * 0.52).abs() < 1e-4
        );
        let over = |a: f32| {
            let (bg, ac) = (l.kit.c.bg_base, l.kit.c.bg_accent);
            Rgba8::from_color(rune::Color {
                r: bg.r * (1.0 - a) + ac.r * a,
                g: bg.g * (1.0 - a) + ac.g * a,
                b: bg.b * (1.0 - a) + ac.b * a,
                a: 1.0,
            })
        };
        let txt = Rgba8::from_color(l.kit.c.text_base);
        assert!(
            crate::theme::contrast(txt, over(unf.a))
                >= crate::theme::contrast(txt, over(act.a)).min(4.5)
        );
    }
}
