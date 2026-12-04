// SPDX-License-Identifier: MIT

//! Responsive breakpoints and dimensions for the Settings dialog.

use strata_desktop::settings::TextSize;

use crate::{App, shell};

pub(super) const DIALOG_WIDTH: f32 = 1250.0;
pub(super) const DIALOG_HEIGHT: f32 = 800.0;
const RAIL_CHROME: f32 = 75.0;
const RAIL_LABELS: f32 = 175.0;
const COMPACT_RAIL_WIDTH: f32 = 61.0;

pub(super) const COMPACT_NAV_BREAKPOINT: f32 = 900.0;
pub(super) const COMPACT_CONTENT_BREAKPOINT: f32 = DIALOG_WIDTH;
pub(super) const NARROW_CONTROLS_BREAKPOINT: f32 = 620.0;

const ACTIVATION_MATRIX_MIN: f32 = 620.0;
const ACTIVATION_MATRIX_SCALE_ALLOWANCE: f32 = 320.0;
const ACTIVATION_INLINE_OPTIONS_MIN: f32 = 350.0;
const ACTIVATION_CHROME: f32 = 330.0;
const COMPACT_ACTIVATION_CHROME: f32 = 100.0;

const ROW_PAD: f32 = 18.0;
const COMPACT_ROW_PAD: f32 = 10.0;
const DEPENDENT_ROW_PAD: f32 = 20.0;

const CONTENT_PAD_X: f32 = 48.0;
const CONTENT_PAD_Y: f32 = 24.0;
const CONTENT_BOTTOM_PAD: f32 = 40.0;
const COMPACT_CONTENT_PAD_X: f32 = 20.0;
const COMPACT_CONTENT_PAD_Y: f32 = 18.0;
const COMPACT_CONTENT_BOTTOM_PAD: f32 = 32.0;

/// Responsive layout decisions for the Settings dialog at the current window width and text scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ResponsiveLayout {
    pub(super) dialog_width: f32,
    pub(super) logical_width: f32,
    pub(super) scale: f32,
    pub(super) compact_nav: bool,
    pub(super) compact_content: bool,
    pub(super) narrow_controls: bool,
}

impl ResponsiveLayout {
    pub(super) fn for_app(app: &App) -> Self {
        let margin = app.look.space.xxl;
        let text_size = shell::preferences(app).text_size;
        let text_scale = shell::text_scale(app);
        let window_width = app.window_size().map(|(w, _)| w);
        Self::from_dimensions(window_width, margin, text_size, text_scale)
    }

    pub(super) fn from_dimensions(
        window_width: Option<i32>,
        margin: f32,
        text_size: TextSize,
        text_scale: f32,
    ) -> Self {
        let dialog_width = match window_width {
            Some(width) => ((width as f32) - margin * 2.0).clamp(1.0, DIALOG_WIDTH),
            None => DIALOG_WIDTH,
        };
        let text_size_px = u16::try_from(text_size.root_font_px()).unwrap_or(u16::MAX);
        let root_px = strata_kit::typography::root_px(
            text_size_px,
            crate::theme::sanitize_text_scale(text_scale),
        );
        let scale = strata_kit::typography::factor(root_px).max(0.1);
        let logical_width = dialog_width / scale;
        Self {
            dialog_width,
            logical_width,
            scale,
            compact_nav: logical_width < COMPACT_NAV_BREAKPOINT,
            compact_content: logical_width < COMPACT_CONTENT_BREAKPOINT,
            narrow_controls: logical_width < NARROW_CONTROLS_BREAKPOINT,
        }
    }

    /// GTK sized the rail to its labels, so it widens with the text.
    pub(super) fn rail_width(self) -> f32 {
        if self.compact_nav {
            COMPACT_RAIL_WIDTH
        } else {
            (RAIL_CHROME + RAIL_LABELS * self.scale).round()
        }
    }

    pub(super) const fn content_padding(self) -> (f32, f32, f32) {
        if self.compact_content {
            (
                COMPACT_CONTENT_PAD_X,
                COMPACT_CONTENT_PAD_Y,
                COMPACT_CONTENT_BOTTOM_PAD,
            )
        } else {
            (CONTENT_PAD_X, CONTENT_PAD_Y, CONTENT_BOTTOM_PAD)
        }
    }

    pub(super) const fn row_padding(self) -> f32 {
        if self.compact_content {
            COMPACT_ROW_PAD
        } else {
            ROW_PAD
        }
    }

    /// A dependent row starts 20 px in until the content reflows.
    pub(super) const fn row_start_padding(self, indented: bool) -> f32 {
        if indented && !self.compact_content {
            DEPENDENT_ROW_PAD
        } else {
            self.row_padding()
        }
    }

    fn activation_width(self) -> f32 {
        let chrome = if self.compact_nav {
            COMPACT_ACTIVATION_CHROME
        } else {
            ACTIVATION_CHROME
        };
        self.dialog_width - chrome
    }

    /// The click-activation matrix gives way to one stacked block per view.
    pub(super) fn activation_stacked(self) -> bool {
        let needed =
            ACTIVATION_MATRIX_MIN + (self.scale - 1.0).max(0.0) * ACTIVATION_MATRIX_SCALE_ALLOWANCE;
        self.activation_width() < needed
    }

    /// In the stacked block, each control drops below its own label.
    pub(super) fn activation_options_stacked(self) -> bool {
        self.activation_width() < ACTIVATION_INLINE_OPTIONS_MIN
    }

    pub(super) fn content_width(self) -> f32 {
        let (pad_x, _, _) = self.content_padding();
        (self.dialog_width - self.rail_width() - pad_x * 2.0).max(240.0)
    }
}

#[cfg(test)]
mod tests;
