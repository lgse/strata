// SPDX-License-Identifier: MIT

//! The Settings dialog's button and row surfaces, as its GTK stylesheet drew them.

use rune::{Color, El, Shadow, TextStyle, el, text};
use rune_kit::{Button, ButtonVariant, Kit};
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

/// GTK's press on a button: it shrinks a little while held.
pub(super) const PRESS_SCALE: f32 = 0.97;

/// Drops a kit button's own hover and press overlays, so only GTK's states show.
fn without_kit_states(button: El) -> El {
    button.hover(Color::TRANSPARENT).press(Color::TRANSPARENT)
}

/// GTK's outlined action button over a built kit button: clear fill, a faint border, 28 px tall,
/// with [`action_states`] and the accent ink while pressed.
pub(super) fn action_surface(look: &Look, button: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    action_states(look, without_kit_states(button))
        .h(28.0_f32.max(fonts::text(look).line_height + 4.0))
        .px(8.0)
        .radius(look.round(5.0))
        .fill(Color::TRANSPARENT)
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.54))
        .press_color(c.text_accent)
}

/// GTK's action-button states: an accent wash and a text-coloured border on hover, a deeper wash
/// and the accent border while pressed. GTK's icons keep their colour, so the ink is left alone.
pub(super) fn action_states(look: &Look, button: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    button
        .hover_fill(kit.alpha(c.bg_accent, 0.15))
        .hover_border(c.text_base)
        .press_fill(kit.alpha(c.bg_accent, 0.22))
        .press_border(c.border_active)
        .press_scale(PRESS_SCALE)
}

/// GTK's danger action-button states: a danger wash and a full danger border, hovered or pressed.
pub(super) fn danger_states(look: &Look, button: El) -> El {
    let kit = &look.kit;
    let danger = kit.c.danger.fg;
    let wash = kit.alpha(danger, 0.14);
    button
        .hover_fill(wash)
        .hover_border(danger)
        .press_fill(wash)
        .press_border(danger)
        .press_scale(PRESS_SCALE)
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
        .hover_fill(kit.alpha(accent, 0.18))
        .hover_border(accent)
        .press_fill(kit.alpha(accent, 0.28))
        .press_border(accent)
}

/// One of GTK's dialog buttons: an accent confirm or an outlined cancel.
pub(super) struct DialogButton {
    pub label: String,
    pub primary: bool,
    pub disabled: bool,
    pub on_press: fn(&mut App, &mut rune::Tx),
}

/// Builds a [`DialogButton`] on the surface GTK gave its state.
pub(super) fn dialog_button(look: &Look, spec: DialogButton) -> El {
    let button = if spec.primary && !spec.disabled {
        accent_button(look, spec.label)
    } else {
        form_button(spec.label)
    };
    let built = button
        .disabled(spec.disabled)
        .on_press_tx(spec.on_press)
        .build(&look.kit);
    match (spec.disabled, spec.primary) {
        (true, _) => disabled_surface(look, built),
        (false, true) => confirm_surface(look, built),
        (false, false) => cancel_surface(look, built),
    }
}

/// Either dialog button while it cannot be pressed.
pub(super) fn disabled_surface(look: &Look, button: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let muted = look.fill.muted;
    let fill = kit.alpha(muted, muted.a * 0.3);
    let border = kit.alpha(c.std_border, c.std_border.a * 0.38);
    cancel_surface(look, button)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(fill)
        .hover_border(border)
        .press_scale(1.0)
}

/// GTK's form-control surface over a built kit button: muted fill, a full border, 8 px corners.
/// GTK gives a plain form button no hover or press look, and draws it undimmed while disabled.
pub(super) fn form_surface(look: &Look, button: El) -> El {
    without_kit_states(button)
        .layer_opacity(1.0)
        .h(fonts::text(look).line_height + 14.0)
        .px(12.0)
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, control_border(look))
}

/// A form control that GTK lights on hover (its dropdowns and update checks): an accent wash
/// and border, then the highlight fill and accent ink while pressed.
pub(super) fn lit_form_states(look: &Look, control: El) -> El {
    let c = &look.kit.c;
    control
        .hover_fill(look.kit.alpha(c.bg_accent, 0.14))
        .hover_border(c.border_active)
        .press_fill(look.fill.highlight)
        .press_color(c.text_accent)
        .press_scale(PRESS_SCALE)
}

/// A row in one of GTK's menus or lists of choices: an accent wash on hover, deeper while
/// pressed, with the press's shrink.
pub(super) fn menu_row_states(look: &Look, row: El) -> El {
    let kit = &look.kit;
    row.hover_fill(kit.alpha(kit.c.bg_accent, 0.15))
        .press_fill(kit.alpha(kit.c.bg_accent, 0.22))
        .press_scale(PRESS_SCALE)
}

/// A segmented option's live states, as GTK drew them: no hover fill (the label brightens
/// through the hover group) and an accent fill while pressed.
pub(super) fn segment_states(look: &Look, option: El) -> El {
    option
        .hover_group()
        .press_fill(look.kit.alpha(look.kit.c.bg_accent, 0.28))
}

/// The fill, border and ink of one of GTK's category chips (`.action-library-category`).
pub(super) fn category_chip_colors(look: &Look, active: bool) -> (Color, Color, Color) {
    let kit = &look.kit;
    let c = &kit.c;
    if active {
        (kit.alpha(c.bg_accent, 0.20), c.border_active, c.text_base)
    } else {
        (
            Color::TRANSPARENT,
            kit.alpha(c.std_border, c.std_border.a * 0.40),
            c.text_muted,
        )
    }
}

/// A category chip's live states: a chip that is off takes the highlight (its label brightens
/// through the hover group), and a press shows the chosen look.
pub(super) fn category_chip_states(look: &Look, chip: El, active: bool) -> El {
    let kit = &look.kit;
    let chip = chip
        .hover_group()
        .press_fill(kit.alpha(kit.c.bg_accent, 0.20))
        .press_border(kit.c.border_active);
    if active {
        chip
    } else {
        chip.hover_fill(look.fill.highlight)
    }
}

/// GTK's search clear button (`.theme-search-clear`): an accent wash, hovered or pressed.
pub(super) fn clear_states(look: &Look, button: El) -> El {
    let wash = look.kit.alpha(look.kit.c.bg_accent, 0.22);
    without_kit_states(button)
        .hover_fill(wash)
        .press_fill(wash)
        .press_scale(PRESS_SCALE)
}

/// GTK's update-check button inside Settings: the form-control surface, lit on hover.
pub(super) fn check_surface(look: &Look, button: El) -> El {
    lit_form_states(look, form_surface(look, button))
}

/// The kit to build a Settings entry with: GTK's form entries cast no shadow.
pub(super) fn entry_kit(kit: &Kit) -> Kit {
    // An empty list falls back to the button shadow, so the one layer is a clear blur.
    let clear = Shadow {
        blur: 1.0,
        color: Color::TRANSPARENT,
        ..Shadow::default()
    };
    let mut flat = kit.clone();
    flat.elevation = flat.elevation.with_input([clear]);
    flat
}

/// GTK's form entry inside Settings, built with [`entry_kit`]: the form-control surface, whose
/// border alone takes a soft accent on hover.
pub(super) fn entry_surface(look: &Look, field: El) -> El {
    let kit = &look.kit;
    field
        .hover(Color::TRANSPARENT)
        .h(fonts::text(look).line_height + 14.0)
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, control_border(look))
        .hover_border(kit.alpha(kit.c.border_active, 0.68))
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
