// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use rune::{Align, Anim, Color, Curve, Easing, El, Icon, col, el, icon, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::slots::columns as tokens;

use super::keys::{BADGE, DETAIL, SUBTLE_BADGE};
use super::view::{ColumnsParts, Shared};
use crate::collection::element::{
    ContentSlot, Describe, LABEL, RowCx, dim_hidden, entry_dim_opacity,
};

/// Subtle trailing monochrome indicator shown immediately before a folder's chevron in Columns view.
#[derive(Clone, Copy, Debug)]
pub struct SubtleBadge {
    /// Monochrome vector glyph drawn at `look.icon_size.sm`; when `None` or `dot` is true, draws a 5 pt dot.
    pub icon: Option<&'static Icon>,
    /// Forces the compact 5 pt dot style even when `icon` is present.
    pub dot: bool,
    /// Optional explicit colour override; when `None`, follows the active theme's subtle icon token.
    pub color: Option<Color>,
}

fn color_bits(color: Option<Color>) -> Option<[u32; 4]> {
    color.map(|c| [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()])
}

impl PartialEq for SubtleBadge {
    fn eq(&self, other: &Self) -> bool {
        self.dot == other.dot
            && self.icon.map(|i| i.name) == other.icon.map(|i| i.name)
            && color_bits(self.color) == color_bits(other.color)
    }
}

impl Eq for SubtleBadge {}

impl Hash for SubtleBadge {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.dot.hash(state);
        self.icon.map(|i| i.name).hash(state);
        color_bits(self.color).hash(state);
    }
}

const SUBTLE_DOT_SIZE: f32 = 5.0;

/// The hover's fade in: Strata's `transition: opacity 120ms ease-out`.
const FADE_IN: Anim = Anim::new(Curve::tween(0.12, Easing::EASE_OUT));

fn depth_in(p: &ColumnsParts<'_>, serial: u64) -> Option<usize> {
    p.state.depth_of(serial).filter(|d| *d < p.sources.len())
}

fn shown_text_in<'s>(
    p: &ColumnsParts<'s>,
    depth: Option<usize>,
    rcx: &RowCx<'_>,
    show_sizes: bool,
) -> Option<Cow<'s, str>> {
    if rcx.state.renaming || !show_sizes {
        return None;
    }
    let depth = depth?;
    p.sources.badge(depth, rcx.index).filter(|t| !t.is_empty())
}

/// The memo version of a row's badge: its text, and what of the look only the badge reads.
fn version_of(text: Option<&str>, look: &Look) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    text.hash(&mut h);
    look.animations.hash(&mut h);
    look.fill.highlight.hash(&mut h);
    for v in [
        tokens::badge_radius(look),
        tokens::badge_pad(look),
        tokens::badge_inset(look),
    ] {
        v.to_bits().hash(&mut h);
    }
    h.finish()
}

fn detail_text_in<'s>(
    p: &ColumnsParts<'s>,
    depth: Option<usize>,
    rcx: &RowCx<'_>,
) -> Option<Cow<'s, str>> {
    let depth = depth?;
    if !p.sources.has_details(depth) {
        return None;
    }
    p.sources.detail(depth, rcx.index).filter(|t| !t.is_empty())
}

/// The line height of a detail line's type.
fn detail_line(look: &Look) -> f32 {
    let t = look.kit.ty.small;
    match t.line_height > 0.0 {
        true => t.line_height,
        false => t.size * 1.25,
    }
}

/// The height of a row `base` points tall with room for two detail lines under its name.
pub(super) fn detailed_height(look: &Look, base: f32) -> f32 {
    (base + 2.0 * detail_line(look) + look.space.xxs).round()
}

/// The name, and the detail under it when there is one: muted, wrapped to two lines.
fn with_detail(label: El, detail: Option<&str>, rcx: &RowCx<'_>) -> El {
    let Some(detail) = detail else {
        return label;
    };
    let look = rcx.look;
    let kit = &look.kit;
    let line = text(detail.to_owned())
        .key(LABEL)
        .a11y_hidden()
        .font(kit.ty.small)
        .color(kit.c.text_muted)
        .wrap_anywhere()
        .max_lines(2)
        .w_full()
        .min_w(0.0);
    col()
        .shrink()
        .grow(1.0)
        .min_w(0.0)
        .gap(look.space.xxs)
        .child(label)
        .child(dim_hidden(
            col().key(DETAIL).w_full().min_w(0.0).child(line),
            rcx,
        ))
}

fn shows_tooltip(rcx: &RowCx<'_>) -> bool {
    rcx.hover_live
        && !rcx.state.renaming
        && !rcx.state.marks.dragging
        && !rcx.state.marks.peek_anchor
        && !rcx.entry.shown_name().is_empty()
}

/// Version of column `serial`'s hover tooltip for `rcx`.
fn tooltip_version_in(p: &ColumnsParts<'_>, depth: Option<usize>, rcx: &RowCx<'_>) -> u64 {
    if !shows_tooltip(rcx) {
        return 0;
    }
    let Some(depth) = depth else {
        return 0;
    };
    p.sources.tooltip_version(depth, rcx.index)
}

fn column_width_in(p: &ColumnsParts<'_>, depth: Option<usize>) -> Option<f32> {
    let depth = depth?;
    let column = p.state.column(depth)?;
    Some(
        p.state
            .drawn_width(depth, column, super::width::scale(p.look)),
    )
}

fn column_trailing_inset(p: &ColumnsParts<'_>, depth: Option<usize>) -> f32 {
    let bar_shown = depth
        .and_then(|d| p.state.column(d))
        .is_some_and(|c| c.collection.vertical_bar_shown());
    crate::collection::element::row_trailing_inset(
        p.look,
        Some(crate::scroll::BarLook::column(p.look)),
        bar_shown,
    )
}

/// What takes a row's width besides its name.
#[derive(Clone, Copy)]
struct Beside {
    icon: f32,
    subtle_badge: bool,
}

fn name_truncated(col_w: f32, trailing_inset: f32, beside: Beside, rcx: &RowCx<'_>) -> bool {
    let look = rcx.look;
    let row_chrome = strata_kit::slots::collection::row_inset(look)
        + trailing_inset
        + 2.0 * look.space.xs
        + beside.icon
        + look.space.sm;
    let chevron = if rcx.entry.kind.is_folder_like() {
        look.space.sm + look.icon_size.sm
    } else {
        0.0
    };
    let subtle = if beside.subtle_badge {
        look.icon_size.sm + look.space.xs
    } else {
        0.0
    };
    let room = (col_w - row_chrome - chevron - subtle).max(0.0);
    rune::text::advance(rcx.entry.shown_name(), look.kit.ty.ui_compact) > room + 0.5
}

fn subtle_badge_version_in<S>(sh: &Shared<S>, s: &S, depth: Option<usize>, rcx: &RowCx<'_>) -> u64 {
    if rcx.state.renaming {
        return 0;
    }
    let Some(depth) = depth else {
        return 0;
    };
    sh.subtle_badge
        .as_ref()
        .map_or(0, |(ver, _)| ver(s, depth, rcx))
}

fn subtle_badge_in<S>(
    sh: &Shared<S>,
    s: &S,
    depth: Option<usize>,
    rcx: &RowCx<'_>,
) -> Option<SubtleBadge> {
    if rcx.state.renaming {
        return None;
    }
    let depth = depth?;
    sh.subtle_badge.as_ref().and_then(|(_, f)| f(s, depth, rcx))
}

/// Column `serial`'s hover tooltip text for `rcx`: the source's tooltip (for example
/// `"{name}\n{date}"`), or the full shown name when no source tooltip exists and the label
/// truncates.
fn row_tooltip_in<'s>(
    p: &ColumnsParts<'s>,
    depth: Option<usize>,
    beside: Beside,
    rcx: &RowCx<'_>,
) -> Option<Cow<'s, str>> {
    if !shows_tooltip(rcx) {
        return None;
    }
    let depth = depth?;
    if let Some(tip) = p
        .sources
        .tooltip(depth, rcx.index)
        .filter(|t| !t.is_empty())
    {
        return Some(tip);
    }
    let col_w = column_width_in(p, Some(depth))?;
    let trailing = column_trailing_inset(p, Some(depth));
    name_truncated(col_w, trailing, beside, rcx)
        .then(|| Cow::Owned(rcx.entry.shown_name().to_owned()))
}

fn content_version<S>(sh: &Shared<S>, s: &S, serial: u64, rcx: &RowCx<'_>) -> u64 {
    let p = (sh.parts)(s);
    let depth = depth_in(&p, serial);
    let size = sh.row_size(s);
    let mut h = std::hash::DefaultHasher::new();
    detail_text_in(&p, depth, rcx).hash(&mut h);
    tooltip_version_in(&p, depth, rcx).hash(&mut h);
    column_width_in(&p, depth).map(f32::to_bits).hash(&mut h);
    [size.height, size.icon].map(f32::to_bits).hash(&mut h);
    subtle_badge_version_in(sh, s, depth, rcx).hash(&mut h);
    subtle_badge_in(sh, s, depth, rcx).hash(&mut h);
    rune::text::font_epoch().hash(&mut h);
    let shown = shown_text_in(&p, depth, rcx, (sh.show_sizes)(s));
    h.finish() ^ version_of(shown.as_deref(), rcx.look)
}

pub(super) fn content<S: 'static>(sh: &Rc<Shared<S>>, serial: u64) -> ContentSlot<S> {
    let (v, b) = (sh.clone(), sh.clone());
    ContentSlot::new(
        move |s: &S, rcx: &RowCx<'_>| content_version(&v, s, serial, rcx),
        move |s: &S, rcx: &RowCx<'_>, row_icon: El, label: El| {
            let look = rcx.look;
            let p = (b.parts)(s);
            let depth = depth_in(&p, serial);
            let subtle = subtle_badge_in(&b, s, depth, rcx);
            let size = b.row_size(s);
            let beside = Beside {
                icon: size.icon,
                subtle_badge: subtle.is_some(),
            };
            let tooltip = row_tooltip_in(&p, depth, beside, rcx);
            let label = with_detail(label, detail_text_in(&p, depth, rcx).as_deref(), rcx);
            let mut middle = row().grow(1.0).h_full().min_w(0.0).center_y().child(label);
            let shown = shown_text_in(&p, depth, rcx, (b.show_sizes)(s));
            let live = shown.is_some() && rcx.hover_live;
            if let Some(t) = &shown {
                middle = middle.child(chip(size.height, t, rcx, live));
            }
            let mut content = row()
                .w_full()
                .h_full()
                .gap(look.space.md)
                .center_y()
                .child(row_icon.ml(1.0))
                .child(middle);
            content = append_trailing(content, look, subtle, rcx);
            if let Some(tip) = tooltip {
                content = content
                    .help(crate::tooltip::wrappable(&tip).into_owned())
                    .help_delay(crate::tooltip::ENTRY_DELAY_SECS);
            }
            if shown.is_some() {
                let enter = if look.animations {
                    FADE_IN
                } else {
                    Anim::INSTANT
                };
                content = content.hover_group().hover_motion(enter, Anim::INSTANT);
                if !live {
                    content = content.child(
                        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .hover_alone()
                            .a11y_hidden(),
                    );
                }
            }
            content
        },
    )
}

fn append_trailing(content: El, look: &Look, subtle: Option<SubtleBadge>, rcx: &RowCx<'_>) -> El {
    match (subtle, rcx.entry.kind.is_folder_like()) {
        (Some(badge), true) => content.child(
            row()
                .gap(look.space.xs)
                .center_y()
                .child(subtle_badge_el(look, badge, rcx))
                .child(folder_chevron(look, rcx)),
        ),
        (Some(badge), false) => content.child(subtle_badge_el(look, badge, rcx)),
        (None, true) => content.child(folder_chevron(look, rcx)),
        (None, false) => content,
    }
}

fn subtle_badge_el(look: &Look, badge: SubtleBadge, rcx: &RowCx<'_>) -> El {
    let selected = rcx.state.selected || rcx.state.marks.active_path;
    let (color, base_opacity) = match badge.color {
        Some(custom) => (custom, 1.0_f32),
        None if selected => (look.kit.c.text_base, 0.75_f32),
        None => (look.kit.c.icon_faint, 1.0_f32),
    };
    let opacity = base_opacity * entry_dim_opacity(rcx);
    let size = look.icon_size.sm;
    let glyph = match (badge.dot, badge.icon) {
        (false, Some(art)) => icon(art, size).color(color).a11y_hidden(),
        _ => el()
            .w(SUBTLE_DOT_SIZE)
            .h(SUBTLE_DOT_SIZE)
            .radius(SUBTLE_DOT_SIZE * 0.5)
            .fill(color)
            .a11y_hidden(),
    };
    let mut slot = row()
        .key(SUBTLE_BADGE)
        .w(size)
        .h(size)
        .center()
        .a11y_hidden()
        .child(glyph);
    if opacity < 1.0 {
        slot = slot.opacity(opacity);
    }
    slot
}

/// Trailing disclosure chevron on folder rows (Strata's `.file-chevron`).
fn folder_chevron(look: &Look, rcx: &RowCx<'_>) -> El {
    let base = if rcx.state.selected || rcx.state.marks.active_path {
        1.0
    } else {
        0.55
    };
    let opacity = base * entry_dim_opacity(rcx);
    let chevron = icon(look.icon(IconName::ChevronRight), look.icon_size.sm)
        .key("chevron")
        .color(look.kit.c.icon_accent)
        .a11y_hidden();
    if opacity < 1.0 {
        chevron.opacity(opacity)
    } else {
        chevron
    }
}

/// The size badge: one height whatever the row's, level with the name (`base` is the row's height
/// without its detail lines, which grow it below the name).
fn chip(base: f32, t: &str, rcx: &RowCx<'_>, hover_live: bool) -> El {
    let look = rcx.look;
    let kit = &look.kit;
    let open_path = rcx.state.marks.active_path;
    let rest = if rcx.state.selected || open_path {
        1.0
    } else {
        0.0
    };
    let hovered = if hover_live { 1.0 } else { rest };
    let fill = if open_path {
        look.fill.highlight
    } else {
        kit.c.surface_raised
    };
    let h = (look.row.columns - 2.0 * tokens::badge_inset(look)).max(1.0);
    let top = ((base - h) * 0.5).max(0.0);
    text(t.to_owned())
        .key(BADGE)
        .font(kit.ty.small)
        .align_y(Align::Center)
        .h(h)
        .color(kit.c.text_muted)
        .pin(None, Some(top), Some(0.0), None)
        .px(tokens::badge_pad(look))
        .radius(tokens::badge_radius(look))
        .fill(fill)
        .group_opacity(rest, hovered)
        .opacity_motion(Anim::INSTANT)
        // The row's description carries the text; the chip takes no input.
        .a11y_hidden()
        .inert()
}

pub(super) fn describe<S: 'static>(sh: &Rc<Shared<S>>, serial: u64) -> Describe<S> {
    let (v, b) = (sh.clone(), sh.clone());
    Describe::new(
        move |s: &S, rcx: &RowCx<'_>| {
            let p = (v.parts)(s);
            let depth = depth_in(&p, serial);
            let mut h = std::hash::DefaultHasher::new();
            described_in(&p, depth, rcx).hash(&mut h);
            shown_text_in(&p, depth, rcx, (v.show_sizes)(s)).hash(&mut h);
            detail_text_in(&p, depth, rcx).hash(&mut h);
            if let Some((ver, _)) = &v.extra_description {
                ver(s, rcx.entry.id).hash(&mut h);
            }
            h.finish()
        },
        move |s: &S, rcx: &RowCx<'_>| {
            let p = (b.parts)(s);
            let depth = depth_in(&p, serial);
            let mut parts: Vec<String> = Vec::new();
            if let Some(base) = described_in(&p, depth, rcx).filter(|t| !t.is_empty()) {
                parts.push(base.into_owned());
            }
            if let Some(badge) =
                shown_text_in(&p, depth, rcx, (b.show_sizes)(s)).filter(|t| !t.is_empty())
                && parts.last().map(String::as_str) != Some(badge.as_ref())
            {
                parts.push(badge.into_owned());
            }
            if let Some(detail) = detail_text_in(&p, depth, rcx).filter(|t| !t.is_empty()) {
                parts.push(detail.into_owned());
            }
            if let Some(extra) = b
                .extra_description
                .as_ref()
                .and_then(|(_, text)| text(s, rcx.entry.id))
                .filter(|t| !t.is_empty())
            {
                parts.push(extra);
            }
            (!parts.is_empty()).then(|| parts.join(", "))
        },
    )
}

fn described_in<'s>(
    p: &ColumnsParts<'s>,
    depth: Option<usize>,
    rcx: &RowCx<'_>,
) -> Option<Cow<'s, str>> {
    depth.and_then(|depth| p.sources.description(depth, rcx.index))
}
