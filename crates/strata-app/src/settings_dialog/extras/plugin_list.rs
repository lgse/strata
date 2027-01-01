// SPDX-License-Identifier: MIT

//! What the Plugins and Integrations pages show around their lists: the button that downloads
//! the community list and why it is not there, and for plugins the updates switch and the
//! plugins that moved out of Strata.

use std::rc::Rc;

use rune::{El, row};
use strata_core::i18n::{join_sentences, tr};
use strata_desktop::{build_info::updater_enabled, services::extras::moved};
use strata_kit::icons::IconName;

use super::{BROWSE_KEY, Browse, Page, UPDATE_ALL_KEY, browse, updates};
use crate::{
    App,
    settings_dialog::{
        controls::{PageCtx, RowSpec, row_pad, switch_row},
        integrations::{IconLabelButton, icon_label_button, note_text},
    },
    shell,
};

pub(in crate::settings_dialog) fn automatic_row(ctx: PageCtx<'_>) -> Option<El> {
    let prefs = shell::preferences(ctx.app);
    switch_row(
        ctx,
        RowSpec::new(
            "plugins-auto-updates",
            "Install plugin updates automatically",
            "Updates that ask for new permissions, and plugins you changed, still wait for you.",
        )
        .disabled(!prefs.check_for_updates || !updater_enabled()),
        prefs.install_plugin_updates,
        |app, on, _| {
            shell::saved(app).change(|saved| saved.install_plugin_updates = on);
            if on {
                updates::check(app);
            }
        },
    )
}

/// Downloads the list, or `None` when online features are compiled out.
pub(in crate::settings_dialog) fn load_button(app: &App) -> Option<El> {
    if !cfg!(feature = "online") {
        return None;
    }
    let state = &app.settings_dialog.extras;
    let (icon, label) = match state.browse {
        Browse::Closed => (IconName::Globe, "Load list"),
        Browse::Loading => (IconName::Globe, "Loading…"),
        Browse::Open => (IconName::Refresh, "Reload list"),
        Browse::Failed(_) => (IconName::Refresh, "Try again"),
    };
    Some(icon_label_button(
        &app.look,
        IconLabelButton {
            key: BROWSE_KEY.to_owned(),
            icon,
            label: tr(label),
            accessible: tr(label),
            disabled: state.browse == Browse::Loading,
            on_press: Rc::new(browse),
        },
    ))
}

/// Installs every update of `page` that needs no decision; nothing when there is none.
pub(in crate::settings_dialog) fn update_all(app: &App, page: Page) -> Option<El> {
    updates::any_ready(page).then(|| {
        icon_label_button(
            &app.look,
            IconLabelButton {
                key: UPDATE_ALL_KEY.to_owned(),
                icon: IconName::Downloads,
                label: tr("Update all"),
                accessible: tr("Update all"),
                disabled: !updates::any_idle(app, page),
                on_press: Rc::new(move |app, tx| updates::update_all(app, page, tx)),
            },
        )
    })
}

/// Why the list below may not be the whole or the newest one: the download failed, or the user
/// told Strata not to ask GitHub unasked.
pub(in crate::settings_dialog) fn list_notice(app: &App) -> Option<El> {
    if !cfg!(feature = "online") {
        return None;
    }
    let state = &app.settings_dialog.extras;
    let saved = state.index.is_some();
    let (message, error) = match &state.browse {
        Browse::Failed(message) if saved => {
            let saved = tr("The list below is from the last download.");
            (join_sentences(message, &saved), true)
        }
        Browse::Failed(message) => (message.clone(), true),
        Browse::Closed if !shell::preferences(app).check_for_updates => (
            tr(
                "The community list is downloaded only when you ask, because checking for updates automatically is off.",
            ),
            false,
        ),
        Browse::Closed | Browse::Loading | Browse::Open => return None,
    };
    Some(note_text(&app.look, message, error).key("extras-message"))
}

/// The plugins, each with its English name, that the user had turned on while Strata still
/// bundled them and has not installed since. None until every worker has looked: a plugin that
/// is not found yet is not a missing one.
pub(super) fn missed(app: &App) -> Vec<(&'static str, &'static str)> {
    let service = crate::plugins::service(app);
    if !service.discovered() {
        return Vec::new();
    }
    let config = service.plugins_config_snapshot();
    let known = service.descriptors();
    moved::PLUGINS
        .into_iter()
        .filter(|(id, _)| {
            let turned_on = config.plugins.get(*id).and_then(|stored| stored.enabled);
            turned_on == Some(true) && !known.iter().any(|desc| desc.manifest.id == *id)
        })
        .collect()
}

/// A row for each plugin that [`missed`] names, saying where it went.
pub(in crate::settings_dialog) fn moved_notes(ctx: PageCtx<'_>) -> Vec<Option<El>> {
    let moved = missed(ctx.app).into_iter();
    moved
        .map(|(id, name)| Some(moved_row(ctx, id, &tr(name))))
        .collect()
}

fn moved_row(ctx: PageCtx<'_>, id: &'static str, name: &str) -> El {
    let look = &ctx.app.look;
    let note = rust_i18n::t!(
        "%{name} no longer comes with Strata. To keep using it, install it from the community list.",
        name = name
    );
    let dismiss = icon_label_button(
        look,
        IconLabelButton {
            key: dismiss_key(id),
            icon: IconName::Close,
            label: tr("Dismiss"),
            accessible: join_sentences(&tr("Dismiss"), name),
            disabled: false,
            on_press: Rc::new(move |app, tx| {
                crate::plugins::service(app).set_enabled(id, false);
                tx.focus_when_shown(BROWSE_KEY, tx.focus_visible() || tx.by_keys());
            }),
        },
    );
    row()
        .key(format!("extras-moved-{id}"))
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(16.0)
        .items_center()
        .child(
            note_text(look, note.into_owned(), false)
                .min_w(0.0)
                .grow(1.0),
        )
        .child(dismiss)
}

pub(super) fn dismiss_key(id: &str) -> String {
    format!("extras-moved-dismiss-{id}")
}
