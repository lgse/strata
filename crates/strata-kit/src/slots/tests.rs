// SPDX-License-Identifier: MIT

use crate::look::Look;
use crate::shape::LookParams;
use crate::theme::{Rgba8, bundled};
use crate::tokens::{self, Value};
use crate::transparency::TransparencyParams;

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

#[test]
fn category_icon_colours_are_distinct_theme_aware_and_overridable() {
    use crate::icons::FileCategory;
    use crate::slots::category;

    let dark = Look::fallback(true);
    let light = Look::fallback(false);
    for (i, a) in FileCategory::ALL.iter().enumerate() {
        for b in &FileCategory::ALL[i + 1..] {
            assert_ne!(
                category::color(&dark, *a),
                category::color(&dark, *b),
                "{a:?} vs {b:?}"
            );
        }
        assert!(
            category::color(&dark, *a).to_oklab()[0] > category::color(&light, *a).to_oklab()[0],
            "{a:?} keeps dark icons lighter than light ones"
        );
    }

    let fallback = rune::Color {
        r: 0.2,
        g: 0.3,
        b: 0.4,
        a: 1.0,
    };
    let mut look = Look::fallback(false);
    assert_eq!(
        look.file_icon_color(Some(FileCategory::Code), fallback),
        fallback
    );
    look.category_icons = true;
    assert_eq!(
        look.file_icon_color(Some(FileCategory::Code), fallback),
        category::color(&look, FileCategory::Code)
    );
    assert_eq!(look.file_icon_color(None, fallback), fallback);

    let before = category::version(&look);
    tokens::set(
        &mut look,
        "category.icon.code",
        Value::Color(rune::Color::WHITE),
    )
    .unwrap();
    assert_eq!(
        category::color(&look, FileCategory::Code),
        rune::Color::WHITE
    );
    assert_ne!(category::version(&look), before);
}

#[test]
fn the_rail_takes_the_full_sidebars_spacing_until_it_has_its_own() {
    use super::sidebar as slot;
    let mut look = Look::fallback(false);
    let plain = slot::rail_width(&look);
    let mut set = |name, x| {
        tokens::set(&mut look, name, Value::Length(x)).unwrap();
        look.clone()
    };
    set("sidebar.card.padding", 8.0);
    set("sidebar.row.padding", 6.0);
    let inherited = set("sidebar.row.radius", 14.0);
    assert_eq!(slot::rail_width(&inherited), plain + 2.0 * (3.0 + 6.0));
    assert_eq!(slot::rail_row_padding(&inherited), 6.0);
    assert_eq!(slot::rail_row_radius(&inherited), 14.0);

    set("sidebar.rail.padding", 2.0);
    let own = set("sidebar.rail.row_radius", 3.0);
    assert_eq!(slot::rail_padding(&own), 2.0);
    assert_eq!(slot::rail_row_radius(&own), 3.0);

    let narrow = set("sidebar.rail.width", slot::icon_box(&own) + 4.0);
    assert_eq!(slot::rail_row_padding(&narrow), 0.0, "the icon still fits");
}

#[test]
fn a_bar_line_keeps_the_frosted_minimum_until_it_has_its_own_colour() {
    let mut look = Look::fallback(false).with_params(&LookParams {
        transparency: TransparencyParams {
            enabled: true,
            frosted_glass: true,
            ..TransparencyParams::default()
        },
        ..LookParams::default()
    });
    let clear = Value::Color(rune::Color::TRANSPARENT);
    tokens::set(&mut look, "color.border_base", clear).unwrap();
    for name in [
        "header.card.border",
        "tabs.card.border",
        "footer.card.border",
        "pane.header.border",
    ] {
        let Ok(Value::Color(line)) = tokens::get(&look, name) else {
            panic!("{name}: a colour");
        };
        assert!(line.a > 0.0, "{name}: visible on glass");
        tokens::set(&mut look, name, clear).unwrap();
        assert_eq!(tokens::get(&look, name), Ok(clear), "{name}");
    }

    let mut look = Look::fallback(false);
    assert!(super::tabs::line(&look).is_some());
    let strip = Value::Color(rune::Color::srgb(0x334c66));
    tokens::set(&mut look, "tabs.strip.fill", strip).unwrap();
    assert_eq!(tokens::get(&look, "tabs.card.fill"), Ok(strip));
    tokens::set(&mut look, "tabs.card.radius", Value::Length(12.0)).unwrap();
    assert!(super::tabs::line(&look).is_none());
}
