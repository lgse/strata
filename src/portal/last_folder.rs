// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    fs,
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use ashpd::desktop::file_chooser::SelectedFiles;
use gio::prelude::*;
use serde::{Deserialize, Serialize};

use crate::storage::writer::{self, Policy};

const STORE_VERSION: u32 = 1;
const FILE_NAME: &str = "chooser-last-folders.toml";
const MAX_APP_ENTRIES: usize = 128;
const MAX_APP_ID_BYTES: usize = 256;

#[derive(Default, Clone, Debug, Eq, PartialEq)]
struct FolderMemory {
    global: Option<PathBuf>,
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
pub(super) struct LastFolderStore {
    path: Option<PathBuf>,
    state: Mutex<FolderMemory>,
}

impl LastFolderStore {
    pub(super) fn open_default() -> Self {
        Self::open(crate::storage::state_directory().join(FILE_NAME))
    }

    pub(super) fn open(path: PathBuf) -> Self {
        let memory = match fs::read(&path) {
            Ok(contents) => load_memory(&contents),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => FolderMemory::default(),
            Err(error) => {
                tracing::warn!(
                    %error,
                    path = %path.display(),
                    "chooser last-folder history could not be read"
                );
                FolderMemory::default()
            }
        };
        Self {
            path: Some(path),
            state: Mutex::new(memory),
        }
    }

    pub(super) fn fallback_candidates(&self, app_id: Option<&str>) -> Vec<PathBuf> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut candidates = Vec::new();
        if let Some(app_id) = normalize_app_id(app_id)
            && let Some((_, path)) = state.apps.iter().find(|(id, _)| id == &app_id)
            && path.is_absolute()
        {
            candidates.push(path.clone());
        }
        if let Some(global) = state.global.as_ref().filter(|path| path.is_absolute())
            && !candidates.contains(global)
        {
            candidates.push(global.clone());
        }
        candidates
    }

    pub(super) fn record(&self, app_id: Option<&str>, folder: &Path) {
        if !folder.is_absolute() || is_temporary_download_dir(folder) {
            return;
        }
        if encode_folder(folder).is_none() {
            return;
        }
        let normalized_app = normalize_app_id(app_id);

        let serialized = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.global = Some(folder.to_path_buf());
            if let Some(app_id) = normalized_app {
                state.apps.retain(|(existing, _)| existing != &app_id);
                state.apps.insert(0, (app_id, folder.to_path_buf()));
                state.apps.truncate(MAX_APP_ENTRIES);
            }
            self.path.as_ref().and_then(|path| {
                serialize_memory(&state)
                    .map(|bytes| (path.clone(), bytes))
                    .ok()
            })
        };

        if let Some((path, bytes)) = serialized {
            drop(writer::save(
                path,
                Some(bytes),
                Policy::State,
                Some("unable to save chooser last folder"),
            ));
        }
    }
}

pub(super) fn normalize_app_id(app_id: Option<&str>) -> Option<String> {
    let trimmed = app_id?.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_APP_ID_BYTES
        || trimmed.bytes().any(|byte| byte.is_ascii_control())
    {
        return None;
    }
    Some(trimmed.to_owned())
}

pub(super) fn folder_from_selection(
    selected: &SelectedFiles,
    directory_open: bool,
) -> Option<PathBuf> {
    let uris = selected.uris();
    let first = uris.first()?;
    let path = gio::File::for_uri(first.as_str()).path()?;
    if directory_open && uris.len() == 1 {
        path.is_absolute().then_some(path)
    } else {
        path.parent()
            .filter(|parent| parent.is_absolute())
            .map(Path::to_path_buf)
    }
}

fn is_temporary_download_dir(folder: &Path) -> bool {
    let temp = std::env::temp_dir();
    let Ok(relative) = folder.strip_prefix(&temp) else {
        return false;
    };
    relative.components().next().is_some_and(|component| {
        component
            .as_os_str()
            .as_bytes()
            .starts_with(crate::storage::DOWNLOAD_PREFIX.as_bytes())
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

fn load_memory(contents: &[u8]) -> FolderMemory {
    let Ok(text) = std::str::from_utf8(contents) else {
        tracing::warn!("chooser last-folder history is not valid UTF-8");
        return FolderMemory::default();
    };
    let stored: StoredFolders = match toml::from_str(text) {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(%error, "chooser last-folder history could not be parsed");
            return FolderMemory::default();
        }
    };
    if stored.version != STORE_VERSION {
        return FolderMemory::default();
    }
    let global = stored.global.as_deref().and_then(decode_folder);
    let mut apps = Vec::new();
    for entry in stored.apps {
        if let (Some(app_id), Some(path)) = (
            normalize_app_id(Some(entry.app_id.as_str())),
            decode_folder(&entry.uri),
        ) && !apps.iter().any(|(existing, _)| existing == &app_id)
        {
            apps.push((app_id, path));
            if apps.len() == MAX_APP_ENTRIES {
                break;
            }
        }
    }
    FolderMemory { global, apps }
}

fn serialize_memory(memory: &FolderMemory) -> Result<Vec<u8>, toml::ser::Error> {
    let stored = StoredFolders {
        version: STORE_VERSION,
        global: memory.global.as_deref().and_then(encode_folder),
        apps: memory
            .apps
            .iter()
            .filter_map(|(app_id, path)| {
                encode_folder(path).map(|uri| StoredAppFolder {
                    app_id: app_id.clone(),
                    uri,
                })
            })
            .collect(),
    };
    toml::to_string(&stored).map(String::into_bytes)
}
