// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_core::{
    i18n::tr,
    model::FileEntry,
    util::{DateDisplay, modified_date_for_seconds},
};
use strata_preview::sandbox::executable_metadata::{ExecutableMetadata, is_portable_executable};

use crate::file_details::Rows;

pub(crate) fn supports(entry: &FileEntry) -> bool {
    !entry.is_directory()
        && (is_portable_executable(Path::new(&entry.native_name))
            || is_portable_executable(Path::new(&entry.display_name)))
}

/// Only the fields the file fills in.
pub(crate) fn rows(metadata: &ExecutableMetadata) -> Rows {
    let dll = if metadata.dll { "Yes" } else { "No" };
    [
        ("PRODUCT NAME", metadata.product_name.clone()),
        ("FILE DESCRIPTION", metadata.file_description.clone()),
        ("FILE VERSION", metadata.file_version.clone()),
        ("COMPANY NAME", metadata.company_name.clone()),
        ("FORMAT", Some(metadata.format().to_owned())),
        ("ARCHITECTURE", Some(metadata.architecture())),
        ("SUBSYSTEM", subsystem(metadata.subsystem).map(tr)),
        ("DLL", Some(tr(dll))),
        (
            "BUILT",
            metadata
                .built
                .map(|seconds| modified_date_for_seconds(seconds, DateDisplay::Full)),
        ),
    ]
    .into_iter()
    .filter_map(|(heading, value)| Some((heading, value?)))
    .collect()
}

fn subsystem(value: u16) -> Option<&'static str> {
    match value {
        1 => Some("Native program"),
        2 | 9 => Some("Graphical application"),
        3 | 5 | 7 => Some("Console application"),
        10..=13 => Some("EFI program"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
