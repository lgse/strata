// SPDX-License-Identifier: MIT

//! Extracting or dragging the members picked in an archive's preview.

use rune::Tx;
use strata_components::{contract::Point, viewers::archive::Picking};
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_fs::services::{ArchiveMembers, SecretString};

use super::{Afterwards, ExtractJob, run_extract};
use crate::{App, shell};

/// A drag or chooser can outlive the preview, or finish in another tab.
#[derive(Clone)]
pub(crate) struct Picked {
    entry: FileEntry,
    members: ArchiveMembers,
    password: Option<SecretString>,
}

pub(crate) fn picked(app: &App) -> Option<Picked> {
    let state = crate::preview::archive_state(app)?;
    let entry = crate::preview::current_entry(app)?;
    entry.location.native_path()?;
    let mut members = ArchiveMembers {
        folder: state.listing().crumbs().join("/"),
        ..Default::default()
    };
    for (name, occurrence) in state.picked() {
        if let Some(index) = occurrence {
            members.files.entry(name.into()).or_default().insert(index);
        } else {
            members.folders.insert(name.into());
        }
    }
    (!members.files.is_empty() || !members.folders.is_empty()).then(|| Picked {
        entry: entry.clone(),
        members,
        password: crate::preview::archive_password(app),
    })
}

pub(crate) fn on_pick(app: &mut App, picking: Picking, tx: &mut Tx) {
    match picking {
        Picking::Menu(at) => crate::menus::open_archive_members(app, Point::new(at.x, at.y), tx),
        Picking::Drag(_) => crate::dnd::begin_archive_members(app, tx),
    }
}

pub(crate) fn extract(app: &mut App, picked: Picked, destination: Location, tx: &mut Tx) {
    if super::refuse_while_busy(app) {
        return;
    }
    app.archive.batch = None;
    let job = ExtractJob {
        entry: picked.entry,
        destination,
        members: Some(picked.members),
        afterwards: Afterwards::Keep,
    };
    let password = picked.password.map(|secret| secret.expose().to_owned());
    let tab = shell::tabs::shown_tab(app);
    run_extract(app, tab, (job, password), tx);
}

pub(crate) fn extract_here(app: &mut App, tx: &mut Tx) {
    let Some(picked) = picked(app) else {
        return;
    };
    if app.is_preview_window() {
        crate::preview::window::extract_here_in_browser(app, picked);
        return;
    }
    extract_picked_here(app, picked, tx);
}

pub(crate) fn extract_picked_here(app: &mut App, picked: Picked, tx: &mut Tx) {
    if let Some(parent) = picked.entry.location.parent() {
        extract(app, picked, parent, tx);
    }
}

pub(crate) fn extract_to(app: &mut App) {
    let Some(picked) = picked(app) else {
        return;
    };
    if app.is_preview_window() {
        crate::preview::window::extract_to_in_browser(app, picked);
        return;
    }
    extract_picked_to(app, picked);
}

pub(crate) fn extract_picked_to(app: &mut App, picked: Picked) {
    let labels = (tr("Extract to"), tr("Extract here"));
    crate::chooser::floating::pick_folder(app, labels.0, labels.1, move |app, tx, folder| {
        if let Some(folder) = folder {
            if super::refuse_while_busy(app) {
                return;
            }
            let destination = Location::local(folder);
            super::navigate_when_extracted(app, destination.clone());
            extract(app, picked, destination, tx);
        }
    });
}
