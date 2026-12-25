// SPDX-License-Identifier: MIT

use strata_kit::look::Look;

use super::state::ColumnsState;
use super::view::ColumnsParts;
use super::width;
use crate::preview_drawer::{ColumnsFit, DrawerRules};

pub(super) fn columns_fit(st: &ColumnsState, look: &Look, rules: &DrawerRules) -> ColumnsFit {
    let spans = st.spans(look);
    let standard = st.drawn_floor(width::scale(look));
    let Some(&(left, right)) = spans.get(st.active.min(spans.len().saturating_sub(1))) else {
        return ColumnsFit::new(rules, 0.0, 0.0).standard_column(standard);
    };
    let total = spans.last().map_or(0.0, |s| s.1);
    let active = right - left;
    ColumnsFit::new(rules, right, active)
        .keep_focused_standard(active.min(standard))
        .trailing(total - right)
        .standard_column(standard)
}

/// The width that fits column `depth`'s title and its names on screen, after icons `icon` points wide.
pub(super) fn content_width(p: &ColumnsParts<'_>, depth: usize, icon: f32) -> f32 {
    use strata_kit::slots::{collection, columns as tokens};
    let (sources, st, look) = (p.sources, p.state, p.look);
    let measure = |t: &str, font| rune::text::measure(t, &[], font, None).0;
    let Some(column) = st.columns.get(depth) else {
        return 0.0;
    };
    if depth >= sources.len() {
        return 0.0;
    }
    // The header's padding either side of its title; its line is a bottom border.
    let title = tokens::header_inset(look)
        + measure(sources.title(depth), tokens::header_title_font(look))
        + look.space.xs;
    let trailing = crate::collection::element::row_trailing_inset(
        look,
        Some(crate::scroll::BarLook::column(look)),
        column.collection.vertical_bar_shown(),
    );
    let row_chrome =
        collection::row_inset(look) + trailing + 2.0 * look.space.xs + icon + look.space.sm;
    let source = sources.source(depth);
    let rows = column.collection.visible_range();
    let names = (rows.start..rows.end.min(source.len()))
        .map(|i| row_chrome + measure(source.entry(i).shown_name(), look.kit.ty.ui_compact));
    names.fold(title, f32::max)
}
