// SPDX-License-Identifier: MIT

use rune::{El, ScrollSpec, TextStyle, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::{
    i18n::tr,
    model::{FileEntry, hidden_names::Leftover},
    util::{DateDisplay, modified_date_for_seconds},
};
use strata_kit::{icons::IconName, look::Look, typography};

use super::{
    Action, Review, ReviewItem,
    text::{Inside, explanation, heading, title},
};
use crate::{App, shell, slots::Frame};

/// Matches `.delete-confirmation-list` corner radius (0 px at 0, 1.8 px at 60, 6 px at 200).
const LIST_RADIUS: f32 = 3.0;
const LIST_MAX_HEIGHT: f32 = 400.0;
const CARD_RADIUS: f32 = 10.0;
const CARD_FILL_ALPHA: f32 = 0.42;
const CARD_BORDER_ALPHA: f32 = 0.55;

fn entry_art(look: &Look, entry: &FileEntry) -> &'static rune::Icon {
    let fallback = if entry.is_directory() {
        IconName::Folder
    } else {
        IconName::File
    };
    look.icon_named(crate::entry_icon::entry_icon(entry))
        .unwrap_or_else(|| look.icon(fallback))
}

fn detail_row(look: &Look, label: String, value: El) -> El {
    let kit = &look.kit;
    row()
        .w_full()
        .items_start()
        .gap(look.space.md)
        .child(text(label).font(kit.ty.small).color(kit.c.text_muted))
        .child(value)
}

fn card_details(look: &Look, item: &ReviewItem) -> El {
    let kit = &look.kit;
    let mut details = col().w_full().mt(look.space.xs).gap(look.space.xxs);
    match &item.inside {
        Some(Inside::Contains(contents)) => {
            let value = text(contents.clone())
                .key("contents")
                .font(kit.ty.small)
                .color(kit.c.text_base)
                .wrap_anywhere()
                .grow(1.0)
                .min_w(0.0);
            details = details.child(detail_row(look, tr("Contains"), value));
        }
        Some(Inside::Status(status)) => {
            details = details.child(
                text(status.clone())
                    .key("status")
                    .font(kit.ty.small)
                    .color(kit.c.text_base)
                    .wrap_anywhere()
                    .w_full(),
            );
        }
        None => {}
    }
    let disk_name = text(item.entry.display_name.clone())
        .key("disk-name")
        .font(kit.ty.small)
        .color(kit.c.text_base)
        .truncate_middle()
        .grow(1.0)
        .min_w(0.0)
        .description(item.entry.display_name.clone());
    details.child(detail_row(look, tr("On disk"), disk_name))
}

fn action_button(look: &Look, key: String, label: String, index: usize, action: Action) -> El {
    Button::new(label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            super::run_review_action(app, index, action, tx);
        })
        .build(&look.kit)
        .key(key)
}

fn card_actions(look: &Look, prefix: &str, index: usize, item: &ReviewItem) -> El {
    let mut actions = row()
        .w_full()
        .mt(look.space.sm)
        .flex_wrap()
        .justify_end()
        .gap(look.space.xs);
    let specs = [
        (Action::Restore, "restore", "Restore", item.can_restore),
        (Action::Show, "show", "Show", true),
        (
            Action::Delete,
            "delete",
            "Delete…",
            item.kind == Leftover::IncompleteCopy,
        ),
    ];
    for (action, suffix, label, offered) in specs {
        if offered {
            let key = format!("{prefix}-item-{index}-{suffix}");
            actions = actions.child(action_button(look, key, tr(label), index, action));
        }
    }
    actions
}

fn leftover_card(look: &Look, prefix: &str, index: usize, item: &ReviewItem) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let mut body = col().grow(1.0).min_w(0.0).gap(look.space.xxs).child(
        text(heading(item.kind))
            .key("heading")
            .font(TextStyle {
                weight: 600.0,
                ..kit.ty.ui
            })
            .color(c.text_base)
            .wrap_anywhere()
            .w_full(),
    );
    if let Some(seconds) = item.modified {
        let formatted = modified_date_for_seconds(seconds, DateDisplay::Full);
        body = body.child(
            text(formatted)
                .key("date")
                .font(kit.ty.small)
                .color(c.text_muted)
                .wrap_anywhere()
                .w_full(),
        );
    }
    body = body
        .child(
            text(explanation(item.kind))
                .key("explanation")
                .font(kit.ty.ui)
                .color(c.text_muted)
                .wrap_anywhere()
                .w_full()
                .mt(look.space.xs),
        )
        .child(card_details(look, item));

    let lead = row()
        .w_full()
        .items_start()
        .gap(look.space.md)
        .child(
            icon(entry_art(look, &item.entry), look.icon_size.md)
                .key("icon")
                .color(c.icon_accent)
                .a11y_hidden(),
        )
        .child(body);

    let radius = look.round(CARD_RADIUS);
    col()
        .key(format!("{prefix}-item-{index}"))
        .w_full()
        .padding(look.space.lg)
        .radius(radius)
        .fill(kit.alpha(look.fill.highlight, look.fill.highlight.a * CARD_FILL_ALPHA))
        .border(1.0, kit.alpha(c.border_base, CARD_BORDER_ALPHA))
        .child(lead)
        .child(card_actions(look, prefix, index, item))
}

fn list_min_height(look: &Look, has_items: bool) -> f32 {
    if !has_items {
        return 0.0;
    }
    let line = typography::line_of(look.kit.ty.ui).max(look.icon_size.md);
    (line * 2.0 + 2.0 * look.space.lg).min(LIST_MAX_HEIGHT)
}

fn item_list(look: &Look, review: &Review, key: &str) -> El {
    let mut cards = col().w_full().gap(look.space.md);
    for (index, item) in review.items.iter().enumerate() {
        cards = cards.child(leftover_card(look, key, index, item));
    }
    let radius = look.round(LIST_RADIUS);
    let min_height = list_min_height(look, !review.items.is_empty());
    let viewport = col()
        .key(format!("{key}-items"))
        .w_full()
        .shrink()
        .min_h(min_height)
        .max_h(LIST_MAX_HEIGHT)
        .radius(radius)
        .clip_rounded(radius)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(cards);
    look.kit.scroll_bar(viewport)
}

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let leftovers = &app.leftovers;
    let review = leftovers.review.as_ref()?;
    let key = format!("leftover-review-{}", review.generation);
    let subtitle =
        rust_i18n::t!("In “%{folder}”", folder = review.folder.display_name()).into_owned();
    let loading = review.loading.then(|| tr("Reading what each item holds…"));
    let mut dialog = StrataDialog::new(key.clone(), title(), super::close)
        .open(leftovers.open)
        .subtitle(subtitle)
        .icon(IconName::Warning)
        .tone(Tone::Accent)
        .loading(loading)
        .flex_body(true)
        .child(item_list(&app.look, review, &key))
        .message(tr(
            "Another program or computer may still be using these items. Restore never replaces an existing item.",
        ))
        .primary(tr("Close"), super::close)
        .initial_focus(Focus::Primary)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }
    dialog.build(&app.look, frame.layer);
    None
}
