// SPDX-License-Identifier: MIT

//! Semantic [`strata_kit::look::Look`] snapshot conversion for `strata.theme`.

use std::collections::BTreeMap;

use rune::Color;
use strata_kit::look::Look;
use strata_luau::ThemeInfo;

/// Whether `look`'s base background has light luminance.
pub(crate) fn is_light_look(look: &Look) -> bool {
    let bg = look.kit.c.bg_base;
    let luma = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
    luma >= 0.5
}

/// Converts a [`Look`] and active theme name into a read-only [`ThemeInfo`] snapshot.
pub(crate) fn theme_info_from_look(look: &Look, name: impl Into<String>) -> ThemeInfo {
    let kit = &look.kit;
    let c = &kit.c;
    let mut tokens = BTreeMap::new();
    let entries: [(&str, Color); 30] = [
        ("bg_base", c.bg_base),
        ("bg_deep", c.bg_deep),
        ("surface", c.layer_01),
        ("surface_muted", look.fill.muted),
        ("surface_raised", c.surface_raised),
        ("surface_highlight", look.fill.highlight),
        ("text_base", c.text_base),
        ("text_strong", c.text_strong),
        ("text_muted", c.text_muted),
        ("text_faint", c.text_faint),
        ("text_accent", c.text_accent),
        ("text_inverse", c.text_inverse),
        ("accent", c.bg_accent),
        ("accent_bg", kit.alpha(c.bg_accent, 0.18)),
        ("border", c.border_base),
        ("border_base", c.border_base),
        ("border_muted", c.border_muted),
        ("border_strong", c.border_strong),
        ("border_focus", c.border_focus),
        ("hover", c.hover),
        ("pressed", c.pressed),
        ("danger", c.danger.fg),
        ("danger_bg", c.danger.bg),
        ("danger_border", c.danger.border),
        ("success", c.success.fg),
        ("success_bg", c.success.bg),
        ("success_border", c.success.border),
        ("warning", c.warning.fg),
        ("warning_bg", c.warning.bg),
        ("warning_border", c.warning.border),
    ];
    for (key, color) in entries {
        tokens.insert(key.to_owned(), color_to_hex(color));
    }
    tokens.insert("info".to_owned(), color_to_hex(c.info.fg));
    tokens.insert("info_bg".to_owned(), color_to_hex(c.info.bg));
    tokens.insert("info_border".to_owned(), color_to_hex(c.info.border));

    ThemeInfo {
        is_light: is_light_look(look),
        name: name.into(),
        tokens,
    }
}

/// Formats a [`Color`] as `#rrggbb` when opaque or `#rrggbbaa` when translucent.
pub(crate) fn color_to_hex(color: Color) -> String {
    let channel = |v: f32| -> u8 {
        if !v.is_finite() {
            return 0;
        }
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    let r = channel(color.r);
    let g = channel(color.g);
    let b = channel(color.b);
    let a = channel(color.a);
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}
