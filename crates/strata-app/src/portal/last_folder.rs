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
const MAX_APP_ENTRIES: usize = 128;
const MAX_APP_ID_BYTES: usize = 256;

#[derive(Default, Debug, Eq, PartialEq)]
struct FolderMemory {
    global: Option<PathBuf>,
    /// Most recently used first.
    apps: Vec<(String, PathBuf)>,
}

#[derive(Deserialize, Serialize)]
struct StoredFolders {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    global: Option<String>,
    #[serde(default)]
    apps: Vec<StoredAppFolder>,
}

#[derive(Deserialize, Serialize)]
struct StoredAppFolder {
    #[serde(default)]
    app_id: String,
    #[serde(default)]
    uri: String,
}

#[derive(Default)]
pub(super) enum Remembered {
    #[default]
    None,
    App(PathBuf),
    Shared(PathBuf),
}

impl Remembered {
    pub(super) fn candidates(self, hint: Option<PathBuf>) -> Vec<PathBuf> {
        match self {
            Self::None => hint.into_iter().collect(),
            Self::App(folder) => hint.into_iter().chain([folder]).collect(),
            Self::Shared(folder) => std::iter::once(folder).chain(hint).collect(),
        }
    }
}

impl FolderMemory {
    fn lookup(&self, app_id: Option<&str>, shared: bool) -> Remembered {
        if shared {
            return self
                .global
                .clone()
                .map(Remembered::Shared)
                .unwrap_or_default();
        }
        self.apps
            .iter()
            .find(|(id, _)| Some(id.as_str()) == app_id)
            .map(|(_, folder)| Remembered::App(folder.clone()))
            .unwrap_or_default()
    }

    fn record(&mut self, app_id: Option<String>, folder: PathBuf) {
        if let Some(app_id) = app_id {
            self.apps.retain(|(existing, _)| *existing != app_id);
            self.apps.insert(0, (app_id, folder.clone()));
            self.apps.truncate(MAX_APP_ENTRIES);
        }
        self.global = Some(folder);
    }
}

fn history_path() -> PathBuf {
    storage::state_directory().join(FILE_NAME)
}

pub(super) async fn remembered(app_id: &str) -> Remembered {
    let app_id = normalize_app_id(app_id);
    let path = history_path();
    let load = writer::run(move || {
        let (prefs, _, _) = strata_desktop::settings::read_loaded_preferences();
        load_from(&path).lookup(app_id.as_deref(), prefs.shared_chooser_folder)
    });
    match glib::future_with_timeout(PATH_IO_TIMEOUT, load).await {
        Ok(Ok(candidates)) => candidates,
        Ok(Err(_)) | Err(_) => Remembered::None,
    }
}

pub(super) fn remember(app_id: &str, kind: &ChooserKind, result: &SelectedResult) {
    let Some(folder) = accepted_folder(kind, &result.uris) else {
        return;
    };
    let app_id = normalize_app_id(app_id);
    let path = history_path();
    drop(writer::run(move || {
        let mut memory = load_from(&path);
        memory.record(app_id, folder);
        save_to(&path, &memory);
    }));
}

fn normalize_app_id(app_id: &str) -> Option<String> {
    // Unsandboxed callers can share the portal's empty ID, separate from named apps.
    if app_id.is_empty() {
        return Some(String::new());
    }
    let trimmed = app_id.trim();
    let usable = !trimmed.is_empty()
        && trimmed.len() <= MAX_APP_ID_BYTES
        && !trimmed.bytes().any(|byte| byte.is_ascii_control());
    usable.then(|| trimmed.to_owned())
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

fn load_from(path: &Path) -> FolderMemory {
    ui_thread::assert_off();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return FolderMemory::default();
        }
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "unable to read chooser folder history");
            return FolderMemory::default();
        }
    };
    let stored: StoredFolders = match toml::from_str(&text) {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "ignoring malformed chooser folder history");
            return FolderMemory::default();
        }
    };
    if stored.version != STORE_VERSION {
        return FolderMemory::default();
    }
    let mut apps: Vec<(String, PathBuf)> = Vec::new();
    for entry in stored.apps.into_iter().take(MAX_APP_ENTRIES) {
        if let (Some(app_id), Some(folder)) =
            (normalize_app_id(&entry.app_id), decode_folder(&entry.uri))
            && !apps.iter().any(|(existing, _)| *existing == app_id)
        {
            apps.push((app_id, folder));
        }
    }
    FolderMemory {
        global: stored.global.as_deref().and_then(decode_folder),
        apps,
    }
}

fn save_to(path: &Path, memory: &FolderMemory) {
    let stored = StoredFolders {
        version: STORE_VERSION,
        global: memory.global.as_deref().and_then(encode_folder),
        apps: memory
            .apps
            .iter()
            .filter_map(|(app_id, folder)| {
                encode_folder(folder).map(|uri| StoredAppFolder {
                    app_id: app_id.clone(),
                    uri,
                })
            })
            .collect(),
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
