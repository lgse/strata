// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    rc::Rc,
    time::Duration,
};

use super::{
    folder_view_file::{
        FolderViewsSave, folder_views_path, load_folder_views, load_volume_folder_views,
        save_folder_views, save_volume_folder_views,
    },
    folder_views::{FolderViews, VolumeRoot, keeper},
};
use crate::{adapters::RemovableRoot, storage::writer};

pub const SAVE_DELAY: Duration = Duration::from_millis(500);
/// Opening folders only refreshes use times, which can wait for other changes.
pub const USE_SAVE_DELAY: Duration = Duration::from_secs(60);

/// The values in memory and why saving is off, if it is.
pub struct FolderViewStore {
    views: FolderViews,
    /// Why saving is off for this session: the file existed but could not be read.
    load_failure: Option<Rc<io::Error>>,
    /// The mounted volumes whose folders' values are saved on the volume, not in the file.
    volumes: Vec<VolumeRoot>,
}

/// A write on its way to the file.
pub struct PendingWrite {
    path: PathBuf,
    edits: u64,
    done: Pin<Box<dyn Future<Output = FolderViewsSave>>>,
}

impl PendingWrite {
    /// Waits for the writer. A writer that went away counts as a cancelled write.
    pub async fn finished(self) -> Written {
        match self.done.await {
            FolderViewsSave::Busy => Written::Busy,
            FolderViewsSave::Failed(error) => Written::Failed {
                path: self.path,
                error,
            },
            FolderViewsSave::Saved(merged) => Written::Saved {
                merged,
                write: SavedWrite { edits: self.edits },
            },
        }
    }
}

/// How a write went, for the interface to act on.
pub enum Written {
    /// Another process was saving: ask for a write again, [`SAVE_DELAY`] from now.
    Busy,
    /// Not written. The changes stay unsaved, and the next write tries again.
    Failed { path: PathBuf, error: io::Error },
    Saved {
        merged: Option<FolderViews>,
        write: SavedWrite,
    },
}

/// A write that reached the file, until [`FolderViewStore::finish_write`] takes it.
#[must_use = "the changes a write carried stay unsaved until finish_write takes it"]
pub struct SavedWrite {
    edits: u64,
}

pub struct UnreadableAtStartup {
    pub path: PathBuf,
    pub error: Rc<io::Error>,
}

impl FolderViewStore {
    /// Reads the file, on the calling thread. Once in a process, at start-up.
    pub fn load() -> Self {
        let (views, load_failure) = load_folder_views();
        Self {
            views,
            load_failure: load_failure.map(Rc::new),
            volumes: Vec::new(),
        }
    }

    pub fn volumes(&self) -> &[VolumeRoot] {
        &self.volumes
    }

    /// Reads what the volume at `root` keeps of its folders, off the calling thread.
    pub fn read_volume(root: PathBuf) -> impl Future<Output = Option<FolderViews>> {
        let read = writer::run(move || load_volume_folder_views(&root));
        async move { read.await.ok().flatten() }
    }

    /// Starts keeping `root`'s folders' values on the volume, with `saved` as it holds them
    /// now. Returns whether a folder's value changed.
    pub fn attach_volume(&mut self, root: VolumeRoot, saved: Option<FolderViews>) -> bool {
        self.volumes.retain(|known| known.path != root.path);
        self.volumes.push(root.clone());
        let volumes = &self.volumes;
        self.views
            .attach(|key| keeper(volumes, key) == Some(&root), saved)
    }

    /// Records the key GIO gives each volume's folders once it lists the volume as a removable
    /// drive. Returns the volumes whose key was learned: their files hold values under it
    /// that [`Self::attach_volume`] could not take in before.
    pub fn learn_removable(&mut self, removable: &[RemovableRoot]) -> Vec<PathBuf> {
        let mut learned = Vec::new();
        for index in 0..self.volumes.len() {
            let volume = &self.volumes[index];
            let uuid = removable
                .iter()
                .find(|root| root.path == volume.path)
                .map(|root| &root.uuid);
            let Some(uuid) = uuid.filter(|uuid| volume.uuid.as_ref() != Some(*uuid)) else {
                continue;
            };
            self.volumes[index].uuid = Some(uuid.clone());
            learned.push(self.volumes[index].path.clone());
            // What the system disk's file holds under the key moves with the next write.
            let (volumes, learned) = (&self.volumes, &self.volumes[index]);
            self.views
                .attach(|key| keeper(volumes, key) == Some(learned), None);
        }
        learned
    }

    /// Forgets `root`'s folders' values: its volume was locked or unmounted.
    pub fn detach_volume(&mut self, root: &Path) -> bool {
        let Some(index) = self.volumes.iter().position(|known| known.path == root) else {
            return false;
        };
        let volumes = &self.volumes;
        let gone = &volumes[index];
        let changed = self.views.detach(|key| keeper(volumes, key) == Some(gone));
        self.volumes.remove(index);
        changed
    }

    pub fn views(&self) -> &FolderViews {
        &self.views
    }

    pub fn views_mut(&mut self) -> &mut FolderViews {
        &mut self.views
    }

    pub fn load_failure(&self) -> Option<&io::Error> {
        self.load_failure.as_deref()
    }

    pub fn begin_write(&self, exit: bool) -> Result<PendingWrite, UnreadableAtStartup> {
        let volumes = self.volumes.clone();
        for root in &volumes {
            let part = self.views.only(|key| keeper(&volumes, key) == Some(root));
            if part.has_unsaved() {
                let root = root.clone();
                drop(writer::run(move || save_volume_folder_views(&root, part)));
            }
        }
        let path = folder_views_path();
        if let Some(error) = &self.load_failure {
            return Err(UnreadableAtStartup {
                path,
                error: error.clone(),
            });
        }
        let snapshot = self.views.only(|key| keeper(&volumes, key).is_none());
        let edits = snapshot.edits();
        let saving = path.clone();
        let saved = writer::run(move || {
            save_folder_views(&saving, snapshot, exit, |key| {
                keeper(&volumes, key).is_none()
            })
        });
        Ok(PendingWrite {
            path,
            edits,
            done: Box::pin(async move {
                saved.await.unwrap_or_else(|_| {
                    FolderViewsSave::Failed(io::Error::from(rustix::io::Errno::CANCELED))
                })
            }),
        })
    }

    pub fn finish_write(&mut self, write: SavedWrite) {
        self.views.mark_saved_through(write.edits);
    }

    pub fn reread() -> impl Future<Output = Option<FolderViews>> {
        let saved = writer::reread(folder_views_path(), |contents| {
            FolderViews::parse(contents).map(|(views, _)| views)
        });
        async move { saved.await.ok().and_then(Result::ok).flatten() }
    }

    pub fn adopt(&mut self, saved: FolderViews) -> bool {
        let volumes = &self.volumes;
        let in_file = |key: &_| keeper(volumes, key).is_none();
        let merged = self
            .views
            .only(in_file)
            .merged_over(saved.only(in_file))
            .joined(self.views.only(|key| !in_file(key)));
        let changed = !merged.same_views(&self.views);
        self.views = merged;
        changed
    }
}

#[cfg(test)]
mod tests;
