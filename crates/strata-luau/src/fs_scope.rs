// SPDX-License-Identifier: MIT

//! Which paths `strata.fs` may read for one plugin.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use strata_plugin_ir::PreviewFileInfo;

use crate::error::{HostError, HostResult};

/// A plugin reads its own folder and the folder the running hook is about: the previewed file's
/// folder, or the directory an annotation hook was asked about. Nothing else, whatever the
/// manifest declares.
pub(crate) struct FsScope {
    plugin_dir: PathBuf,
    active_file: Arc<Mutex<Option<PreviewFileInfo>>>,
    annotated: Mutex<Option<PathBuf>>,
}

/// Ends an annotation hook's access to its directory when dropped.
pub(crate) struct AnnotatedGuard<'a>(&'a FsScope);

impl Drop for AnnotatedGuard<'_> {
    fn drop(&mut self) {
        *self.0.annotated() = None;
    }
}

struct Root {
    given: PathBuf,
    canonical: PathBuf,
}

impl FsScope {
    pub(crate) fn new(plugin_dir: &Path, active_file: Arc<Mutex<Option<PreviewFileInfo>>>) -> Self {
        Self {
            plugin_dir: plugin_dir.to_path_buf(),
            active_file,
            annotated: Mutex::new(None),
        }
    }

    pub(crate) fn annotating(&self, root: &Path) -> AnnotatedGuard<'_> {
        *self.annotated() = Some(root.to_path_buf());
        AnnotatedGuard(self)
    }

    /// The canonical form of `raw` when it lies in a readable folder, and `None` when nothing is
    /// there. The path is checked as written before it is resolved, so a path outside never
    /// reveals whether it exists, and again after, so a link inside a folder cannot lead out of
    /// it.
    pub(crate) fn resolve(&self, raw: &str) -> HostResult<Option<String>> {
        let path = Path::new(raw);
        if raw.is_empty() || raw.contains('\0') || !path.is_absolute() {
            return Err(HostError::InvalidArgument(
                "path must be absolute and free of NUL bytes".to_owned(),
            ));
        }
        let roots = self.roots();
        let written_inside = path.components().all(|part| part != Component::ParentDir)
            && roots
                .iter()
                .any(|root| path.starts_with(&root.given) || path.starts_with(&root.canonical));
        if !written_inside {
            return Err(outside(raw));
        }
        let canonical = match fs::canonicalize(path) {
            Ok(canonical) => canonical,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                return Err(HostError::Denied(error.to_string()));
            }
            Err(error) => return Err(HostError::OperationFailed(error.to_string())),
        };
        if !roots
            .iter()
            .any(|root| canonical.starts_with(&root.canonical))
        {
            return Err(outside(raw));
        }
        match canonical.into_os_string().into_string() {
            Ok(canonical) => Ok(Some(canonical)),
            Err(_) => Err(HostError::InvalidArgument(
                "path is not valid UTF-8".to_owned(),
            )),
        }
    }

    /// As [`Self::resolve`], for a call that needs the path to exist.
    pub(crate) fn existing(&self, raw: &str) -> HostResult<String> {
        self.resolve(raw)?
            .ok_or_else(|| HostError::NotFound(format!("'{raw}' does not exist")))
    }

    fn roots(&self) -> Vec<Root> {
        let previewed = self
            .active_file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|file| Path::new(&file.path).parent().map(Path::to_path_buf));
        let annotated = self.annotated().clone();
        [Some(self.plugin_dir.clone()), previewed, annotated]
            .into_iter()
            .flatten()
            .filter_map(|given| {
                let canonical = fs::canonicalize(&given).ok()?;
                Some(Root { given, canonical })
            })
            .collect()
    }

    fn annotated(&self) -> MutexGuard<'_, Option<PathBuf>> {
        self.annotated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn outside(raw: &str) -> HostError {
    HostError::Denied(format!(
        "'{raw}' is outside the folders this plugin may read (its own, and the folder being previewed or annotated)"
    ))
}

#[cfg(test)]
mod tests;
