// SPDX-License-Identifier: MIT

//! Installs integrations from the extras repository the way the bundled catalog is installed,
//! with a record of where they came from.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{download::hex_digest, index::fingerprint};
use crate::services::{
    file_providers,
    integration_catalog::{
        self, Entry, ExtraOrigin, MANIFEST_FILE, RECORD_FILE, Record, Status, private_directory,
        read_installed, read_record, write_private,
    },
};

const PREVIOUS_DIRECTORY: &str = "providers-previous";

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
    let origin = record.origin.clone()?;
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
    if root.join(&entry.id).exists() {
        let (record, _) = extra_record(root, &entry.id)
            .ok_or_else(|| format!("{} was not installed from the extras", entry.id))?;
        keep(root, &entry.id, &record)?;
    }
    integration_catalog::install_from(entry, root, Some(origin)).map(|_| ())
}

/// Reinstalls the version the last update replaced and keeps the current one in its place.
pub fn restore_previous(root: &Path, id: &str) -> Result<(), String> {
    let (current, _) = extra_record(root, id).ok_or_else(|| format!("{id} is not installed"))?;
    let (entry, mut origin) = read_previous(root, id)?;
    origin.skipped = Some(recorded_fingerprint(&current));
    keep(root, id, &current)?;
    integration_catalog::install_from(&entry, root, Some(origin)).map(|_| ())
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

/// Copies the installed files to the previous version's place. Changes the user made are not
/// kept: the copy would then not be the version its record names.
fn keep(root: &Path, id: &str, record: &Record) -> Result<(), String> {
    let previous = previous_root(root)?;
    private_directory(&previous)?;
    let describe = |error: std::io::Error| format!("{}: {error}", previous.display());
    let target = previous.join(id);
    if integration_catalog::is_directory(&target) {
        fs::remove_dir_all(&target).map_err(describe)?;
    }
    let installed = root.join(id);
    let mut files = Vec::new();
    for (name, hash) in record
        .files
        .iter()
        .filter(|(name, _)| *name != MANIFEST_FILE)
    {
        match fs::read(installed.join(name)) {
            Ok(bytes) if hex_digest(&bytes) == *hash => files.push((name, bytes)),
            _ => return Ok(()),
        }
    }
    private_directory(&target)?;
    for (name, bytes) in files {
        let path = target.join(name);
        if let Some(parent) = path.parent().filter(|parent| *parent != target) {
            private_directory(parent)?;
        }
        write_private(&path, &bytes)?;
    }
    let record = serde_json::to_vec_pretty(record).map_err(|error| error.to_string())?;
    write_private(&target.join(RECORD_FILE), &record)
}

#[cfg(test)]
mod tests;
