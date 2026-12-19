// SPDX-License-Identifier: MIT

use std::{collections::HashMap, path::Path};

use strata_components::contract::{EntryId, EntrySource};
use strata_core::model::{FileEntry, Location, MetadataValue};
use strata_fs::services::SearchItem;

use crate::listing::Column;

/// One delivery of search results to show in a column or pane.
pub(crate) struct HitsUpdate {
    pub(crate) hits: Column,
    /// Clear the results' selection (a changed query over results that replace the listing).
    pub(crate) clear: bool,
    /// A renamed result's `(old_id, new_id)` to relocate before syncing, when `!clear`.
    pub(crate) relocated: Option<(EntryId, EntryId)>,
}

impl HitsUpdate {
    pub(crate) fn plain(hits: Column, clear: bool) -> Self {
        Self {
            hits,
            clear,
            relocated: None,
        }
    }

    pub(crate) fn relocation(&self, old: &dyn EntrySource) -> Option<(EntryId, EntryId)> {
        let (from, to) = self.relocated.filter(|_| !self.clear)?;
        let replaced = old.index_of(to).is_none()
            && self.hits.index_of(to).is_some()
            && self.hits.index_of(from).is_none();
        replaced.then_some((from, to))
    }
}

/// The entry result `item` is, with nothing known of it beyond its name, kind and mode.
pub(crate) fn entry_of(item: &SearchItem) -> FileEntry {
    FileEntry {
        location: Location::local(item.path.clone()),
        native_name: item.path.file_name().unwrap_or_default().to_os_string(),
        thumbnail_path: None,
        display_name: item.name.clone(),
        kind: item.kind,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: item.name.starts_with('.'),
        mode: item.mode.clone(),
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    }
}

/// `location` relative to `root` when both are native paths, falling back to `location`
/// if it lies outside `root`.
pub(super) fn relative_path<'a>(root: &Location, location: &'a Location) -> Option<&'a Path> {
    let root = root.native_path()?;
    let path = location.native_path()?;
    Some(path.strip_prefix(root).unwrap_or(path))
}

pub(super) fn relative_display_path(root: &Location, location: &Location) -> Option<String> {
    relative_path(root, location).map(|path| path.to_string_lossy().into_owned())
}

pub(super) fn paths(
    root: &Location,
    found: &HashMap<EntryId, FileEntry>,
) -> HashMap<EntryId, String> {
    found
        .iter()
        .filter_map(|(id, entry)| {
            relative_display_path(root, &entry.location).map(|path| (*id, path))
        })
        .collect()
}

#[cfg(test)]
mod tests;
