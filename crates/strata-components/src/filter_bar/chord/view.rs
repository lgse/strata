// SPDX-License-Identifier: MIT

//! The chord's footer pill, and its panel of next keys above it.

use rune::{El, LiveRegion, col, row, text};
use rune_kit::{Keybind, Placement, popover};
use strata_kit::look::Look;

use super::state::{ChordOption, ChordState};

/// Matches Rune's anchored overlay viewport margin (`MARGIN = 8.0`).
const VIEWPORT_MARGIN: f32 = 8.0;
/// Raised popover horizontal border (1 px on each side).
const PANEL_BORDER_X: f32 = 2.0;
/// Minimum comfortable column width, in `ty.small` ems, before falling back to one column.
const MIN_COLUMN_EMS: f32 = 18.0;

/// The pill's key under `key`.
pub fn pill_key(key: &str) -> String {
    format!("{key}-pill")
}

/// The panel's key under `key`.
pub fn panel_key(key: &str) -> String {
    format!("{key}-panel")
}

/// Line `i`'s key under `key`.
pub fn option_key(key: &str, i: usize) -> String {
    format!("{key}-option-{i}")
}

pub fn pill<A: Clone>(look: &Look, key: &str, state: &ChordState<A>) -> Option<El> {
    let map = state.armed()?;
    Some(
        crate::footer::pill(look, &map.mark)
            .key(pill_key(key))
            .role("status")
            .label(map.mark.clone())
            .live_region(LiveRegion::Polite),
    )
}

/// A pane on the window's trailing edge that the chord's panel sits beside, not over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailingPane<'a> {
    pub key: &'a str,
    pub width: f32,
}

/// The room the chord's panel has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PanelRoom<'a> {
    /// The window's width, when known.
    pub viewport_width: Option<f32>,
    pub beside: Option<TrailingPane<'a>>,
}

impl PanelRoom<'_> {
    /// The width left for the panel, beside the trailing pane when there is one.
    fn width(&self) -> Option<f32> {
        let taken = self.beside.map_or(0.0, |pane| pane.width);
        self.viewport_width.map(|width| width - taken)
    }
}

struct PanelLayout {
    panel_max_w: Option<f32>,
    column_max_w: Option<f32>,
    column_count: usize,
}

fn panel_layout(look: &Look, option_count: usize, room_width: Option<f32>) -> PanelLayout {
    let panel_max_w = room_width
        .filter(|w| w.is_finite() && *w > 0.0)
        .map(|w| (w - 2.0 * VIEWPORT_MARGIN).max(1.0));
    let chrome_x = look.space.sm * 2.0 + PANEL_BORDER_X;
    let inner_max_w = panel_max_w.map(|w| (w - chrome_x).max(1.0));
    let min_two_col = 2.0 * MIN_COLUMN_EMS * look.kit.ty.small.size.max(1.0) + look.space.lg;
    let two_columns = option_count > 1 && inner_max_w.is_none_or(|w| w >= min_two_col);
    let column_count = if two_columns { 2 } else { 1 };
    let column_max_w = inner_max_w.map(|w| {
        if two_columns {
            ((w - look.space.lg) / 2.0).max(1.0)
        } else {
            w
        }
    });
    PanelLayout {
        panel_max_w,
        column_max_w,
        column_count,
    }
}

struct PanelCtx<'a> {
    look: &'a Look,
    key: &'a str,
    total: usize,
}

fn option_row<A>(ctx: &PanelCtx<'_>, i: usize, o: &ChordOption<A>) -> El {
    let k = &ctx.look.kit;
    row()
        .key(option_key(ctx.key, i))
        .role("listitem")
        .label(format!("{}: {}", o.keycap, o.label))
        .position_in_set(i + 1, ctx.total)
        .w_full()
        .shrink()
        .min_w(0.0)
        .gap(ctx.look.space.sm)
        .items_center()
        .child(
            Keybind::new(&[o.keycap.as_str()])
                .keep_case()
                .build(k)
                .a11y_hidden(),
        )
        .child(
            text(o.label.clone())
                .font(k.ty.small)
                .color(k.c.text_base)
                .truncate_middle()
                .a11y_hidden(),
        )
}

fn build_column<A>(
    ctx: &PanelCtx<'_>,
    chunk: &[ChordOption<A>],
    offset: usize,
    max_w: Option<f32>,
) -> El {
    let mut column = col().gap(ctx.look.space.xs).shrink().min_w(0.0);
    if let Some(max_w) = max_w {
        column = column.max_w(max_w);
    }
    for (j, option) in chunk.iter().enumerate() {
        column = column.child(option_row(ctx, offset + j, option));
    }
    column
}

pub fn panel<A: Clone>(look: &Look, key: &str, state: &ChordState<A>) -> Option<El> {
    panel_in(look, key, state, PanelRoom::default())
}

/// Builds the chord panel bounded to the width `room` leaves it when known, falling back to a
/// single column when two columns cannot fit comfortably and scrolling vertically if taller
/// than the room above the pill. It sits above the pill, or against the leading edge of the
/// trailing pane `room` names so that it does not cover it.
pub fn panel_in<A: Clone>(
    look: &Look,
    key: &str,
    state: &ChordState<A>,
    room: PanelRoom<'_>,
) -> Option<El> {
    let map = state.armed()?;
    let k = &look.kit;
    let n = map.options.len();
    let ctx = PanelCtx {
        look,
        key,
        total: n,
    };
    let layout = panel_layout(look, n, room.width());
    let rows = n.div_ceil(layout.column_count).max(1);
    let body = if layout.column_count == 1 {
        build_column(&ctx, &map.options, 0, layout.column_max_w).w_full()
    } else {
        let equal = layout.column_max_w.is_none();
        let mut columns = row()
            .gap(look.space.lg)
            .items_start()
            .w_full()
            .shrink()
            .min_w(0.0);
        if equal {
            columns = columns.equal_columns(2);
        }
        for (c, chunk) in map.options.chunks(rows).enumerate() {
            let mut column = build_column(&ctx, chunk, c * rows, layout.column_max_w);
            if equal {
                column = column.w_full();
            }
            columns = columns.child(column);
        }
        columns
    };
    let mut content = col()
        .key(panel_key(key))
        .role("list")
        .label(map.name.clone())
        .padding(look.space.sm)
        .min_w(0.0)
        .min_h(0.0)
        .preserve_focus_on_press(true)
        .focusable(false)
        .child(popover::fit_scroll(body).key(format!("{key}-scroll")));
    if let Some(max_w) = layout.panel_max_w {
        content = content.max_w(max_w);
    }
    let surface = strata_kit::transparency::raised_popover(look, content, k.radius.md);
    let pill = pill_key(key);
    let (anchor, placement) = match room.beside {
        Some(pane) => (pane.key, Placement::LeftEnd),
        None => (pill.as_str(), Placement::TopEnd),
    };
    Some(popover::anchored(
        k,
        surface,
        anchor,
        placement,
        look.space.xs,
    ))
}
