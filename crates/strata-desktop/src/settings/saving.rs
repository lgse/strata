// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeSet,
    future::Future,
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{
    InterfaceRenderer, Preferences, RETIRED_SETTINGS, SettingKey, TransparencyPreferences,
    persistence::merged_settings_observing, read_loaded_preferences, record_changes, settings_path,
    transparency::read_saved_transparency,
};
use crate::storage::{
    FileStamp,
    writer::{self, Policy},
};

/// Result of checking `settings.toml` on disk for external changes.
pub enum ExternalReload {
    /// Disk state matched our last observed state, or local changes are pending/unsaved.
    Unchanged,
    /// `settings.toml` changed on disk and was reloaded into fresh values.
    Reloaded {
        preferences: Box<Preferences>,
        rune: RunePreferences,
    },
    /// `settings.toml` changed on disk, but the new file could not be read.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiskState {
    Missing,
    Present {
        dev: u64,
        ino: u64,
        mtime: i64,
        mtime_nsec: i64,
        ctime: i64,
        ctime_nsec: i64,
        len: u64,
        mode: u32,
    },
    Unreadable(io::ErrorKind),
}

impl DiskState {
    fn of(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(meta) => Self::Present {
                dev: meta.dev(),
                ino: meta.ino(),
                mtime: meta.mtime(),
                mtime_nsec: meta.mtime_nsec(),
                ctime: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
                len: meta.len(),
                mode: meta.mode(),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::Missing,
            Err(error) => Self::Unreadable(error.kind()),
        }
    }

    fn file_stamp(self) -> Option<FileStamp> {
        match self {
            Self::Present {
                ino,
                mtime,
                mtime_nsec,
                len,
                ..
            } => Some((ino, mtime, mtime_nsec, len)),
            Self::Missing | Self::Unreadable(_) => None,
        }
    }
}

struct LoadedState {
    preferences: Preferences,
    transparency: TransparencyPreferences,
    load_failure: Option<io::Error>,
    saved_base: toml::Table,
    dirty_keys: BTreeSet<SettingKey>,
}

fn read_loaded_state(track: RuneTracking) -> LoadedState {
    let (mut preferences, load_failure, salvaged) = read_loaded_preferences();
    let (transparency, repaired_transparency) = if track.transparency && load_failure.is_none() {
        read_saved_transparency()
    } else {
        (TransparencyPreferences::default(), Vec::new())
    };
    let parsed = preferences.clone();
    preferences.normalize_loaded();
    let mut saved_base = toml::Table::try_from(&preferences).unwrap_or_default();
    let mut dirty_keys: BTreeSet<SettingKey> =
        salvaged.into_iter().map(|key| (key, None)).collect();
    record_changes(
        &mut dirty_keys,
        &toml::Table::try_from(&parsed).unwrap_or_default(),
        &saved_base,
    );
    if track.transparency {
        transparency.insert_into_table(&mut saved_base);
        for key in repaired_transparency {
            dirty_keys.insert((key.to_owned(), None));
        }
    }
    LoadedState {
        preferences,
        transparency,
        load_failure,
        saved_base,
        dirty_keys,
    }
}

/// Rune-only visual preferences persisted alongside [`Preferences`] in `settings.toml`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunePreferences {
    pub transparency: TransparencyPreferences,
}

#[derive(Clone, Copy, Default)]
struct RuneTracking {
    transparency: bool,
}

#[derive(Clone, Copy, Default)]
struct RuneCommit {
    transparency: Option<TransparencyPreferences>,
}

pub fn load() -> (Preferences, Saving) {
    let (preferences, _, saving) = load_internal(RuneTracking::default());
    (preferences, saving)
}

pub fn load_rune() -> (Preferences, RunePreferences, Saving) {
    load_internal(RuneTracking { transparency: true })
}

fn load_internal(track: RuneTracking) -> (Preferences, RunePreferences, Saving) {
    let path = settings_path();
    let disk_state = DiskState::of(&path);
    writer::note(&path, disk_state.file_stamp());
    let LoadedState {
        preferences,
        transparency,
        load_failure,
        saved_base,
        dirty_keys,
    } = read_loaded_state(track);
    let saving = Saving {
        startup_interface_renderer: preferences.interface_renderer,
        startup_locale: preferences.language.locale(),
        load_failure,
        baseline: preferences.clone(),
        baseline_transparency: track.transparency.then_some(transparency),
        revision: 0,
        unsaved: false,
        generation: 0,
        last_queued: saved_base,
        dirty_keys,
        disk_state,
    };
    (preferences, RunePreferences { transparency }, saving)
}

pub struct Saving {
    startup_interface_renderer: InterfaceRenderer,
    startup_locale: &'static str,
    /// Why saving is off for this session: the file existed but could not be read.
    load_failure: Option<io::Error>,
    /// The values as of the last commit, to see whether the next one changes anything.
    baseline: Preferences,
    baseline_transparency: Option<TransparencyPreferences>,
    revision: u64,
    /// A save is owed: one is on its way, or the last one failed.
    unsaved: bool,
    generation: u64,
    /// The settings as of the last load or queued save, to see what a save changes.
    last_queued: toml::Table,
    /// Changed or repaired since a save last succeeded; a save writes only these.
    dirty_keys: BTreeSet<SettingKey>,
    /// Last observed `settings.toml` filesystem metadata for external-change detection.
    disk_state: DiskState,
}

#[must_use = "a queued save is awaited and its result given to `Saving::saved`"]
pub struct Commit {
    /// Whether a value differs from the commit before.
    pub changed: bool,
    pub save: Option<PendingSave>,
    pub problem: Option<SaveProblem>,
}

struct SaveDone {
    result: io::Result<Option<FileStamp>>,
    saw_expected: bool,
}

type PendingSaveFuture = Pin<Box<dyn Future<Output = SaveDone>>>;

/// A save on its way to the file.
pub struct PendingSave {
    generation: u64,
    path: PathBuf,
    done: PendingSaveFuture,
}

impl PendingSave {
    /// Waits for the writer. A writer that went away counts as a cancelled write.
    pub async fn finished(self) -> FinishedSave {
        let SaveDone {
            result,
            saw_expected,
        } = self.done.await;
        let (result, written_stamp) = match result {
            Ok(stamp) => (Ok(()), stamp),
            Err(error) => (Err(error), None),
        };
        FinishedSave {
            generation: self.generation,
            path: self.path,
            result,
            written_stamp,
            saw_expected,
        }
    }
}

/// The result of one queued save, for [`Saving::saved`].
pub struct FinishedSave {
    generation: u64,
    path: PathBuf,
    result: io::Result<()>,
    written_stamp: Option<FileStamp>,
    saw_expected: bool,
}

/// Why a commit queued no save although one is owed.
pub enum SaveProblem {
    UnreadableAtStartup {
        path: PathBuf,
    },
    /// The values could not be put in the file's form. Each later commit tries again.
    Snapshot {
        path: PathBuf,
        error: io::Error,
    },
}

pub enum SaveOutcome {
    Saved,
    /// Writing failed; each later commit tries again.
    Failed {
        path: PathBuf,
        error: io::Error,
    },
    /// A later save was queued meanwhile, and its result is the one that counts.
    Superseded,
}

impl Saving {
    pub fn commit(&mut self, preferences: &Preferences) -> Commit {
        self.commit_internal(preferences, RuneCommit::default())
    }

    pub fn commit_rune(&mut self, preferences: &Preferences, rune: RunePreferences) -> Commit {
        self.commit_internal(
            preferences,
            RuneCommit {
                transparency: Some(rune.transparency.normalized()),
            },
        )
    }

    fn record_rune(&mut self, rune: RuneCommit, already_changed: bool) -> bool {
        let mut changed = already_changed;
        if let Some(transparency) = rune.transparency
            && self.baseline_transparency != Some(transparency)
        {
            self.baseline_transparency = Some(transparency);
            if !changed {
                self.revision = self.revision.wrapping_add(1);
            }
            changed = true;
        }
        changed
    }

    fn commit_internal(&mut self, preferences: &Preferences, rune: RuneCommit) -> Commit {
        let changed = self.record(preferences);
        let changed = self.record_rune(rune, changed);
        if !changed && !self.unsaved {
            return Commit {
                changed,
                save: None,
                problem: None,
            };
        }
        let path = settings_path();
        if self.load_failure.is_some() {
            return Commit {
                changed,
                save: None,
                problem: changed.then_some(SaveProblem::UnreadableAtStartup { path }),
            };
        }
        self.unsaved = true;
        match toml::Table::try_from(preferences).map_err(io::Error::other) {
            Ok(mut snapshot) => {
                if let Some(transparency) = rune.transparency {
                    transparency.insert_into_table(&mut snapshot);
                }
                Commit {
                    changed,
                    save: Some(self.queue(path, snapshot, preferences)),
                    problem: None,
                }
            }
            Err(error) => Commit {
                changed,
                save: None,
                problem: Some(SaveProblem::Snapshot { path, error }),
            },
        }
    }

    fn queue(
        &mut self,
        path: PathBuf,
        snapshot: toml::Table,
        preferences: &Preferences,
    ) -> PendingSave {
        self.generation += 1;
        record_changes(&mut self.dirty_keys, &self.last_queued, &snapshot);
        self.last_queued = snapshot.clone();
        // Never serialized, so a migration cannot show up as a change.
        if preferences.legacy_omarchy_variant.is_none() {
            self.dirty_keys.insert(("omarchy_variant".to_owned(), None));
        }
        self.dirty_keys
            .extend(RETIRED_SETTINGS.map(|key| (key.to_owned(), None)));
        let keys = self.dirty_keys.clone();
        let target = path.clone();
        let expected_disk_state = self.disk_state;
        let saw_expected = Arc::new(AtomicBool::new(false));
        let saw_expected_writer = Arc::clone(&saw_expected);
        let saved = writer::save_locked(path.clone(), Policy::Config, move || {
            merged_settings_observing(&target, &snapshot, &keys, |locked| {
                saw_expected_writer.store(
                    locked && DiskState::of(&target) == expected_disk_state,
                    Ordering::Relaxed,
                );
            })
        });
        PendingSave {
            generation: self.generation,
            path,
            done: Box::pin(async move {
                let result = saved
                    .await
                    .unwrap_or_else(|_| Err(io::Error::from(rustix::io::Errno::CANCELED)));
                SaveDone {
                    result,
                    saw_expected: saw_expected.load(Ordering::Relaxed),
                }
            }),
        }
    }

    /// Takes the result of a queued save. Only the latest save's result counts.
    pub fn saved(&mut self, finished: FinishedSave) -> SaveOutcome {
        if finished.generation != self.generation {
            return SaveOutcome::Superseded;
        }
        match finished.result {
            Ok(()) => {
                self.unsaved = false;
                self.dirty_keys.clear();
                if finished.saw_expected
                    && let Some(written_stamp) = finished.written_stamp
                {
                    let current = DiskState::of(&finished.path);
                    if current.file_stamp() == Some(written_stamp) {
                        self.disk_state = current;
                    }
                }
                SaveOutcome::Saved
            }
            Err(error) => SaveOutcome::Failed {
                path: finished.path,
                error,
            },
        }
    }

    fn has_pending_changes(&self, preferences: &Preferences, rune: RunePreferences) -> bool {
        self.unsaved
            || self.baseline != *preferences
            || self
                .baseline_transparency
                .is_some_and(|base| base != rune.transparency.normalized())
    }

    /// Reloads `settings.toml` only when its on-disk metadata changed and no local save is owed.
    pub fn reload_rune_if_changed_on_disk(
        &mut self,
        current_preferences: &Preferences,
        current_rune: RunePreferences,
    ) -> ExternalReload {
        if self.has_pending_changes(current_preferences, current_rune) {
            return ExternalReload::Unchanged;
        }
        let path = settings_path();
        let disk_state = DiskState::of(&path);
        if disk_state == self.disk_state {
            return ExternalReload::Unchanged;
        }
        writer::note(&path, disk_state.file_stamp());
        let loaded = read_loaded_state(RuneTracking { transparency: true });
        self.disk_state = disk_state;
        if let Some(error) = loaded.load_failure {
            self.load_failure = Some(error);
            return ExternalReload::Failed;
        }
        self.load_failure = None;
        self.baseline = loaded.preferences.clone();
        self.baseline_transparency = Some(loaded.transparency);
        self.last_queued = loaded.saved_base;
        self.dirty_keys = loaded.dirty_keys;
        self.revision = self.revision.wrapping_add(1);
        ExternalReload::Reloaded {
            preferences: Box::new(loaded.preferences),
            rune: RunePreferences {
                transparency: loaded.transparency,
            },
        }
    }

    pub fn record_adopted(&mut self, preferences: &Preferences, keys: &[&str]) -> bool {
        if let Ok(current) = toml::Table::try_from(preferences) {
            for key in keys {
                match current.get(*key) {
                    Some(value) => self.last_queued.insert((*key).to_owned(), value.clone()),
                    None => self.last_queued.remove(*key),
                };
                self.dirty_keys.remove(&((*key).to_owned(), None));
            }
        }
        self.record(preferences)
    }

    pub fn rebase(&mut self, preferences: &Preferences) {
        if let Ok(mut normalized) = toml::Table::try_from(preferences) {
            if let Some(transparency) = self.baseline_transparency {
                transparency.insert_into_table(&mut normalized);
            }
            record_changes(&mut self.dirty_keys, &self.last_queued, &normalized);
            self.last_queued = normalized;
        }
        self.baseline = preferences.clone();
    }

    fn record(&mut self, preferences: &Preferences) -> bool {
        if self.baseline == *preferences {
            return false;
        }
        self.baseline = preferences.clone();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether a save not yet written, or one that failed, would replace `key` on disk.
    pub fn setting_unsaved(&self, key: &str) -> bool {
        self.dirty_keys.iter().any(|(dirty, _)| dirty == key)
    }

    /// Whether a save is owed: one is on its way, or the last one failed.
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }

    /// Why saving is off for this session: the file existed but could not be read.
    pub fn load_failure(&self) -> Option<&io::Error> {
        self.load_failure.as_ref()
    }

    pub fn startup_interface_renderer(&self) -> InterfaceRenderer {
        self.startup_interface_renderer
    }

    pub fn startup_locale(&self) -> &'static str {
        self.startup_locale
    }
}

#[cfg(test)]
mod tests;
