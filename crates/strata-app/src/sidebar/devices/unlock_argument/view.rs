// SPDX-License-Identifier: MIT

use rune::{El, LiveRegion, col, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Spinner};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};

use crate::buttons;

pub(super) const OVERLAY_KEY: &str = "unlock-argument-overlay";
pub(crate) const STATUS_KEY: &str = "unlock-argument-status";
pub(super) const MESSAGE_KEY: &str = "unlock-argument-message";
pub(crate) const CANCEL_KEY: &str = "unlock-argument-cancel";
pub(crate) const DISMISS_KEY: &str = "unlock-argument-dismiss";

const CARD_RADIUS: f32 = 8.0;
const MESSAGE_MAX_WIDTH: f32 = 320.0;

pub(super) fn waiting(look: &Look) -> El {
    let kit = &look.kit;
    let message = tr("Waiting for encrypted volume…");
    let cancel = buttons::on_return(
        CANCEL_KEY,
        Button::new(tr("Cancel"))
            .variant(ButtonVariant::Neutral)
            .on_press_tx(super::cancel)
            .build(kit),
    );
    let content = row()
        .items_center()
        .gap(look.space.md)
        .child(
            Spinner::new()
                .size(look.icon_size.md)
                .build(kit)
                .a11y_hidden(),
        )
        .child(
            text(message.clone())
                .key(MESSAGE_KEY)
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .wrap()
                .max_w(MESSAGE_MAX_WIDTH)
                .a11y_hidden(),
        );
    status_card(look, message, true, content, cancel)
}

pub(super) fn not_found(look: &Look) -> El {
    let kit = &look.kit;
    let message = tr("The encrypted volume was not found");
    let dismiss_label = tr("Dismiss");
    let dismiss = buttons::on_return(
        DISMISS_KEY,
        IconButton::new(look.icon(IconName::Close))
            .variant(IconButtonVariant::Ghost)
            .label(dismiss_label.clone())
            .on_press_tx(super::dismiss)
            .build(kit)
            .help(dismiss_label),
    );
    let content = text(message.clone())
        .key(MESSAGE_KEY)
        .font(kit.ty.ui)
        .color(kit.c.danger.fg)
        .wrap()
        .max_w(MESSAGE_MAX_WIDTH)
        .a11y_hidden();
    status_card(look, message, false, content, dismiss)
}

fn status_card(look: &Look, message: String, busy: bool, content: El, action: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let space = look.space;
    let mut card = row()
        .key(STATUS_KEY)
        .role("status")
        .live_region(LiveRegion::Polite)
        .busy(busy)
        .label(message)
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
        .child(content)
        .child(action);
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
