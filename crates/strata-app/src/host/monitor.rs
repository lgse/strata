// SPDX-License-Identifier: MIT

//! Logical monitor work-area resolution for chooser initial window sizing.
//!
//! Uses Rune's `WindowHandle::placement()` when available (X11, macOS, Windows),
//! `WindowHandle::display()` for per-window monitor affinity (including
//! multi-monitor Wayland `wl_output` / `zxdg_output_v1`), optional compositor
//! hints (Hyprland focused monitor queried off-thread for portal requests), and
//! `rune::displays()` (primary display or sole Wayland output).

use rune::{Display, WindowPlacement};

/// Resolves the logical monitor work area for a floating chooser from parent placement, parent
/// display, or connected displays.
pub(super) fn resolve_floating_monitor(
    placement: Option<&WindowPlacement>,
    display: Option<&Display>,
    displays: impl FnOnce() -> Vec<Display>,
) -> Option<(i32, i32)> {
    placement
        .and_then(placement_monitor_dimensions)
        .or_else(|| display.and_then(display_logical_work_area))
        .or_else(|| select_display_dimensions(&displays()))
}

/// Resolves the logical monitor work area for a portal chooser from a compositor hint or displays.
pub(super) fn resolve_portal_monitor(
    monitor_size_hint: Option<(i32, i32)>,
    displays: impl FnOnce() -> Vec<Display>,
) -> Option<(i32, i32)> {
    positive_dimensions(monitor_size_hint).or_else(|| select_display_dimensions(&displays()))
}

/// Extracts logical work-area dimensions from a live window's `WindowPlacement`.
pub(super) fn placement_monitor_dimensions(placement: &WindowPlacement) -> Option<(i32, i32)> {
    if !placement.scale.is_finite() || placement.scale <= 0.0 {
        return None;
    }
    placement
        .logical_work_area()
        .and_then(|(_, (width, height))| {
            rounded_positive_dimensions(f64::from(width), f64::from(height))
        })
        .or_else(|| {
            placement
                .display
                .and_then(|(_, size)| logical_size_from_physical(size, placement.scale))
        })
}

/// Selects the logical work area of the primary display, or the sole connected display.
///
/// Returns `None` when no display is reported or when multiple displays exist with none
/// marked `primary` (multi-monitor Wayland without per-window output affinity).
pub(super) fn select_display_dimensions(displays: &[Display]) -> Option<(i32, i32)> {
    let display = displays
        .iter()
        .find(|display| display.primary)
        .or_else(|| (displays.len() == 1).then(|| &displays[0]))?;
    display_logical_work_area(display)
}

fn display_logical_work_area(display: &Display) -> Option<(i32, i32)> {
    let (_, work_size) = display.work_area();
    logical_size_from_physical(work_size, display.scale)
        .or_else(|| logical_size_from_physical(display.size, display.scale))
}

pub(super) fn logical_size_from_physical(size: (u32, u32), scale: f64) -> Option<(i32, i32)> {
    if size.0 == 0 || size.1 == 0 || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    rounded_positive_dimensions(f64::from(size.0) / scale, f64::from(size.1) / scale)
}

fn rounded_positive_dimensions(width: f64, height: f64) -> Option<(i32, i32)> {
    if !width.is_finite() || !height.is_finite() {
        return None;
    }
    let width = width.round();
    let height = height.round();
    let max = f64::from(i32::MAX);
    if width < 1.0 || height < 1.0 || width > max || height > max {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "bounds checked in 1..=i32::MAX after rounding"
    )]
    Some((width as i32, height as i32))
}

fn positive_dimensions(size: Option<(i32, i32)>) -> Option<(i32, i32)> {
    size.filter(|(width, height)| *width > 0 && *height > 0)
}

#[cfg(test)]
mod tests;
