// SPDX-License-Identifier: MIT

//! The bundled plugins as compiled into this binary. An updater older than bundled plugins
//! replaces only the binary, which then finds no plugins beside it, and so does a binary a
//! failed update fell back to, whose restart removed that release's plugins. This writes them
//! where an installer would have, and later updates replace them like any other install's.

use std::{
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

type BundledFile = (&'static str, &'static [u8]);
type BundledEntry = (&'static str, &'static [BundledFile]);

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/bundled_plugins.rs"));
}

/// The plugins that ship with this build, wherever it finds them.
pub fn bundled_plugin_ids() -> impl Iterator<Item = &'static str> {
    bundle::BUNDLED.iter().map(|(id, _)| *id)
}

/// Does nothing in a build that never updates itself, when `STRATA_BUNDLED_PLUGINS_DIR` names
/// the plugins to use, or when any bundled plugin directory exists. A failure only leaves the
/// plugins missing.
pub fn restore_missing_bundled_plugins() {
    if cfg!(any(debug_assertions, strata_updater_disabled))
        || std::env::var_os(super::BUNDLED_PLUGINS_ENV).is_some()
    {
        return;
    }
    if let Ok(executable) = std::env::current_exe() {
        restore_beside(&executable, &super::bundled_plugins_dirs());
    }
}

fn restore_beside(executable: &Path, searched: &[PathBuf]) {
    if searched.iter().any(|directory| directory.is_dir()) {
        return;
    }
    let Some(exe_dir) = executable.parent() else {
        return;
    };
    let target = super::installed_bundled_plugins_dir(exe_dir);
    if let Err(error) = write_plugins(&target) {
        tracing::debug!(%error, path = %target.display(), "could not restore the bundled plugins");
    }
}

fn write_plugins(target: &Path) -> io::Result<()> {
    let parent = target.parent().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".plugins-restore-")
        .tempdir_in(parent)?;
    let staged = stage.path().join("plugins");
    create_directory(&staged)?;
    for (plugin, files) in bundle::BUNDLED {
        let directory = staged.join(plugin);
        create_directory(&directory)?;
        for (name, contents) in *files {
            let file = directory.join(name);
            if let Some(parent) = file.parent()
                && !parent.is_dir()
            {
                create_directory(parent)?;
            }
            fs::write(&file, contents)?;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
        }
    }
    // Refused when another instance has written them meanwhile, which serves as well.
    fs::rename(&staged, target)
}

fn create_directory(directory: &Path) -> io::Result<()> {
    fs::create_dir(directory)?;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o755))
}

#[cfg(test)]
mod tests;
