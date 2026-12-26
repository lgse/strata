// SPDX-License-Identifier: MIT

//! Installs plugins from the extras repository into the user's plugin directory.
//!
//! An installed plugin holds a record of the files it came with, which tells it from one the
//! user added by hand: Strata only updates or removes a plugin that has one. The version an
//! update replaces is kept beside the plugin directory, one per plugin, so it can be restored.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read as _},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};
use strata_plugin_ir::PluginManifest;

use super::{Entry, EntryVersion, ExtrasError, Kind, download::hex_digest, updates::Update};

const RECORD_FILE: &str = ".strata-install.json";
const RECORD_VERSION: u32 = 1;
const MANIFEST_FILE: &str = "manifest.toml";
const PREVIOUS_DIRECTORY: &str = "plugins-previous";
const STAGE_PREFIX: &str = ".plugins-install-";

#[derive(Debug)]
pub enum PluginInstallError {
    Entry(ExtrasError),
    /// A plugin the user added by hand has this id.
    Manual,
    NotInstalled,
    Io(io::Error),
}

impl From<io::Error> for PluginInstallError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// How an installed plugin compares with the files it was installed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: EntryVersion,
    /// A file was changed, added or removed since.
    pub modified: bool,
    /// The version [`restore_previous`] would bring back.
    pub previous: Option<EntryVersion>,
    /// The version the user went back from, which is not to be installed again unasked.
    pub skipped: Option<EntryVersion>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    record_version: u32,
    /// The commit of the extras repository the files came from.
    commit: String,
    version: String,
    files: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skipped: Option<String>,
}

impl Record {
    fn read(plugin: &Path) -> Option<Self> {
        let path = plugin.join(RECORD_FILE);
        if !is_real(plugin, fs::Metadata::is_dir) || !is_real(&path, fs::Metadata::is_file) {
            return None;
        }
        let record: Self = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        (record.record_version == RECORD_VERSION).then_some(record)
    }

    fn write(&self, plugin: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        crate::storage::atomic_write(&plugin.join(RECORD_FILE), &json)
    }

    fn matches(&self, plugin: &Path) -> io::Result<bool> {
        let mut found = BTreeSet::new();
        if !list_files(plugin, "", 0, &mut found)? {
            return Ok(false);
        }
        found.remove(RECORD_FILE);
        if !found.iter().eq(self.files.keys()) {
            return Ok(false);
        }
        for (path, hash) in &self.files {
            let mut bytes = Vec::new();
            fs::File::open(plugin.join(path))?
                .take(super::download::MAX_FILE_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if hex_digest(&bytes) != *hash {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// `None` unless `id` is installed from the extras repository.
pub fn installed(plugins: &Path, id: &str) -> Option<Installed> {
    let plugin = plugins.join(id);
    let record = Record::read(&plugin)?;
    let previous = previous_directory(plugins)
        .ok()
        .and_then(|previous| Record::read(&previous.join(id)))
        .and_then(|record| EntryVersion::parse(&record.version));
    Some(Installed {
        version: EntryVersion::parse(&record.version)?,
        modified: !record.matches(&plugin).unwrap_or(false),
        previous,
        skipped: record.skipped.as_deref().and_then(EntryVersion::parse),
    })
}

/// The ids of every plugin installed from the extras repository.
pub fn installed_ids(plugins: &Path) -> Vec<String> {
    let mut ids: Vec<String> = fs::read_dir(plugins)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| Record::read(&entry.path()).is_some())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    ids.sort();
    ids
}

/// The update `entry` is to the installed copy, if it is one to offer.
pub(super) fn update_of(plugins: &Path, entry: &Entry) -> Option<Update> {
    let found = installed(plugins, &entry.id)?;
    let version = entry.version.as_ref()?;
    let Kind::Plugin(info) = &entry.kind else {
        return None;
    };
    if !entry.supported || *version <= found.version || found.skipped.as_ref() == Some(version) {
        return None;
    }
    let manifest = fs::read_to_string(plugins.join(&entry.id).join(MANIFEST_FILE)).ok();
    let allowed = manifest
        .and_then(|text| PluginManifest::from_toml_str(&text).ok())
        .map(|manifest| manifest.permissions())
        .unwrap_or_default();
    Some(Update {
        plugin: true,
        id: entry.id.clone(),
        release: version.to_string(),
        modified: found.modified,
        asks_more: !info.permissions.is_subset(&allowed),
    })
}

/// One change at a time: an update nobody asked for must not meet one the user makes.
fn changing() -> MutexGuard<'static, ()> {
    static CHANGING: Mutex<()> = Mutex::new(());
    CHANGING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Like [`install`], but only while the update still needs no decision from the user. Returns
/// whether it was installed.
pub(super) fn install_unattended(
    plugins: &Path,
    entry: &Entry,
    commit: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<bool, PluginInstallError> {
    let _changing = changing();
    if update_of(plugins, entry).is_none_or(|update| update.needs_decision()) {
        return Ok(false);
    }
    install_files(plugins, entry, commit, files).map(|_| true)
}

/// Installs `files`, downloaded for `entry` at `commit`, or updates the installed copy, whose
/// files are kept for [`restore_previous`]. Returns the manifest that is now installed.
///
/// The plugin directory always holds either the old or the new version: the new one is written
/// elsewhere and then moved into place.
pub fn install(
    plugins: &Path,
    entry: &Entry,
    commit: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<PluginManifest, PluginInstallError> {
    let _changing = changing();
    install_files(plugins, entry, commit, files)
}

fn install_files(
    plugins: &Path,
    entry: &Entry,
    commit: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<PluginManifest, PluginInstallError> {
    let manifest = check(entry, files).map_err(PluginInstallError::Entry)?;
    fs::create_dir_all(plugins)?;
    if added_under_another_name(plugins, &entry.id) {
        return Err(PluginInstallError::Manual);
    }
    let target = plugins.join(&entry.id);
    let replaces = fs::symlink_metadata(&target).is_ok();
    let record = Record {
        record_version: RECORD_VERSION,
        commit: commit.to_owned(),
        version: manifest.version.clone(),
        files: files
            .iter()
            .map(|(path, bytes)| (path.clone(), hex_digest(bytes)))
            .collect(),
        skipped: None,
    };
    if replaces {
        let current = Record::read(&target).ok_or(PluginInstallError::Manual)?;
        // Installing it again would lose the version kept from the last real update.
        if current.files == record.files && current.matches(&target)? {
            return Ok(manifest);
        }
    }

    let stage = stage(plugins)?;
    let staged = stage.path().join(&entry.id);
    write_files(&staged, files)?;
    record.write(&staged)?;

    if replaces {
        let previous = previous_directory(plugins)?;
        fs::create_dir_all(&previous)?;
        replace(&target, &staged, &previous.join(&entry.id), stage.path())?;
    } else {
        fs::rename(&staged, &target)?;
    }
    Ok(manifest)
}

/// Swaps the installed copy with the one the last update replaced, which can be undone the
/// same way.
pub fn restore_previous(plugins: &Path, id: &str) -> Result<(), PluginInstallError> {
    let _changing = changing();
    let target = plugins.join(id);
    let previous = previous_directory(plugins)?.join(id);
    let (Some(current), Some(mut restored)) = (Record::read(&target), Record::read(&previous))
    else {
        return Err(PluginInstallError::NotInstalled);
    };
    restored.skipped = Some(current.version);
    restored.write(&previous)?;
    let stage = stage(plugins)?;
    let staged = stage.path().join(id);
    fs::rename(&previous, &staged)?;
    if let Err(error) = replace(&target, &staged, &previous, stage.path()) {
        fs::rename(&staged, &previous)?;
        return Err(error.into());
    }
    Ok(())
}

/// Deletes a plugin installed from the extras repository, and the version kept for it.
pub fn remove(plugins: &Path, id: &str) -> Result<(), PluginInstallError> {
    let _changing = changing();
    let target = plugins.join(id);
    if Record::read(&target).is_none() {
        return Err(PluginInstallError::NotInstalled);
    }
    let previous = previous_directory(plugins)?.join(id);
    if Record::read(&previous).is_some() {
        fs::remove_dir_all(previous)?;
    }
    // Moved away first, so a failure cannot leave half a plugin to load.
    let stage = stage(plugins)?;
    fs::rename(&target, stage.path().join(id))?;
    Ok(())
}

/// The index says what the user was shown before installing, so the files must agree with it.
fn check(entry: &Entry, files: &BTreeMap<String, Vec<u8>>) -> Result<PluginManifest, ExtrasError> {
    let invalid = |problem: &str| ExtrasError::Entry(format!("{MANIFEST_FILE}: {problem}"));
    let Kind::Plugin(info) = &entry.kind else {
        return Err(ExtrasError::Entry("not a plugin".to_owned()));
    };
    if !entry.supported {
        return Err(ExtrasError::Unsupported);
    }
    let text = files
        .get(MANIFEST_FILE)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .ok_or_else(|| invalid("missing or not UTF-8"))?;
    let manifest =
        PluginManifest::from_toml_str(text).map_err(|error| invalid(&error.to_string()))?;
    if manifest.id != entry.id {
        return Err(invalid("the id differs from the index"));
    }
    if EntryVersion::parse(&manifest.version) != entry.version {
        return Err(invalid("the version differs from the index"));
    }
    if manifest.permissions() != info.permissions {
        return Err(invalid("the permissions differ from the index"));
    }
    if !files.contains_key(&manifest.entry) {
        return Err(invalid("the entry script is not among the files"));
    }
    Ok(manifest)
}

/// Whether a directory not named `id` holds a plugin with that id. Strata loads one plugin per
/// id, so the copy from the extras would either never load, or hide that one and run with the
/// consent given to it.
fn added_under_another_name(plugins: &Path, id: &str) -> bool {
    fs::read_dir(plugins)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() != id)
        .filter_map(|entry| fs::read_to_string(entry.path().join(MANIFEST_FILE)).ok())
        .filter_map(|text| PluginManifest::from_toml_str(&text).ok())
        .any(|manifest| manifest.id == id)
}

/// Beside the real plugin directory, which may be a link: moves then stay in one file system,
/// and out of the directory Strata watches for plugins.
fn beside(plugins: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(plugins)?
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

fn previous_directory(plugins: &Path) -> io::Result<PathBuf> {
    Ok(beside(plugins)?.join(PREVIOUS_DIRECTORY))
}

fn stage(plugins: &Path) -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(STAGE_PREFIX)
        .tempdir_in(beside(plugins)?)
}

fn write_files(plugin: &Path, files: &BTreeMap<String, Vec<u8>>) -> io::Result<()> {
    for (path, bytes) in files {
        let file = plugin.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&file, bytes)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
        fs::File::open(&file)?.sync_all()?;
    }
    Ok(())
}

/// Moves `target` to `kept` and `staged` to `target`. What `kept` held goes to `discard`.
/// A failure puts everything back.
fn replace(target: &Path, staged: &Path, kept: &Path, discard: &Path) -> io::Result<()> {
    let discarded = discard.join("discarded");
    let had_kept = match fs::rename(kept, &discarded) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    let restore_kept = || {
        if had_kept {
            let _restored = fs::rename(&discarded, kept);
        }
    };
    fs::rename(target, kept).inspect_err(|_| restore_kept())?;
    fs::rename(staged, target).inspect_err(|_| {
        let _restored = fs::rename(kept, target);
        restore_kept();
    })
}

/// Whether `path` itself, not what it links to, is what `kind` asks for.
fn is_real(path: &Path, kind: impl Fn(&fs::Metadata) -> bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| kind(&metadata))
}

/// Adds the path of every file below `directory`. `false` if it holds what Strata never
/// installs: a link or special file, which could lead out of the plugin or never end when read,
/// or a tree deeper or larger than an entry may be.
fn list_files(
    directory: &Path,
    prefix: &str,
    depth: usize,
    found: &mut BTreeSet<String>,
) -> io::Result<bool> {
    if depth > super::index::MAX_DEPTH {
        return Ok(false);
    }
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        let installable = if kind.is_dir() {
            list_files(&entry.path(), &format!("{path}/"), depth + 1, found)?
        } else {
            kind.is_file() && found.insert(path)
        };
        // One more than an entry's files: the record.
        if !installable || found.len() > super::index::MAX_FILES + 1 {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
