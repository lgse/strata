// SPDX-License-Identifier: MIT

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use super::{
    folder_views::{FolderKey, FolderViews, VolumeRoot},
    lock_saves, read_state_file,
};
use crate::{
    adapters::private_volumes,
    storage::{file_stamp, writer},
};

const FILE_NAME: &str = "folder-views.toml";
/// Another process saves in milliseconds; one stopped mid-save must not hold up exit.
const EXIT_LOCK_WAIT: Duration = Duration::from_secs(1);

pub fn folder_views_path() -> PathBuf {
    crate::storage::state_directory().join(FILE_NAME)
}

pub fn load_folder_views() -> (FolderViews, Option<io::Error>) {
    let path = folder_views_path();
    writer::note(&path, file_stamp(&path));
    let loaded = read_state_file(&path).and_then(|contents| match contents {
        Some(contents) => FolderViews::parse(&contents),
        None => Ok((FolderViews::default(), false)),
    });
    let (views, load_failure) = match loaded {
        Ok((views, repaired)) => {
            if repaired {
                tracing::warn!(path = %path.display(),
                    "folder settings file has invalid entries; keeping the valid ones");
            }
            (views, None)
        }
        Err(error) => (FolderViews::default(), Some(error)),
    };
    if let Some(error) = &load_failure {
        tracing::warn!(%error, path = %path.display(),
            "unable to load folder settings; using none without saving; fix the file and restart Strata");
    }
    (views, load_failure)
}

/// How one save went.
pub enum FolderViewsSave {
    /// Another process holds the lock, and this is not the save at exit: try again later.
    Busy,
    Saved(Option<FolderViews>),
    /// Not written. The file was unreadable or from a newer version, or the write failed.
    Failed(io::Error),
}

/// Reads on the calling thread.
pub fn load_volume_folder_views(root: &Path) -> Option<FolderViews> {
    let store = private_volumes::Store::open(root, false)?;
    let contents = read_state_file(&store.path().join(FILE_NAME)).ok()??;
    FolderViews::parse_in(&contents, Some(root))
        .ok()
        .map(|(views, _)| views)
}

/// Best effort: a volume that cannot be written keeps its folders' values in memory only.
pub fn save_volume_folder_views(root: &VolumeRoot, snapshot: FolderViews) {
    let Some(store) = private_volumes::Store::open(&root.path, true) else {
        return;
    };
    let path = store.path().join(FILE_NAME);
    // Waits for another process like the save at exit: nothing asks for this one again.
    let file = ViewsFile {
        path: &path,
        volume: Some(&root.path),
    };
    if let FolderViewsSave::Failed(error) = save_to(file, snapshot, true, |key| root.holds(key)) {
        tracing::debug!(%error, "a volume's folder settings could not be saved");
    }
}

/// `belongs` tells which of the file's own values stay: the rest are another file's to hold.
pub fn save_folder_views(
    path: &Path,
    snapshot: FolderViews,
    exit: bool,
    belongs: impl Fn(&FolderKey) -> bool,
) -> FolderViewsSave {
    save_to(ViewsFile { path, volume: None }, snapshot, exit, belongs)
}

struct ViewsFile<'a> {
    path: &'a Path,
    /// The root of the private volume the file is on, which its folders are named relative to.
    volume: Option<&'a Path>,
}

fn save_to(
    ViewsFile { path, volume }: ViewsFile<'_>,
    snapshot: FolderViews,
    exit: bool,
    belongs: impl Fn(&FolderKey) -> bool,
) -> FolderViewsSave {
    let lock = lock_saves(path, if exit { EXIT_LOCK_WAIT } else { Duration::ZERO });
    if let Err(error) = &lock {
        if error.kind() == io::ErrorKind::WouldBlock && !exit {
            return FolderViewsSave::Busy;
        }
        tracing::debug!(%error, path = %path.display(), "saving folder settings unlocked");
    }
    let saved = match read_state_file(path).and_then(|contents| {
        contents
            .map(|contents| {
                FolderViews::parse_in(&contents, volume).map(|(views, _)| views.only(&belongs))
            })
            .transpose()
    }) {
        Ok(saved) => saved,
        Err(error) => return FolderViewsSave::Failed(error),
    };
    let (written, changed) = match saved {
        Some(saved) => {
            let merged = snapshot.merged_over(saved);
            let changed = !merged.same_views(&snapshot);
            (merged, changed)
        }
        None => (snapshot, false),
    };
    let result = written.to_toml_in(volume).and_then(|contents| {
        fs::create_dir_all(path.parent().unwrap_or(path))?;
        crate::storage::atomic_write(path, contents.as_bytes())
    });
    if result.is_ok() {
        writer::note(path, file_stamp(path));
    }
    drop(lock);
    match result {
        Ok(()) => FolderViewsSave::Saved(changed.then_some(written)),
        Err(error) => FolderViewsSave::Failed(error),
    }
}

#[cfg(test)]
pub(super) mod tests;
