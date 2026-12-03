// SPDX-License-Identifier: MIT

//! The Settings dialog's button and row surfaces, as its GTK stylesheet drew them.

use rune::{Color, El, TextStyle, el, text};
use rune_kit::{Button, ButtonVariant};
use strata_desktop::services::BuildKind;
use strata_kit::look::Look;

use super::{controls::control_border, fonts, responsive::ResponsiveLayout};
use crate::App;

/// The pill beside a pre-release's name; nothing for a stable build.
pub(super) fn prerelease_badge(look: &Look, kind: BuildKind) -> Option<El> {
    if kind == BuildKind::Stable {
        return None;
    }
    let kit = &look.kit;
    let ink = kit.c.danger.fg;
    let ui = kit.ty.ui;
    Some(
        el().px(9.0)
            .py(2.0)
            .radius(look.round(999.0))
            .fill(kit.alpha(ink, 0.14))
            .border(1.0, ink)
            .child(
                text(kind.localized_label())
                    .font(TextStyle {
                        size: ui.size * 0.78,
                        weight: 700.0,
                        ..kit.ty.small
                    })
                    .color(ink),
            ),
    )
}

/// A kit button labelled at the regular weight, as GTK set its form buttons.
pub(super) fn form_button(label: String) -> Button {
    let shown = label.clone();
    let button = Button::new(label).variant(ButtonVariant::Ghost);
    button.label_with(move |font, ink| {
        text(shown)
            .font(TextStyle {
                weight: 400.0,
                ..font
            })
            .color(ink)
    })
}

/// GTK's outlined action button over a built kit button: clear fill, a faint border, 28 px tall.
pub(super) fn action_surface(look: &Look, button: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    button
        .h(28.0_f32.max(fonts::text(look).line_height + 4.0))
        .px(8.0)
        .radius(look.round(5.0))
        .fill(Color::TRANSPARENT)
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.54))
        .hover(kit.alpha(c.bg_accent, 0.15))
        .press(kit.alpha(c.bg_accent, 0.22))
}

/// GTK's form-control surface over a built kit button: muted fill, a full border, 8 px corners.
pub(super) fn form_surface(look: &Look, button: El) -> El {
    let kit = &look.kit;
    button
        .h(fonts::text(look).line_height + 14.0)
        .px(12.0)
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, control_border(look))
        .hover(kit.alpha(kit.c.bg_accent, 0.14))
        .press(look.fill.highlight)
}

/// The padding inside a row or card: GTK's 18 px, and 10 px once the content reflows.
pub(super) fn row_pad(app: &App) -> f32 {
    ResponsiveLayout::for_app(app).row_padding()
}

/// The paragraph under a section heading, pulled 6 px up into the heading's gap.
pub(super) fn section_description(look: &Look, description: String) -> El {
    text(description)
        .font(fonts::description(look))
        .color(look.kit.c.text_muted)
        .px(4.0)
        .mt(-6.0)
        .pb(12.0)
        .wrap()
}
