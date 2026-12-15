// SPDX-License-Identifier: MIT

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use strata_components::{
    dialog::{Focus, MESSAGE_WIDTH, StrataDialog},
    footer,
};
use strata_core::{
    i18n::{count, tr},
    model::Location,
};
use strata_desktop::keys::{self, Keys, bindings::SPACE};
use strata_kit::icons::IconName;

use super::{choose, clear, close, open};
use crate::{App, buttons, clipboard::paths, details, listing, menus, shell, slots::Frame};

fn summary(app: &App) -> String {
    let basket = &app.basket;
    format!(
        "{} · {}",
        count("items", basket.items.len()),
        basket.size_label()
    )
}

pub(crate) fn counter(app: &App) -> Option<El> {
    let total = app.basket.items.len();
    if !app.basket.selecting || total == 0 || app.browser.is_chooser_mode() {
        return None;
    }
    let kit = app.look.accent_icon_kit();
    let accent = kit.c.icon_accent;
    let button = Button::new(total.to_string())
        .icon(app.look.icon(IconName::Check))
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(open)
        .build(&kit)
        .fill(kit.alpha(accent, footer::PILL_FILL_ALPHA))
        .border(1.0, kit.alpha(accent, footer::PILL_BORDER_ALPHA))
        .label(format!("{} · {}", tr("Basket"), count("items", total)))
        .description(tr("Open file basket"));
    Some(buttons::on_return("header-basket", button))
}

pub(crate) fn indicator(app: &App) -> Option<El> {
    if app.basket.selecting || app.basket.items.is_empty() || app.browser.is_chooser_mode() {
        return None;
    }
    let label = format!("{} · {}", tr("Basket"), summary(app));
    let kit = &app.look.kit;
    let font = kit.ty.small;
    let ink = kit.c.text_muted;
    let button = Button::new(label.clone())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label_with(move |_, _| {
            text(label.clone())
                .font(font)
                .color(ink)
                .truncate()
                .min_w(0.0)
                .a11y_hidden()
        })
        .on_press(open)
        .build(kit)
        .shrink()
        .min_w(0.0)
        .description(tr("Open file basket"));
    Some(buttons::on_return("basket", button))
}

fn remove_item(app: &mut App, index: usize, location: &Location, tx: &mut Tx) {
    let basket = &mut app.basket;
    let matches = basket
        .items
        .get(index)
        .is_some_and(|item| &item.entry.location == location);
    if !matches {
        return;
    }
    if basket.items.len() == 1 {
        clear(app);
        return;
    }
    let remaining = basket.items.len() - 1;
    basket.items.remove(index);
    basket.pane = None;
    basket.changed();
    if app.basket.selecting {
        super::selection::sync_all_fills(app);
    }
    if tx.by_keys() {
        let next = index.min(remaining - 1);
        tx.focus(format!("basket-remove-{next}"), true);
    }
}

fn item_row(app: &App, index: usize, height: f32) -> El {
    let item = &app.basket.items[index];
    let look = &app.look;
    let kit = &look.kit;
    let parent = item
        .entry
        .location
        .parent()
        .as_ref()
        .map(menus::compact_path)
        .unwrap_or_default();
    let glyph = if item.entry.is_directory() {
        IconName::Folder
    } else {
        IconName::File
    };
    let remove = rust_i18n::t!(
        "Remove %{name} from basket",
        name = &item.entry.display_name
    )
    .into_owned();
    let location = item.entry.location.clone();
    let details = col()
        .grow(1.0)
        .min_w(0.0)
        .child(
            text(item.entry.display_name.clone())
                .font(kit.ty.ui)
                .color(kit.c.text_base)
                .w_full()
                .truncate_middle(),
        )
        .child(
            text(parent.clone())
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .w_full()
                .truncate_middle(),
        );
    let button = IconButton::new(look.icon(IconName::Close))
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label(remove.clone())
        .help(remove)
        .on_press_tx(move |app: &mut App, tx: &mut Tx| remove_item(app, index, &location, tx))
        .build(kit)
        .description(parent);
    row()
        .w_full()
        .h(height)
        .items_center()
        .gap(look.space.sm)
        .child(
            icon(look.icon(glyph), look.frame.control * 0.65)
                .color(kit.c.icon_accent)
                .a11y_hidden(),
        )
        .child(details)
        .children(listing::known(&item.entry.child_count).map(|n| {
            text(details::item_count(n))
                .key("child-count")
                .font(kit.ty.small)
                .color(kit.c.text_muted)
        }))
        .child(buttons::on_return(format!("basket-remove-{index}"), button))
}

fn list(app: &App) -> El {
    let look = &app.look;
    let basket = &app.basket;
    let height = look.frame.control * 2.0;
    let rows = col()
        .key("basket-rows")
        .w_full()
        .min_w(0.0)
        .pr(look.space.lg)
        .growth(GrowthSpec::default())
        .virtual_rows(
            basket.items.len(),
            height,
            |_: &App, index| format!("basket-item-{index}").into(),
            move |app: &App, index| item_row(app, index, height),
        )
        .virtual_rows_version(basket.revision);
    let visible = u8::try_from(basket.items.len()).unwrap_or(u8::MAX).min(6);
    let viewport = col()
        .key("basket-list")
        .w_full()
        .h(f32::from(visible) * height)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(rows);
    look.kit.scroll_bar(viewport)
}

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let basket = &app.basket;
    if !basket.open {
        if basket.mounted {
            StrataDialog::new("basket-review", tr("File basket"), close)
                .open(false)
                .build(&app.look, frame.layer);
        }
        return None;
    }
    let mut dialog = StrataDialog::new("basket-review", tr("File basket"), close)
        .open(true)
        .initial_focus(Focus::Close)
        .default_button(false)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    if basket.items.is_empty() {
        let hint = if shell::preferences(app).tenxer_mode {
            format!(
                "{} · {}",
                keys::label(&Keys::One(SPACE.shown())),
                tr("Toggle the focused item and move down")
            )
        } else {
            tr("Choose Add to basket from a file or folder’s menu.")
        };
        dialog = dialog.message(hint).primary(tr("Close"), close);
    } else {
        dialog = dialog
            .subtitle(summary(app))
            .flex_body(true)
            .child(list(app))
            .action("clear", tr("Clear"), clear)
            .secondary(tr("Move to…"), |app| choose(app, true))
            .secondary_enabled(
                basket
                    .items
                    .iter()
                    .all(|i| paths::can_remove(&i.entry.location)),
            )
            .primary(tr("Copy to…"), |app| choose(app, false));
    }
    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }
    dialog.build(&app.look, frame.layer);
    None
}
