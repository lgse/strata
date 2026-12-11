// SPDX-License-Identifier: MIT

//! Extracting or dragging the members picked in an archive's preview.

use rune::Tx;
use strata_components::{contract::Point, viewers::archive::Picking};
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_fs::services::ArchiveMembers;

use super::{ExtractJob, run_extract};
use crate::App;

/// The archive previewed and the members selected in it.
pub(crate) fn picked(app: &App) -> Option<(FileEntry, ArchiveMembers)> {
    let (folder, names) = crate::preview::archive_state(app)?.picked()?;
    let entry = crate::preview::current_entry(app)?;
    entry.location.native_path()?;
    Some((entry.clone(), ArchiveMembers { folder, names }))
}

pub(crate) fn on_pick(app: &mut App, picking: Picking, tx: &mut Tx) {
    match picking {
        Picking::Menu(at) => crate::menus::open_archive_members(app, Point::new(at.x, at.y), tx),
        Picking::Drag(_) => crate::dnd::begin_archive_members(app, tx),
    }
}

/// Extracts `members` of the previewed archive `entry` into `destination`.
pub(crate) fn extract(
    app: &mut App,
    (entry, members): (FileEntry, ArchiveMembers),
    destination: Location,
    tx: &mut Tx,
) {
    app.archive.batch = None;
    let job = ExtractJob {
        entry,
        destination,
        members: Some(members),
    };
    let password = crate::preview::archive_password(app);
    run_extract(app, job, password, tx);
}

/// Extracts the picked members beside the archive.
pub(crate) fn extract_here(app: &mut App, tx: &mut Tx) {
    let Some(picked) = picked(app) else {
        return;
    };
    if let Some(parent) = picked.0.location.parent() {
        extract(app, picked, parent, tx);
    }
}

/// Asks for a folder, then extracts the picked members there.
pub(crate) fn extract_to(app: &mut App) {
    let Some(picked) = picked(app) else {
        return;
    };
    let labels = (tr("Extract to"), tr("Extract here"));
    crate::chooser::floating::pick_folder(app, labels.0, labels.1, move |app, tx, folder| {
        if let Some(folder) = folder {
            app.archive.pending_navigate = Some(Location::local(folder.clone()));
            extract(app, picked, Location::local(folder), tx);
        }
    });
}
