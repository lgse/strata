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
    app::{is_path_like_input, parse_location_input},
    services::remote_file_url,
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
    if !is_path_like_input(input) {
        return Ok(NameInput::Basename);
    }
    if input.contains('\0') {
        return Err(tr("Names cannot contain NUL characters"));
    }
    let parsed = parse_location_input(input, base).map_err(|error| error.message())?;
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

pub(super) async fn inspect_open_path(
    path: PathBuf,
    trailing_slash: bool,
    root_limit: Option<PathBuf>,
) -> Result<FileEntry, String> {
    let location = Location::local(&path);
    if !chooser_location_allowed(root_limit.as_deref(), &location) {
        return Err(tr(OUTSIDE_ROOT));
    }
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
    }
    let result = check_destinations(parent, &[file_name.to_os_string()]).await;
    SavePathOutcome::Destinations(result)
}

async fn query_is_directory(path: &Path) -> bool {
    let file = gio::File::for_path(path);
    glib::future_with_timeout(
        PATH_IO_TIMEOUT,
        file.query_info_future(
            gio::FILE_ATTRIBUTE_STANDARD_TYPE,
            gio::FileQueryInfoFlags::NONE,
            glib::Priority::DEFAULT,
        ),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .is_some_and(|info| info.file_type() == gio::FileType::Directory)
}
