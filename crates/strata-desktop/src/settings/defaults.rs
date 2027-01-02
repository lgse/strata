// SPDX-License-Identifier: MIT

//! Defaults for settings a file omits.

use super::*;
pub(super) use crate::window_controls::default_window_buttons_visible as default_window_buttons;

impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: "theme".to_owned(),
            theme: "tokyo-night".to_owned(),
            legacy_omarchy_variant: None,
            omarchy_variants: HashMap::new(),
            omarchy_corner_roundness: HashMap::new(),
            folder_peeking: false,
            preview_destination: PreviewDestination::default(),
            single_click_previews: true,
            columns_mirror_selection: true,
            columns_show_sizes: true,
            columns_width_ratio: ColumnWidthRatios::default(),
            render_documents_by_default: true,
            hardware_accelerated_video_previews: None,
            video_preview_backend: default_video_preview_backend(),
            search_open_files_directly: false,
            search_exclusions: Vec::new(),
            search_time_limit: default_search_time_limit(),
            search_entry_limit: default_search_entry_limit(),
            type_to_search: true,
            arrow_navigation_scoped: false,
            tenxer_mode: false,
            filter_include_subfolders: true,
            show_keybinding_hints: true,
            window_show_close: default_window_buttons(),
            window_show_minimize: default_window_buttons(),
            window_show_maximize: default_window_buttons(),
            reduce_motion: false,
            element_glow: true,
            file_icon_colors: FileIconColors::default(),
            browser_mode: default_browser_mode(),
            browser_density: default_browser_density(),
            browser_density_custom_px: default_density_custom_px(),
            frame_density: default_frame_density(),
            frame_density_custom_px: default_density_custom_px(),
            group_by_type: false,
            columns_file_clicks: default_file_clicks(),
            columns_folder_clicks: default_folder_clicks(),
            icons_file_clicks: default_file_clicks(),
            icons_folder_clicks: default_double_clicks(),
            list_file_clicks: default_file_clicks(),
            list_folder_clicks: default_double_clicks(),
            sidebar_order: default_sidebar_order(),
            sidebar_show_home: true,
            sidebar_show_trash: true,
            sidebar_show_network: true,
            sidebar_show_recent: true,
            sidebar_show_desktop: true,
            sidebar_show_documents: true,
            sidebar_show_downloads: true,
            sidebar_show_music: true,
            sidebar_show_pictures: true,
            sidebar_show_videos: true,
            sidebar_show_system_mounts: false,
            sidebar_hidden_system_mounts: Vec::new(),
            sidebar_expanded: true,
            sidebar_pinned_collapsed: false,
            sidebar_devices_collapsed: false,
            sidebar_sections: Vec::new(),
            pin_aliases: HashMap::new(),
            sidebar_compact: false,
            show_hidden: false,
            text_size: TextSize::default(),
            corner_roundness: default_corner_roundness(),
            scrollbar_expand_on_hover: true,
            scrollbar_hover_width: ScrollbarHoverWidth::default(),
            touchpad_scroll_speed: TouchpadScrollSpeed::default(),
            interface_font: None,
            interface_font_weight: FontWeight::default(),
            interface_renderer: InterfaceRenderer::default(),
            language: crate::i18n::Language::default(),
            folders_first: true,
            hidden_last: false,
            sort_key: default_sort_key(),
            sort_direction: default_sort_direction(),
            natural_sort: true,
            case_sensitive_sort: false,
            check_for_updates: true,
            preview_muted: false,
            preview_volume: default_full_volume(),
            preview_text_wrap: true,
            unit_system: UnitSystem::Metric,
            preview_autoplay: false,
            preview_video_start: 0,
            watch_network_folders: true,
            document_templates: true,
            thumbnail_workers: crate::sandbox::browser::default_worker_limit(),
            show_thumbnails: true,
            stl_thumbnails: false,
            icons_thumbnail_size: default_icons_thumbnail_size(),
            list_thumbnail_size: None,
            columns_thumbnail_size: None,
            chooser_column_width: None,
            chooser_size: None,
            window_size: None,
            browser_column_width: None,
            cross_volume_drop_strategy: default_cross_volume_drop_strategy(),
            open_folder_after_drop: false,
            drag_hover_navigation: true,
            shared_chooser_folder: false,
            date_format: default_date_format(),
            custom_date_format: default_custom_date_format(),
            release_channel: default_release_channel(),
            terminal: default_terminal(),
            terminal_custom_command: String::new(),
            default_directory: None,
            restore_tabs: true,
            encrypted_volume_data_on_volume: true,
            remember_folder_views: true,
            remember_folder_view_modes: false,
            folder_colors: HashMap::new(),
            custom_icons: HashMap::new(),
            send_to_recent_destinations: HashMap::new(),
            device_labels: HashMap::new(),
            chooser_list_columns: None,
            browser_list_columns: None,
            list_column_order: default_list_column_order(),
            list_hidden_columns: Vec::new(),
            list_shown_columns: Vec::new(),
            plugins_enabled: true,
            install_plugin_updates: false,
            keymap: KeymapOverrides::default(),
        }
    }
}

pub fn default_enabled() -> bool {
    true
}

pub fn default_release_channel() -> String {
    "stable".to_owned()
}

/// `"auto"`, `"custom"`, or the program name of a chosen terminal emulator.
pub fn default_terminal() -> String {
    "auto".to_owned()
}

pub fn default_browser_mode() -> String {
    "columns".to_owned()
}

pub fn default_video_preview_backend() -> String {
    "automatic".to_owned()
}

pub fn default_browser_density() -> String {
    "compact".to_owned()
}

pub fn default_frame_density() -> String {
    "compact".to_owned()
}

/// Only read when the matching density is `"custom"`.
pub fn default_density_custom_px() -> u8 {
    0
}

pub fn default_file_clicks() -> u8 {
    2
}

pub fn default_folder_clicks() -> u8 {
    1
}

pub fn default_double_clicks() -> u8 {
    2
}

pub fn default_sidebar_order() -> Vec<String> {
    vec![
        "home".to_owned(),
        "trash".to_owned(),
        "network".to_owned(),
        "recent".to_owned(),
        "desktop".to_owned(),
        "documents".to_owned(),
        "downloads".to_owned(),
        "music".to_owned(),
        "pictures".to_owned(),
        "videos".to_owned(),
    ]
}

pub fn default_search_time_limit() -> u32 {
    SearchLimits::default()
        .time_budget
        .and_then(|budget| u32::try_from(budget.as_secs()).ok())
        .unwrap_or(0)
}

pub fn default_search_entry_limit() -> u32 {
    SearchLimits::default()
        .max_entries
        .and_then(|entries| u32::try_from(entries).ok())
        .unwrap_or(0)
}

pub fn default_sort_key() -> String {
    "name".to_owned()
}

pub fn default_sort_direction() -> String {
    "ascending".to_owned()
}

pub fn default_full_volume() -> f64 {
    1.0
}

pub fn default_icons_thumbnail_size() -> i32 {
    super::DEFAULT_ICONS_THUMBNAIL_SIZE
}

pub fn default_custom_date_format() -> String {
    "%d.%m.%Y %H:%M".to_owned()
}

pub fn default_date_format() -> String {
    crate::util::DateFormat::default().as_str().to_owned()
}

pub fn default_cross_volume_drop_strategy() -> String {
    CrossVolumeDropStrategy::Ask.as_str().to_owned()
}

pub fn default_natural_sort() -> bool {
    true
}
