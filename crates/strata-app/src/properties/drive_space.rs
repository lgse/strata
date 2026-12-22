// SPDX-License-Identifier: MIT

//! The free space of the drive a folder is on, as its Properties show it.

use std::path::{Path, PathBuf};

use gio::prelude::*;
use rune::Tx;
use strata_core::{
    i18n::{file_size, tr},
    model::Location,
};
use strata_fs::adapters::gio_file_for_location;

use super::Dialog;
use crate::{App, drive_ops, slots::Later};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DriveSpace {
    Pending,
    Known { available: u64 },
    Unavailable,
}

impl DriveSpace {
    pub(super) fn free_text(self) -> String {
        match self {
            Self::Known { available } => file_size(available),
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
        Ok(Some((_, available))) => DriveSpace::Known { available },
        _ => DriveSpace::Unavailable,
    }
}

async fn query_remote(file: &gio::File) -> DriveSpace {
    let Ok(info) = file
        .query_filesystem_info_future(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE, glib::Priority::DEFAULT)
        .await
    else {
        return DriveSpace::Unavailable;
    };
    if !info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE) {
        return DriveSpace::Unavailable;
    }
    let available = info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE);
    DriveSpace::Known { available }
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
