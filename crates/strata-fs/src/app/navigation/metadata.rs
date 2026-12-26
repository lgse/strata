// SPDX-License-Identifier: MIT

use std::{collections::HashMap, sync::Arc};

use crate::{
    model::{FileEntry, Location, MetadataValue, SortKey},
    services::{MetadataUpdate, RequestId},
};

use super::{ColumnState, NavigationState};

impl NavigationState {
    /// Order never changes, so views can refresh rows in place.
    pub fn apply_metadata(
        &mut self,
        request_id: RequestId,
        updates: Vec<MetadataUpdate>,
    ) -> Option<(usize, Vec<usize>)> {
        let (depth, column) = self.column_for_request_mut(request_id)?;
        let updates: HashMap<&Location, &MetadataUpdate> = updates
            .iter()
            .map(|update| (&update.location, update))
            .collect();
        if updates.is_empty() {
            return None;
        }
        column.index_metadata_positions();
        let index = column.metadata_positions.as_ref().expect("indexed entries");
        let mut positions = if index.len() == column.entries.len() {
            update_indexed_entries(&mut column.entries, index, updates)
        } else {
            // Providers may repeat a location; keep updating every matching entry.
            update_every_matching_entry(&mut column.entries, &updates)
        };
        if positions.is_empty() {
            return None;
        }
        positions.sort_unstable();
        Some((depth, positions))
    }

    pub(in crate::app) fn clear_metadata_positions(&mut self, depth: usize) {
        if let Some(column) = self.columns.get_mut(depth) {
            column.metadata_positions = None;
        }
    }

    /// Stale rows keep their placeholders and retry on the next bind.
    pub fn apply_positioned_metadata(
        &mut self,
        request_id: RequestId,
        updates: Vec<(usize, MetadataUpdate)>,
    ) -> Option<(usize, Vec<usize>, Vec<Location>)> {
        let (depth, column) = self.column_for_request_mut(request_id)?;
        let mut positions = Vec::new();
        let mut stale = Vec::new();
        for (position, update) in &updates {
            let current = column.entries.get(*position);
            if current.is_some_and(|entry| entry.location == update.location) {
                let entry = column.entries.get_mut(*position).expect("position checked");
                if apply_shared_metadata_update(entry, update) {
                    positions.push(*position);
                }
            } else {
                stale.push(update.location.clone());
            }
        }
        if positions.is_empty() && stale.is_empty() {
            return None;
        }
        Some((depth, positions, stale))
    }

    pub fn resolve_entry_at(
        &mut self,
        depth: usize,
        position: usize,
        location: &Location,
    ) -> Option<(usize, Arc<FileEntry>)> {
        let column = self.columns.get_mut(depth)?;
        let position = if column
            .entries
            .get(position)
            .is_some_and(|entry| &entry.location == location)
        {
            position
        } else {
            column.index_metadata_positions();
            *column.metadata_positions.as_ref()?.get(location)?
        };
        Some((position, column.entries.get(position)?.clone()))
    }

    /// Directories qualify for mtime only; directory size stays unknown by design.
    pub(crate) fn column_unknown_sort_metadata(
        &self,
        depth: usize,
        key: SortKey,
    ) -> impl Iterator<Item = (usize, &Location)> {
        self.columns
            .get(depth)
            .filter(move |_| key.uses_file_stat() || key.uses_media_metadata())
            .into_iter()
            .flat_map(|column| column.entries.iter().enumerate())
            .filter(move |(_, entry)| sort_metadata_missing(key, entry))
            .map(|(position, entry)| (position, &entry.location))
    }
}

pub(crate) fn sort_metadata_missing(key: SortKey, entry: &FileEntry) -> bool {
    match key {
        SortKey::Created => entry.created_unix_seconds == MetadataValue::Unknown,
        SortKey::Size | SortKey::Modified => {
            entry.modified_unix_seconds == MetadataValue::Unknown
                || (!entry.is_directory() && entry.size == MetadataValue::Unknown)
        }
        SortKey::Duration | SortKey::Dimensions => media_sort_metadata_missing(key, entry),
        _ => false,
    }
}

fn media_sort_metadata_missing(key: SortKey, entry: &FileEntry) -> bool {
    if entry.is_directory() {
        return false;
    }
    let Some(path) = entry.location.native_path() else {
        return false;
    };
    if key == SortKey::Duration {
        return entry.duration_seconds == MetadataValue::Unknown
            && crate::services::is_media_path(path);
    }
    if entry.image_dimensions != MetadataValue::Unknown {
        return false;
    }
    let (content_type, _) = crate::services::guess_content_type(path);
    content_type.starts_with("image/") || content_type.starts_with("video/")
}

impl ColumnState {
    pub(super) fn index_metadata_positions(&mut self) {
        // Sort chunks and shifted viewport targets share one index per structural revision.
        if self.metadata_positions.is_none() {
            self.metadata_positions = Some(
                self.entries
                    .iter()
                    .enumerate()
                    .map(|(position, entry)| (entry.location.clone(), position))
                    .collect(),
            );
        }
    }
}

type MetadataUpdates<'a> = HashMap<&'a Location, &'a MetadataUpdate>;

fn update_indexed_entries(
    entries: &mut [Arc<FileEntry>],
    index: &HashMap<Location, usize>,
    updates: MetadataUpdates<'_>,
) -> Vec<usize> {
    let mut positions = Vec::with_capacity(updates.len());
    for (location, update) in updates {
        if let Some(&position) = index.get(location)
            && apply_shared_metadata_update(&mut entries[position], update)
        {
            positions.push(position);
        }
    }
    positions
}

fn update_every_matching_entry(
    entries: &mut [Arc<FileEntry>],
    updates: &MetadataUpdates<'_>,
) -> Vec<usize> {
    let mut positions = Vec::with_capacity(updates.len());
    for (position, entry) in entries.iter_mut().enumerate() {
        if let Some(update) = updates.get(&entry.location)
            && apply_shared_metadata_update(entry, update)
        {
            positions.push(position);
        }
    }
    positions
}

/// Takes a known `update` value, and returns whether it changed `current`.
fn merge_known<T: Clone + PartialEq>(
    current: &mut MetadataValue<T>,
    update: &MetadataValue<T>,
) -> bool {
    if *update == MetadataValue::Unknown || current == update {
        return false;
    }
    *current = update.clone();
    true
}

/// Views may still hold the entry: copy it only when the update changes something.
fn apply_shared_metadata_update(entry: &mut Arc<FileEntry>, update: &MetadataUpdate) -> bool {
    if let Some(entry) = Arc::get_mut(entry) {
        return apply_metadata_update(entry, update);
    }
    let mut updated = FileEntry::clone(entry);
    let changed = apply_metadata_update(&mut updated, update);
    if changed {
        *entry = Arc::new(updated);
    }
    changed
}

fn apply_metadata_update(entry: &mut FileEntry, update: &MetadataUpdate) -> bool {
    let changed = [
        merge_known(&mut entry.size, &update.size),
        merge_known(
            &mut entry.modified_unix_seconds,
            &update.modified_unix_seconds,
        ),
        merge_known(
            &mut entry.created_unix_seconds,
            &update.created_unix_seconds,
        ),
        merge_known(&mut entry.mode, &update.mode),
        merge_known(&mut entry.image_dimensions, &update.image_dimensions),
        merge_known(&mut entry.child_count, &update.child_count),
        merge_known(&mut entry.duration_seconds, &update.duration_seconds),
        merge_known(&mut entry.listable, &update.listable),
    ];
    changed.contains(&true)
}
