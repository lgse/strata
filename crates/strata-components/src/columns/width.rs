// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_kit::look::Look;

/// One standard column, in base points: the narrowest a column draws, and the width new columns open at with nothing saved.
pub const STANDARD: f32 = 300.0;

/// Safety minimum width, in base points, when custom column width ratios are active.
pub const MIN_RATIO_WIDTH: f32 = 120.0;

/// How far a column's resize edge reaches either side of the line between columns.
pub const EDGE_REACH: f32 = 6.0;

/// How long the pointer rests on an edge before the "Column width" caption shows.
pub const CAPTION_DELAY: Duration = Duration::from_millis(400);

/// Two presses on one column edge within this many seconds of the host's clock fit the column to its content.
pub const AUTOFIT_WITHIN: f64 = 0.4;

/// A resize of column `depth`'s edge in progress, in base points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Resize {
    pub depth: usize,
    /// The width at the press, put back if the drag is cancelled.
    pub start: f32,
    /// The width now.
    pub live: f32,
    /// The strip's scroll offset at the press: keeping it keeps the edge under the pointer.
    pub scroll: f32,
}

/// The factor widths are drawn at: the text size over the base.
pub fn scale(look: &Look) -> f32 {
    crate::list_table::text_scale(look)
}

/// Whether `ratios` is the default uniform `1` multiplier.
pub fn is_default_ratios(ratios: &[f32]) -> bool {
    ratios.is_empty() || (ratios.len() == 1 && (ratios[0] - 1.0).abs() <= f32::EPSILON)
}

/// Width multiplier for column `depth` out of `len` open columns.
///
/// A single value scales every column. Multiple values align from the right end of
/// the stack; any columns further up the stack use `1.0`.
pub fn ratio_at(ratios: &[f32], depth: usize, len: usize) -> f32 {
    match ratios {
        [] => 1.0,
        [single] => *single,
        many => {
            let from_end = len.saturating_sub(1).saturating_sub(depth);
            if from_end < many.len() {
                many[many.len() - 1 - from_end]
            } else {
                1.0
            }
        }
    }
}

/// Target base width for column `depth` out of `len` open columns given `base` and `ratios`.
pub fn for_column(base: f32, ratios: &[f32], depth: usize, len: usize) -> f32 {
    let floor = if is_default_ratios(ratios) {
        STANDARD
    } else {
        MIN_RATIO_WIDTH
    };
    (base * ratio_at(ratios, depth, len)).max(floor)
}

/// A width from a saved or hand-edited value, in base points.
pub fn sane(base: f32) -> Option<f32> {
    (base.is_finite() && base > 0.0).then(|| base.max(STANDARD))
}

/// The width `base` draws at, at `scale`: never below one standard column.
pub fn drawn(base: f32, scale: f32) -> f32 {
    drawn_with_floor(base, STANDARD, scale)
}

/// The width `base` draws at, at `scale`: never below `floor` base points.
pub fn drawn_with_floor(base: f32, floor: f32, scale: f32) -> f32 {
    base.max(floor) * scale
}

/// Lower and upper width constraints for a drag or autofit: `floor` in base points, `cap` in drawn points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Minimum column width in base points.
    pub floor: f32,
    /// Optional maximum column width in drawn points.
    pub cap: Option<f32>,
}

/// The width a drag of `travel` points from `start` (base points) gives, at `scale`, under the area's `cap` (points).
pub fn dragged(start: f32, travel: f32, scale: f32, cap: Option<f32>) -> f32 {
    dragged_bounded(
        start,
        travel,
        scale,
        Bounds {
            floor: STANDARD,
            cap,
        },
    )
}

/// The width a drag of `travel` points from `start` (base points) gives, at `scale`,
/// clamped to `bounds`.
pub fn dragged_bounded(start: f32, travel: f32, scale: f32, bounds: Bounds) -> f32 {
    let w = start + travel / scale;
    let w = match bounds.cap {
        Some(cap) => w.min((cap / scale).max(bounds.floor)),
        None => w,
    };
    w.max(bounds.floor)
}

/// The width, in base points, that content `drawn` points wide fits in at `scale`, under the area's `cap` (points).
pub fn fitted(drawn: f32, scale: f32, cap: Option<f32>) -> f32 {
    fitted_bounded(
        drawn,
        scale,
        Bounds {
            floor: STANDARD,
            cap,
        },
    )
}

/// The width, in base points, that content `drawn` points wide fits in at `scale`,
/// clamped to `bounds`.
pub fn fitted_bounded(drawn: f32, scale: f32, bounds: Bounds) -> f32 {
    dragged_bounded(0.0, drawn.ceil(), scale, bounds)
}
