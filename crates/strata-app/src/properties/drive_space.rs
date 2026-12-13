// SPDX-License-Identifier: MIT

//! The free space of the drive a folder is on, as its Properties show it.

use std::path::{Path, PathBuf};

use gio::prelude::*;
use rune::{El, Tx, col};
use strata_core::{
    i18n::{file_size, tr},
    model::Location,
};
use strata_fs::adapters::gio_file_for_location;
use strata_kit::look::Look;

use super::{
    Dialog,
    rows::{self, PAD_X, SECTION_GAP},
};
use crate::{App, drive_dialogs::capacity_meter, drive_ops, slots::Later};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DriveSpace {
    Pending,
    Known { total: u64, available: u64 },
    Unavailable,
}

impl DriveSpace {
    pub(super) fn free_text(self) -> String {
        match self {
            Self::Known { available, .. } => file_size(available),
            Self::Pending => "—".to_owned(),
            Self::Unavailable => tr("Unavailable"),
        }
    }
}

pub(super) fn spawn(
    later: Later<App>,
    generation: u64,
    location: Location,
) -> glib::JoinHandle<()> {
    glib::MainContext::default().spawn_local(async move {
        let space = match location.native_path().map(Path::to_owned) {
            Some(path) => query_local(path).await,
            None => query_remote(&gio_file_for_location(&location)).await,
        };
        later.then(move |app: &mut App, _: &mut Tx| apply(app, generation, space));
    })
}

/// `statvfs` can stall on an unresponsive network mount, so it stays off the UI thread.
async fn query_local(path: PathBuf) -> DriveSpace {
    match gio::spawn_blocking(move || drive_ops::usage_for_path(&path)).await {
        Ok(Some((total, available))) => DriveSpace::Known { total, available },
        _ => DriveSpace::Unavailable,
    }
}

async fn query_remote(file: &gio::File) -> DriveSpace {
    let attrs = format!(
        "{},{}",
        gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE,
        gio::FILE_ATTRIBUTE_FILESYSTEM_FREE
    );
    let Ok(info) = file
        .query_filesystem_info_future(&attrs, glib::Priority::DEFAULT)
        .await
    else {
        return DriveSpace::Unavailable;
    };
    if !info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE) {
        return DriveSpace::Unavailable;
    }
    let available = info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE);
    let total = if info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE) {
        info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_SIZE)
    } else {
        0
    };
    DriveSpace::Known { total, available }
}

fn apply(app: &mut App, generation: u64, space: DriveSpace) -> bool {
    match app.properties.dialog.as_mut() {
        Some(Dialog::Single(single)) if single.generation == generation => {
            single.drive_space = Some(space);
            true
        }
        _ => false,
    }
}

/// The drive's usage bar, once its capacity is known.
pub(super) fn meter_section(look: &Look, key: &str, space: Option<DriveSpace>) -> Option<El> {
    let Some(DriveSpace::Known { total, available }) = space else {
        return None;
    };
    (total > 0).then(|| {
        col()
            .key(format!("{key}-drive"))
            .w_full()
            .mt(SECTION_GAP)
            .pt(12.0)
            .pb(14.0)
            .px(PAD_X)
            .border_sides([1.0, 0.0, 0.0, 0.0], rows::rule(look))
            .border_layout()
            .child(capacity_meter(look, key, total, available))
    })
}
