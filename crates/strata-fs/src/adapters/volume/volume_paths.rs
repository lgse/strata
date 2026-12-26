// SPDX-License-Identifier: MIT

//! Paths named in a file on a private volume. The volume may be mounted somewhere else the next
//! time the file is read, so they are kept relative to its root, which is the empty path.

use std::path::{Component, Path, PathBuf};

/// `None` for a path on no volume mounted at `root`: a file there names nothing else.
pub fn to_stored(root: &Path, path: &Path) -> Option<PathBuf> {
    path.strip_prefix(root).ok().map(Path::to_path_buf)
}

/// Where a path from such a file is now. Absolute ones come from before paths were kept relative,
/// and count only while the volume is still mounted where they say.
pub fn from_stored(root: &Path, stored: &Path) -> Option<PathBuf> {
    if stored.is_absolute() {
        return stored.starts_with(root).then(|| stored.to_path_buf());
    }
    stored
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then(|| root.join(stored).components().collect())
}
