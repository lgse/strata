// SPDX-License-Identifier: MIT

//! How settings are stored: string forms of sorts and backends, and the ranges values are kept within.

use std::path::Component;

use super::*;

#[cfg(test)]
mod tests;

pub const SEND_TO_RECENT_DESTINATIONS_LIMIT: usize = 3;

/// Whether `path` is a non-empty relative path made solely of normal path components.
pub fn is_valid_send_to_relative_path(path: &Path) -> bool {
    let mut components = path.components();
    matches!(components.next(), Some(Component::Normal(_)))
        && components.all(|component| matches!(component, Component::Normal(_)))
}

pub fn normalized_volume(volume: f64) -> f64 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

pub const SEARCH_TIME_LIMIT_CHOICES: [(&str, u32); 6] = [
    ("10 s", 10),
    ("30 s", 30),
    ("1 min", 60),
    ("5 min", 300),
    ("15 min", 900),
    ("No limit", 0),
];

pub const SEARCH_ENTRY_LIMIT_CHOICES: [(&str, u32); 5] = [
    ("200,000", 200_000),
    ("500,000", 500_000),
    ("1,000,000", 1_000_000),
    ("5,000,000", 5_000_000),
    ("No limit", 0),
];

/// A blank family keeps the bundled default rather than naming no font.
pub fn normalized_font_family(family: Option<String>) -> Option<String> {
    family
        .map(|family| family.trim().to_owned())
        .filter(|family| !family.is_empty())
}

pub const MAX_PREVIEW_VIDEO_START: u32 = 99;

pub fn normalized_video_start(percent: u32) -> u32 {
    percent.min(MAX_PREVIEW_VIDEO_START)
}

pub fn normalized_search_limit(value: u32, choices: &[(&str, u32)]) -> u32 {
    if value == 0 {
        return 0;
    }
    choices
        .iter()
        .map(|(_, limit)| *limit)
        .filter(|limit| *limit != 0)
        .find(|limit| *limit >= value)
        .unwrap_or(0)
}

pub fn sort_preferences(preferences: &Preferences) -> ViewPreferences {
    let sorting = SortKey::from_stored(&preferences.sort_key)
        .zip(SortDirection::from_stored(&preferences.sort_direction))
        .unwrap_or((SortKey::Name, SortDirection::Ascending));
    ViewPreferences {
        show_hidden: preferences.show_hidden,
        folders_first: preferences.folders_first,
        hidden_last: preferences.hidden_last,
        sort_key: sorting.0,
        sort_direction: sorting.1,
        name_comparison: crate::model::NameComparison {
            natural: preferences.natural_sort,
            case_sensitive: preferences.case_sensitive_sort,
        },
    }
}

pub fn store_sort(
    preferences: &mut Preferences,
    (sort_key, sort_direction, comparison): crate::model::SortOptions,
) -> bool {
    let Some(stored_key) = sort_key.stored_name() else {
        return false;
    };
    preferences.sort_key = stored_key.to_owned();
    preferences.sort_direction = sort_direction.stored_name().to_owned();
    preferences.natural_sort = comparison.natural;
    preferences.case_sensitive_sort = comparison.case_sensitive;
    true
}

pub fn configured_video_preview_backend(preferences: &Preferences) -> MediaPreviewBackend {
    match preferences.video_preview_backend.as_str() {
        "vaapi" => MediaPreviewBackend::VaApi,
        "vulkan" => MediaPreviewBackend::Vulkan,
        _ => MediaPreviewBackend::Automatic,
    }
}

pub fn configured_hardware_acceleration(
    preferences: &Preferences,
    polaris_available: bool,
) -> bool {
    preferences
        .hardware_accelerated_video_previews
        .unwrap_or(!polaris_available)
}

impl Preferences {
    pub fn date_format(&self) -> crate::util::DateFormat {
        crate::util::DateFormat::parse(&self.date_format, &self.custom_date_format)
    }

    /// Brings loaded values back within the ranges, column sets and sidebar sections the interface
    /// accepts.
    pub fn normalize_loaded(&mut self) {
        if crate::util::custom_date_example(&self.custom_date_format).is_none() {
            self.custom_date_format = super::defaults::default_custom_date_format();
        }
        self.preview_volume = normalized_volume(self.preview_volume);
        self.search_time_limit =
            normalized_search_limit(self.search_time_limit, &SEARCH_TIME_LIMIT_CHOICES);
        self.search_entry_limit =
            normalized_search_limit(self.search_entry_limit, &SEARCH_ENTRY_LIMIT_CHOICES);
        self.preview_video_start = normalized_video_start(self.preview_video_start);
        self.thumbnail_workers = self
            .thumbnail_workers
            .clamp(1, crate::sandbox::browser::MAX_WORKERS);
        self.icons_thumbnail_size = self
            .icons_thumbnail_size
            .clamp(MIN_ICONS_THUMBNAIL_SIZE, MAX_ICONS_THUMBNAIL_SIZE);
        self.list_thumbnail_size = self.list_thumbnail_size.map(clamp_row_thumbnail_size);
        self.columns_thumbnail_size = self.columns_thumbnail_size.map(clamp_row_thumbnail_size);
        self.chooser_column_width = self.chooser_column_width.filter(|width| *width > 0);
        self.chooser_size = self
            .chooser_size
            .filter(|(width, height)| *width > 0 && *height > 0);
        self.window_size = self
            .window_size
            .filter(|(width, height)| *width > 0 && *height > 0);
        self.browser_column_width = self.browser_column_width.filter(|width| *width > 0);
        self.chooser_list_columns = self
            .chooser_list_columns
            .take()
            .filter(ListColumns::is_valid);
        self.browser_list_columns = self
            .browser_list_columns
            .take()
            .filter(ListColumns::is_valid);
        self.list_column_order = sanitize_list_column_order(&self.list_column_order);
        self.list_hidden_columns = sanitize_list_hidden_columns(&self.list_hidden_columns);
        self.interface_font = normalized_font_family(self.interface_font.take());
        self.sidebar_sections = sidebar_sections::listed(&self.sidebar_sections);
    }

    pub fn send_to_recent_destinations(&self, device_id: &str) -> Vec<PathBuf> {
        self.send_to_recent_destinations
            .get(device_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn remember_send_to_destination(
        &mut self,
        device_id: &str,
        relative_path: &Path,
        remove_relative_path: Option<&Path>,
    ) -> bool {
        if !is_valid_send_to_relative_path(relative_path) {
            return false;
        }
        let recent = self
            .send_to_recent_destinations
            .entry(device_id.to_owned())
            .or_default();
        recent.retain(|path| path != relative_path && Some(path.as_path()) != remove_relative_path);
        recent.insert(0, relative_path.to_path_buf());
        recent.truncate(SEND_TO_RECENT_DESTINATIONS_LIMIT);
        true
    }
}
