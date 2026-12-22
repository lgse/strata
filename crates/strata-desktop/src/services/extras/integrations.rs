// SPDX-License-Identifier: MIT

//! Installs integrations from the extras repository the way the bundled catalog is installed,
//! with a record of where they came from.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{download::hex_digest, index::fingerprint, moved};
use crate::services::{
    file_providers,
    integration_catalog::{
        self, Entry, ExtraOrigin, MANIFEST_FILE, RECORD_FILE, Record, Status, installed_files,
        private_directory, read_installed, read_record, write_private,
    },
};

const PREVIOUS_DIRECTORY: &str = "providers-previous";
/// Not a provider id, so what it names is never taken for a kept version.
const STAGED_PREFIX: &str = ".new-";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub entry: Entry,
    /// An installed file was changed or removed since.
    pub modified: bool,
    /// An index entry with another [`fingerprint`](super::Entry::fingerprint) is an update.
    pub fingerprint: String,
    /// Whether [`restore_previous`] has a version to bring back.
    pub has_previous: bool,
    /// The fingerprint the user went back from, which is not to be installed again unasked.
    pub skipped: Option<String>,
}

/// Every integration installed from the extras repository. One whose files no longer make a
/// valid entry is left out, so it is listed as added by hand.
pub fn installed(root: &Path) -> Vec<Installed> {
    let mut installed: Vec<Installed> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| read(root, entry.file_name().to_str()?))
        .collect();
    installed.sort_by(|a, b| a.entry.id.cmp(&b.entry.id));
    installed
}

fn read(root: &Path, id: &str) -> Option<Installed> {
    let (record, origin) = extra_record(root, id)?;
    let entry = read_installed(root, id, &record)
        .inspect_err(|error| tracing::warn!(id, error, "unreadable installed integration"))
        .ok()?;
    let modified = matches!(
        integration_catalog::status(&entry, root),
        Status::Installed { modified: true, .. }
    );
    Some(Installed {
        entry,
        modified,
        fingerprint: recorded_fingerprint(&record),
        has_previous: read_previous(root, id).is_ok(),
        skipped: origin.skipped,
    })
}

fn extra_record(root: &Path, id: &str) -> Option<(Record, ExtraOrigin)> {
    let directory = root.join(id);
    if !file_providers::slug(id) || !integration_catalog::is_directory(&directory) {
        return None;
    }
    let record = read_record(&directory)?;
    let bundled_before = || {
        moved::is_integration(id).then(|| ExtraOrigin {
            commit: String::new(),
            skipped: None,
        })
    };
    let origin = record.origin.clone().or_else(bundled_before)?;
    Some((record, origin))
}

/// Leaves out the registration, which Strata writes itself.
fn recorded_fingerprint(record: &Record) -> String {
    let mut files = record.files.clone();
    files.remove(MANIFEST_FILE);
    fingerprint(&files)
}

/// Installs `entry`, downloaded at `commit`, or updates the installed copy, whose files are
/// kept for [`restore_previous`].
pub fn install(root: &Path, entry: &Entry, commit: &str) -> Result<(), String> {
    let origin = ExtraOrigin {
        commit: commit.to_owned(),
        skipped: None,
    };
    if !root.join(&entry.id).exists() {
        return integration_catalog::install_from(entry, root, Some(origin)).map(|_| ());
    }
    let (current, _) = extra_record(root, &entry.id)
        .ok_or_else(|| format!("{} was not installed from the extras", entry.id))?;
    // Installing it again would lose the version kept from the last real update.
    if current.catalog == entry.hash && !current.modified(&root.join(&entry.id)) {
        return Ok(());
    }
    replace(root, entry, origin, &current)
}

/// Reinstalls the version the last update replaced and keeps the current one in its place.
pub fn restore_previous(root: &Path, id: &str) -> Result<(), String> {
    let (current, _) = extra_record(root, id).ok_or_else(|| format!("{id} is not installed"))?;
    let (entry, mut origin) = read_previous(root, id)?;
    origin.skipped = Some(recorded_fingerprint(&current));
    replace(root, &entry, origin, &current)
}

/// Deletes an integration and the version kept for it.
pub fn remove(root: &Path, id: &str) -> Result<(), String> {
    integration_catalog::remove(root, id)?;
    let previous = previous_root(root)?.join(id);
    if integration_catalog::is_directory(&previous) {
        fs::remove_dir_all(&previous)
            .map_err(|error| format!("{}: {error}", previous.display()))?;
    }
    Ok(())
}

fn previous_root(root: &Path) -> Result<PathBuf, String> {
    Ok(root
        .parent()
        .ok_or("the provider folder has no parent")?
        .join(PREVIOUS_DIRECTORY))
}

/// The kept version, refused if any of its files changed since it was kept.
fn read_previous(root: &Path, id: &str) -> Result<(Entry, ExtraOrigin), String> {
    let previous = previous_root(root)?;
    let (record, origin) =
        extra_record(&previous, id).ok_or_else(|| format!("no previous version of {id}"))?;
    let entry = read_installed(&previous, id, &record)?;
    let intact = entry
        .files
        .iter()
        .all(|(name, bytes)| record.files.get(name) == Some(&hex_digest(bytes)));
    if !intact {
        return Err(format!("the previous version of {id} was changed"));
    }
    Ok((entry, origin))
}

/// Installs `entry` over the copy `current` records, which becomes the previous version. The
/// kept version changes only once the installed one did, so an install that is refused leaves
/// both as they were.
fn replace(
    root: &Path,
    entry: &Entry,
    origin: ExtraOrigin,
    current: &Record,
) -> Result<(), String> {
    let id = &entry.id;
    let staged = stage_current(root, id, current)?;
    let installed = integration_catalog::install_from(entry, root, Some(origin)).map(|_| ());
    let previous = previous_root(root)?.join(id);
    let settled = match staged {
        // Written over, if only in part: the staged copy is the last one of that version.
        Some(staged) if installed.is_ok() || current.modified(&root.join(id)) => {
            remove_directory(&previous).and_then(|()| fs::rename(staged, &previous))
        }
        Some(staged) => fs::remove_dir_all(staged),
        // A copy the user changed is not kept, and what was kept before is then older than
        // "previous" says, unless an install that failed half way had kept this very version.
        None if installed.is_ok() && !keeps(root, id, current) => remove_directory(&previous),
        None => Ok(()),
    };
    if let Err(error) = settled {
        tracing::warn!(id, %error, "unable to keep the previous version of an integration");
    }
    installed
}

/// Whether the kept version is the one `record` names, as it was installed.
fn keeps(root: &Path, id: &str, record: &Record) -> bool {
    read_previous(root, id).is_ok_and(|(kept, _)| kept.hash == record.catalog)
}

fn remove_directory(path: &Path) -> std::io::Result<()> {
    if integration_catalog::is_directory(path) {
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

/// Copies the installed files beside the kept version, for [`replace`] to put in its place.
/// `None` if the user changed them: the copy would then not be the version its record names.
fn stage_current(root: &Path, id: &str, record: &Record) -> Result<Option<PathBuf>, String> {
    let previous = previous_root(root)?;
    private_directory(&previous)?;
    let staged = previous.join(format!("{STAGED_PREFIX}{id}"));
    // One may be left by a run that was cut short.
    remove_directory(&staged).map_err(|error| format!("{}: {error}", staged.display()))?;
    let Ok(files) = installed_files(&root.join(id), record) else {
        return Ok(None);
    };
    let changed =
        |(name, bytes): (&String, &Vec<u8>)| record.files.get(name) != Some(&hex_digest(bytes));
    if files.iter().any(changed) {
        return Ok(None);
    }
    private_directory(&staged)?;
    for (name, bytes) in &files {
        let path = staged.join(name);
        if let Some(parent) = path.parent().filter(|parent| *parent != staged) {
            private_directory(parent)?;
        }
        write_private(&path, bytes)?;
    }
    let record = serde_json::to_vec_pretty(record).map_err(|error| error.to_string())?;
    write_private(&staged.join(RECORD_FILE), &record)?;
    Ok(Some(staged))
}

#[cfg(test)]
mod tests;
