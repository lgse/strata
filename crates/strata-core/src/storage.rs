// SPDX-License-Identifier: MIT

use std::{
    env, fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

pub mod writer;

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);
static CONFIG_PATH_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();
static THEMES_DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

const MAX_LINK_HOPS: usize = 8;

pub const DOWNLOAD_PREFIX: &str = "strata-download-";

// The shared temp directory is listable by every local user, and tempfile and
// `File::create` follow the umask (typically 0755/0644).
pub fn private_download_dir() -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(DOWNLOAD_PREFIX)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
}

pub fn create_private_file(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkPolicy {
    /// Never follow a final-component symlink: caches, state, installers.
    Reject,
    FollowUserOwned,
}

struct Destination {
    /// Where the temporary file is renamed to: the resolved target for links.
    path: PathBuf,
    /// Permission bits of the existing destination, kept by config writes.
    mode: Option<u32>,
}

/// `Display` is English for logs and tests; [`Self::message`] is for the UI.
#[derive(Debug)]
pub enum DestinationError {
    NonRegular {
        path: PathBuf,
    },
    MissingTarget {
        link: PathBuf,
        target: PathBuf,
    },
    TooManyLinks {
        path: PathBuf,
    },
    NotOwned {
        symlink: bool,
        path: PathBuf,
    },
    /// A link's target may live elsewhere, so the error names the file that failed.
    AtTarget {
        target: PathBuf,
        error: io::Error,
    },
}

impl fmt::Display for DestinationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonRegular { path } => write!(
                formatter,
                "refusing to replace non-regular destination {}",
                path.display()
            ),
            Self::MissingTarget { link, target } => write!(
                formatter,
                "symlink {} points to missing target {}",
                link.display(),
                target.display()
            ),
            Self::TooManyLinks { path } => write!(
                formatter,
                "too many levels of symbolic links resolving {}",
                path.display()
            ),
            Self::NotOwned { symlink, path } => write!(
                formatter,
                "refusing to write through {} {} owned by another user",
                if *symlink { "symlink" } else { "file" },
                path.display()
            ),
            Self::AtTarget { target, error } => {
                write!(formatter, "symlink target {}: {error}", target.display())
            }
        }
    }
}

impl std::error::Error for DestinationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::AtTarget { error, .. } => Some(error),
            _ => None,
        }
    }
}

impl DestinationError {
    /// Localized, standalone text for the UI.
    pub fn message(&self) -> String {
        match self {
            Self::NonRegular { path } => rust_i18n::t!(
                "The destination “%{path}” is not a regular file",
                path = path.display()
            )
            .into_owned(),
            Self::MissingTarget { link, target } => rust_i18n::t!(
                "The symlink “%{link}” points to a missing target “%{target}”",
                link = link.display(),
                target = target.display()
            )
            .into_owned(),
            Self::TooManyLinks { path } => rust_i18n::t!(
                "There are too many levels of symbolic links in “%{path}”",
                path = path.display()
            )
            .into_owned(),
            Self::NotOwned {
                symlink: true,
                path,
            } => rust_i18n::t!(
                "The symlink “%{path}” belongs to another user",
                path = path.display()
            )
            .into_owned(),
            Self::NotOwned {
                symlink: false,
                path,
            } => rust_i18n::t!(
                "The file “%{path}” belongs to another user",
                path = path.display()
            )
            .into_owned(),
            Self::AtTarget { target, error } => rust_i18n::t!(
                "Could not write the symlink target “%{path}”: %{error}",
                path = target.display(),
                error = crate::error_text::io_error_detail(error)
            )
            .into_owned(),
        }
    }

    fn into_io(self, kind: io::ErrorKind) -> io::Error {
        io::Error::new(kind, self)
    }
}

fn resolve_override_path(path: PathBuf) -> PathBuf {
    if path.is_relative()
        && let Ok(cwd) = env::current_dir()
    {
        cwd.join(path)
    } else {
        path
    }
}

pub fn set_config_path_override(path: PathBuf) {
    let _ = CONFIG_PATH_OVERRIDE.set(resolve_override_path(path));
}

pub fn config_path_override() -> Option<PathBuf> {
    CONFIG_PATH_OVERRIDE.get().cloned().or_else(|| {
        env::var_os("STRATA_CONFIG")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    })
}

pub fn set_themes_dir_override(path: PathBuf) {
    let _ = THEMES_DIR_OVERRIDE.set(resolve_override_path(path));
}

pub fn themes_dir_override() -> Option<PathBuf> {
    THEMES_DIR_OVERRIDE.get().cloned().or_else(|| {
        env::var_os("STRATA_THEMES_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    })
}

/// Captures `STRATA_CONFIG` and `STRATA_THEMES_DIR` relative to the launch directory before the
/// process changes its working directory to `/`.
pub fn resolve_env_path_overrides() {
    if CONFIG_PATH_OVERRIDE.get().is_none()
        && let Some(value) = env::var_os("STRATA_CONFIG").filter(|value| !value.is_empty())
    {
        set_config_path_override(PathBuf::from(value));
    }
    if THEMES_DIR_OVERRIDE.get().is_none()
        && let Some(value) = env::var_os("STRATA_THEMES_DIR").filter(|value| !value.is_empty())
    {
        set_themes_dir_override(PathBuf::from(value));
    }
}

fn is_path_read_only(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(metadata) => {
            metadata.permissions().readonly()
                || matches!(
                    rustix::fs::accessat(
                        rustix::fs::CWD,
                        path,
                        rustix::fs::Access::WRITE_OK,
                        rustix::fs::AtFlags::EACCESS,
                    ),
                    Err(rustix::io::Errno::ACCESS | rustix::io::Errno::ROFS)
                )
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => path
            .ancestors()
            .skip(1)
            .find(|ancestor| ancestor.exists())
            .is_some_and(is_path_read_only),
        Err(_) => false,
    }
}

/// Returns true when an explicitly overridden config file is read-only (e.g. in `/nix/store`).
pub fn is_config_read_only(path: &Path) -> bool {
    config_path_override().is_some() && is_path_read_only(path)
}

/// Returns true when an explicitly overridden themes directory is read-only (e.g. in `/nix/store`).
pub fn is_themes_dir_read_only() -> bool {
    themes_dir_override().is_some_and(|dir| is_path_read_only(&dir))
}

pub fn config_directory() -> PathBuf {
    glib::user_config_dir().join("strata")
}

pub fn state_directory() -> PathBuf {
    glib::user_state_dir().join("strata")
}

pub type FileStamp = (u64, i64, i64, u64);

pub fn stamp_of(metadata: &fs::Metadata) -> FileStamp {
    (
        metadata.ino(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.len(),
    )
}

pub fn file_stamp(path: &Path) -> Option<FileStamp> {
    fs::metadata(path).ok().map(|metadata| stamp_of(&metadata))
}

pub fn atomic_write_config_unless_changed(
    path: &Path,
    contents: &[u8],
    expected: Option<FileStamp>,
) -> io::Result<bool> {
    replace(
        path,
        LinkPolicy::FollowUserOwned,
        |file| file.write_all(contents),
        |destination| Ok(file_stamp(destination) == expected),
    )
    .map(|stamp| stamp.is_some())
}

pub fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    atomic_write_with(path, LinkPolicy::Reject, |file| file.write_all(contents)).map(|_| ())
}

pub fn atomic_write_config(path: &Path, contents: &[u8]) -> io::Result<()> {
    atomic_write_with(path, LinkPolicy::FollowUserOwned, |file| {
        file.write_all(contents)
    })
    .map(|_| ())
}

fn atomic_write_with(
    path: &Path,
    policy: LinkPolicy,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<FileStamp> {
    replace(path, policy, write, |_| Ok(true))?
        .ok_or_else(|| io::Error::other("unconditional write was skipped"))
}

fn remove_with(path: &Path, policy: LinkPolicy) -> io::Result<()> {
    crate::util::ui_thread::assert_off();
    let destination = resolve_destination(path, policy)?;
    if destination.mode.is_none() {
        return Ok(());
    }
    match fs::remove_file(&destination.path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(wrap_target_error(path, &destination.path, error)),
    }
}

fn wrap_target_error(path: &Path, target: &Path, error: io::Error) -> io::Error {
    if target == path {
        error
    } else {
        let kind = error.kind();
        DestinationError::AtTarget {
            target: target.to_path_buf(),
            error,
        }
        .into_io(kind)
    }
}

fn replace(
    path: &Path,
    policy: LinkPolicy,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    unchanged: impl FnOnce(&Path) -> io::Result<bool>,
) -> io::Result<Option<FileStamp>> {
    crate::util::ui_thread::assert_off();
    let destination = resolve_destination(path, policy)?;
    let parent = destination
        .path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "destination has no parent"))?;
    let at_target = |error: io::Error| wrap_target_error(path, &destination.path, error);
    let (temporary_path, mut file) = create_temporary_file(parent).map_err(at_target)?;

    let result = (|| {
        write(&mut file)?;
        file.flush()?;
        if policy == LinkPolicy::FollowUserOwned
            && let Some(mode) = destination.mode
        {
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()?;
        // Stamped before the rename: a stat by path afterwards could adopt an external edit as
        // our own write.
        let stamp = stamp_of(&file.metadata()?);
        drop(file);
        // `rename` never follows a link, so a target swapped for one after this
        // check is replaced itself rather than written through.
        validate_destination(&destination.path)?;
        if !unchanged(&destination.path)? {
            return Ok(None);
        }
        fs::rename(&temporary_path, &destination.path).map_err(at_target)?;
        Ok(Some(stamp))
    })();
    if !matches!(result, Ok(Some(_))) {
        let _ = fs::remove_file(temporary_path);
    }
    result
}

fn resolve_destination(path: &Path, policy: LinkPolicy) -> io::Result<Destination> {
    let owner = rustix::process::geteuid().as_raw();
    let mut current = path.to_path_buf();
    let mut hops = 0;
    loop {
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound && hops == 0 => {
                return Ok(Destination {
                    path: current,
                    mode: None,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(DestinationError::MissingTarget {
                    link: path.to_path_buf(),
                    target: current,
                }
                .into_io(io::ErrorKind::NotFound));
            }
            Err(error) => return Err(error),
        };
        let file_type = metadata.file_type();
        if file_type.is_file() {
            if hops > 0 && metadata.uid() != owner {
                return Err(not_owned(false, current));
            }
            return Ok(Destination {
                path: current,
                mode: Some(metadata.mode() & 0o777),
            });
        }
        if !file_type.is_symlink() || policy == LinkPolicy::Reject {
            return Err(non_regular(&current));
        }
        if hops == MAX_LINK_HOPS {
            return Err(DestinationError::TooManyLinks {
                path: path.to_path_buf(),
            }
            .into_io(io::ErrorKind::InvalidInput));
        }
        if metadata.uid() != owner {
            return Err(not_owned(true, current));
        }
        let target = fs::read_link(&current)?;
        current = match current.parent() {
            Some(parent) if target.is_relative() => parent.join(target),
            _ => target,
        };
        hops += 1;
    }
}

fn validate_destination(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(()),
        Ok(_) => Err(non_regular(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn non_regular(path: &Path) -> io::Error {
    DestinationError::NonRegular {
        path: path.to_path_buf(),
    }
    .into_io(io::ErrorKind::InvalidInput)
}

fn not_owned(symlink: bool, path: PathBuf) -> io::Error {
    DestinationError::NotOwned { symlink, path }.into_io(io::ErrorKind::PermissionDenied)
}

fn create_temporary_file(parent: &Path) -> io::Result<(PathBuf, File)> {
    loop {
        let path = parent.join(format!(
            ".strata-write-{}-{}.tmp",
            std::process::id(),
            NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests;
