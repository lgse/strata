// SPDX-License-Identifier: MIT

//! A release archive carries its bundled plugins in `plugins`. An update installs them with the
//! binary, so the plugin API a binary offers and the plugins beside it come from one release.

use std::{
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use crate::settings::plugins::installed_bundled_plugins_dir;

const ARCHIVE_DIRECTORY: &str = "plugins";
const RETIRED_DIRECTORY: &str = "retired";

/// A release's plugins, copied onto the file system of the installed ones but not yet in use.
/// Dropping it removes the copy.
pub(super) struct StagedPlugins {
    installed: PathBuf,
    stage: tempfile::TempDir,
    replacement: Option<PathBuf>,
}

pub(super) fn stage(package_dir: &Path, exe_dir: &Path) -> Result<StagedPlugins, String> {
    stage_beside_installed(package_dir, exe_dir).map_err(|error| staging_error(&error))
}

fn stage_beside_installed(package_dir: &Path, exe_dir: &Path) -> io::Result<StagedPlugins> {
    let installed = installed_bundled_plugins_dir(exe_dir);
    let parent = installed.parent().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".plugins-update-")
        .tempdir_in(parent)?;
    let source = package_dir.join(ARCHIVE_DIRECTORY);
    let replacement = if source.is_dir() {
        let replacement = stage.path().join(ARCHIVE_DIRECTORY);
        copy_tree(&source, &replacement)?;
        Some(replacement)
    } else {
        None
    };
    Ok(StagedPlugins {
        installed,
        stage,
        replacement,
    })
}

impl StagedPlugins {
    /// Replaces the installed plugins, or removes them when the release has none. A failure
    /// leaves the installed plugins as they were.
    pub(super) fn commit(self) -> Result<(), String> {
        self.swap().map_err(|error| staging_error(&error))
    }

    fn swap(&self) -> io::Result<()> {
        let retired = self.stage.path().join(RETIRED_DIRECTORY);
        let had_installed = match fs::rename(&self.installed, &retired) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        if let Some(replacement) = &self.replacement {
            fs::rename(replacement, &self.installed).inspect_err(|_error| {
                if had_installed {
                    let _restored = fs::rename(&retired, &self.installed);
                }
            })?;
        }
        // The swap is done: failing here would roll the binary back and leave the new plugins.
        if let Some(parent) = self.installed.parent() {
            let _synced = fs::File::open(parent).and_then(|directory| directory.sync_all());
        }
        Ok(())
    }
}

fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir(target)?;
    fs::set_permissions(target, fs::Permissions::from_mode(0o755))?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let copy = target.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &copy)?;
        } else {
            fs::copy(entry.path(), &copy)?;
            fs::set_permissions(&copy, fs::Permissions::from_mode(0o644))?;
            fs::File::open(&copy)?.sync_all()?;
        }
    }
    Ok(())
}

fn staging_error(error: &io::Error) -> String {
    rust_i18n::t!(
        "Could not stage the update: %{error}",
        error = crate::services::io_error_detail(error)
    )
    .into_owned()
}

#[cfg(test)]
mod tests;
