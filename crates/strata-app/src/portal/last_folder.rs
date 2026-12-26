// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
};

use gio::prelude::*;
use serde::{Deserialize, Serialize};
use strata_core::{
    storage::{self, atomic_write, writer},
    util::ui_thread,
};
use strata_fs::adapters::private_volumes;

use super::{ChooserKind, PATH_IO_TIMEOUT, SelectedResult};

const STORE_VERSION: u32 = 1;
const FILE_NAME: &str = "chooser-last-folders.toml";

/// Earlier versions also kept an `apps` table of per-application folders: it is ignored.
#[derive(Deserialize, Serialize)]
struct StoredFolders {
    #[serde(default)]
    version: u32,
    /// The folder accepted last, by any application.
    #[serde(default)]
    global: Option<String>,
}

fn history_path() -> PathBuf {
    storage::state_directory().join(FILE_NAME)
}

/// The folder the last accepted request, from any application, was in.
pub(super) async fn remembered() -> Option<PathBuf> {
    let path = history_path();
    let load = writer::run(move || load_from(&path));
    glib::future_with_timeout(PATH_IO_TIMEOUT, load)
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
}

pub(super) fn remember(kind: &ChooserKind, result: &SelectedResult) {
    let Some(folder) = accepted_folder(kind, &result.uris) else {
        return;
    };
    let path = history_path();
    drop(writer::run(move || save_to(&path, &folder)));
}

fn accepted_folder(kind: &ChooserKind, uris: &[String]) -> Option<PathBuf> {
    let path = gio::File::for_uri(uris.first()?).path()?;
    let picked_one_folder = matches!(
        kind,
        ChooserKind::Open {
            directory: true,
            ..
        }
    ) && uris.len() == 1;
    let folder = if picked_one_folder {
        path
    } else {
        path.parent()?.to_path_buf()
    };
    // The file is on the system disk, where a private volume's folders are never named.
    (folder.is_absolute()
        && !is_temporary_download_dir(&folder)
        && private_volumes::root_for(&folder).is_none())
    .then_some(folder)
}

/// URL downloads land in private temp folders that are swept after a day.
fn is_temporary_download_dir(folder: &Path) -> bool {
    let Ok(relative) = folder.strip_prefix(std::env::temp_dir()) else {
        return false;
    };
    relative.components().next().is_some_and(|component| {
        component
            .as_os_str()
            .as_bytes()
            .starts_with(storage::DOWNLOAD_PREFIX.as_bytes())
    })
}

fn encode_folder(path: &Path) -> Option<String> {
    glib::filename_to_uri(path, None)
        .ok()
        .map(|uri| uri.to_string())
}

fn decode_folder(uri: &str) -> Option<PathBuf> {
    let (path, host) = glib::filename_from_uri(uri).ok()?;
    if host.is_some_and(|host| !host.is_empty() && !host.eq_ignore_ascii_case("localhost")) {
        return None;
    }
    path.is_absolute().then_some(path)
}

fn load_from(path: &Path) -> Option<PathBuf> {
    ui_thread::assert_off();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "unable to read chooser folder history");
            return None;
        }
    };
    let stored: StoredFolders = match toml::from_str(&text) {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "ignoring malformed chooser folder history");
            return None;
        }
    };
    if stored.version != STORE_VERSION {
        return None;
    }
    stored.global.as_deref().and_then(decode_folder)
}

fn save_to(path: &Path, folder: &Path) {
    let stored = StoredFolders {
        version: STORE_VERSION,
        global: encode_folder(folder),
    };
    let contents = match toml::to_string(&stored) {
        Ok(contents) => contents,
        Err(error) => {
            tracing::warn!(%error, "unable to encode chooser folder history");
            return;
        }
    };
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        tracing::warn!(path = %path.display(), %error, "unable to create the chooser folder history directory");
        return;
    }
    if let Err(error) = atomic_write(path, contents.as_bytes()) {
        tracing::warn!(path = %path.display(), %error, "unable to save chooser folder history");
    }
}
