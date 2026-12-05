// SPDX-License-Identifier: MIT

use rune::{Align, El, LiveRegion, col, row, text};
use rune_kit::{Button, ButtonVariant, Spinner};
use strata_core::i18n::tr;
use strata_kit::look::Look;

use super::UnavailableTarget;
use crate::buttons;

pub(super) const OVERLAY_KEY: &str = "open-argument-overlay";
pub(crate) const STATUS_KEY: &str = "open-argument-status";
pub(super) const MESSAGE_KEY: &str = "open-argument-message";
pub(crate) const CANCEL_KEY: &str = "open-argument-cancel";
pub(crate) const RETRY_KEY: &str = "open-argument-retry";

const CARD_RADIUS: f32 = 8.0;
const CONNECTING_MAX_WIDTH: f32 = 320.0;
const UNAVAILABLE_MAX_WIDTH: f32 = 480.0;

pub(super) fn connecting(look: &Look) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let space = look.space;
    let message = tr("Connecting to location…");
    let cancel = buttons::on_return(
        CANCEL_KEY,
        Button::new(tr("Cancel"))
            .variant(ButtonVariant::Neutral)
            .on_press_tx(super::cancel)
            .build(kit),
    );
    let mut card = row()
        .key(STATUS_KEY)
        .role("status")
        .live_region(LiveRegion::Polite)
        .busy(true)
        .label(message.clone())
        .items_center()
        .gap(space.md)
        .px(space.lg)
        .py(space.sm)
        .radius(look.round(CARD_RADIUS))
        .fill(c.layer_01)
        .border(
            1.0,
            look.transparency
                .frosted_border(kit.alpha(c.border_base, 0.6)),
        )
        .shadow(2.0, 10.0, kit.alpha(c.bg_base, 0.4))
        .child(
            Spinner::new()
                .size(look.icon_size.md)
                .build(kit)
                .a11y_hidden(),
        )
        .child(
            text(message)
                .key(MESSAGE_KEY)
                .font(kit.ty.ui)
                .color(c.text_base)
                .wrap()
                .max_w(CONNECTING_MAX_WIDTH)
                .a11y_hidden(),
        )
        .child(cancel);
    if look.transparency.frosted_glass {
        card = card.backdrop_blur(look.transparency.backdrop_blur);
    }
    col()
        .key(OVERLAY_KEY)
        .role("none")
        .pin(Some(0.0), Some(space.lg), Some(0.0), None)
        .px(space.lg)
        .items_center()
        .child(card)
}

pub(super) fn unavailable(look: &Look, target: &UnavailableTarget) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let space = look.space;
    let (display, action) = match target {
        UnavailableTarget::Location(location) => (
            location.display_path(),
            buttons::on_return(
                RETRY_KEY,
                Button::new(tr("Retry"))
                    .variant(ButtonVariant::Neutral)
                    .on_press_tx(super::retry)
                    .build(kit),
            ),
        ),
        UnavailableTarget::Unresolvable(raw) => (
            raw.clone(),
            buttons::on_return(
                CANCEL_KEY,
                Button::new(tr("Cancel"))
                    .variant(ButtonVariant::Neutral)
                    .on_press_tx(super::cancel)
                    .build(kit),
            ),
        ),
    };
    let message = rust_i18n::t!(
        "The requested location is unavailable\n%{value1}",
        value1 = display
    )
    .into_owned();
    let content = col()
        .key(STATUS_KEY)
        .role("status")
        .live_region(LiveRegion::Polite)
        .label(message.clone())
        .items_center()
        .gap(space.md)
        .max_w(UNAVAILABLE_MAX_WIDTH)
        .child(
            text(message)
                .key(MESSAGE_KEY)
                .font(kit.ty.ui)
                .color(c.danger.fg)
                .align(Align::Center)
                .wrap_anywhere()
                .w_full()
                .a11y_hidden(),
        )
        .child(action);
    col()
        .key(OVERLAY_KEY)
        .role("none")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(c.bg_base)
        .padding(space.xl)
        .center()
        .child(content)
}
