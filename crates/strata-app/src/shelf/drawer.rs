// SPDX-License-Identifier: MIT

use rune::{El, Mods, Tx};
use rune_kit::{Button, ButtonVariant, ControlSize};
use strata_components::{
    contract::dnd::{DropAction, DropActions, DropHover, DropOffer, DropZone},
    footer,
    shelf_drawer::{LIST_KEY, ShelfDrawer, ShelfIntent, ShelfLabels, ShelfState},
};
use strata_core::i18n::{count, tr};
use strata_desktop::keys::Active;
use strata_kit::icons::IconName;

use super::{PART, close, empty, leave, reveal, take_out, transfer_here};
use crate::{App, buttons, commands, dnd, menus, shell};

const COUNTER_KEY: &str = "header-shelf";

fn state(app: &App) -> &ShelfState {
    &app.shelf.drawer
}

fn state_mut(app: &mut App) -> &mut ShelfState {
    &mut app.shelf.drawer
}

fn labels(app: &App) -> ShelfLabels {
    let shelf = &app.shelf;
    let mut labels = ShelfLabels::default();
    labels.title = tr("Shelf");
    labels.summary = match shelf.items.len() {
        0 => String::new(),
        total => rust_i18n::t!(
            "%{items} · %{size}",
            items = count("items", total),
            size = shelf.size_label()
        )
        .into_owned(),
    };
    labels.hint = tr("Drag files here, or choose Add to shelf from a file or folder’s menu.");
    labels.status = super::destination(app)
        .map(|folder| {
            rust_i18n::t!("Into %{folder}", folder = menus::compact_path(&folder)).into_owned()
        })
        .unwrap_or_default();
    if shelf.pending.any() || shelf.revealing.is_some() {
        labels.status = tr("Checking…");
    }
    labels.copy_here = tr("Copy here");
    labels.move_here = tr("Move here");
    labels.take_out = tr("Take off the shelf");
    labels.empty = tr("Empty the shelf");
    labels.close = tr("Close the shelf");
    labels.list = tr("Shelf items");
    labels
}

fn view(app: &App) -> ShelfDrawer<App> {
    let letters = !shell::live_keys(app).type_to_search_active();
    let ready = super::destination(app).is_some() && !app.shelf.pending.any();
    ShelfDrawer::new(state, state_mut, |app: &App| &app.look)
        .labels(labels(app))
        .letters(letters)
        .transfers(ready, ready)
        .pending(app.shelf.pending.any())
        .drops(dnd::binder(app), drop_action)
        .before_keys(commands::before_view)
        .on_drag_phase(|app: &mut App, d, key, tx| dnd::drag_phase(app, d, key, tx))
        .on_intent(heard)
}

/// The drawer, for the shell to put after the files.
pub(crate) fn panel(app: &App) -> Option<El> {
    (app.shelf.drawer.is_open() && !app.browser.is_chooser_mode()).then(|| view(app).build(app))
}

pub(super) fn tick(app: &mut App, tx: &mut Tx) -> bool {
    if !app.shelf.drawer.is_open() || app.shelf.drawer.is_empty() {
        return false;
    }
    view(app).tick(app, tx)
}

/// Gives the drawer's list the keyboard, with its cursor on a row.
pub(super) fn take_keys(app: &mut App, tx: &mut Tx) {
    if app.shelf.drawer.is_empty() {
        return;
    }
    app.shelf.drawer.enter();
    tx.focus_when_shown(LIST_KEY, true);
}

/// Keeps the keyboard in the drawer after rows left it: on the list, or on Close once the list
/// is gone.
pub(super) fn keep_keys(app: &mut App, tx: &mut Tx) {
    if app.shelf.drawer.is_empty() {
        tx.focus_when_shown("shelf-close", true);
    } else {
        take_keys(app, tx);
    }
}

fn heard(app: &mut App, intent: ShelfIntent, tx: &mut Tx) {
    match intent {
        ShelfIntent::Close => close(app, tx),
        ShelfIntent::Leave => leave(app, tx),
        ShelfIntent::Reveal(id) => reveal::start(app, id),
        ShelfIntent::CopyHere => {
            transfer_here(app, false);
        }
        ShelfIntent::MoveHere => {
            transfer_here(app, true);
        }
        other => changed(app, other, tx),
    }
    shell::settle(app, tx);
}

/// The intents that change what the shelf holds, or carry its rows away.
fn changed(app: &mut App, intent: ShelfIntent, tx: &mut Tx) {
    let removed = match intent {
        ShelfIntent::Empty => empty(app),
        ShelfIntent::TakeOut(ids) => take_out(app, &ids) > 0,
        ShelfIntent::BeginDrag(ids, _) => {
            let dragged = app.shelf.items.iter().filter(|item| {
                ids.contains(&item.id) && item.verified && !app.shelf.checking(item.id)
            });
            let snapshot = super::Snapshot::capture(dragged);
            app.shelf.supersede_reveal();
            if snapshot.entries.len() != ids.len() {
                super::unavailable(app);
                return;
            }
            dnd::begin_shelf(app, snapshot, tx);
            false
        }
        ShelfIntent::Dropped(dropped) => {
            if let Some(sources) = dnd::dropped_sources(&dropped.data) {
                super::add_drop(app, sources);
            }
            false
        }
        _ => false,
    };
    if removed {
        keep_keys(app, tx);
    }
}

/// Whether the shelf takes what a drag carries. Taking is noting where the files are, so the
/// drag's source keeps them: the action is never a move.
pub(super) fn drop_action(app: &App, offer: &DropOffer, _: Mods) -> Option<DropAction> {
    if app.browser.is_chooser_mode() || !dnd::refers_to_files(app) {
        return None;
    }
    let takes = match dnd::hovering_locations(app, offer) {
        Some(locations) => app.shelf.takes(&locations),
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
        app.shelf.counter_hover = false;
        if let Some(sources) = dnd::dropped_sources(&dropped.data) {
            super::add_drop(app, sources);
        }
        shell::settle(app, tx);
    })
    .on_hover(|app: &mut App, hover, _: &DropOffer, _: &mut Tx| {
        app.shelf.counter_hover = hover == DropHover::Accepting;
    })
    .action(drop_action)
}

/// The header's shelf pill: how many items it holds. It shows while the shelf holds
/// anything, while its drawer is open, and while files are dragged in this window, when it is
/// where to drop them.
pub(crate) fn counter(app: &App) -> Option<El> {
    if app.browser.is_chooser_mode() {
        return None;
    }
    let total = app.shelf.items.len();
    let open = app.shelf.drawer.is_open();
    if total == 0 && !app.shelf.pending.any() && !open && !dnd::dragging_files(app) {
        return None;
    }
    let kit = app.look.accent_icon_kit();
    let accent = kit.c.icon_accent;
    let lit = open || app.shelf.counter_hover;
    let (fill, border) = if lit {
        (footer::PILL_BORDER_ALPHA, 1.0)
    } else {
        (footer::PILL_FILL_ALPHA, footer::PILL_BORDER_ALPHA)
    };
    let described = if open {
        tr("Close the shelf")
    } else {
        tr("Open the shelf")
    };
    let button = Button::new(if app.shelf.pending.any() {
        tr("Checking…")
    } else {
        total.to_string()
    })
    .icon(app.look.icon(IconName::PackagePlus))
    .variant(ButtonVariant::Ghost)
    .control_size(ControlSize::Small)
    .pressed(open)
    .on_press(|app: &mut App, tx: &mut Tx| {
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
    .label(rust_i18n::t!("Shelf: %{items}", items = count("items", total)).into_owned())
    .description(described);
    let button = buttons::on_return(COUNTER_KEY, button);
    Some(dnd::binder(app).drop_zone_keyed(button, COUNTER_KEY, counter_zone()))
}

/// Whether the keyboard is in the drawer.
pub(super) fn has_keys(app: &App, tx: &Tx) -> bool {
    commands::Situation::of(app, tx).within(PART)
}
