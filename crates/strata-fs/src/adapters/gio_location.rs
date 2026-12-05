// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, path::Path};

use crate::model::{BracketedDeviceUri, Location};
use crate::services::{sanitize_diagnostic_target, sanitize_uri_credentials};
use gio::prelude::*;

use super::solid_mtp::{is_solid_mtp_uri, translate_solid_mtp_uri};

pub fn gio_file_for_location(location: &Location) -> gio::File {
    location
        .native_path()
        .map(gio::File::for_path)
        .unwrap_or_else(|| gio::File::for_uri(location.uri_value().unwrap_or_default()))
}

fn resolve_solid_mtp_uri(uri: &str) -> Option<Location> {
    let Some(translated) = translate_solid_mtp_uri(uri) else {
        tracing::warn!(
            uri = %sanitize_diagnostic_target(uri),
            "unresolvable KDE Solid MTP URI"
        );
        return None;
    };
    let (sanitized, _) = sanitize_uri_credentials(&translated).ok()?;
    Some(Location::uri(sanitized))
}

pub fn location_for_file(file: &gio::File) -> Option<Location> {
    if file.is_native()
        && let Some(path) = file.path()
    {
        return Some(Location::local(path));
    }
    let uri = file.uri();
    if is_solid_mtp_uri(&uri) {
        return resolve_solid_mtp_uri(&uri);
    }
    let (sanitized, _) = sanitize_uri_credentials(&uri).ok()?;
    Some(Location::uri(sanitized))
}

/// Resolves a CLI path or URI argument, translating KDE Solid `mtp:udi=...` URIs before `gio::File`
/// construction so `GDaemonFile` cannot normalize traversal segments beforehand.
pub fn location_for_commandline_arg(argument: &OsStr, cwd: Option<&Path>) -> Option<Location> {
    let lossy = argument.to_string_lossy();
    if is_solid_mtp_uri(&lossy) {
        return match argument.to_str() {
            Some(text) => resolve_solid_mtp_uri(text),
            None => {
                tracing::warn!(
                    uri = %sanitize_diagnostic_target(&lossy),
                    "unresolvable KDE Solid MTP URI"
                );
                None
            }
        };
    }
    let file = match cwd {
        Some(cwd) => gio::File::for_commandline_arg_and_cwd(argument, cwd),
        None => gio::File::for_commandline_arg(argument),
    };
    location_for_file(&file)
}

/// Resolves a URI argument (D-Bus `Open` / `FileManager1`), translating Solid MTP URIs pre-GIO.
pub fn location_for_uri_arg(uri: &str) -> Option<Location> {
    if is_solid_mtp_uri(uri) {
        return resolve_solid_mtp_uri(uri);
    }
    location_for_file(&gio::File::for_uri(uri))
}

/// Builds a canonical `gio::File` for a URI argument after Solid MTP translation and sanitization.
pub fn gio_file_for_uri_arg(uri: &str) -> Option<gio::File> {
    location_for_uri_arg(uri).map(|location| gio_file_for_location(&location))
}

/// Rebuild the child as GIO listings do, preserving location equality across URI spellings.
pub fn reveal_target_for_file(file: &gio::File) -> Option<(Location, Location)> {
    if !file.is_native() && BracketedDeviceUri::parse(&file.uri()).is_some() {
        let location = location_for_file(file)?;
        let parent = location.parent()?;
        let name = file.basename()?;
        return Some((parent.clone(), parent.child(name.as_os_str())?));
    }
    let parent = file.parent()?;
    let name = file.basename()?;
    Some((
        location_for_file(&parent)?,
        location_for_file(&parent.child(name))?,
    ))
}

pub const CONTENT_TYPE_ATTRIBUTES: &str = "standard::content-type,standard::fast-content-type";

pub fn content_type_of(info: &gio::FileInfo) -> Option<glib::GString> {
    [
        gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
        gio::FILE_ATTRIBUTE_STANDARD_FAST_CONTENT_TYPE,
    ]
    .into_iter()
    .find_map(|attribute| info.attribute_string(attribute))
}

#[cfg(test)]
mod tests;
