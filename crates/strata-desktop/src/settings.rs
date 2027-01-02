// SPDX-License-Identifier: MIT

use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    model::{SortDirection, SortKey, ViewPreferences},
    sandbox::MediaPreviewBackend,
    services::{CrossVolumeDropStrategy, SearchLimits},
};

mod column_width_ratios;
mod corner_roundness;
mod defaults;
mod density;
mod edits;
pub mod folder_sort_policy;
mod folder_view_file;
pub mod folder_view_policy;
mod folder_view_store;
pub mod folder_views;
mod font_weight;
pub mod item_customization;
mod keymap;
mod keymap_edits;
mod keymap_resolve;
mod list_columns;
mod persistence;
pub mod plugins;
pub mod save_notice;
mod saving;
mod scrollbar_hover_width;
pub mod sidebar_sections;
mod stored;
mod text_size;
mod touchpad_scroll_speed;
mod transparency;
pub mod trashed;

pub use column_width_ratios::ColumnWidthRatios;
pub use corner_roundness::{CornerRoundness, default_corner_roundness};
pub use defaults::default_sidebar_order;
use defaults::{
    default_browser_density, default_browser_mode, default_cross_volume_drop_strategy,
    default_date_format, default_density_custom_px, default_double_clicks, default_enabled,
    default_file_clicks, default_folder_clicks, default_frame_density, default_full_volume,
    default_icons_thumbnail_size, default_release_channel, default_search_entry_limit,
    default_search_time_limit, default_sort_direction, default_sort_key, default_terminal,
    default_video_preview_backend, default_window_buttons,
};
pub use density::{DensityPresets, store_density_px, stored_density_px};
pub use edits::{ADOPTED_DEFAULT_KEYS, ThemeAvailability};
pub use folder_view_file::{
    FolderViewsSave, folder_views_path, load_folder_views, save_folder_views,
};
pub use folder_view_store::{
    FolderViewStore, PendingWrite, SAVE_DELAY as FOLDER_VIEWS_SAVE_DELAY, SavedWrite,
    USE_SAVE_DELAY as FOLDER_VIEWS_USE_SAVE_DELAY, UnreadableAtStartup, Written,
};
pub use font_weight::FontWeight;
pub use item_customization::{
    EMOJI_PREFIX, ICON_CHOICES, TrashedCustomizations, custom_emoji, is_icon_choice,
};
pub use keymap::KeymapOverrides;
pub use keymap_edits::report_keymap_conflicts;
pub use keymap_resolve::resolve_keymap;
use list_columns::is_default_list_column_order;
pub use list_columns::{
    ListColumnId, ListColumns, default_list_column_order, sanitize_list_column_order,
    sanitize_list_hidden_columns,
};
#[cfg(any(test, feature = "test-support"))]
pub use persistence::read_preferences;
pub use persistence::{
    RETIRED_SETTINGS, SettingKey, lock_saves, merged_settings, parse_preferences,
    read_loaded_preferences, read_state_file, record_changes, salvage_preferences, settings_path,
};
pub use plugins::{
    PluginStoredConfig, PluginsConfig, bundled_plugins_dirs, load_plugins_config,
    parse_plugins_config, plugins_config_path, plugins_dir, queue_save_plugins_config,
    save_plugins_config,
};
pub use saving::{
    Commit, ExternalReload, FinishedSave, PendingSave, RunePreferences, SaveOutcome, SaveProblem,
    Saving, load, load_rune,
};
pub use scrollbar_hover_width::{
    DEFAULT_SCROLLBAR_HOVER_WIDTH, MAX_SCROLLBAR_HOVER_WIDTH, MIN_SCROLLBAR_HOVER_WIDTH,
    ScrollbarHoverWidth,
};
pub use sidebar_sections::SidebarSection;
pub use stored::{
    MAX_PREVIEW_VIDEO_START, SEARCH_ENTRY_LIMIT_CHOICES, SEARCH_TIME_LIMIT_CHOICES,
    SEND_TO_RECENT_DESTINATIONS_LIMIT, configured_hardware_acceleration,
    configured_video_preview_backend, is_valid_send_to_relative_path, normalized_font_family,
    normalized_search_limit, normalized_video_start, normalized_volume, sort_preferences,
    store_sort,
};
pub use text_size::TextSize;
pub use touchpad_scroll_speed::TouchpadScrollSpeed;
pub use transparency::{
    DEFAULT_BACKGROUND_TRANSPARENCY, DEFAULT_RAISED_SURFACE_TRANSPARENCY,
    DEFAULT_UNFOCUSED_TRANSPARENCY_MULTIPLIER, MAX_SURFACE_TRANSPARENCY,
    MAX_UNFOCUSED_TRANSPARENCY_MULTIPLIER, MIN_SURFACE_TRANSPARENCY,
    MIN_UNFOCUSED_TRANSPARENCY_MULTIPLIER, TransparencyPreferences,
    UNFOCUSED_TRANSPARENCY_MULTIPLIER_STEP, normalized_surface_transparency,
    normalized_unfocused_transparency_multiplier, parse_transparency_preferences,
};

/// The range of the Icons view's thumbnail size, in pixels.
pub const MIN_ICONS_THUMBNAIL_SIZE: i32 = 32;
pub const MAX_ICONS_THUMBNAIL_SIZE: i32 = 256;
pub const DEFAULT_ICONS_THUMBNAIL_SIZE: i32 = 64;

/// The range of the Columns view's default column width in Settings, in base points.
pub const MIN_COLUMN_WIDTH: i32 = 300;
pub const MAX_COLUMN_WIDTH: i32 = 2000;
pub const DEFAULT_COLUMN_WIDTH: i32 = 300;
pub const COLUMN_WIDTH_STEP: i32 = 20;

/// The range of the List and Columns views' icon and thumbnail sizes, in pixels.
pub const MIN_ROW_THUMBNAIL_SIZE: i32 = 16;
pub const MAX_ROW_THUMBNAIL_SIZE: i32 = 64;

fn clamp_row_thumbnail_size(size: i32) -> i32 {
    size.clamp(MIN_ROW_THUMBNAIL_SIZE, MAX_ROW_THUMBNAIL_SIZE)
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceRenderer {
    Cairo,
    #[default]
    System,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OmarchyVariant {
    #[serde(alias = "original")]
    Lighter,
    #[default]
    Darker,
    #[serde(alias = "high_contrast")]
    Contrast,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileIconColors {
    #[default]
    Brand,
    Theme,
    Category,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnitSystem {
    #[default]
    Metric,
    Imperial,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PreviewDestination {
    #[default]
    Panel,
    Window,
}

/// What `settings.toml` holds, with each value as it is stored.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Preferences {
    pub mode: String,
    pub theme: String,
    /// Pre-per-theme global choice, migrated to the active Omarchy theme.
    #[serde(default, rename = "omarchy_variant", skip_serializing)]
    pub legacy_omarchy_variant: Option<OmarchyVariant>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub omarchy_variants: HashMap<String, OmarchyVariant>,
    /// Roundness chosen while following Omarchy, by theme. Others match its window corners.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub omarchy_corner_roundness: HashMap<String, CornerRoundness>,
    #[serde(default)]
    pub folder_peeking: bool,
    #[serde(default)]
    pub preview_destination: PreviewDestination,
    #[serde(default = "default_enabled")]
    pub single_click_previews: bool,
    #[serde(default = "default_enabled")]
    pub columns_mirror_selection: bool,
    #[serde(default = "default_enabled")]
    pub columns_show_sizes: bool,
    #[serde(default, skip_serializing_if = "ColumnWidthRatios::is_default")]
    pub columns_width_ratio: ColumnWidthRatios,
    #[serde(default = "default_enabled")]
    pub render_documents_by_default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_accelerated_video_previews: Option<bool>,
    #[serde(default = "default_video_preview_backend")]
    pub video_preview_backend: String,
    #[serde(default)]
    pub search_open_files_directly: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_exclusions: Vec<String>,
    #[serde(default = "default_search_time_limit")]
    pub search_time_limit: u32,
    #[serde(default = "default_search_entry_limit")]
    pub search_entry_limit: u32,
    #[serde(default = "default_enabled")]
    pub type_to_search: bool,
    #[serde(default)]
    pub arrow_navigation_scoped: bool,
    #[serde(default)]
    pub tenxer_mode: bool,
    #[serde(default = "default_enabled")]
    pub filter_include_subfolders: bool,
    #[serde(default = "default_enabled")]
    pub show_keybinding_hints: bool,
    #[serde(default = "default_window_buttons")]
    pub window_show_close: bool,
    #[serde(default = "default_window_buttons")]
    pub window_show_minimize: bool,
    #[serde(default = "default_window_buttons")]
    pub window_show_maximize: bool,
    #[serde(default)]
    pub reduce_motion: bool,
    #[serde(default = "default_enabled")]
    pub element_glow: bool,
    #[serde(default)]
    pub file_icon_colors: FileIconColors,
    #[serde(default = "default_browser_mode")]
    pub browser_mode: String,
    #[serde(default = "default_browser_density")]
    pub browser_density: String,
    #[serde(default = "default_density_custom_px")]
    pub browser_density_custom_px: u8,
    #[serde(default = "default_frame_density")]
    pub frame_density: String,
    #[serde(default = "default_density_custom_px")]
    pub frame_density_custom_px: u8,
    #[serde(default)]
    pub group_by_type: bool,
    #[serde(default = "default_file_clicks", rename = "list_file_clicks")]
    pub columns_file_clicks: u8,
    #[serde(default = "default_folder_clicks", rename = "list_folder_clicks")]
    pub columns_folder_clicks: u8,
    #[serde(default = "default_file_clicks", rename = "grid_file_clicks")]
    pub icons_file_clicks: u8,
    #[serde(default = "default_double_clicks", rename = "grid_folder_clicks")]
    pub icons_folder_clicks: u8,
    #[serde(default = "default_file_clicks", rename = "explorer_file_clicks")]
    pub list_file_clicks: u8,
    #[serde(default = "default_double_clicks", rename = "explorer_folder_clicks")]
    pub list_folder_clicks: u8,
    #[serde(default = "default_sidebar_order")]
    pub sidebar_order: Vec<String>,
    #[serde(default = "default_enabled")]
    pub sidebar_show_home: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_trash: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_network: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_recent: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_desktop: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_documents: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_downloads: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_music: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_pictures: bool,
    #[serde(default = "default_enabled")]
    pub sidebar_show_videos: bool,
    #[serde(default)]
    pub sidebar_show_system_mounts: bool,
    /// Mount keys (mount path, or URI for non-UTF-8 paths) hidden from system drives under Devices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sidebar_hidden_system_mounts: Vec<String>,
    #[serde(default = "default_enabled")]
    pub sidebar_expanded: bool,
    #[serde(default)]
    pub sidebar_pinned_collapsed: bool,
    #[serde(default)]
    pub sidebar_devices_collapsed: bool,
    /// The sections the user made, in the order the sidebar lists them under PINNED.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sidebar_sections: Vec<SidebarSection>,
    /// Sidebar names keyed by bookmark URI. The shared bookmark keeps its own label.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub pin_aliases: HashMap<String, String>,
    #[serde(default)]
    pub sidebar_compact: bool,
    #[serde(default)]
    pub show_hidden: bool,
    #[serde(default)]
    pub text_size: TextSize,
    #[serde(default = "default_corner_roundness")]
    pub corner_roundness: CornerRoundness,
    #[serde(default = "default_enabled")]
    pub scrollbar_expand_on_hover: bool,
    #[serde(default)]
    pub scrollbar_hover_width: ScrollbarHoverWidth,
    #[serde(default)]
    pub touchpad_scroll_speed: TouchpadScrollSpeed,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_font: Option<String>,
    #[serde(default)]
    pub interface_font_weight: FontWeight,
    #[serde(default)]
    pub interface_renderer: InterfaceRenderer,
    #[serde(default)]
    pub language: crate::i18n::Language,
    #[serde(default = "default_enabled")]
    pub folders_first: bool,
    #[serde(default)]
    pub hidden_last: bool,
    #[serde(default = "default_sort_key")]
    pub sort_key: String,
    #[serde(default = "default_sort_direction")]
    pub sort_direction: String,
    #[serde(default = "defaults::default_natural_sort")]
    pub natural_sort: bool,
    #[serde(default)]
    pub case_sensitive_sort: bool,
    #[serde(default = "default_enabled")]
    pub check_for_updates: bool,
    #[serde(default)]
    pub preview_muted: bool,
    #[serde(default = "default_full_volume")]
    pub preview_volume: f64,
    #[serde(default = "default_enabled")]
    pub preview_text_wrap: bool,
    #[serde(default)]
    pub unit_system: UnitSystem,
    #[serde(default)]
    pub preview_autoplay: bool,
    #[serde(default)]
    pub preview_video_start: u32,
    #[serde(default = "default_enabled")]
    pub watch_network_folders: bool,
    #[serde(default = "default_enabled")]
    pub document_templates: bool,
    #[serde(default = "crate::sandbox::browser::default_worker_limit")]
    pub thumbnail_workers: usize,
    #[serde(default = "default_enabled")]
    pub show_thumbnails: bool,
    #[serde(default)]
    pub stl_thumbnails: bool,
    #[serde(default = "default_icons_thumbnail_size")]
    pub icons_thumbnail_size: i32,
    /// The List view's chosen icon size, or `None` to follow the text size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_thumbnail_size: Option<i32>,
    /// The Columns view's chosen icon size, or `None` to follow the text size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns_thumbnail_size: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chooser_column_width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chooser_size: Option<(i32, i32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<(i32, i32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_column_width: Option<i32>,
    #[serde(default = "default_cross_volume_drop_strategy")]
    pub cross_volume_drop_strategy: String,
    #[serde(default)]
    pub open_folder_after_drop: bool,
    #[serde(default = "default_enabled")]
    pub drag_hover_navigation: bool,
    #[serde(default)]
    pub shared_chooser_folder: bool,
    #[serde(default = "default_date_format")]
    pub date_format: String,
    #[serde(default = "defaults::default_custom_date_format")]
    pub custom_date_format: String,
    #[serde(default = "default_release_channel")]
    pub release_channel: String,
    #[serde(default = "default_terminal")]
    pub terminal: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub terminal_custom_command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_directory: Option<PathBuf>,
    #[serde(default = "default_enabled")]
    pub restore_tabs: bool,
    #[serde(default = "default_enabled")]
    pub encrypted_volume_data_on_volume: bool,
    #[serde(default = "default_enabled")]
    pub remember_folder_views: bool,
    #[serde(default)]
    pub remember_folder_view_modes: bool,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub folder_colors: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub custom_icons: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub send_to_recent_destinations: HashMap<String, Vec<PathBuf>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub device_labels: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chooser_list_columns: Option<ListColumns>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_list_columns: Option<ListColumns>,
    #[serde(
        default = "default_list_column_order",
        skip_serializing_if = "is_default_list_column_order"
    )]
    pub list_column_order: Vec<ListColumnId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list_hidden_columns: Vec<ListColumnId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list_shown_columns: Vec<ListColumnId>,
    #[serde(default = "default_enabled")]
    pub plugins_enabled: bool,
    #[serde(default)]
    pub install_plugin_updates: bool,
    #[serde(default, skip_serializing_if = "KeymapOverrides::is_empty")]
    pub keymap: KeymapOverrides,
}
