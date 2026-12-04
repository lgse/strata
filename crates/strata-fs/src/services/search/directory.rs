// SPDX-License-Identifier: MIT

use super::{mount_lane, *};
use crate::adapters::mount_lanes;

#[cfg(test)]
mod tests;

pub(super) fn build_index(
    index: &SharedIndex,
    roots: Vec<PathBuf>,
    show_hidden: bool,
    max_entries: usize,
    time_budget: Duration,
    exclusions: &SearchExclusions,
) {
    let start = Instant::now();
    let mut last_publish = start;
    let mut count = 0;
    let mut pending = Vec::with_capacity(256);
    let mut coverage = SearchCoverage::default();
    // Depth-limited recursive walkers can still open child directories. A plain
    // directory iterator also keeps immediate ignored/generated entries eligible.
    'roots: for root in roots {
        let Ok(admitted) = mount_lanes::admit(&root, mount_lanes::Class::Interactive) else {
            coverage.unreadable = true;
            continue;
        };
        let listed = file_activity::list(&root);
        admitted.progress().answered(&listed);
        let Ok(entries) = listed else {
            coverage.unreadable = true;
            continue;
        };
        let hidden_names = native_hidden_names(&root);
        for entry in entries {
            if index.indexing_cancelled() {
                return;
            }
            if start.elapsed() >= time_budget {
                coverage.time_limit = true;
                break 'roots;
            }
            admitted.progress().answered(&entry);
            let Ok(entry) = entry else {
                coverage.unreadable = true;
                continue;
            };
            if !show_hidden && is_hidden_name(&entry.file_name(), &hidden_names) {
                continue;
            }
            if count >= max_entries {
                coverage.entry_limit = true;
                break 'roots;
            }
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => {
                    coverage.unreadable = true;
                    continue;
                }
            };
            let path = entry.path();
            let (kind, raw_mode) = mount_lane::entry_kind_and_mode(
                &path,
                Some(file_type),
                || entry.metadata().ok(),
                admitted.progress(),
            );
            let is_directory = matches!(
                kind,
                EntryKind::Directory | EntryKind::DirectorySymbolicLink
            );
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if exclusions.is_excluded(&path, &name, is_directory) {
                continue;
            }
            let mode = if is_directory {
                MetadataValue::Unknown
            } else {
                raw_mode
            };
            pending.push(SearchItem::with_metadata(
                path,
                &root,
                is_directory,
                kind,
                mode,
            ));
            count += 1;
            if pending.len() >= 256 {
                append_index_items(index, &mut pending, true, coverage);
            }
            if last_publish.elapsed() >= PUBLISH_INTERVAL {
                append_index_items(index, &mut pending, true, coverage);
                index.broadcast_change();
                last_publish = Instant::now();
            }
        }
    }
    append_index_items(index, &mut pending, false, coverage);
    index.broadcast_change();
}
