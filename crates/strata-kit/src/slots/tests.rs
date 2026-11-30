// SPDX-License-Identifier: MIT

use crate::look::Look;
use crate::tokens::{self, Value};

/// Each slot token that inherits from a core token, with that token.
const SEEDS: &[(&str, &str)] = &[
    ("collection.row.radius", "radius.md"),
    ("columns.header.height", "frame.bar"),
    ("list.row.height", "row.list"),
    ("sidebar.row.height", "row.sidebar"),
    ("tabs.tab.height", "frame.bar"),
];

fn length(look: &Look, name: &str) -> f32 {
    match tokens::get(look, name) {
        Ok(Value::Length(x)) => x,
        other => panic!("{name} read as {other:?}"),
    }
}

#[test]
fn an_unset_slot_token_follows_its_source() {
    for &(slot, source) in SEEDS {
        let mut look = Look::fallback(false);
        let before = length(&look, slot);
        let raised = length(&look, source) + 5.0;
        tokens::set(&mut look, source, Value::Length(raised)).expect("set");
        assert_eq!(length(&look, slot), before + 5.0, "{slot} follows {source}");
    }
}

#[test]
fn a_set_slot_token_stops_following_its_source() {
    for &(slot, source) in SEEDS {
        let mut look = Look::fallback(false);
        tokens::set(&mut look, slot, Value::Length(50.0)).expect("set");
        tokens::set(&mut look, source, Value::Length(10.0)).expect("set");
        assert_eq!(length(&look, slot), 50.0, "{slot} keeps its own value");
    }
}

#[test]
fn slot_token_names_are_the_slot_id_a_part_and_a_property() {
    for (id, slot) in super::TOKENS {
        for token in *slot {
            let segments: Vec<_> = token.name().split('.').collect();
            assert_eq!(segments.len(), 3, "{}", token.name());
            assert_eq!(segments[0], *id, "{} is in slot {id}", token.name());
        }
    }
}

#[test]
fn scroll_hover_width_token_toggles_optional_hover_thickness() {
    let mut look = Look::fallback(false);
    assert_eq!(super::scroll::hover_width(&look), None);
    assert_eq!(length(&look, "scroll.bar.hover_width"), 0.0);

    tokens::set(&mut look, "scroll.bar.hover_width", Value::Length(14.0)).expect("set");
    assert_eq!(super::scroll::hover_width(&look), Some(14.0));
    assert_eq!(length(&look, "scroll.bar.hover_width"), 14.0);

    tokens::set(&mut look, "scroll.bar.hover_width", Value::Length(0.0)).expect("clear");
    assert_eq!(super::scroll::hover_width(&look), None);
}

#[test]
fn sidebar_icon_box_and_rail_width_scale_with_text_size_and_respect_overrides() {
    use super::sidebar;
    use crate::shape::LookParams;

    let default = Look::fallback(false);
    assert_eq!(sidebar::icon_box(&default), sidebar::ICON_BOX);
    assert_eq!(sidebar::rail_width(&default), 32.0);

    let mut prev_rail = 0.0;
    for text_size in [8, 13, 25, 32, 38, 48] {
        let look = Look::fallback(false).with_params(&LookParams {
            text_size,
            ..LookParams::default()
        });
        let box_size = sidebar::icon_box(&look);
        let rail = sidebar::rail_width(&look);
        assert!(
            box_size >= look.icon_size.md && box_size <= sidebar::row_height(&look),
            "text_size={text_size}: icon_box={box_size} icon_md={} row_h={}",
            look.icon_size.md,
            sidebar::row_height(&look)
        );
        assert!(
            rail > prev_rail && rail >= box_size + 2.0 * (sidebar::ROW_INSET + look.space.xs),
            "text_size={text_size}: rail_width={rail} prev={prev_rail} box={box_size}"
        );
        prev_rail = rail;
    }

    // Lowering sidebar.row.height caps icon_box so glyphs never spill out of their row.
    let mut cramped = Look::fallback(false);
    tokens::set(&mut cramped, "sidebar.row.height", Value::Length(12.0)).expect("set");
    assert_eq!(sidebar::icon_box(&cramped), 12.0);
    assert_eq!(
        sidebar::rail_width(&cramped),
        12.0 + 2.0 * (sidebar::ROW_INSET + cramped.space.xs)
    );

    // An explicit sidebar.rail.width override stops following text_size changes.
    let mut overridden = Look::fallback(false);
    tokens::set(&mut overridden, "sidebar.rail.width", Value::Length(44.0)).expect("set");
    overridden.apply_params(&LookParams {
        text_size: 38,
        ..LookParams::default()
    });
    assert_eq!(sidebar::rail_width(&overridden), 44.0);
}
