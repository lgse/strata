// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use rune::{Color, El, Family, Icon, SurfaceFit, TextStyle};
use strata_kit::icons::{IconName, catppuccin, lucide};
use strata_kit::look::Look;
use strata_plugin_ir::{
    Align as NodeAlign, BadgeTone, EdgeInsets, FontWeight, ImageFit, Justify, NodeStyle,
};

const MAX_INTERNED_FAMILIES: usize = 64;

/// Resolves a semantic [`Look`] color token or CSS-style hex / `rgb()` / `rgba()` color string.
///
/// Semantic tokens follow live theme, Omarchy, and transparency changes automatically; hex and
/// `rgb()`/`rgba()` strings are supported for plugin data-visualization elements such as canvas
/// primitives.
#[must_use]
pub fn resolve_color(token: &str, look: &Look) -> Option<Color> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('#') {
        return parse_hex_color(trimmed);
    }
    resolve_semantic_token(trimmed, look).or_else(|| parse_rgb_function(trimmed))
}

fn resolve_semantic_token(token: &str, look: &Look) -> Option<Color> {
    let kit = &look.kit;
    let c = &kit.c;
    match token.to_ascii_lowercase().as_str() {
        "text_base" | "text.base" | "text" | "fg" => Some(c.text_base),
        "text_strong" | "text.strong" => Some(c.text_strong),
        "text_muted" | "text.muted" | "muted" => Some(c.text_muted),
        "text_faint" | "text.faint" | "faint" | "subtle" => Some(c.text_faint),
        "text_accent" | "text.accent" | "accent_fg" | "accent.fg" => Some(c.text_accent),
        "text_inverse" | "text.inverse" | "inverse" => Some(c.text_inverse),
        "accent" | "bg_accent" => Some(c.bg_accent),
        "accent_bg" | "accent.bg" => Some(kit.alpha(c.bg_accent, 0.18)),
        "bg_base" | "bg" => Some(c.bg_base),
        "bg_deep" | "surface_deep" => Some(c.bg_deep),
        "surface" => Some(c.layer_01),
        "surface_muted" | "surface_raised" | "surface.raised" => Some(look.fill.muted),
        "surface_highlight" | "highlight" => Some(look.fill.highlight),
        "border" | "border_base" => Some(c.border_base),
        "border_muted" | "border.muted" => Some(c.border_muted),
        "border_strong" | "border.strong" => Some(c.border_strong),
        "border_focus" | "focus" => Some(c.border_focus),
        "hover" => Some(c.hover),
        "pressed" => Some(c.pressed),
        "danger" | "error" => Some(c.danger.fg),
        "danger_bg" | "danger.bg" => Some(c.danger.bg),
        "danger_border" => Some(c.danger.border),
        "success" => Some(c.success.fg),
        "success_bg" | "success.bg" => Some(c.success.bg),
        "success_border" => Some(c.success.border),
        "warning" => Some(c.warning.fg),
        "warning_bg" | "warning.bg" => Some(c.warning.bg),
        "warning_border" => Some(c.warning.border),
        "info" => Some(c.info.fg),
        "info_bg" | "info.bg" => Some(c.info.bg),
        "info_border" => Some(c.info.border),
        "transparent" | "none" => Some(Color::TRANSPARENT),
        "white" => Some(c.white),
        "black" => Some(c.black),
        _ => None,
    }
}

fn parse_hex_color(raw: &str) -> Option<Color> {
    let hex = raw.strip_prefix('#')?;
    let bytes = match hex.len() {
        3 => {
            let r = parse_hex_nibble(hex.as_bytes()[0])?;
            let g = parse_hex_nibble(hex.as_bytes()[1])?;
            let b = parse_hex_nibble(hex.as_bytes()[2])?;
            [r * 17, g * 17, b * 17, 255]
        }
        4 => {
            let r = parse_hex_nibble(hex.as_bytes()[0])?;
            let g = parse_hex_nibble(hex.as_bytes()[1])?;
            let b = parse_hex_nibble(hex.as_bytes()[2])?;
            let a = parse_hex_nibble(hex.as_bytes()[3])?;
            [r * 17, g * 17, b * 17, a * 17]
        }
        6 => [
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
            255,
        ],
        8 => [
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
            u8::from_str_radix(&hex[6..8], 16).ok()?,
        ],
        _ => return None,
    };
    Some(Color {
        r: f32::from(bytes[0]) / 255.0,
        g: f32::from(bytes[1]) / 255.0,
        b: f32::from(bytes[2]) / 255.0,
        a: f32::from(bytes[3]) / 255.0,
    })
}

fn parse_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_rgb_function(raw: &str) -> Option<Color> {
    let lower = raw.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split(',')
        .map(|s| s.trim().parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [r, g, b] => Some(Color {
            r: (r / 255.0).clamp(0.0, 1.0),
            g: (g / 255.0).clamp(0.0, 1.0),
            b: (b / 255.0).clamp(0.0, 1.0),
            a: 1.0,
        }),
        [r, g, b, a] => Some(Color {
            r: (r / 255.0).clamp(0.0, 1.0),
            g: (g / 255.0).clamp(0.0, 1.0),
            b: (b / 255.0).clamp(0.0, 1.0),
            a: a.clamp(0.0, 1.0),
        }),
        _ => None,
    }
}

/// Resolves a named vector icon from `strata_kit::icons` (active `Look`, Lucide, or Catppuccin).
#[must_use]
pub fn resolve_named_icon(name: &str, look: &Look) -> Option<&'static Icon> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("catppuccin:") {
        return (catppuccin::SET.named)(rest)
            .or_else(|| find_icon_by_id(catppuccin::SET.icon, rest));
    }
    if let Some(rest) = trimmed.strip_prefix("lucide:") {
        return (lucide::SET.named)(rest).or_else(|| find_icon_by_id(lucide::SET.icon, rest));
    }
    look.icon_named(trimmed)
        .or_else(|| (lucide::SET.named)(trimmed))
        .or_else(|| (catppuccin::SET.named)(trimmed))
        .or_else(|| find_icon_by_id(look.icons.icon, trimmed))
}

fn find_icon_by_id(lookup: fn(IconName) -> &'static Icon, query: &str) -> Option<&'static Icon> {
    let normalized = query.trim().to_ascii_lowercase().replace('-', "_");
    IconName::ALL
        .iter()
        .copied()
        .find(|candidate| candidate.id().eq_ignore_ascii_case(&normalized))
        .map(lookup)
}

/// Semantic `(fill, border, text_color)` triple for a [`BadgeTone`].
#[must_use]
pub fn badge_colors(tone: BadgeTone, look: &Look) -> (Color, Color, Color) {
    let kit = &look.kit;
    let c = &kit.c;
    match tone {
        BadgeTone::Default => (look.fill.muted, c.border_base, c.text_base),
        BadgeTone::Muted => (c.layer_01, c.border_muted, c.text_muted),
        BadgeTone::Accent => (
            kit.alpha(c.bg_accent, 0.16),
            kit.alpha(c.bg_accent, 0.42),
            c.text_accent,
        ),
        BadgeTone::Success => (c.success.bg, c.success.border, c.success.fg),
        BadgeTone::Warning => (c.warning.bg, c.warning.border, c.warning.fg),
        BadgeTone::Danger => (c.danger.bg, c.danger.border, c.danger.fg),
    }
}

/// Resolves a font family name into a Rune [`Family`] with bounded string interning.
#[must_use]
pub fn resolve_font_family(name: &str) -> Family {
    match name.trim() {
        "" | "sans" | "system" | "default" => Family::Sans,
        "mono" | "monospace" => Family::Mono,
        "system-mono" => Family::SystemMono,
        other => intern_font_family(other),
    }
}

fn intern_font_family(name: &str) -> Family {
    static INTERNED: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let map = INTERNED.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(&static_name) = guard.get(name) {
        return Family::Named(static_name);
    }
    if guard.len() >= MAX_INTERNED_FAMILIES {
        return Family::Sans;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    guard.insert(name.to_owned(), leaked);
    Family::Named(leaked)
}

/// Maps a [`NodeStyle`]'s typography properties onto a Rune [`TextStyle`].
#[must_use]
pub fn text_style_for(style: &NodeStyle, look: &Look) -> TextStyle {
    let mut ts = if style.monospace == Some(true) {
        look.kit.ty.mono
    } else {
        look.kit.ty.ui
    };
    if let Some(size) = style.font_size.filter(|s| s.is_finite() && *s > 0.0) {
        ts.size = size.clamp(6.0, 128.0);
        ts.line_height = (ts.size * 1.4).round();
    }
    if let Some(weight) = style.font_weight {
        ts.weight = font_weight_value(weight);
    }
    if let Some(italic) = style.italic {
        ts.italic = italic;
    }
    if let Some(fam) = style.font_family.as_deref() {
        ts = ts.family(resolve_font_family(fam));
    }
    ts
}

const fn font_weight_value(weight: FontWeight) -> f32 {
    match weight {
        FontWeight::Thin => 100.0,
        FontWeight::Light => 300.0,
        FontWeight::Normal => 400.0,
        FontWeight::Medium => 500.0,
        FontWeight::SemiBold => 600.0,
        FontWeight::Bold => 700.0,
        FontWeight::ExtraBold => 800.0,
    }
}

/// Converts a plugin [`ImageFit`] into Rune's [`SurfaceFit`].
#[must_use]
pub const fn surface_fit(fit: ImageFit) -> SurfaceFit {
    match fit {
        ImageFit::Contain | ImageFit::ScaleDown | ImageFit::None => SurfaceFit::Fit,
        ImageFit::Cover | ImageFit::Fill => SurfaceFit::Fill,
    }
}

/// Applies layout, visual, and transform [`NodeStyle`] properties onto a Rune [`El`].
#[must_use]
pub fn apply_node_style(mut el: El, style: &NodeStyle, look: &Look) -> El {
    el = apply_dimensions(el, style);
    el = apply_spacing_and_alignment(el, style);
    el = apply_visuals(el, style, look);
    apply_transforms(el, style)
}

fn apply_dimensions(mut el: El, style: &NodeStyle) -> El {
    if let Some(w) = finite_non_neg(style.width) {
        el = el.w(w);
    }
    if let Some(h) = finite_non_neg(style.height) {
        el = el.h(h);
    }
    if let Some(w) = finite_non_neg(style.min_width) {
        el = el.min_w(w);
    }
    if let Some(w) = finite_non_neg(style.max_width) {
        el = el.max_w(w);
    }
    if let Some(h) = finite_non_neg(style.min_height) {
        el = el.min_h(h);
    }
    if let Some(h) = finite_non_neg(style.max_height) {
        el = el.max_h(h);
    }
    if let Some(flex) = finite_non_neg(style.flex) {
        el = el.grow(flex);
    }
    el
}

fn apply_spacing_and_alignment(mut el: El, style: &NodeStyle) -> El {
    if let Some(pad) = style.padding {
        el = apply_padding(el, pad);
    }
    if let Some(margin) = style.margin {
        el = apply_margin(el, margin);
    }
    if let Some(gap) = finite_non_neg(style.gap) {
        el = el.gap(gap);
    }
    el = apply_alignment(el, style.align, style.justify);
    el
}

fn apply_padding(el: El, p: EdgeInsets) -> El {
    let s = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    el.pt(s(p.top)).pr(s(p.right)).pb(s(p.bottom)).pl(s(p.left))
}

fn apply_margin(el: El, m: EdgeInsets) -> El {
    let s = |v: f32| if v.is_finite() { v } else { 0.0 };
    el.mt(s(m.top)).mr(s(m.right)).mb(s(m.bottom)).ml(s(m.left))
}

/// Applies cross-axis [`NodeAlign`] and main-axis [`Justify`] on flex containers.
#[must_use]
pub fn apply_alignment(mut el: El, align: Option<NodeAlign>, justify: Option<Justify>) -> El {
    if let Some(a) = align {
        el = match a {
            NodeAlign::Start => el.items_start(),
            NodeAlign::Center => el.items_center(),
            NodeAlign::End => el.items_end(),
            NodeAlign::Stretch => el.items_stretch(),
        };
    }
    if let Some(j) = justify {
        el = match j {
            Justify::Start => el.justify_start(),
            Justify::Center => el.justify_center(),
            Justify::End => el.justify_end(),
            Justify::SpaceBetween => el.justify_between(),
            Justify::SpaceAround => el.justify_around(),
            Justify::SpaceEvenly => el.justify_evenly(),
        };
    }
    el
}

fn apply_visuals(mut el: El, style: &NodeStyle, look: &Look) -> El {
    let radius = finite_non_neg(style.radius).map(|r| look.round(r));
    if let Some(r) = radius {
        el = el.radius(r);
    }
    if style.clip == Some(true) {
        el = el.clip_rounded(radius.unwrap_or(0.0));
    }
    if let Some(opacity) = style.opacity.filter(|v| v.is_finite()) {
        el = el.layer_opacity(opacity.clamp(0.0, 1.0));
    }
    if let Some(bg) = style.bg.as_deref().and_then(|t| resolve_color(t, look)) {
        el = el.fill(bg);
    }
    if let Some(border_tok) = style.border_color.as_deref()
        && let Some(bc) = resolve_color(border_tok, look)
    {
        let bw = finite_non_neg(style.border_width).unwrap_or(1.0);
        if bw > 0.0 {
            el = el.border(bw, bc);
        }
    }
    if let Some(hb) = style
        .hover_bg
        .as_deref()
        .and_then(|t| resolve_color(t, look))
    {
        el = el.hover(hb);
    }
    if let Some(hb) = style
        .hover_border
        .as_deref()
        .and_then(|t| resolve_color(t, look))
    {
        el = el.hover_border(hb);
    }
    el
}

fn apply_transforms(mut el: El, style: &NodeStyle) -> El {
    if style.x.is_some() || style.y.is_some() {
        let x = style.x.filter(|v| v.is_finite()).unwrap_or(0.0);
        let y = style.y.filter(|v| v.is_finite()).unwrap_or(0.0);
        el = el.absolute(x, y);
    }
    if style.translate_x.is_some() || style.translate_y.is_some() {
        let tx = style.translate_x.filter(|v| v.is_finite()).unwrap_or(0.0);
        let ty = style.translate_y.filter(|v| v.is_finite()).unwrap_or(0.0);
        el = el.offset(tx, ty);
    }
    if let Some(s) = style.scale.filter(|v| v.is_finite() && *v > 0.0) {
        el = el.scale(s);
    }
    if let Some(deg) = style.rotate_deg.filter(|v| v.is_finite()) {
        el = el.rotate(deg.to_radians());
    }
    if let Some(ps) = style.press_scale.filter(|v| v.is_finite() && *v > 0.0) {
        el = el.press_scale(ps);
    }
    el
}

fn finite_non_neg(v: Option<f32>) -> Option<f32> {
    v.filter(|x| x.is_finite()).map(|x| x.max(0.0))
}
