// SPDX-License-Identifier: MIT

use std::{collections::BTreeSet, rc::Rc};

use rune::{El, Tx, col, row};
use strata_core::i18n::{list, tr};
use strata_desktop::services::extras::{Entry, Kind};
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::PluginDescriptor;

use super::{
    ExtrasState, Page, PluginChange,
    actions::{
        accept_change, cancel_change, cancel_key, confirm_key, install_plugin, remove_key,
        remove_plugin, restore_key, restore_plugin, update_key,
    },
};
use crate::{
    App,
    settings_dialog::integrations::{
        ConfirmButtonSpec, IconLabelButton, confirm_button, icon_label_button, note_text,
    },
    settings_dialog::plugins::{BadgeTone, badge_pill},
};

/// What the community list has for an installed copy.
enum Offer<'a> {
    None,
    Update(&'a Entry),
    /// Newer, but not for this Strata.
    Held(&'a Entry),
}

fn plugin_offer<'a>(state: &'a ExtrasState, id: &str) -> Offer<'a> {
    let (Some(installed), Some(entry)) = (state.plugins.get(id), state.plugin_entry(id)) else {
        return Offer::None;
    };
    if entry.version.as_ref() <= Some(&installed.version) {
        Offer::None
    } else if entry.supported {
        Offer::Update(entry)
    } else {
        Offer::Held(entry)
    }
}

pub(in crate::settings_dialog) fn has_update(app: &App, id: &str) -> bool {
    matches!(
        plugin_offer(&app.settings_dialog.extras, id),
        Offer::Update(_)
    )
}

/// Beside an installed plugin's name.
pub(in crate::settings_dialog) fn plugin_badges(app: &App, id: &str) -> Vec<El> {
    let state = &app.settings_dialog.extras;
    let badge = |label: &str, tone| badge_pill(&app.look, tr(label), tone);
    let mut badges = Vec::new();
    if matches!(plugin_offer(state, id), Offer::Update(_)) {
        badges.push(badge("Update available", BadgeTone::Accent));
    }
    if state.plugins.contains_key(id) && state.plugin_entry(id).is_some_and(|e| e.unmaintained) {
        badges.push(badge("Unmaintained", BadgeTone::Warning));
    }
    badges
}

/// What the user can do with a plugin installed from the community list; nothing for another.
pub(in crate::settings_dialog) fn plugin_controls(
    app: &App,
    desc: &PluginDescriptor,
    name: &str,
) -> Option<El> {
    let state = &app.settings_dialog.extras;
    let look = &app.look;
    let id = &desc.manifest.id;
    let installed = state.plugins.get(id)?;
    let offer = plugin_offer(state, id);
    let locked = state.busy.contains(id) || state.confirm.as_ref().is_some_and(|(of, _)| of == id);

    let mut notes = notices(state, Page::Plugins, (id, &offer));
    if let Offer::Update(entry) = offer
        && let Some(asks) = new_permissions(desc, entry)
    {
        notes.push(asks);
    }
    let message = state
        .messages
        .get(id)
        .map(|message| (message.clone(), true));
    let mut buttons = Vec::new();
    if let Offer::Update(entry) = offer {
        buttons.push(update_button(look, (id, name), entry, locked));
    }
    if let Some(previous) = &installed.previous {
        buttons.push(restore_button(
            look,
            (id, name),
            &previous.to_string(),
            locked,
        ));
    }
    buttons.push(remove_button(look, (id, name), locked));
    let confirmation = state
        .confirm
        .as_ref()
        .filter(|(of, _)| of == id)
        .map(|(_, change)| confirmation(look, (id, name), *change));
    Some(
        col()
            .key(format!("extras-controls-{id}"))
            .w_full()
            .min_w(0.0)
            .pt(look.space.sm)
            .gap(look.space.sm)
            .children(
                notes
                    .into_iter()
                    .map(|note| (note, false))
                    .chain(message)
                    .enumerate()
                    .map(|(at, (note, error))| {
                        note_text(look, note, error).key(format!("extras-note-{id}-{at}"))
                    }),
            )
            .child(row().gap(8.0).flex_wrap().children(buttons))
            .children(confirmation),
    )
}

fn notices(state: &ExtrasState, page: Page, (id, offer): (&str, &Offer<'_>)) -> Vec<String> {
    let mut notes = Vec::new();
    if state.is_removed(page, id) {
        notes.push(tr(
            "This was removed from the community list. Your copy keeps working but gets no updates.",
        ));
    }
    if let Offer::Held(entry) = offer {
        notes.push(match &entry.version {
            Some(version) => rust_i18n::t!(
                "Update Strata to get version %{version}.",
                version = version
            )
            .into_owned(),
            None => tr("Update Strata to get the latest version."),
        });
    }
    notes
}

/// Strata turns a plugin off when an update asks for more, until the user agrees.
fn new_permissions(desc: &PluginDescriptor, entry: &Entry) -> Option<String> {
    let Kind::Plugin(info) = &entry.kind else {
        return None;
    };
    let allowed = desc.manifest.permissions();
    let asks: Vec<String> = info
        .permissions
        .difference(&allowed)
        .filter_map(|permission| permission_label(permission).map(|(label, _)| label))
        .collect();
    (!asks.is_empty()).then(|| {
        rust_i18n::t!(
            "The update asks for new permissions: %{items}. The plugin stays off until you turn it on again.",
            items = list(asks)
        )
        .into_owned()
    })
}

pub(in crate::settings_dialog) fn permission_chips(
    look: &Look,
    permissions: &BTreeSet<String>,
) -> Vec<El> {
    permissions
        .iter()
        .filter_map(|permission| permission_label(permission))
        .map(|(label, tone)| badge_pill(look, label, tone))
        .collect()
}

/// A permission as the installed plugin's own chips show it. `run`, which every plugin has,
/// is not shown.
fn permission_label(permission: &str) -> Option<(String, BadgeTone)> {
    if permission == "run" {
        return None;
    }
    if let Some((kind, value)) = permission.split_once(':') {
        let tone = match kind {
            "process" | "unix-socket" => BadgeTone::Warning,
            _ => BadgeTone::Muted,
        };
        return Some((value.to_owned(), tone));
    }
    let tone = match permission {
        "process" | "unix_http" => BadgeTone::Warning,
        _ => BadgeTone::Muted,
    };
    let key = format!("plugin_capability.{permission}");
    let label = tr(&key);
    // One a newer Strata added has no name here.
    let label = if label == key {
        permission.to_owned()
    } else {
        label
    };
    Some((label, tone))
}

fn update_button(look: &Look, (id, name): (&str, &str), entry: &Entry, locked: bool) -> El {
    let version = entry
        .version
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    let target = id.to_owned();
    icon_label_button(
        look,
        IconLabelButton {
            key: update_key(id),
            icon: IconName::Downloads,
            label: rust_i18n::t!("Update to %{version}", version = version).into_owned(),
            accessible: rust_i18n::t!("Update %{name}", name = name).into_owned(),
            disabled: locked,
            on_press: Rc::new(move |app, tx| install_plugin(app, &target, false, tx)),
        },
    )
}

fn restore_button(look: &Look, (id, name): (&str, &str), version: &str, locked: bool) -> El {
    let target = id.to_owned();
    icon_label_button(
        look,
        IconLabelButton {
            key: restore_key(id),
            icon: IconName::Undo,
            label: rust_i18n::t!("Go back to %{version}", version = version).into_owned(),
            accessible: rust_i18n::t!("Go back to the previous version of %{name}", name = name)
                .into_owned(),
            disabled: locked,
            on_press: Rc::new(move |app, tx| restore_plugin(app, &target, tx)),
        },
    )
}

fn remove_button(look: &Look, (id, name): (&str, &str), locked: bool) -> El {
    let target = id.to_owned();
    icon_label_button(
        look,
        IconLabelButton {
            key: remove_key(id),
            icon: IconName::Trash,
            label: tr("Remove"),
            accessible: rust_i18n::t!("Remove %{name}", name = name).into_owned(),
            disabled: locked,
            on_press: Rc::new(move |app, tx| remove_plugin(app, &target, false, tx)),
        },
    )
}

fn confirmation(look: &Look, (id, name): (&str, &str), change: PluginChange) -> El {
    let (question, label, accessible) = match change {
        PluginChange::Update => (
            "The installed copy has local changes. Updating replaces them.",
            "Replace",
            rust_i18n::t!("Confirm replacing %{name}", name = name),
        ),
        PluginChange::Remove => (
            "The installed copy has local changes that are deleted with it.",
            "Remove",
            rust_i18n::t!("Confirm removing %{name}", name = name),
        ),
    };
    let cancel = confirm_button(
        look,
        ConfirmButtonSpec {
            key: cancel_key(id),
            label: tr("Cancel"),
            accessible: tr("Cancel"),
            primary: false,
            on_press: Rc::new(cancel_change),
        },
    );
    let accept = confirm_button(
        look,
        ConfirmButtonSpec {
            key: confirm_key(id),
            label: tr(label),
            accessible: accessible.into_owned(),
            primary: true,
            on_press: Rc::new(|app: &mut App, tx: &mut Tx| accept_change(app, tx)),
        },
    );
    col()
        .key(format!("extras-confirmation-{id}"))
        .w_full()
        .gap(8.0)
        .child(note_text(look, tr(question), false))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(cancel)
                .child(accept),
        )
}

/// What the Integrations page shows on one installed from the community list.
pub(in crate::settings_dialog) struct IntegrationOffer {
    pub(in crate::settings_dialog) update: bool,
    pub(in crate::settings_dialog) notes: Vec<String>,
}

pub(in crate::settings_dialog) fn integration_offer(
    app: &App,
    id: &str,
    fingerprint: &str,
) -> IntegrationOffer {
    let state = &app.settings_dialog.extras;
    let entry = state.integration_entry(id);
    let offer = match entry {
        Some(entry) if entry.fingerprint() == fingerprint => Offer::None,
        Some(entry) if entry.supported => Offer::Update(entry),
        Some(entry) => Offer::Held(entry),
        None => Offer::None,
    };
    let mut notes = notices(state, Page::Integrations, (id, &offer));
    if entry.is_some_and(|entry| entry.unmaintained) {
        notes.push(tr("Nobody maintains this integration any more."));
    }
    IntegrationOffer {
        update: matches!(offer, Offer::Update(_)),
        notes,
    }
}
