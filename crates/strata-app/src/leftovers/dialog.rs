// SPDX-License-Identifier: MIT

use rune::{Color, El, ScrollSpec, TextStyle, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone, form};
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

/// `.delete-confirmation-list` and `-files`: a tinted scroller of cards.
const LIST_RADIUS: f32 = 3.0;
const LIST_MAX_HEIGHT: f32 = 400.0;
const LIST_FILL_ALPHA: f32 = 0.42;
const LIST_PAD_Y: f32 = 8.0;
const LIST_PAD_X: f32 = 10.0;
const LIST_GAP: f32 = 10.0;
/// `.leftover-card`.
const CARD_RADIUS: f32 = 10.0;
const CARD_PAD: f32 = 18.0;
const CARD_GAP: f32 = 12.0;
const CARD_MUTED_MIX: f32 = 0.25;
const CARD_BORDER_ALPHA: f32 = 0.55;
const CARD_ICON: f32 = 16.0;
const BODY_GAP: f32 = 4.0;
const SECTION_MARGIN: f32 = 6.0;
const DETAIL_ROW_GAP: f32 = 2.0;
const DETAIL_COLUMN_GAP: f32 = 10.0;
const SMALL_EM: f32 = 0.82;
const TEXT_EM: f32 = 0.9375;
/// `.update-dialog-action`.
const ACTION_GAP: f32 = 6.0;
const ACTION_HEIGHT: f32 = 40.0;
const ACTION_PAD_X: f32 = 14.0;
const ACTION_RADIUS: f32 = 5.0;

fn entry_art(look: &Look, entry: &FileEntry) -> &'static rune::Icon {
    let fallback = if entry.is_directory() {
        IconName::Folder
    } else {
        IconName::File
    };
    look.icon_named(crate::entry_icon::entry_icon(entry))
        .unwrap_or_else(|| look.icon(fallback))
}

fn small(look: &Look, value: String, ink: Color) -> El {
    text(value).font(form::font(look, SMALL_EM)).color(ink)
}

/// A detail's label column takes the widest label, as GTK's grid did.
fn detail_labels(look: &Look, item: &ReviewItem) -> (Vec<String>, f32) {
    let mut labels = vec![tr("On disk")];
    if matches!(item.inside, Some(Inside::Contains(_))) {
        labels.insert(0, tr("Contains"));
    }
    let font = form::font(look, SMALL_EM);
    let width = labels
        .iter()
        .map(|label| rune::text::measure(label, &[], font, None).0.ceil())
        .fold(0.0, f32::max);
    (labels, width)
}

fn detail_row(look: &Look, label: String, label_w: f32, value: El) -> El {
    row()
        .w_full()
        .items_start()
        .gap(DETAIL_COLUMN_GAP)
        .child(small(look, label, look.kit.c.text_muted).w(label_w))
        .child(value)
}

fn card_details(look: &Look, item: &ReviewItem) -> El {
    let c = &look.kit.c;
    let (labels, label_w) = detail_labels(look, item);
    let mut labels = labels.into_iter();
    let mut details = col().w_full().mt(SECTION_MARGIN).gap(DETAIL_ROW_GAP);
    match &item.inside {
        Some(Inside::Contains(contents)) => {
            let value = small(look, contents.clone(), c.text_base)
                .key("contents")
                .truncate()
                .grow(1.0)
                .min_w(0.0);
            let label = labels.next().unwrap_or_default();
            details = details.child(detail_row(look, label, label_w, value));
        }
        Some(Inside::Status(status)) => {
            details = details.child(
                small(look, status.clone(), c.text_base)
                    .key("status")
                    .wrap_anywhere()
                    .w_full(),
            );
        }
        None => {}
    }
    let disk_name = small(look, item.entry.display_name.clone(), c.text_base)
        .key("disk-name")
        .selectable(true)
        .truncate_middle()
        .grow(1.0)
        .min_w(0.0)
        .description(item.entry.display_name.clone());
    let label = labels.next().unwrap_or_default();
    details.child(detail_row(look, label, label_w, disk_name))
}

fn action_button(look: &Look, key: String, label: String, index: usize, action: Action) -> El {
    let kit = &look.kit;
    let accent = kit.c.bg_accent;
    let ink = kit.c.text_accent;
    let font = form::font(look, 1.0);
    let shown = label.clone();
    Button::new(label)
        .variant(ButtonVariant::Ghost)
        .label_with(move |_, _| text(shown.clone()).font(font).color(ink))
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            super::run_review_action(app, index, action, tx);
        })
        .build(kit)
        .key(key)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .h(ACTION_HEIGHT)
        .px(ACTION_PAD_X)
        .radius(look.round(ACTION_RADIUS))
        .border_layout()
        .fill(kit.alpha(accent, 0.12))
        .border(1.0, kit.alpha(accent, 0.6))
        .hover_fill(kit.alpha(accent, 0.22))
        .hover_border(accent)
        .press_fill(kit.alpha(accent, 0.32))
        .focus_ring(2.0, 1.0, accent.alpha(0.5))
}

fn card_actions(look: &Look, prefix: &str, index: usize, item: &ReviewItem) -> El {
    let mut actions = row().self_center().gap(ACTION_GAP);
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

fn card_body(look: &Look, item: &ReviewItem) -> El {
    let c = &look.kit.c;
    let mut body = col().grow(1.0).min_w(0.0).gap(BODY_GAP).child(
        text(heading(item.kind))
            .key("heading")
            .font(TextStyle {
                weight: 600.0,
                ..form::font(look, 1.0)
            })
            .color(c.text_base)
            .wrap_anywhere()
            .w_full(),
    );
    if let Some(seconds) = item.modified {
        let formatted = modified_date_for_seconds(seconds, DateDisplay::Full);
        body = body.child(small(look, formatted, c.text_muted).key("date").w_full());
    }
    body.child(
        text(explanation(item.kind))
            .key("explanation")
            .font(form::font(look, TEXT_EM))
            .color(c.text_muted)
            .wrap_anywhere()
            .w_full()
            .mt(SECTION_MARGIN),
    )
    .child(card_details(look, item))
}

fn leftover_card(look: &Look, prefix: &str, index: usize, item: &ReviewItem) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    row()
        .key(format!("{prefix}-item-{index}"))
        .w_full()
        .gap(CARD_GAP)
        .padding(CARD_PAD)
        .radius(look.round(CARD_RADIUS))
        .fill(c.bg_base.mix(look.fill.muted, CARD_MUTED_MIX))
        .border(
            1.0,
            kit.alpha(c.std_border, c.std_border.a * CARD_BORDER_ALPHA),
        )
        .border_layout()
        .child(
            icon(entry_art(look, &item.entry), CARD_ICON)
                .key("icon")
                .color(c.icon_accent)
                .self_start()
                .a11y_hidden(),
        )
        .child(card_body(look, item))
        .child(card_actions(look, prefix, index, item))
}

fn list_min_height(look: &Look, has_items: bool) -> f32 {
    if !has_items {
        return 0.0;
    }
    let line = typography::line_of(look.kit.ty.ui).max(CARD_ICON);
    (line * 2.0 + 2.0 * (CARD_PAD + LIST_PAD_Y)).min(LIST_MAX_HEIGHT)
}

fn item_list(look: &Look, review: &Review, key: &str) -> El {
    let kit = &look.kit;
    let cards = col()
        .w_full()
        .py(LIST_PAD_Y)
        .px(LIST_PAD_X)
        .gap(LIST_GAP)
        .children(
            review
                .items
                .iter()
                .enumerate()
                .map(|(index, item)| leftover_card(look, key, index, item)),
        );
    let radius = look.round(LIST_RADIUS);
    let tint = look.fill.highlight;
    let viewport = col()
        .key(format!("{key}-items"))
        .w_full()
        .shrink()
        .min_h(list_min_height(look, !review.items.is_empty()))
        .max_h(LIST_MAX_HEIGHT)
        .radius(radius)
        .clip_rounded(radius)
        .fill(kit.alpha(tint, tint.a * LIST_FILL_ALPHA))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(cards);
    kit.scroll_bar(viewport)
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
