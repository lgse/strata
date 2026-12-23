// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::Tx;
use strata_core::i18n::tr;
use strata_desktop::services::extras::{
    Entry, ExtrasSource, Index, integrations, plugins, plugins::PluginInstallError,
};
use strata_fs::services::{error_detail, io_error_message};

use super::{
    Page, PluginChange, Review, error_text, keyboard_waits, plugin_list, refresh_installed, run,
};
use crate::{
    App,
    settings_dialog::{integrations as page, plugins as plugins_page, step_aside},
};

pub(in crate::settings_dialog) fn install_key(id: &str) -> String {
    format!("extras-install-{id}")
}

pub(super) fn update_key(id: &str) -> String {
    format!("extras-update-{id}")
}

pub(super) fn restore_key(id: &str) -> String {
    format!("extras-restore-{id}")
}

pub(super) fn remove_key(id: &str) -> String {
    format!("extras-remove-{id}")
}

pub(super) fn cancel_key(id: &str) -> String {
    format!("extras-cancel-{id}")
}

pub(super) fn confirm_key(id: &str) -> String {
    format!("extras-confirm-{id}")
}

/// The controls of `id` that a change may be asked from.
fn controls(id: &str) -> [String; 6] {
    [
        install_key(id),
        update_key(id),
        restore_key(id),
        remove_key(id),
        cancel_key(id),
        confirm_key(id),
    ]
}

enum Outcome {
    Done,
    /// The installed files were edited, which the user has not agreed to lose.
    Edited,
}

type Work = Box<dyn FnOnce() -> Result<Outcome, String> + Send>;

struct Change {
    kind: PluginChange,
    work: Work,
    /// The plugin has a note saying it moved out of Strata, which a failure must not take away.
    missed: bool,
}

impl Change {
    fn of(kind: PluginChange, work: Work) -> Self {
        Self {
            kind,
            work,
            missed: false,
        }
    }
}

struct Download {
    source: ExtrasSource,
    index: Arc<Index>,
    entry: Entry,
}

fn download_of(app: &App, id: &str) -> Option<Download> {
    let state = &app.settings_dialog.extras;
    let index = state.index.clone()?;
    let entry = index.entries.iter().find(|entry| entry.id == id)?.clone();
    Some(Download {
        source: state.source.clone(),
        index,
        entry,
    })
}

/// Installs or updates a plugin. A newly installed one stays off: switching it on is what
/// allows it its permissions.
pub(super) fn install_plugin(app: &mut App, id: &str, discard_edits: bool, tx: &mut Tx) {
    let Some(download) = download_of(app, id) else {
        return;
    };
    let missed = plugin_list::missed(app)
        .iter()
        .any(|(moved, _)| *moved == id);
    let service = crate::plugins::service(app);
    if !service
        .descriptors()
        .iter()
        .any(|desc| desc.manifest.id == id)
    {
        // What was allowed to a copy that is gone is not allowed to this one.
        service.set_enabled(id, false);
    }
    let directory = service.plugins_dir();
    let work = Box::new(move || {
        let Download {
            source,
            index,
            entry,
        } = download;
        if !discard_edits && edited(&directory, &entry.id) {
            return Ok(Outcome::Edited);
        }
        let files = source
            .fetch_files(&index, &entry)
            .map_err(|error| error_text(&error))?;
        plugins::install(&directory, &entry, &index.commit, &files)
            .map(|_| Outcome::Done)
            .map_err(|error| install_error_text(&error))
    });
    let change = Change {
        kind: PluginChange::Update,
        work,
        missed,
    };
    change_plugin(app, id, change, tx);
}

pub(super) fn remove_plugin(app: &mut App, id: &str, discard_edits: bool, tx: &mut Tx) {
    let directory = crate::plugins::service(app).plugins_dir();
    let target = id.to_owned();
    let work = Box::new(move || {
        if !discard_edits && edited(&directory, &target) {
            return Ok(Outcome::Edited);
        }
        plugins::remove(&directory, &target)
            .map(|()| Outcome::Done)
            .map_err(|error| install_error_text(&error))
    });
    change_plugin(app, id, Change::of(PluginChange::Remove, work), tx);
}

pub(super) fn restore_plugin(app: &mut App, id: &str, tx: &mut Tx) {
    let directory = crate::plugins::service(app).plugins_dir();
    let target = id.to_owned();
    let work = Box::new(move || {
        plugins::restore_previous(&directory, &target)
            .map(|()| Outcome::Done)
            .map_err(|error| install_error_text(&error))
    });
    change_plugin(app, id, Change::of(PluginChange::Update, work), tx);
}

fn edited(directory: &std::path::Path, id: &str) -> bool {
    plugins::installed(directory, id).is_some_and(|installed| installed.modified)
}

fn change_plugin(app: &mut App, id: &str, change: Change, tx: &mut Tx) {
    let Change {
        kind: change,
        work,
        missed,
    } = change;
    let state = &mut app.settings_dialog.extras;
    if !state.busy.insert(id.to_owned()) {
        return;
    }
    state.messages.remove(id);
    state.confirm = None;
    let session = state.session;
    let ring = step_aside(app, tx);
    let id = id.to_owned();
    run(app, work, move |app, result, tx| {
        let state = &mut app.settings_dialog.extras;
        state.busy.remove(&id);
        let shown = state.session == session;
        let result = result.unwrap_or_else(|| Err(tr("The change failed.")));
        let focus = match result {
            Ok(Outcome::Done) => {
                let service = crate::plugins::service(app);
                if change == PluginChange::Remove {
                    service.set_enabled(&id, false);
                }
                service.reload_all();
                refresh_installed(app);
                plugins_page::focus_after_change(app, &id, change == PluginChange::Remove)
            }
            Ok(Outcome::Edited) if shown => {
                state.confirm = Some((id.clone(), change));
                cancel_key(&id)
            }
            Ok(Outcome::Edited) => return false,
            Err(message) => {
                if shown {
                    let installed = state.plugins.contains_key(&id);
                    state.messages.insert(id.clone(), message);
                    let open = app.settings_dialog.plugins.selected_id.as_ref() == Some(&id);
                    // Update all changes plugins whose drawer, which shows why, is closed.
                    if installed && !open {
                        plugins_page::reveal_plugin(app, &id, tx);
                    }
                }
                if missed {
                    // Installing turned it off, and the note is for a plugin that is on.
                    crate::plugins::service(app).set_enabled(&id, true);
                }
                error_focus(app, &id, change)
            }
        };
        if shown && keyboard_waits(app, tx, Page::Plugins, &controls(&id)) {
            tx.focus_when_shown(focus, ring);
        }
        shown
    });
}

fn error_focus(app: &App, id: &str, change: PluginChange) -> String {
    match change {
        PluginChange::Remove => remove_key(id),
        PluginChange::Update if app.settings_dialog.extras.plugins.contains_key(id) => {
            update_key(id)
        }
        PluginChange::Update => install_key(id),
    }
}

pub(super) fn accept_change(app: &mut App, tx: &mut Tx) {
    let Some((id, change)) = app.settings_dialog.extras.confirm.take() else {
        return;
    };
    match change {
        PluginChange::Update => install_plugin(app, &id, true, tx),
        PluginChange::Remove => remove_plugin(app, &id, true, tx),
    }
}

pub(super) fn cancel_change(app: &mut App, tx: &mut Tx) {
    let Some((id, change)) = app.settings_dialog.extras.confirm.take() else {
        return;
    };
    let key = match change {
        PluginChange::Update => update_key(&id),
        PluginChange::Remove => remove_key(&id),
    };
    tx.focus_when_shown(key, tx.focus_visible() || tx.by_keys());
}

fn install_error_text(error: &PluginInstallError) -> String {
    match error {
        PluginInstallError::Entry(error) => error_text(error),
        PluginInstallError::Manual => tr(
            "You already have a copy of this plugin that Strata did not install. Remove it first.",
        ),
        PluginInstallError::NotInstalled => tr("The change failed."),
        PluginInstallError::Io(error) => io_error_message(error),
    }
}

/// Downloads an integration and shows what it would run. Nothing is installed yet.
pub(super) fn review_integration(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(download) = download_of(app, id) else {
        return;
    };
    let page = &mut app.settings_dialog.integrations;
    let check = Arc::clone(&page.source.check);
    let state = &mut app.settings_dialog.extras;
    if !state.busy.insert(id.to_owned()) {
        return;
    }
    page.row_messages.remove(id);
    state.messages.remove(id);
    state.review = None;
    let session = state.session;
    let ring = step_aside(app, tx);
    let id = id.to_owned();
    let work = move || {
        let entry = download
            .source
            .fetch_integration(&download.index, &download.entry)
            .map_err(|error| error_text(&error))?;
        Ok::<_, String>(Review {
            requirements: check(&entry),
            commit: download.index.commit.clone(),
            entry,
        })
    };
    run(app, work, move |app, result, tx| {
        let state = &mut app.settings_dialog.extras;
        state.busy.remove(&id);
        if state.session != session {
            return false;
        }
        let focus = match result.unwrap_or_else(|| Err(tr("The change failed."))) {
            Ok(review) => {
                state.review = Some(review);
                cancel_key(&id)
            }
            Err(message) => {
                state.messages.insert(id.clone(), message);
                install_key(&id)
            }
        };
        if keyboard_waits(app, tx, Page::Integrations, &controls(&id)) {
            tx.focus_when_shown(focus, ring);
        }
        true
    });
}

pub(super) fn cancel_review(app: &mut App, tx: &mut Tx) {
    if let Some(review) = app.settings_dialog.extras.review.take() {
        let ring = tx.focus_visible() || tx.by_keys();
        tx.focus_when_shown(install_key(&review.entry.id), ring);
    }
}

/// Installs the reviewed integration.
pub(in crate::settings_dialog) fn install_integration(app: &mut App, tx: &mut Tx) {
    let Some(review) = app.settings_dialog.extras.review.take() else {
        return;
    };
    let id = review.entry.id.clone();
    page::change(app, (id.clone(), install_key(&id)), tx, move |root| {
        integrations::install(root, &review.entry, &review.commit)
    });
}

pub(in crate::settings_dialog) fn update_integration(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(download) = download_of(app, id) else {
        return;
    };
    let on_error = page::update_key(id);
    page::change(app, (id.to_owned(), on_error), tx, move |root| {
        // The page shows the reason after a colon.
        let entry = download
            .source
            .fetch_integration(&download.index, &download.entry)
            .map_err(|error| error_detail(error_text(&error)))?;
        integrations::install(root, &entry, &download.index.commit)
    });
}
