// SPDX-License-Identifier: MIT

//! A plugin the community list offers and the user does not have.

use std::rc::Rc;

use rune::El;
use strata_core::i18n::tr;
use strata_desktop::services::extras::{Entry, Kind};
use strata_kit::{icons::IconName, look::Look};

use super::{
    actions::{install_key, install_plugin},
    installed::permission_chips,
};
use crate::{
    App,
    settings_dialog::integrations::{IconLabelButton, icon_label_button},
};

pub(in crate::settings_dialog) fn install_button(app: &App, entry: &Entry) -> El {
    let state = &app.settings_dialog.extras;
    let id = entry.id.clone();
    icon_label_button(
        &app.look,
        IconLabelButton {
            key: install_key(&entry.id),
            icon: IconName::Downloads,
            label: tr("Install"),
            accessible: rust_i18n::t!("Install %{name}", name = entry.shown_name()).into_owned(),
            disabled: !entry.supported || state.busy.contains(&entry.id),
            on_press: Rc::new(move |app, tx| install_plugin(app, &id, false, tx)),
        },
    )
}

/// What installing the plugin and turning it on would allow.
pub(in crate::settings_dialog) fn permissions(look: &Look, entry: &Entry) -> Vec<El> {
    match &entry.kind {
        Kind::Plugin(listing) => permission_chips(look, &listing.permissions),
        Kind::Integration(_) => Vec::new(),
    }
}

/// Who answers for the plugin, when the list says.
pub(in crate::settings_dialog) fn maintained_by(entry: &Entry) -> Option<String> {
    let login = entry.maintainer.as_ref()?;
    Some(rust_i18n::t!("Maintained by %{name} on GitHub.", name = login).into_owned())
}

/// Who answers for a plugin installed from the community list, when the list says.
pub(in crate::settings_dialog) fn maintainer_note(app: &App, id: &str) -> Option<String> {
    maintained_by(app.settings_dialog.extras.plugin_entry(id)?)
}

/// Why the plugin cannot be installed and why installing it failed, each with whether it is
/// an error.
pub(in crate::settings_dialog) fn alerts(app: &App, entry: &Entry) -> Vec<(String, bool)> {
    let mut alerts = Vec::new();
    if !entry.supported {
        alerts.push((tr("Update Strata to install this plugin."), false));
    }
    if let Some(message) = app.settings_dialog.extras.messages.get(&entry.id) {
        alerts.push((message.clone(), true));
    }
    alerts
}
