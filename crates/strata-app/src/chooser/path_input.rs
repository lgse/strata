// SPDX-License-Identifier: MIT

use std::{
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
};

use gio::prelude::*;
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_fs::{
    adapters::{probes, query_file_entry},
    app::{UNSUPPORTED_HOME_SHORTHAND, is_path_like_input, parse_location_input},
    services::{LocationValidationError, remote_file_url},
};

use super::source::{LOCAL_ONLY_REFUSAL, OUTSIDE_ROOT, chooser_location_allowed};
use crate::{
    App,
    portal::{DestinationCheck, PATH_IO_TIMEOUT, check_destinations, directory_is_accessible},
};

pub(super) enum NameInput {
    RemoteUrl(String),
    Basename,
    LocalPath { path: PathBuf, trailing_slash: bool },
}

pub(super) enum SavePathOutcome {
    NavigateDirectory(PathBuf),
    InvalidName(String),
    Destinations(Result<DestinationCheck, String>),
}

pub(super) fn active_local_folder(app: &App) -> Option<PathBuf> {
    app.browser
        .active_location()
        .and_then(|loc| loc.native_path().map(Path::to_path_buf))
}

pub(super) fn classify_name_input(input: &str, base: Option<&Path>) -> Result<NameInput, String> {
    if let Some(url) = remote_file_url(input) {
        return Ok(NameInput::RemoteUrl(url));
    }
    // The portal drops a suggested name that holds a `/`, and only text holding one is a
    // path, so a name an application supplies cannot move the save out of the shown folder.
    if !is_path_like_input(input) {
        return Ok(NameInput::Basename);
    }
    if input.contains('\0') {
        return Err(tr("Names cannot contain NUL characters"));
    }
    let parsed = parse_location_input(input, base).map_err(chooser_parse_error)?;
    let Some(path) = parsed.location.native_path() else {
        return Err(tr(LOCAL_ONLY_REFUSAL));
    };
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(tr("Names cannot contain NUL characters"));
    }
    if !path.is_absolute() {
        return Err(tr("Choose an accessible local folder"));
    }
    Ok(NameInput::LocalPath {
        path: path.to_path_buf(),
        trailing_slash: parsed.trailing_slash,
    })
}

fn chooser_parse_error(error: LocationValidationError) -> String {
    match error {
        LocationValidationError::UnsupportedScheme(_)
        | LocationValidationError::EmbeddedCredential => tr(LOCAL_ONLY_REFUSAL),
        LocationValidationError::UnsupportedShorthand(message)
            if message != UNSUPPORTED_HOME_SHORTHAND =>
        {
            tr(LOCAL_ONLY_REFUSAL)
        }
        other => other.message(),
    }
}

pub(super) async fn inspect_open_path(
    path: PathBuf,
    trailing_slash: bool,
    root_limit: Option<PathBuf>,
) -> Result<FileEntry, String> {
    let location = Location::local(&path);
    if !chooser_location_allowed(root_limit.as_deref(), &location) {
        return Err(tr(OUTSIDE_ROOT));
    }
    glib::future_with_timeout(
        PATH_IO_TIMEOUT,
        inspect_open_path_io(path, location, trailing_slash, root_limit),
    )
    .await
    .map_err(|_| tr("Timed out while inspecting the destination"))?
}

async fn inspect_open_path_io(
    path: PathBuf,
    location: Location,
    trailing_slash: bool,
    root_limit: Option<PathBuf>,
) -> Result<FileEntry, String> {
    let entry = query_file_entry(location)
        .await
        .map_err(|_| tr("Choose an existing, accessible file"))?;
    if let Some(root) = root_limit.as_deref() {
        ensure_open_confined(&path, &entry, root).await?;
    }
    if trailing_slash && !entry.is_directory() {
        return Err(tr("Choose an existing, accessible file"));
    }
    Ok(entry)
}

async fn ensure_open_confined(path: &Path, entry: &FileEntry, root: &Path) -> Result<(), String> {
    let folder = if entry.is_directory() {
        path
    } else {
        path.parent()
            .ok_or_else(|| tr("Choose an existing, accessible file"))?
    };
    match probes::real_folder(folder).await {
        Ok(real) if real.starts_with(root) => {}
        Ok(_) => return Err(tr(OUTSIDE_ROOT)),
        Err(_) => return Err(tr("Choose an existing, accessible file")),
    }
    if entry.is_directory() {
        return Ok(());
    }
    let owned = path.to_owned();
    let root = root.to_owned();
    let inside =
        gio::spawn_blocking(move || owned.canonicalize().map(|real| real.starts_with(&root)))
            .await
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    match inside {
        Ok(true) => Ok(()),
        Ok(false) => Err(tr(OUTSIDE_ROOT)),
        Err(_) => Err(tr("Choose an existing, accessible file")),
    }
}

pub(super) async fn inspect_save_path(
    path: PathBuf,
    trailing_slash: bool,
    root_limit: Option<PathBuf>,
) -> SavePathOutcome {
    if !chooser_location_allowed(root_limit.as_deref(), &Location::local(&path)) {
        return SavePathOutcome::Destinations(Err(tr(OUTSIDE_ROOT)));
    }
    glib::future_with_timeout(
        PATH_IO_TIMEOUT,
        inspect_save_path_io(path, trailing_slash, root_limit),
    )
    .await
    .unwrap_or_else(|_| {
        SavePathOutcome::Destinations(Err(tr("Timed out while inspecting the destination")))
    })
}

async fn inspect_save_path_io(
    path: PathBuf,
    trailing_slash: bool,
    root_limit: Option<PathBuf>,
) -> SavePathOutcome {
    let directory_target = trailing_slash || path.file_name().is_none();
    if query_is_directory(&path).await {
        return inspect_save_directory(path, directory_target, root_limit.as_deref()).await;
    }
    if directory_target {
        return SavePathOutcome::InvalidName(tr("Choose an accessible local folder"));
    }
    inspect_save_file(path, root_limit.as_deref()).await
}

async fn inspect_save_directory(
    path: PathBuf,
    directory_target: bool,
    root_limit: Option<&Path>,
) -> SavePathOutcome {
    if let Some(root) = root_limit {
        return match probes::real_folder(&path).await {
            Ok(real) if real.starts_with(root) => SavePathOutcome::NavigateDirectory(path),
            Ok(_) => SavePathOutcome::Destinations(Err(tr(OUTSIDE_ROOT))),
            Err(_) => inaccessible_folder(directory_target),
        };
    }
    if directory_is_accessible(&path).await {
        SavePathOutcome::NavigateDirectory(path)
    } else {
        inaccessible_folder(directory_target)
    }
}

fn inaccessible_folder(directory_target: bool) -> SavePathOutcome {
    let message = tr("Choose an accessible local folder");
    if directory_target {
        SavePathOutcome::InvalidName(message)
    } else {
        SavePathOutcome::Destinations(Err(message))
    }
}

async fn inspect_save_file(path: PathBuf, root_limit: Option<&Path>) -> SavePathOutcome {
    let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) else {
        return SavePathOutcome::InvalidName(tr("Choose an accessible local folder"));
    };
    if let Some(root) = root_limit {
        match probes::real_folder(parent).await {
            Ok(real) if real.starts_with(root) => {}
            Ok(_) => return SavePathOutcome::Destinations(Err(tr(OUTSIDE_ROOT))),
            Err(_) => {
                return SavePathOutcome::Destinations(Err(tr("Choose an accessible local folder")));
            }
        }
        if let Err(message) = ensure_save_target_confined(&path, root).await {
            return SavePathOutcome::Destinations(Err(message));
        }
    }
    let result = check_destinations(parent, &[file_name.to_os_string()]).await;
    SavePathOutcome::Destinations(result)
}

async fn ensure_save_target_confined(path: &Path, root: &Path) -> Result<(), String> {
    let owned = path.to_owned();
    let root = root.to_owned();
    let allowed = gio::spawn_blocking(move || match std::fs::symlink_metadata(&owned) {
        Ok(meta) if meta.file_type().is_symlink() => owned
            .canonicalize()
            .is_ok_and(|real| real.starts_with(&root)),
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    })
    .await
    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    if allowed {
        Ok(())
    } else {
        Err(tr(OUTSIDE_ROOT))
    }
}

async fn query_is_directory(path: &Path) -> bool {
    gio::File::for_path(path)
        .query_info_future(
            gio::FILE_ATTRIBUTE_STANDARD_TYPE,
            gio::FileQueryInfoFlags::NONE,
            glib::Priority::DEFAULT,
        )
        .await
        .is_ok_and(|info| info.file_type() == gio::FileType::Directory)
}
