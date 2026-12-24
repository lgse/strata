// SPDX-License-Identifier: MIT

use std::hash::{Hash, Hasher};
use std::rc::Rc;

use rune::{Align, Color, El, TextStyle, row, text};
use strata_kit::look::Look;
use strata_kit::slots::list as tokens;

use super::Shared;
use super::column::{CellColor, CellContent};
use super::resolve::Resolved;
use crate::collection::element::{ContentSlot, Region, RowCx, dim_hidden};
use crate::contract::Point;
use crate::row_size::RowSize;

/// The key of a row's cell in column `id`, under its row (`row-{entry}/cell-{id}`).
pub fn cell_key(id: &str) -> String {
    format!("cell-{id}")
}

/// What every row's cells draw with, worked out once per build rather than per row.
pub(super) struct Fonts {
    text: TextStyle,
    mono: TextStyle,
    base: Color,
    muted: Color,
    pad: f32,
    gap: f32,
    icon: f32,
}

impl Fonts {
    pub(super) fn of(look: &Look, icon: f32) -> Self {
        let kit = &look.kit;
        Self {
            text: kit.ty.ui_compact,
            mono: rune_kit::TableStyle::from_kit(kit).mono,
            base: kit.c.text_base,
            muted: kit.c.text_muted,
            pad: tokens::cell_pad(look),
            gap: tokens::NAME_GAP,
            icon,
        }
    }
}

pub(super) fn content<S: 'static>(
    shared: &Rc<Shared<S>>,
    resolved: &Rc<Resolved>,
    fonts: Fonts,
) -> ContentSlot<S> {
    let (version_shared, build_shared) = (shared.clone(), shared.clone());
    let (version_resolved, build_resolved) = (resolved.clone(), resolved.clone());
    let size_bits = [fonts.pad, fonts.icon].map(f32::to_bits);
    ContentSlot::new(
        move |s: &S, rcx: &RowCx<'_>| {
            let mut h = std::hash::DefaultHasher::new();
            version_resolved.fingerprint.hash(&mut h);
            size_bits.hash(&mut h);
            rune::text::font_epoch().hash(&mut h);
            if let Some(f) = &version_shared.cells_version {
                f(s, rcx).hash(&mut h);
            }
            h.finish()
        },
        move |s: &S, rcx: &RowCx<'_>, icon: El, label: El| {
            cells(&build_shared, &build_resolved, &fonts, s, rcx, icon, label)
        },
    )
}

impl Fonts {
    fn primary_tooltip<S>(
        &self,
        shared: &Shared<S>,
        width: f32,
        (s, rcx): (&S, &RowCx<'_>),
    ) -> Option<String> {
        let provide = shared.tooltip.as_ref()?;
        let shown_name = rcx.entry.shown_name();
        if !rcx.hover_live
            || rcx.state.renaming
            || rcx.state.marks.dragging
            || rcx.state.marks.peek_anchor
            || shown_name.is_empty()
        {
            return None;
        }
        let room = (width - tokens::NAME_PAD - self.icon - self.gap).max(0.0);
        let truncated = || rune::text::advance(shown_name, self.text) > room + 0.5;
        provide(s, rcx, &truncated)
            .filter(|tip| !tip.is_empty())
            .map(|tip| crate::tooltip::wrappable(&tip).into_owned())
    }
}

fn cells<S: 'static>(
    shared: &Shared<S>,
    resolved: &Resolved,
    fonts: &Fonts,
    s: &S,
    rcx: &RowCx<'_>,
    icon: El,
    label: El,
) -> El {
    let pad = fonts.pad;
    // The cells' widths add up to this row's, so none shrinks.
    let mut out = row().w(resolved.content).h_full().center_y();
    let mut parts = Some((icon, label));
    for p in &resolved.cols {
        let column = &shared.columns[p.def];
        let key = cell_key(column.id.as_str());
        let cell = match &column.cell {
            None => {
                let (icon, label) = parts.take().unwrap_or_else(|| (rune::el(), rune::el()));
                // No role and so no node of its own: the item is named by the entry already.
                let mut cell = row()
                    .key(key)
                    .role("none")
                    .label(rcx.entry.name)
                    .w(p.w)
                    .h_full()
                    .center_y()
                    .gap(fonts.gap)
                    .pl(tokens::NAME_PAD)
                    .child(icon)
                    .child(label);
                if let Some(tip) = fonts.primary_tooltip(shared, p.w, (s, rcx)) {
                    cell = cell.help(tip).help_delay(crate::tooltip::ENTRY_DELAY_SECS);
                }
                cell
            }
            Some(f) => {
                let cell = f(s, rcx);
                match cell.content {
                    CellContent::Text(t) => {
                        let color = resolve_cell_color(cell.color, cell.muted, rcx, fonts);
                        let font = if cell.mono { fonts.mono } else { fonts.text };
                        dim_hidden(
                            text(t)
                                .key(key)
                                .w(p.w)
                                .pl(pad)
                                .font(font)
                                .color(color)
                                .align(column.align)
                                .truncate(),
                            rcx,
                        )
                    }
                    // An element is cut at the cell's edge.
                    CellContent::El(e) => dim_hidden(
                        justify(
                            row()
                                .key(key)
                                .w(p.w)
                                .h_full()
                                .center_y()
                                .pl(pad)
                                .clip_soft(0.0),
                            column.align,
                        )
                        .child(*e),
                        rcx,
                    ),
                }
            }
        };
        out = out.child(cell);
    }
    out
}

pub(super) fn resolve_cell_color(
    color: Option<CellColor>,
    muted: bool,
    _rcx: &RowCx<'_>,
    fonts: &Fonts,
) -> Color {
    match color {
        Some(CellColor::Fixed(c) | CellColor::Semantic(c)) => c,
        None if muted => fonts.muted,
        None => fonts.base,
    }
}

fn justify(e: El, a: Align) -> El {
    match a {
        Align::Start => e,
        Align::Center => e.justify_center(),
        Align::End => e.justify_end(),
    }
}

/// The row a point is tested against.
pub(super) struct HitRow<'a> {
    pub look: &'a Look,
    pub size: RowSize,
    pub name: &'a str,
}

pub(super) fn region(resolved: &Resolved, hit: &HitRow<'_>, local: Point) -> Region {
    let x = local.x - resolved.lead;
    let Some(p) = resolved.column_at(x) else {
        return Region::Gutter;
    };
    if !p.primary {
        return Region::Gutter;
    }
    let RowSize {
        height,
        icon: icon_size,
    } = hit.size;
    let icon = icon_size + tokens::NAME_GAP;
    let at = x - p.x - tokens::NAME_PAD;
    if at < icon {
        return if at >= 0.0 && in_centered_band(local.y, height, icon_size) {
            Region::Content
        } else {
            Region::Gutter
        };
    }
    let font = hit.look.kit.ty.ui_compact;
    let (drawn, text_h) = rune::text::measure(hit.name, &[], font, None);
    let room = (p.w - tokens::NAME_PAD - icon).max(0.0);
    let label_h = text_h.max(font.line_height);
    if at < icon + drawn.min(room) && in_centered_band(local.y, height, label_h) {
        Region::Name
    } else {
        Region::Gutter
    }
}

fn in_centered_band(y: f32, container: f32, band: f32) -> bool {
    let margin = ((container - band) * 0.5).max(0.0);
    y >= margin && y < container - margin
}
