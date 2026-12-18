// SPDX-License-Identifier: MIT

use rune::{El, Mods, Tx};
use rune_kit::{Button, ButtonVariant, ControlSize};
use strata_components::{
    basket_drawer::{BasketDrawer, BasketIntent, BasketLabels, BasketState, LIST_KEY},
    contract::dnd::{DropAction, DropActions, DropHover, DropOffer, DropZone},
    footer,
};
use strata_core::i18n::{count, tr};
use strata_desktop::keys::Active;
use strata_kit::icons::IconName;

use super::{PART, add_locations, close, empty, leave, reveal, take_out, transfer_here};
use crate::{App, buttons, commands, dnd, menus, shell};

const COUNTER_KEY: &str = "header-basket";

fn state(app: &App) -> &BasketState {
    &app.basket.drawer
}

fn state_mut(app: &mut App) -> &mut BasketState {
    &mut app.basket.drawer
}

fn labels(app: &App) -> BasketLabels {
    let basket = &app.basket;
    let mut labels = BasketLabels::default();
    labels.title = tr("Basket");
    labels.summary = match basket.items.len() {
        0 => String::new(),
        total => rust_i18n::t!(
            "%{items} · %{size}",
            items = count("items", total),
            size = basket.size_label()
        )
        .into_owned(),
    };
    labels.hint = tr("Drag files here, or choose Add to basket from a file or folder’s menu.");
    labels.status = super::destination(app)
        .map(|folder| {
            rust_i18n::t!("Into %{folder}", folder = menus::compact_path(&folder)).into_owned()
        })
        .unwrap_or_default();
    labels.copy_here = tr("Copy here");
    labels.move_here = tr("Move here");
    labels.take_out = tr("Take out of the basket");
    labels.empty = tr("Empty the basket");
    labels.close = tr("Close the basket");
    labels.list = tr("Basket items");
    labels
}

fn view(app: &App) -> BasketDrawer<App> {
    let letters = !shell::live_keys(app).type_to_search_active();
    let ready = super::destination(app).is_some();
    BasketDrawer::new(state, state_mut, |app: &App| &app.look)
        .labels(labels(app))
        .letters(letters)
        .transfers(ready, ready)
        .drops(dnd::binder(app), drop_action)
        .before_keys(commands::before_view)
        .on_drag_phase(|app: &mut App, d, key, tx| dnd::drag_phase(app, d, key, tx))
        .on_intent(heard)
}

/// The drawer, for the shell to put after the files.
pub(crate) fn panel(app: &App) -> Option<El> {
    (app.basket.drawer.is_open() && !app.browser.is_chooser_mode()).then(|| view(app).build(app))
}

pub(super) fn tick(app: &mut App, tx: &mut Tx) -> bool {
    if !app.basket.drawer.is_open() || app.basket.drawer.is_empty() {
        return false;
    }
    view(app).tick(app, tx)
}

/// Gives the drawer's list the keyboard, with its cursor on a row.
pub(super) fn take_keys(app: &mut App, tx: &mut Tx) {
    if app.basket.drawer.is_empty() {
        // The drawer covers the preview: the keyboard cannot stay in what no longer shows.
        if commands::Situation::of(app, tx).within("preview") {
            leave(app, tx);
        }
        return;
    }
    app.basket.drawer.enter();
    tx.focus_when_shown(LIST_KEY, true);
}

/// Keeps the keyboard in the drawer after rows left it: on the list, or on Close once the list
/// is gone.
pub(super) fn keep_keys(app: &mut App, tx: &mut Tx) {
    if app.basket.drawer.is_empty() {
        tx.focus_when_shown("basket-close", true);
    } else {
        take_keys(app, tx);
    }
}

fn heard(app: &mut App, intent: BasketIntent, tx: &mut Tx) {
    match intent {
        BasketIntent::Close => close(app, tx),
        BasketIntent::Leave => leave(app, tx),
        BasketIntent::Reveal(id) => reveal(app, id),
        BasketIntent::CopyHere => {
            transfer_here(app, false);
        }
        BasketIntent::MoveHere => {
            transfer_here(app, true);
        }
        other => changed(app, other, tx),
    }
    shell::settle(app, tx);
}

/// The intents that change what the basket holds, or carry its rows away.
fn changed(app: &mut App, intent: BasketIntent, tx: &mut Tx) {
    let removed = match intent {
        BasketIntent::Empty => empty(app),
        BasketIntent::TakeOut(ids) => take_out(app, &ids) > 0,
        BasketIntent::BeginDrag(ids, _) => {
            let items = app.basket.items.iter();
            let dragged = items.filter(|item| ids.contains(&item.id));
            let entries = dragged.map(|item| item.entry.clone()).collect();
            dnd::begin_entries(app, entries, 1.0, tx);
            false
        }
        BasketIntent::Dropped(dropped) => {
            if let Some(locations) = dnd::dropped_locations(&dropped.data) {
                add_locations(app, locations);
            }
            false
        }
        _ => false,
    };
    if removed {
        keep_keys(app, tx);
    }
}

/// Whether the basket takes what a drag carries. Taking is noting where the files are, so the
/// drag's source keeps them: the action is never a move.
pub(super) fn drop_action(app: &App, offer: &DropOffer, _: Mods) -> Option<DropAction> {
    if app.browser.is_chooser_mode() || !dnd::refers_to_files(app) {
        return None;
    }
    let takes = match dnd::hovering_locations(app, offer) {
        Some(locations) => app.basket.takes(&locations),
        // Another process's files, unread until the drop.
        None => dnd::offers_uris(offer),
    };
    if !takes {
        return None;
    }
    [
        (DropActions::COPY, DropAction::Copy),
        (DropActions::LINK, DropAction::Link),
    ]
    .into_iter()
    .find(|(allowed, _)| offer.actions.contains(*allowed))
    .map(|(_, action)| action)
}

fn counter_zone() -> DropZone<App> {
    DropZone::new(|app: &mut App, dropped, tx: &mut Tx| {
        app.basket.counter_hover = false;
        if let Some(locations) = dnd::dropped_locations(&dropped.data) {
            add_locations(app, locations);
        }
        shell::settle(app, tx);
    })
    .on_hover(|app: &mut App, hover, _: &DropOffer, _: &mut Tx| {
        app.basket.counter_hover = hover == DropHover::Accepting;
    })
    .action(drop_action)
}

/// The header's basket pill: how many items it holds. It shows while the basket holds
/// anything, while its drawer is open, and while files are dragged in this window, when it is
/// where to drop them.
pub(crate) fn counter(app: &App) -> Option<El> {
    if app.browser.is_chooser_mode() {
        return None;
    }
    let total = app.basket.items.len();
    let open = app.basket.drawer.is_open();
    if total == 0 && !open && !dnd::dragging_files(app) {
        return None;
    }
    let kit = app.look.accent_icon_kit();
    let accent = kit.c.icon_accent;
    let lit = open || app.basket.counter_hover;
    let (fill, border) = if lit {
        (footer::PILL_BORDER_ALPHA, 1.0)
    } else {
        (footer::PILL_FILL_ALPHA, footer::PILL_BORDER_ALPHA)
    };
    let described = if open {
        tr("Close the basket")
    } else {
        tr("Open the basket")
    };
    let button = Button::new(total.to_string())
        .icon(app.look.icon(IconName::PackagePlus))
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .pressed(open)
        .on_press_tx(|app: &mut App, tx: &mut Tx| {
            if super::is_open(app) {
                close(app, tx);
            } else {
                super::open(app, tx);
            }
            shell::settle(app, tx);
        })
        .build(&kit)
        .fill(kit.alpha(accent, fill))
        .border(1.0, kit.alpha(accent, border))
        .label(rust_i18n::t!("Basket: %{items}", items = count("items", total)).into_owned())
        .description(described);
    let button = buttons::on_return(COUNTER_KEY, button);
    Some(dnd::binder(app).drop_zone_keyed(button, COUNTER_KEY, counter_zone()))
}

/// Whether the keyboard is in the drawer.
pub(super) fn has_keys(app: &App, tx: &Tx) -> bool {
    commands::Situation::of(app, tx).within(PART)
}
