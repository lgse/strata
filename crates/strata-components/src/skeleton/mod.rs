// SPDX-License-Identifier: MIT

//! View-shaped, inert loading skeletons for Columns, Icons, and List views.

#![warn(missing_docs)]

#[cfg(test)]
mod tests;

use rune::{Align, Color, Cycle, El, LiveRegion, col, el, row};
use strata_kit::{
    look::Look,
    slots::{collection as collection_tokens, icons as icons_tokens, list as list_tokens},
};

use crate::{icons_grid::TileMetrics, list_table::ResolvedColumn};

/// Default number of placeholder rows rendered in Columns and List loading skeletons.
pub const ROW_COUNT: usize = 18;

/// Maximum placeholder bar width for the primary Name column in List view.
pub const LIST_NAME_MAX_WIDTH: f32 = 92.0;

const NAME_WIDTHS: [f32; 6] = [96.0, 72.0, 112.0, 84.0, 104.0, 64.0];
const BAR_RADIUS_BASE: f32 = 4.0;
const ROW_GAP_Y: f32 = 1.0;
const SIZE_BAR_WIDTH: f32 = 24.0;
const SIZE_BAR_HEIGHT: f32 = 8.0;
const DEFAULT_ICONS_COLUMNS: usize = 4;
const DEFAULT_ICONS_ROWS: usize = 5;
const MAX_ICONS_ROWS: usize = 12;

const PULSE_STOPS: &[(f32, f32)] = &[(0.0, 0.55), (0.5, 1.0), (1.0, 0.55)];
const PULSE: Cycle = Cycle {
    period: 1.6,
    phase: 0.0,
    stops: PULSE_STOPS,
    still: 1.0,
    fps: 24.0,
};

/// Deterministic placeholder name bar width in points for entry position `index`.
pub fn name_width(index: usize) -> f32 {
    NAME_WIDTHS[index % NAME_WIDTHS.len()]
}

fn bar_fill(look: &Look) -> Color {
    let muted = look.kit.c.text_muted;
    look.kit.alpha(muted, muted.a * 0.22)
}

fn bar_height(look: &Look) -> f32 {
    (look.kit.ty.ui_compact.size * 0.78)
        .round()
        .clamp(8.0, 14.0)
}

fn block(width: f32, height: f32, radius: f32, fill: Color) -> El {
    el().w(width.max(0.0))
        .h(height.max(0.0))
        .radius(radius)
        .fill(fill)
}

fn shell(key: &str, label: &str, look: &Look, body: El) -> El {
    let mut visual = col()
        .key(format!("{key}-body"))
        .w_full()
        .h_full()
        .clip_soft(0.0)
        .a11y_hidden()
        .child(body);
    if look.animations {
        visual = visual.cycle(PULSE);
    }
    let mut root = col()
        .key(key.to_owned())
        .w_full()
        .h_full()
        .clip_soft(0.0)
        .inert()
        .child(visual);
    if !label.is_empty() {
        root = root
            .role("status")
            .label(label.to_owned())
            .live_region(LiveRegion::Polite);
    }
    root
}

/// Loading skeleton shaped like a Miller Columns listing.
#[derive(Clone, Copy, Debug)]
pub struct ColumnsSkeleton<'a> {
    key: &'a str,
    label: &'a str,
    rows: usize,
    show_sizes: bool,
    row_height: Option<f32>,
    icon_size: Option<f32>,
}

impl<'a> ColumnsSkeleton<'a> {
    /// A Columns skeleton keyed `key`, showing [`ROW_COUNT`] placeholder rows with trailing size bars.
    pub fn new(key: &'a str) -> Self {
        Self {
            key,
            label: "",
            rows: ROW_COUNT,
            show_sizes: true,
            row_height: None,
            icon_size: None,
        }
    }

    /// The localized accessible status label (e.g. `"Loading"`).
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = label;
        self
    }

    /// Overrides the number of placeholder rows.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    /// Whether rows include a trailing size placeholder bar (Strata's "Show sizes in Columns view").
    pub fn show_sizes(mut self, show: bool) -> Self {
        self.show_sizes = show;
        self
    }

    /// Overrides each placeholder row's height in points, its 1-point gaps included: `row.columns` by default.
    pub fn row_height(mut self, height: f32) -> Self {
        self.row_height = Some(height);
        self
    }

    /// Overrides the placeholder icon's side in points: `icon_size.md` by default.
    pub fn icon_size(mut self, points: f32) -> Self {
        self.icon_size = Some(points);
        self
    }

    /// Builds the inert Columns loading skeleton element for `look`.
    pub fn build(self, look: &Look) -> El {
        let fill = bar_fill(look);
        let radius = look.round(BAR_RADIUS_BASE);
        let text_h = bar_height(look);
        let inset = collection_tokens::row_inset(look);
        let icon_side = self.icon_size.unwrap_or(look.icon_size.md);
        let row_h = self.row_height.unwrap_or(look.row.columns);
        let mut rows = col().w_full();
        for index in 0..self.rows {
            let mut inner = row()
                .w_full()
                .h_full()
                .px(look.space.xs)
                .gap(look.space.sm)
                .center_y()
                .clip_soft(0.0)
                .child(block(icon_side, icon_side, radius, fill))
                .child(
                    block(name_width(index), text_h, radius, fill)
                        .shrink()
                        .min_w(0.0),
                );
            if self.show_sizes {
                inner = inner.child(el().grow(1.0).min_w(0.0)).child(
                    block(SIZE_BAR_WIDTH, SIZE_BAR_HEIGHT, radius, fill)
                        .key(format!("{}-size-{index}", self.key)),
                );
            }
            let item = row()
                .key(format!("{}-row-{index}", self.key))
                .w_full()
                .h(row_h)
                .px(inset)
                .py(ROW_GAP_Y)
                .child(inner);
            rows = rows.child(item);
        }
        shell(self.key, self.label, look, rows)
    }
}

/// Loading skeleton shaped like an Icons tile grid.
#[derive(Clone, Copy, Debug)]
pub struct IconsSkeleton<'a> {
    key: &'a str,
    label: &'a str,
    tile_size: f32,
    viewport: (f32, f32),
}

impl<'a> IconsSkeleton<'a> {
    /// An Icons grid skeleton keyed `key` sized for `tile_size`.
    pub fn new(key: &'a str, tile_size: f32) -> Self {
        Self {
            key,
            label: "",
            tile_size,
            viewport: (0.0, 0.0),
        }
    }

    /// The localized accessible status label (e.g. `"Loading"`).
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = label;
        self
    }

    /// The viewport dimensions in points, used to match the real grid's column count and fill the visible area.
    pub fn viewport(mut self, width: f32, height: f32) -> Self {
        self.viewport = (width, height);
        self
    }

    /// Builds the inert Icons loading skeleton element for `look`.
    pub fn build(self, look: &Look) -> El {
        let m = TileMetrics::new(look, self.tile_size, 2, true);
        let (vp_w, vp_h) = self.viewport;
        let per = if vp_w > 0.0 {
            m.per_line(vp_w)
        } else {
            DEFAULT_ICONS_COLUMNS
        };
        let cell_w = if vp_w > 0.0 {
            m.cell_width(vp_w, per)
        } else {
            m.min_cell
        };
        let rows_count = if vp_h > 0.0 && m.height > 0.0 {
            ((vp_h / m.height).ceil() as usize).clamp(1, MAX_ICONS_ROWS)
        } else {
            DEFAULT_ICONS_ROWS
        };
        let caption_w = m.caption_width(cell_w);
        let fill = bar_fill(look);
        let frame_radius = icons_tokens::frame_radius(look);
        let label_radius = look.round(BAR_RADIUS_BASE);
        let text_h = bar_height(look);

        let mut lines = col().w_full();
        for r in 0..rows_count {
            let mut line = row()
                .key(format!("{}-line-{r}", self.key))
                .w_full()
                .h(m.height)
                .px(m.grid_pad);
            for c in 0..per {
                let index = r * per + c;
                let label_w = name_width(index).min(caption_w).max(8.0);
                let tile = col()
                    .key(format!("{}-tile-{index}", self.key))
                    .w(0.0)
                    .grow(1.0)
                    .h_full()
                    .items_center()
                    .child(
                        block(m.slot, m.slot, frame_radius, fill)
                            .key(format!("{}-icon-{index}", self.key))
                            .mt(m.margin + m.card_y + m.frame_pad),
                    )
                    .child(
                        block(label_w, text_h, label_radius, fill)
                            .key(format!("{}-label-{index}", self.key))
                            .mt(m.frame_pad + m.caption_gap),
                    );
                line = line.child(tile);
            }
            lines = lines.child(line);
        }
        shell(self.key, self.label, look, lines)
    }
}

/// One visible column in a [`ListSkeleton`].
#[derive(Clone, Debug, PartialEq)]
pub struct ListSkeletonColumn {
    /// Column identifier (matches [`crate::list_table::ColumnId::as_str`]).
    pub id: String,
    /// Resolved column width in points.
    pub width: f32,
    /// Whether this is the primary (icon + name) column.
    pub primary: bool,
    /// Horizontal alignment for non-primary cells.
    pub align: Align,
    /// Placeholder bar width in points (or maximum bar width for the primary column).
    pub bar_width: f32,
}

impl ListSkeletonColumn {
    /// Builds a skeleton column from a resolved [`ResolvedColumn`] and placeholder bar width.
    pub fn from_resolved(column: &ResolvedColumn, bar_width: f32) -> Self {
        Self {
            id: column.id.as_str().to_owned(),
            width: column.width,
            primary: column.primary,
            align: column.align,
            bar_width,
        }
    }
}

/// Loading skeleton shaped like a List view table, following visible column order and widths.
#[derive(Clone, Copy, Debug)]
pub struct ListSkeleton<'a> {
    key: &'a str,
    label: &'a str,
    columns: &'a [ListSkeletonColumn],
    rows: usize,
    row_height: Option<f32>,
    icon_size: Option<f32>,
}

impl<'a> ListSkeleton<'a> {
    /// A List skeleton keyed `key`, laying out `columns` in display order for [`ROW_COUNT`] rows.
    pub fn new(key: &'a str, columns: &'a [ListSkeletonColumn]) -> Self {
        Self {
            key,
            label: "",
            columns,
            rows: ROW_COUNT,
            row_height: None,
            icon_size: None,
        }
    }

    /// The localized accessible status label (e.g. `"Loading"`).
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = label;
        self
    }

    /// Overrides the number of placeholder rows.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    /// Overrides each placeholder row's height in points, its 1-point gaps included: `list::row_height` by default.
    pub fn row_height(mut self, height: f32) -> Self {
        self.row_height = Some(height);
        self
    }

    /// Overrides the placeholder icon's side in points: `icon_size.md` by default.
    pub fn icon_size(mut self, points: f32) -> Self {
        self.icon_size = Some(points);
        self
    }

    /// Builds the inert List loading skeleton element for `look`.
    pub fn build(self, look: &Look) -> El {
        let fill = bar_fill(look);
        let radius = look.round(BAR_RADIUS_BASE);
        let text_h = bar_height(look);
        let row_h = self
            .row_height
            .unwrap_or_else(|| list_tokens::row_height(look));
        let icon_side = self.icon_size.unwrap_or(look.icon_size.md);
        let inset = collection_tokens::row_inset(look);
        let pad = list_tokens::cell_pad(look);
        let content_w: f32 = self.columns.iter().map(|c| c.width).sum();

        let mut rows = col().w_full();
        for index in 0..self.rows {
            let mut cells = row().w(content_w).h_full().center_y();
            for column in self.columns {
                let cell_key = format!("{}-row-{index}-cell-{}", self.key, column.id);
                let cell = list_cell(
                    column,
                    index,
                    &cell_key,
                    ListCellStyle {
                        look,
                        icon_side,
                        pad,
                        text_h,
                        radius,
                        fill,
                    },
                );
                cells = cells.child(cell);
            }
            let inner = row()
                .w_full()
                .h_full()
                .px(look.space.xs)
                .center_y()
                .child(cells);
            let item = row()
                .key(format!("{}-row-{index}", self.key))
                .w_full()
                .h(row_h)
                .px(inset)
                .py(ROW_GAP_Y)
                .child(inner);
            rows = rows.child(item);
        }
        shell(self.key, self.label, look, rows)
    }
}

struct ListCellStyle<'a> {
    look: &'a Look,
    icon_side: f32,
    pad: f32,
    text_h: f32,
    radius: f32,
    fill: Color,
}

fn list_cell(column: &ListSkeletonColumn, index: usize, key: &str, style: ListCellStyle<'_>) -> El {
    let icon_side = style.icon_side;
    let gap = style.look.space.sm;
    if column.primary {
        let max_bar = (column.width - icon_side - gap - style.pad).max(0.0);
        let cap = if column.bar_width > 0.0 {
            column.bar_width
        } else {
            LIST_NAME_MAX_WIDTH
        };
        let bar_w = name_width(index).min(cap).min(max_bar);
        let mut cell = row()
            .key(key.to_owned())
            .w(column.width)
            .h_full()
            .center_y()
            .gap(gap)
            .pr(style.pad)
            .clip_soft(0.0)
            .child(block(icon_side, icon_side, style.radius, style.fill));
        if bar_w > 0.0 {
            cell = cell.child(block(bar_w, style.text_h, style.radius, style.fill));
        }
        return cell;
    }
    let max_bar = (column.width - 2.0 * style.pad).max(0.0);
    let bar_w = column.bar_width.min(max_bar);
    let mut cell = justify(
        row()
            .key(key.to_owned())
            .w(column.width)
            .h_full()
            .center_y()
            .px(style.pad)
            .clip_soft(0.0),
        column.align,
    );
    if bar_w > 0.0 {
        cell = cell.child(block(bar_w, style.text_h, style.radius, style.fill));
    }
    cell
}

fn justify(e: El, align: Align) -> El {
    match align {
        Align::Start => e,
        Align::Center => e.justify_center(),
        Align::End => e.justify_end(),
    }
}
