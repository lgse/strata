// SPDX-License-Identifier: MIT

mod drawn;
mod scrollbar;
mod tooltip;

use strata_kit::look::Look;

use super::reveal::ColumnSpan;
use super::width::{STANDARD, dragged, drawn, sane};

#[test]
fn reveal_target_and_width_clamping() {
    let span = |left, right, trailing| ColumnSpan {
        left,
        right,
        trailing,
    };
    for (s, offset, page, max, expected) in [
        (span(600.0, 904.0, 0.0), 0.0, 900.0, 300.0, 4.0),
        (span(300.0, 600.0, 0.0), 303.0, 300.0, 600.0, 300.0),
        (span(300.0, 600.0, 0.0), 100.0, 900.0, 300.0, 100.0),
        (span(600.0, 1_000.0, 300.0), 0.0, 900.0, 400.0, 400.0),
        (span(600.0, 1_000.0, 900.0), 0.0, 900.0, 1_000.0, 600.0),
        (span(300.0, 1_400.0, 0.0), 400.0, 900.0, 500.0, 400.0),
        (span(300.0, 1_400.0, 0.0), 0.0, 900.0, 500.0, 300.0),
    ] {
        assert_eq!(s.reveal_target(offset, page, 0.0, max), expected);
    }

    assert_eq!(drawn(200.0, 1.0), STANDARD);
    assert_eq!(drawn(400.0, 1.5), 600.0);
    assert_eq!(dragged(300.0, -100.0, 1.0, None), STANDARD);
    assert_eq!(dragged(300.0, 150.0, 1.5, None), 400.0);
    assert_eq!(dragged(300.0, 900.0, 1.0, Some(700.0)), 700.0);
    assert_eq!(dragged(300.0, 900.0, 1.0, Some(100.0)), STANDARD);
    assert_eq!(sane(f32::NAN), None);
    assert_eq!(sane(-5.0), None);
    assert_eq!(sane(120.0), Some(STANDARD));
    assert_eq!(sane(1_729.0), Some(1_729.0));
}

#[test]
fn columns_fit_and_entrance_transitions() {
    use super::state::Entrance;
    use crate::preview_drawer::DrawerRules;

    let look = Look::fallback(false);
    let mut st = super::ColumnsState::new("t", crate::scroll::Autoscroll::new());
    let mut tx = rune::Tx::default();
    let source = crate::contract::ListSource::new(Vec::new());
    let open = super::Opening::new(&source, crate::collection::selection::Listing::Complete);
    for _ in 0..3 {
        st.push(open, super::Focus::Column, &look, &mut tx);
    }
    st.set_active(1, &look, &mut tx);
    let fit = super::fit::columns_fit(&st, &look, &DrawerRules::STRATA);
    assert_eq!(
        (
            fit.navigated,
            fit.keep_focused,
            fit.trailing,
            fit.standard_column
        ),
        (600.0, 300.0, 300.0, 300.0)
    );

    assert_eq!(st.columns[2].entrance, Entrance::Slide);
    let slot = st.columns[1].slot;
    st.swap_from(1, open, super::Focus::Column, &look, &mut tx);
    assert_eq!(
        (st.len(), st.columns[1].entrance, st.columns[1].slot),
        (2, Entrance::Fade, slot)
    );
    assert_ne!(st.column_key(1), Some("t-col-2".into()));

    // Extreme text_size where scaled STANDARD exceeds viewport cap narrows drawn width without
    // corrupting the saved base width, and zooming back restores the saved width.
    let large = Look::fallback(false).with_params(&strata_kit::look::LookParams {
        text_size: 48,
        ..Default::default()
    });
    let mut capped = super::ColumnsState::new("c", crate::scroll::Autoscroll::new());
    capped.push(open, super::Focus::Column, &large, &mut tx);
    capped.set_width_cap(Some(999.0));
    assert!(capped.narrow_to_cap(&large, &mut tx));
    let fit_large = super::fit::columns_fit(&capped, &large, &DrawerRules::STRATA);
    assert_eq!(
        (
            fit_large.navigated,
            fit_large.standard_column,
            capped.column(0).unwrap().width()
        ),
        (999.0, 999.0, STANDARD)
    );
    let _ = capped.tick_widths(&look, &mut tx);
    assert_eq!(
        super::fit::columns_fit(&capped, &look, &DrawerRules::STRATA).navigated,
        STANDARD
    );
}

#[test]
fn width_ratios_resize_columns_on_navigation_and_updates() {
    use super::width::{MIN_RATIO_WIDTH, for_column, ratio_at};

    // Single ratio scales every column; multiple ratios align right with 1x up the stack.
    assert_eq!(ratio_at(&[1.5], 0, 1), 1.5);
    assert_eq!(ratio_at(&[1.5], 0, 3), 1.5);
    assert_eq!(ratio_at(&[1.0, 2.0, 3.0], 0, 1), 3.0);
    assert_eq!(ratio_at(&[1.0, 2.0, 3.0], 0, 2), 2.0);
    assert_eq!(ratio_at(&[1.0, 2.0, 3.0], 1, 2), 3.0);
    assert_eq!(ratio_at(&[1.0, 2.0, 3.0], 0, 4), 1.0);
    assert_eq!(ratio_at(&[1.0, 2.0, 3.0], 1, 4), 1.0);
    assert_eq!(ratio_at(&[1.0, 2.0, 3.0], 2, 4), 2.0);
    assert_eq!(ratio_at(&[1.0, 2.0, 3.0], 3, 4), 3.0);
    assert_eq!(for_column(300.0, &[0.25, 1.0], 0, 2), MIN_RATIO_WIDTH);

    let look = Look::fallback(false);
    let mut st = super::ColumnsState::new("r", crate::scroll::Autoscroll::new());
    let mut tx = rune::Tx::default();
    let source = crate::contract::ListSource::new(Vec::new());
    let open = super::Opening::new(&source, crate::collection::selection::Listing::Complete);
    let widths = |st: &super::ColumnsState| -> Vec<f32> {
        (0..st.len())
            .map(|d| st.column(d).unwrap().width())
            .collect()
    };

    st.set_width_ratios_initial(&[0.5, 1.0, 2.0]);
    st.push(open, super::Focus::Column, &look, &mut tx);
    assert_eq!(widths(&st), vec![600.0]);
    st.push(open, super::Focus::Column, &look, &mut tx);
    assert_eq!(widths(&st), vec![300.0, 600.0]);
    st.push(open, super::Focus::Column, &look, &mut tx);
    assert_eq!(widths(&st), vec![150.0, 300.0, 600.0]);
    st.push(open, super::Focus::Column, &look, &mut tx);
    assert_eq!(widths(&st), vec![300.0, 150.0, 300.0, 600.0]);

    // Going back (truncate) resizes remaining columns so the new last column is widest.
    st.truncate(2, &look, &mut tx);
    assert_eq!(widths(&st), vec![300.0, 600.0]);

    // Swapping a sibling at an earlier depth truncates deeper columns and recalculates ratios.
    st.push(open, super::Focus::Column, &look, &mut tx);
    assert_eq!(widths(&st), vec![150.0, 300.0, 600.0]);
    st.swap_from(1, open, super::Focus::Column, &look, &mut tx);
    assert_eq!(widths(&st), vec![300.0, 600.0]);

    // Live single-value ratio scales every open column; resetting to 1 restores uniform base width.
    assert!(st.set_width_ratios(&[1.5], &look, &mut tx));
    assert_eq!(widths(&st), vec![450.0, 450.0]);
    assert!(st.set_width_ratios(&[1.0], &look, &mut tx));
    assert_eq!(widths(&st), vec![STANDARD, STANDARD]);
}
