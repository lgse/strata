// SPDX-License-Identifier: MIT

use std::collections::VecDeque;

use rune::{El, Tx};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::{
    i18n::{count, tr},
    model::Location,
};
use strata_fs::services::VolumeRelation;
use strata_kit::icons::IconName;

use crate::{
    App,
    commands::Holds,
    conflict_dialog, shell,
    slots::{Frame, Later, Part, Place, Scope, Setup},
    transfer,
};

#[cfg(test)]
mod tests;

pub(crate) fn cross_volume_drop_description(volume: VolumeRelation) -> &'static str {
    match volume {
        VolumeRelation::Different => "The destination is on a different device.",
        VolumeRelation::Same | VolumeRelation::Unknown => {
            "Strata could not determine whether the destination is on the same device."
        }
    }
}

struct Queued {
    reply: Option<strata_platform::dnd::AskReply>,
    destination: Location,
    sources: Vec<Location>,
    volume: VolumeRelation,
}

struct Shown {
    reply: Option<strata_platform::dnd::AskReply>,
    destination: Location,
    sources: Vec<Location>,
    volume: VolumeRelation,
    generation: u64,
    pending: bool,
}

pub(crate) struct DropDialog {
    later: Later<App>,
    shown: Option<Shown>,
    queued: VecDeque<Queued>,
    open: bool,
    opened: u64,
}

impl Part for DropDialog {
    const PLACE: Place<App> = Place::Dialogs(build);
    const SCOPE: Scope = Scope::Tab;

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            shown: None,
            queued: VecDeque::new(),
            open: false,
            opened: 0,
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.drop_dialog
            .open
            .then_some(Holds::Modal { field: false })
    }
}

fn open_prompt(dialog: &mut DropDialog, item: Queued) {
    dialog.opened += 1;
    let generation = dialog.opened;
    dialog.shown = Some(Shown {
        reply: item.reply,
        destination: item.destination,
        sources: item.sources,
        volume: item.volume,
        generation,
        pending: true,
    });
    dialog.open = true;
}

fn open_next(app: &mut App) -> bool {
    let dialog = &mut app.drop_dialog;
    if dialog.open {
        return false;
    }
    let Some(next) = dialog.queued.pop_front() else {
        return false;
    };
    open_prompt(dialog, next);
    true
}

/// Opens the `"Copy or move?"` prompt for `sources` dropped onto `destination`.
pub(crate) fn prompt(
    app: &mut App,
    destination: Location,
    sources: Vec<Location>,
    volume: VolumeRelation,
) {
    if sources.is_empty() {
        return;
    }
    let dialog = &mut app.drop_dialog;
    let item = Queued {
        reply: app.dnd.reply.take(),
        destination,
        sources,
        volume,
    };
    if dialog.open || !dialog.queued.is_empty() {
        dialog.queued.push_back(item);
        if !dialog.open {
            let later = dialog.later.clone();
            later.then(|app, _| open_next(app));
        }
        return;
    }
    open_prompt(dialog, item);
}

pub(crate) fn is_open(app: &App) -> bool {
    app.drop_dialog.open
}

#[cfg(test)]
pub(crate) fn shown_destination(app: &App) -> Option<&Location> {
    app.drop_dialog
        .open
        .then(|| app.drop_dialog.shown.as_ref().map(|s| &s.destination))
        .flatten()
}

fn restore_listing_focus(app: &mut App, tx: &mut Tx) {
    if let Some(view) = shell::view_focus(app)
        && tx.focused() != Some(view)
    {
        tx.focus(view, false);
    }
    app.browser.focus_active();
}

fn dismiss(app: &mut App) {
    if !app.drop_dialog.open {
        return;
    }
    app.drop_dialog.open = false;
    if let Some(shown) = app.drop_dialog.shown.as_mut() {
        shown.pending = false;
        shown.reply.take();
    }
    let later = app.drop_dialog.later.clone();
    later.then(|app, tx| {
        if !open_next(app) && !shell::modal_open(app) {
            restore_listing_focus(app, tx);
        }
        true
    });
}

fn choose(app: &mut App, move_sources: bool) {
    if !app.drop_dialog.open {
        return;
    }
    app.drop_dialog.open = false;
    let Some(shown) = app.drop_dialog.shown.as_mut().filter(|s| s.pending) else {
        return;
    };
    shown.pending = false;
    let destination = shown.destination.clone();
    let sources = shown.sources.clone();
    let reply = shown.reply.take();
    let later = app.drop_dialog.later.clone();
    later.then(move |app, tx| {
        app.dnd.reply = reply;
        transfer::start_drop_transfer(app, destination, sources, move_sources);
        let _ = open_next(app);
        if !shell::modal_open(app) {
            restore_listing_focus(app, tx);
        }
        true
    });
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.drop_dialog;
    let shown = state.shown.as_ref()?;
    let key = format!("drop-confirm-{}", shown.generation);
    let subtitle = rust_i18n::t!(
        "%{items} to %{destination}",
        items = count("items", shown.sources.len()),
        destination = conflict_dialog::compact_display_path(&shown.destination)
    )
    .into_owned();
    let stacked = crate::trash::empty::dialog_open(app)
        || conflict_dialog::is_open(app)
        || app.settings_dialog.dialog_open();
    let mut dialog = StrataDialog::new(key, tr("Copy or move?"), dismiss)
        .open(state.open)
        .stacked(stacked)
        .subtitle(subtitle)
        .icon(IconName::Copy)
        .tone(Tone::Accent)
        .message(tr(cross_volume_drop_description(shown.volume)))
        .action("cancel", tr("Cancel"), dismiss)
        .action("move", tr("Move"), |app| choose(app, true))
        .primary(tr("Copy"), |app| choose(app, false))
        .initial_focus(Focus::Primary)
        .default_button(false)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }
    dialog.build(&app.look, frame.layer);
    None
}
