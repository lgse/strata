// SPDX-License-Identifier: MIT

//! Theme token resolution, icon lookup, and badge composition for directory item annotations.
//!
//! Tone colours come from [`strata_kit::look::Look`] semantic tokens so theme changes apply
//! live; an explicit plugin hex override is the only colour that does not follow the theme.

use rune::{Color, Icon, Pixels};
use strata_components::{
    columns::SubtleBadge,
    contract::EntryId,
    controls::color_picker::Srgba,
    header::HeaderPillStyle,
    thumbnails::{CornerBadge, ResolvedChip},
};
use strata_kit::look::Look;
use strata_plugin_ir::{AnnotationTone, HeaderBadge, ItemBadge, ItemBadgeStyle};

use super::compose::ComposedItemAnnotation;
use crate::{App, listing::Column};

#[must_use]
pub(crate) fn tone_fg(look: &Look, tone: AnnotationTone) -> Color {
    let c = &look.kit.c;
    match tone {
        AnnotationTone::Danger => c.danger.fg,
        AnnotationTone::Warning => c.warning.fg,
        AnnotationTone::Info => c.info.fg,
        AnnotationTone::Success => c.success.fg,
        AnnotationTone::Accent => c.text_accent,
        AnnotationTone::Neutral => c.text_muted,
        AnnotationTone::Muted => c.text_faint,
    }
}

#[must_use]
pub(crate) fn chip_fill(look: &Look, tone: AnnotationTone) -> Color {
    let c = &look.kit.c;
    match tone {
        AnnotationTone::Danger => c.danger.fg,
        AnnotationTone::Warning => c.warning.fg,
        AnnotationTone::Info => c.info.fg,
        AnnotationTone::Success => c.success.fg,
        AnnotationTone::Accent => c.bg_accent,
        AnnotationTone::Neutral => c.icon_muted,
        AnnotationTone::Muted => c.icon_faint,
    }
}

/// Parses an explicit `#RRGGBB` / `#RRGGBBAA` plugin colour override into a linear [`Color`].
#[must_use]
pub(crate) fn parse_hex_color(raw: &str) -> Option<Color> {
    Srgba::parse_hex(raw).map(Srgba::to_color)
}

#[must_use]
pub(crate) fn resolve_tone_or_color(
    look: &Look,
    color: Option<&str>,
    tone: Option<AnnotationTone>,
) -> Option<Color> {
    color
        .and_then(parse_hex_color)
        .or_else(|| tone.map(|t| tone_fg(look, t)))
}

/// Unknown icon keys degrade to dot style so a third-party plugin cannot break rendering.
#[must_use]
pub(crate) fn resolve_chip(look: &Look, badge: &ItemBadge) -> ResolvedChip {
    let fill = badge
        .color
        .as_deref()
        .and_then(parse_hex_color)
        .unwrap_or_else(|| chip_fill(look, badge.tone));
    let ink = look.ink_on(fill);
    let icon = badge.icon.as_deref().and_then(|key| look.icon_named(key));
    let dot = badge.style == ItemBadgeStyle::Dot || icon.is_none();
    ResolvedChip {
        fill,
        ink,
        icon,
        dot,
        cutout: None,
    }
}

#[must_use]
pub(crate) fn header_pill_style_for(look: &Look, badge: &HeaderBadge) -> HeaderPillStyle {
    if let Some(custom) = badge.color.as_deref().and_then(parse_hex_color) {
        return HeaderPillStyle {
            fill: look.kit.alpha(custom, 0.16),
            border: look.kit.alpha(custom, 0.42),
            fg: custom,
        };
    }
    header_pill_style(look, badge.tone)
}

#[must_use]
pub(crate) fn header_pill_style(look: &Look, tone: AnnotationTone) -> HeaderPillStyle {
    let kit = &look.kit;
    let c = &kit.c;
    match tone {
        AnnotationTone::Danger => HeaderPillStyle {
            fill: c.danger.bg,
            border: c.danger.border,
            fg: c.danger.fg,
        },
        AnnotationTone::Warning => HeaderPillStyle {
            fill: c.warning.bg,
            border: c.warning.border,
            fg: c.warning.fg,
        },
        AnnotationTone::Info => HeaderPillStyle {
            fill: c.info.bg,
            border: c.info.border,
            fg: c.info.fg,
        },
        AnnotationTone::Success => HeaderPillStyle {
            fill: c.success.bg,
            border: c.success.border,
            fg: c.success.fg,
        },
        AnnotationTone::Accent => HeaderPillStyle {
            fill: kit.alpha(c.bg_accent, 0.16),
            border: kit.alpha(c.bg_accent, 0.42),
            fg: c.text_accent,
        },
        AnnotationTone::Neutral => HeaderPillStyle {
            fill: c.layer_01,
            border: c.border_base,
            fg: c.text_muted,
        },
        AnnotationTone::Muted => HeaderPillStyle {
            fill: c.layer_01,
            border: c.border_muted,
            fg: c.text_faint,
        },
    }
}

#[must_use]
pub(crate) fn resolve_header_icon(look: &Look, badge: &HeaderBadge) -> Option<&'static Icon> {
    badge.icon.as_deref().and_then(|key| look.icon_named(key))
}

/// Resolves a Columns view subtle trailing indicator when `item` has a badge and no `name_tone`
/// (for example, clean child Git repositories in a parent directory).
#[must_use]
pub(crate) fn resolve_subtle_badge(
    look: &Look,
    item: &ComposedItemAnnotation,
) -> Option<SubtleBadge> {
    if item.name_tone.is_some() || item.name_color.is_some() {
        return None;
    }
    let badge = item.badge.as_ref()?;
    let icon = badge.icon.as_deref().and_then(|key| look.icon_named(key));
    let dot = badge.style == ItemBadgeStyle::Dot || icon.is_none();
    let color = badge.color.as_deref().and_then(parse_hex_color);
    Some(SubtleBadge { icon, dot, color })
}

/// Composes a plugin item badge against an external `file_providers` raster badge.
///
/// Annotation plugins with `priority >= 0` (`badge_beats_file_providers()`) take precedence over
/// raster provider badges; negative-priority plugins yield to `file_providers` when present.
#[must_use]
pub(crate) fn resolve_corner_badge(
    look: &Look,
    item: Option<&ComposedItemAnnotation>,
    provider_pixels: Option<Pixels>,
) -> Option<CornerBadge> {
    if let Some(item) = item
        && item.badge_beats_file_providers()
    {
        return item
            .badge
            .as_ref()
            .map(|badge| CornerBadge::Chip(resolve_chip(look, badge)));
    }
    if let Some(pixels) = provider_pixels {
        return Some(CornerBadge::Pixels(pixels));
    }
    item.and_then(|item| item.badge.as_ref())
        .map(|badge| CornerBadge::Chip(resolve_chip(look, badge)))
}

#[must_use]
pub(crate) fn item_at<'a>(
    app: &'a App,
    listing: &Column,
    index: usize,
) -> Option<&'a ComposedItemAnnotation> {
    let row = listing.row_at(index)?;
    app.plugins
        .annotation_for(listing.location())?
        .items
        .get(row.native_name().as_ref())
}

#[must_use]
pub(crate) fn item_for_id<'a>(
    app: &'a App,
    listing: &Column,
    id: EntryId,
) -> Option<&'a ComposedItemAnnotation> {
    let row = listing.row_of(id)?;
    app.plugins
        .annotation_for(listing.location())?
        .items
        .get(row.native_name().as_ref())
}

#[must_use]
pub(crate) fn combine_a11y(
    base: Option<String>,
    provider: Option<&str>,
    annotation: Option<&str>,
) -> Option<String> {
    let with_provider = crate::file_providers::combine_description(base, provider);
    crate::file_providers::combine_description(with_provider, annotation)
}
