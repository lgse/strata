// SPDX-License-Identifier: MIT

//! The Settings dialog's text styles, as its GTK stylesheet set them.

use rune::{El, TextStyle, icon};
use strata_kit::{icons::IconName, look::Look};

/// A line as tall as GTK laid it out: the font's own height, not the ramp's looser one.
fn natural(style: TextStyle) -> TextStyle {
    hinted(style).lh((style.size * 1.4).ceil())
}

/// GTK hinted its text to a whole-pixel size and whole-pixel advances, which on a fixed-pitch
/// face is a uniform tracking. Without it a line holds fewer characters and wraps before GTK's.
fn hinted(style: TextStyle) -> TextStyle {
    let plain = TextStyle {
        tracking: 0.0,
        ..style
    };
    let advance = |glyph: &str| rune::text::measure(glyph, &[], plain, None).0;
    let (narrow, wide) = (advance("i"), advance("M"));
    if wide <= 0.0 || (wide - narrow).abs() > 0.05 {
        return style;
    }
    let hinted = (wide * style.size.round() / style.size).round();
    TextStyle {
        tracking: style.tracking + hinted - wide,
        ..style
    }
}

/// Body text, control labels and values: the interface size at the regular weight.
pub(super) fn text(look: &Look) -> TextStyle {
    natural(look.kit.ty.ui)
}

/// A row or card title: the interface size at weight 600.
pub(super) fn title(look: &Look) -> TextStyle {
    TextStyle {
        weight: 600.0,
        ..text(look)
    }
}

/// The text under a title: 0.9375em.
pub(super) fn description(look: &Look) -> TextStyle {
    natural(look.kit.ty.text_xsmall)
}

/// A section heading: 0.875em, bold and tracked out.
pub(super) fn heading(look: &Look) -> TextStyle {
    natural(TextStyle {
        weight: 700.0,
        tracking: 1.5,
        ..look.ty.heading
    })
}

/// The dialog's page title: 1.125em, bold.
pub(super) fn page_title(look: &Look) -> TextStyle {
    hinted(TextStyle {
        weight: 700.0,
        ..look.ty.title
    })
}

/// A name set above the body size: `em` times the interface size, bold.
pub(super) fn display(look: &Look, em: f32) -> TextStyle {
    let ui = look.kit.ty.ui;
    natural(TextStyle {
        size: ui.size * em,
        weight: 700.0,
        ..ui
    })
}

/// A count beside a heading: 0.75em, bold.
pub(super) fn badge(look: &Look) -> TextStyle {
    let ui = look.kit.ty.ui;
    natural(TextStyle {
        size: ui.size * 0.75,
        weight: 700.0,
        ..look.kit.ty.small
    })
}

/// A status beside a card title: 0.875em.
pub(super) fn caption(look: &Look) -> TextStyle {
    let ui = look.kit.ty.ui;
    natural(TextStyle {
        size: ui.size * 0.875,
        ..look.kit.ty.small
    })
}

/// The second line of a navigation row: Pango's small at the normal weight.
pub(super) fn nav_subtitle(look: &Look) -> TextStyle {
    natural(look.kit.ty.small)
}

/// The size of an icon drawn at `base` points at the default text size: icons follow the text.
pub(super) fn icon_size(look: &Look, base: f32) -> f32 {
    (base * look.kit.ty.ui.size / strata_kit::typography::BASE_PX)
        .round()
        .max(1.0)
}

/// A decorative icon `base` points across at the default text size.
pub(super) fn glyph(look: &Look, name: IconName, base: f32) -> El {
    icon(look.icon(name), icon_size(look, base)).a11y_hidden()
}
