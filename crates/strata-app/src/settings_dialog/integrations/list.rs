// SPDX-License-Identifier: MIT

//! The list of integrations: a row with a switch for each installed one, and a row with an
//! Install button for each one the bundled catalog or the community list offers.

use std::rc::Rc;

use rune::{El, col, text};
use rune_kit::headless::Disclosure;
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};

use super::{
    CatalogRow, install_entry, install_key, installed,
    library::{Listed, Shown, Source, State, category_label},
    requirements, toggle_row,
    view::{IconLabelButton, icon_label_button, logo_tile, note_text},
};
use crate::{
    App,
    settings_dialog::{
        controls::{PageCtx, group_card, row_pad},
        extras, fonts,
        library::{self as shared, Face},
        plugins::{BadgeTone, badge_pill},
    },
};

pub(super) const NO_MATCH_KEY: &str = "integrations-no-match";
pub(super) const EMPTY_KEY: &str = "integrations-empty";

pub(super) fn trigger_key(id: &str) -> String {
    format!("integration-{id}-select")
}

pub(super) fn build_list(ctx: PageCtx<'_>, shown: &Shown<'_>) -> Vec<El> {
    let app = ctx.app;
    let look = &app.look;
    let searching = app.settings_dialog.search.searching();
    // Until the folder was looked at, "No integrations installed" would be a guess.
    if !app.settings_dialog.integrations.loaded {
        return Vec::new();
    }
    if shown.rows.is_empty() {
        if searching {
            return Vec::new();
        }
        let empty = if shown.total == 0 {
            none_installed(ctx)
        } else {
            shared::no_match(look, NO_MATCH_KEY, tr("No matching integrations"))
        };
        return list_card(look, vec![Some(empty)]).into_iter().collect();
    }
    let rows = shown.rows.iter().map(|listed| Some(row(ctx, listed)));
    let card = list_card(look, rows.collect());
    // The toolbar heads the list, except in a search of Settings, which hides it.
    let card = card.map(|card| if searching { card.mt(12.0) } else { card });
    card.into_iter().collect()
}

/// Keyed, because the toolbar above it comes and goes with a search of Settings.
fn list_card(look: &Look, rows: Vec<Option<El>>) -> Option<El> {
    group_card(look, rows).map(|card| card.key("integrations-list"))
}

fn none_installed(ctx: PageCtx<'_>) -> El {
    let look = &ctx.app.look;
    let nothing_offered = extras::list_loaded(ctx.app)
        .then(|| note_text(look, tr("There are no community integrations yet."), false));
    col()
        .key(EMPTY_KEY)
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(6.0)
        .child(
            text(tr("No integrations installed"))
                .font(fonts::title(look))
                .color(look.kit.c.text_base),
        )
        .children(nothing_offered)
}

fn row(ctx: PageCtx<'_>, listed: &Listed<'_>) -> El {
    let app = ctx.app;
    let look = &app.look;
    let id = listed.id;
    let expanded = app.settings_dialog.integrations.expanded.contains(id);
    let row_key = format!("integration-{id}");
    let face = Face {
        title: text(listed.name.clone())
            .font(fonts::title(look))
            .color(look.kit.c.text_base)
            .truncate(),
        logo: Some(logo_tile(look, listed.logo, listed.category)),
        version: listed.version.clone(),
        category: category_label(listed.category),
        badges: badges(app, listed),
        description: listed.description.clone(),
    };
    let toggle_id = id.to_owned();
    let (trigger, drawer) = Disclosure::new(&row_key, expanded)
        .trigger_key(trigger_key(id))
        .content_key(format!("integration-{id}-drawer"))
        .label(rust_i18n::t!("Select %{name}", name = listed.name).into_owned())
        .trigger(shared::row_face(look, face, expanded))
        .content_with(|| drawer(ctx, listed))
        .on_toggle_tx(move |app: &mut App, tx| {
            toggle_row(app, &toggle_id);
            tx.focus(trigger_key(&toggle_id), tx.by_keys() || tx.focus_visible());
        })
        .build_parts();
    let header = shared::row_header(ctx, trigger, controls(app, listed), expanded);
    col()
        .key(row_key)
        .w_full()
        .min_w(0.0)
        .child(header)
        .children(shared::under_header(
            ctx,
            (expanded, true),
            alerts(app, listed),
        ))
        .children(drawer)
}

fn badges(app: &App, listed: &Listed<'_>) -> Vec<El> {
    let look = &app.look;
    let badge = |label: &str, tone| badge_pill(look, tr(label), tone);
    let mut badges = Vec::new();
    match listed.source {
        Source::Bundled => badges.push(badge("Bundled", BadgeTone::Muted)),
        Source::Manual => badges.push(badge("plugin_source.local", BadgeTone::Muted)),
        Source::Community => {}
    }
    if listed.has_update() {
        badges.push(badge("Update available", BadgeTone::Accent));
    }
    if listed.source == Source::Community && extras::integration_unmaintained(app, listed.id) {
        badges.push(badge("Unmaintained", BadgeTone::Warning));
    }
    if requirements::missing(&app.settings_dialog.integrations, listed.id) == Some(true) {
        badges.push(badge("Missing requirements", BadgeTone::Warning));
    }
    badges
}

/// The switch and buttons of an installed integration, or the button that installs it.
fn controls(app: &App, listed: &Listed<'_>) -> El {
    let look = &app.look;
    let state = &app.settings_dialog.integrations;
    let id = listed.id;
    match &listed.state {
        State::Installed(data) => {
            let locked = state.busy.contains_key(id) || state.confirmations.contains_key(id);
            installed::row_actions(look, (id, &listed.name), data, locked)
        }
        State::Bundled(row) => install_button(app, row, &listed.name),
        State::Community(entry) => extras::integration_install_button(app, entry),
    }
}

fn install_button(app: &App, row: &CatalogRow, name: &str) -> El {
    let entry = row.entry.clone();
    let busy = app
        .settings_dialog
        .integrations
        .busy
        .contains_key(&entry.id);
    icon_label_button(
        &app.look,
        IconLabelButton {
            key: install_key(&entry.id),
            icon: IconName::Downloads,
            label: tr("Install"),
            accessible: rust_i18n::t!("Install %{name}", name = name).into_owned(),
            disabled: !entry.supported || busy,
            on_press: Rc::new(move |app, tx| install_entry(app, entry.clone(), tx)),
        },
    )
}

/// What the buttons in the header led to or wait on, and why Install cannot be pressed. A
/// closed row shows it too: the buttons are in the row, not in the drawer.
fn alerts(app: &App, listed: &Listed<'_>) -> Vec<El> {
    let look = &app.look;
    let state = &app.settings_dialog.integrations;
    let id = listed.id;
    let mut items = Vec::new();
    if listed.installed().is_none() && !listed.supported {
        let newer = tr("Update Strata to install this integration.");
        items.push(note_text(look, newer, false).key(format!("integration-{id}-unsupported")));
    }
    let failures = [
        state.row_messages.get(id),
        extras::integration_message(app, id),
    ];
    let failures = failures.into_iter().flatten().enumerate();
    items.extend(failures.map(|(at, message)| {
        note_text(look, message.clone(), true).key(format!("integration-{id}-message-{at}"))
    }));
    if let Some(pending) = state.confirmations.get(id) {
        items.push(installed::confirmation_bar(look, id, pending));
    }
    items.extend(extras::integration_review(app, id));
    items
}

/// The opened row: what the integration does, where it came from and what it needs.
fn drawer(ctx: PageCtx<'_>, listed: &Listed<'_>) -> El {
    let app = ctx.app;
    let look = &app.look;
    let state = &app.settings_dialog.integrations;
    let id = listed.id;
    let description = if listed.description.is_empty() {
        id.to_owned()
    } else {
        listed.description.clone()
    };
    let installed = listed.installed();
    let origin = installed.map(|installed| {
        note_text(look, tr(installed.origin), false).key(format!("integration-{id}-origin"))
    });
    let maintainer = (listed.source == Source::Community)
        .then(|| extras::integration_maintainer(app, id))
        .flatten()
        .map(|note| note_text(look, note, false));
    let notes = installed.into_iter().flat_map(|installed| &installed.notes);
    let notes = notes.map(|note| note_text(look, note.clone(), false));
    let needs = listed
        .checked
        .then(|| requirements::details(look, state, id));
    col()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(app))
        .gap(look.space.sm)
        .fill(look.kit.alpha(look.kit.c.bg_accent, 0.04))
        .child(
            text(description)
                .font(fonts::description(look))
                .color(look.kit.c.text_base)
                .wrap(),
        )
        .children(origin)
        .children(maintainer)
        .children(notes)
        .children(needs)
}
