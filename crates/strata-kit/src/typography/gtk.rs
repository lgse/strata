// SPDX-License-Identifier: MIT

//! Text set the way GTK main set it: hinted advances and Pango's whole-pixel lines.

use rune::TextStyle;

/// GTK hinted its glyph advances to whole pixels, which on a fixed-pitch face is a uniform
/// tracking. Without it a line holds a different number of characters than GTK's.
pub fn hinted(style: TextStyle) -> TextStyle {
    let plain = TextStyle {
        tracking: 0.0,
        ..style
    };
    let advance = |glyph: &str| rune::text::measure(glyph, &[], plain, None).0;
    let (narrow, wide) = (advance("i"), advance("M"));
    if wide <= 0.0 || (wide - narrow).abs() > 0.05 {
        return style;
    }
    let hinted = wide.round();
    TextStyle {
        tracking: style.tracking + hinted - wide,
        ..style
    }
}

/// The line GTK gave text of `size` px: Pango rounds the interface face's ascent and descent up
/// to whole pixels apiece (1.02 and 0.3 of the size for the default face).
pub fn gtk_line(size: f32) -> f32 {
    (size * 1.02).ceil() + (size * 0.3).ceil()
}

/// The interface font at `em` and `weight` as GTK set it: hinted, one [`gtk_line`] tall.
pub fn gtk_ui(ui: TextStyle, em: f32, weight: f32) -> TextStyle {
    let size = ui.size * em;
    hinted(TextStyle {
        size,
        weight,
        line_height: gtk_line(size),
        ..ui
    })
}
