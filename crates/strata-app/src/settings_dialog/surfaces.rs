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
    regular_button(label, None)
}

/// A form button labelled in the accent, for the surface [`confirm_surface`] draws.
pub(super) fn accent_button(look: &Look, label: String) -> Button {
    regular_button(label, Some(look.kit.c.text_accent))
}

fn regular_button(label: String, ink: Option<Color>) -> Button {
    let shown = label.clone();
    let button = Button::new(label).variant(ButtonVariant::Ghost);
    button.label_with(move |font, kit_ink| {
        text(shown)
            .font(TextStyle {
                weight: 400.0,
                ..font
            })
            .color(ink.unwrap_or(kit_ink))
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

/// GTK's cancel-style dialog button: the outlined action surface, 32 px tall.
pub(super) fn cancel_surface(look: &Look, button: El) -> El {
    action_surface(look, button).h(32.0).px(12.0)
}

/// GTK's confirm-style dialog button: an accent border over a faint accent wash.
pub(super) fn confirm_surface(look: &Look, button: El) -> El {
    let kit = &look.kit;
    let accent = kit.c.bg_accent;
    cancel_surface(look, button)
        .fill(kit.alpha(accent, 0.10))
        .border(1.0, accent)
        .hover(kit.alpha(accent, 0.18))
        .press(kit.alpha(accent, 0.28))
}

/// Either dialog button while it cannot be pressed.
pub(super) fn disabled_surface(look: &Look, button: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let muted = look.fill.muted;
    cancel_surface(look, button)
        .fill(kit.alpha(muted, muted.a * 0.3))
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.38))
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
