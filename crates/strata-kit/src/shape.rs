// SPDX-License-Identifier: MIT

use rune_kit::{ButtonMetrics, BySize, IconButtonMetrics, Kit, PopupRowMetrics, Radius};

use crate::look::{Families, Look};
use crate::transparency::{self, TransparencyParams};
use crate::{density, fonts, typography};

#[cfg(test)]
mod tests;

/// A whole-number setting's range: its ends, the step its control moves by, and its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Steps {
    pub min: u16,
    pub max: u16,
    pub step: u16,
    pub default: u16,
}

impl Steps {
    /// `value` moved into the range.
    pub fn clamp(&self, value: u16) -> u16 {
        value.clamp(self.min, self.max)
    }

    /// `value` moved `delta` steps, clamped to the range.
    pub fn stepped(&self, value: u16, delta: i32) -> u16 {
        let moved = i64::from(self.clamp(value)) + i64::from(delta) * i64::from(self.step);
        moved.clamp(i64::from(self.min), i64::from(self.max)) as u16
    }
}

/// Corner roundness in percent of [`BASE_RADIUS`]: 0 squares every corner, 200 doubles it.
pub const ROUNDNESS: Steps = Steps {
    min: 0,
    max: 200,
    step: 10,
    default: 60,
};

/// Strata's radii at 100 % roundness, by Kit step.
pub const BASE_RADIUS: Radius = Radius {
    xs: 3.0,
    sm: 5.0,
    md: 6.0,
    lg: 9.0,
    xl: 14.0,
};

/// The factor a roundness of `percent` puts on every radius: 1.0 is 100 %.
pub fn factor(percent: u16) -> f32 {
    f32::from(ROUNDNESS.clamp(percent)) / 100.0
}

/// The roundness that gives menus, at [`BASE_RADIUS`]'s `lg`, a corner radius of `px`.
pub fn percent_for_menu_radius(px: u32) -> u16 {
    let percent = f64::from(px) / f64::from(BASE_RADIUS.lg) * 100.0;
    percent.round().min(f64::from(ROUNDNESS.max)) as u16
}

/// `base` at roundness `factor`, rounded to 0.01 pt as Strata rounds its scaled radii.
pub fn scale_radius(base: f32, factor: f32) -> f32 {
    (base * factor * 100.0).round() / 100.0
}

fn scale_radii(base: Radius, factor: f32) -> Radius {
    Radius {
        xs: scale_radius(base.xs, factor),
        sm: scale_radius(base.sm, factor),
        md: scale_radius(base.md, factor),
        lg: scale_radius(base.lg, factor),
        xl: scale_radius(base.xl, factor),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LookParams {
    /// Corner roundness in percent ([`ROUNDNESS`]).
    pub roundness: u16,
    /// Frame density in px ([`density::FRAME`]): the extra inset of the window's bars.
    pub frame_density: u8,
    pub content_density: u8,
    /// The interface text size in px ([`typography::TEXT_SIZE`]).
    pub text_size: u16,
    pub text_scale: f32,
    /// The chosen interface family, or `None` for the app's own.
    pub font: Option<String>,
    /// The CSS weight of regular interface text ([`typography::REGULAR_WEIGHT`] by default).
    pub font_weight: u16,
    pub app_families: Families,
    /// Strata's "Element glow" setting: `glow.on`.
    pub element_glow: bool,
    pub animations: bool,
    /// Surface transparency and frosted glass parameters.
    pub transparency: TransparencyParams,
}

impl Default for LookParams {
    /// Strata's defaults, on the bundled JetBrains Mono ([`fonts::families`]).
    fn default() -> LookParams {
        LookParams {
            roundness: ROUNDNESS.default,
            frame_density: density::FRAME.compact,
            content_density: density::CONTENT.compact,
            text_size: typography::TEXT_SIZE.default,
            text_scale: 1.0,
            font: None,
            font_weight: typography::REGULAR_WEIGHT,
            app_families: fonts::families(),
            element_glow: true,
            animations: true,
            transparency: TransparencyParams::default(),
        }
    }
}

fn scaled_button_metrics(kit: &Kit, text_factor: f32) -> Option<BySize<ButtonMetrics>> {
    if (text_factor - 1.0).abs() < f32::EPSILON {
        return None;
    }
    let base = ButtonMetrics::kit(kit);
    // Horizontal padding scales modestly so buttons stay compact at large text sizes.
    let pad_factor = text_factor.clamp(0.75, 2.0);
    let scale = |m: ButtonMetrics| ButtonMetrics {
        height: (m.height * text_factor).round().max(1.0),
        padding_x: (m.padding_x * pad_factor).round().max(1.0),
        radius: m.radius,
        icon: (m.icon * text_factor).round().max(1.0),
    };
    let ui_line = typography::line_of(kit.ty.ui_medium);
    // Built-in Regular buttons only have 4 px of vertical breathing room at 13 px (24 vs 20 line);
    // ramp extra vertical padding smoothly above base text size so large text (24 px+) never crowds
    // button edges while keeping 13-14 px compact.
    let extra_vpad = ((text_factor - 1.0).max(0.0) * 6.0).floor().min(6.0);
    let mut regular = scale(base.regular);
    if text_factor > 1.0 {
        regular.height = (regular.height + extra_vpad).max(ui_line + 4.0);
    }
    Some(BySize {
        mini: scale(base.mini),
        small: scale(base.small),
        regular,
        large: scale(base.large),
        extra_large: scale(base.extra_large),
    })
}

fn scaled_icon_button_metrics(kit: &Kit, text_factor: f32) -> Option<BySize<IconButtonMetrics>> {
    if (text_factor - 1.0).abs() < f32::EPSILON {
        return None;
    }
    let base = IconButtonMetrics::kit(kit);
    let scale = |m: IconButtonMetrics| IconButtonMetrics {
        size: (m.size * text_factor).round().max(1.0),
        radius: m.radius,
        icon: (m.icon * text_factor).round().max(1.0),
    };
    Some(BySize {
        mini: scale(base.mini),
        small: scale(base.small),
        regular: scale(base.regular),
        large: scale(base.large),
        extra_large: scale(base.extra_large),
    })
}

fn scaled_popup_row_metrics(kit: &Kit, text_factor: f32) -> Option<PopupRowMetrics> {
    if (text_factor - 1.0).abs() < f32::EPSILON {
        return None;
    }
    let base = PopupRowMetrics::kit(kit);
    let line = typography::line_of(kit.ty.ui_compact);
    // Vertical breathing room matches the built-in 28 px row (16 px line + 12 px padding)
    // at base text size and caps padding growth so menus stay compact at 48 px.
    let pad = (12.0 * text_factor.clamp(0.75, 1.5)).round();
    Some(PopupRowMetrics {
        height: (line + pad).max(1.0),
        ..base
    })
}

pub(crate) fn sync_metric_radii(look: &mut Look) {
    let r = look.kit.radius;
    if let Some(button) = &mut look.kit.metrics.button {
        button.mini.radius = r.sm;
        button.small.radius = r.sm;
        button.regular.radius = r.md;
        button.large.radius = r.lg;
        button.extra_large.radius = r.xl;
    }
    if let Some(icon_button) = &mut look.kit.metrics.icon_button {
        icon_button.mini.radius = r.sm;
        icon_button.small.radius = r.sm;
        icon_button.regular.radius = r.md;
        icon_button.large.radius = r.md;
        icon_button.extra_large.radius = r.lg;
    }
    if let Some(popup_row) = &mut look.kit.metrics.popup_row {
        popup_row.radius = r.sm;
    }
}

impl Look {
    pub(crate) fn set_roundness(&mut self, factor: f32) {
        self.roundness = factor;
        self.kit.radius = scale_radii(BASE_RADIUS, factor);
        sync_metric_radii(self);
    }

    pub fn apply_params(&mut self, params: &LookParams) {
        let root = typography::root_px(params.text_size, params.text_scale);
        let text_factor = typography::factor(root);
        typography::apply(self, root, params);
        // Rows are sized from the scaled ramp and icons, so this follows the type step.
        density::apply(
            self,
            params.frame_density,
            params.content_density,
            text_factor,
        );
        self.set_roundness(factor(params.roundness));
        self.kit.metrics.button = scaled_button_metrics(&self.kit, text_factor);
        self.kit.metrics.icon_button = scaled_icon_button_metrics(&self.kit, text_factor);
        self.kit.metrics.popup_row = scaled_popup_row_metrics(&self.kit, text_factor);
        self.glow.on = params.element_glow;
        self.animations = params.animations;
        transparency::apply(self, params.transparency);
    }

    /// `self` with [`Look::apply_params`] applied.
    pub fn with_params(mut self, params: &LookParams) -> Look {
        self.apply_params(params);
        self
    }
}
