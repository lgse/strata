// SPDX-License-Identifier: MIT

//! Pure data intermediate representation for Strata Luau plugins.
//!
//! This crate intentionally stays free of Rune, GLib, C++, and runtime I/O crates
//! so that `strata-luau`, `strata-components`, `strata-desktop`, `strata-gallery`,
//! and `strata-app` can share manifest, preview, health, and declarative UI types.

pub mod annotations;
pub mod health;
pub mod listing;
pub mod manifest;
pub mod messages;
pub mod preview;
pub mod search;
pub mod sidebar;
pub mod unix_http_query;
pub mod view_node;

pub use annotations::{
    AnnotateTrigger, AnnotationTone, ColumnCell, DEFAULT_COLUMN_WIDTH, DirectoryAnnotateCtx,
    DirectoryAnnotation, DirectoryEntryInfo, HeaderBadge, ItemAnnotation, ItemBadge,
    ItemBadgeStyle, MAX_A11Y_LABEL_BYTES, MAX_ACTIVE_PLUGIN_COLUMNS, MAX_ALLOWED_PROGRAMS,
    MAX_ANCESTOR_MARKERS, MAX_ANNOTATE_INPUT_ENTRIES, MAX_ANNOTATED_ITEMS, MAX_ANNOTATION_TTL_MS,
    MAX_BADGE_ICON_BYTES, MAX_BADGE_LABEL_BYTES, MAX_CELL_TEXT_BYTES, MAX_CHILD_MARKER_PROBES,
    MAX_CHILD_MARKERS, MAX_COLUMN_ID_BYTES, MAX_COLUMN_TITLE_BYTES, MAX_COLUMN_WIDTH,
    MAX_COLUMNS_PER_PLUGIN, MAX_COPY_TEXT_BYTES, MAX_HEADER_BADGES_GLOBAL,
    MAX_HEADER_BADGES_PER_PLUGIN, MAX_HEADER_ID_BYTES, MAX_HEADER_TEXT_BYTES,
    MAX_PROCESS_RUNS_PER_ANNOTATE, MAX_SORT_TEXT_BYTES, MAX_WATCH_ROOT_PATHS,
    MIN_ANNOTATION_TTL_MS, MIN_COLUMN_WIDTH, is_valid_hex_color, normalize_hex_color,
};
pub use health::{PluginDescriptor, PluginHealth, PluginMetrics};
pub use listing::{MAX_TOPIC_BYTES, MAX_TOPICS, PluginCategory, is_valid_topic, shown_topics};
pub use manifest::{
    AnnotationMatcher, AnnotationsManifest, CURRENT_PLUGIN_API_VERSION, Capability, ColumnAlign,
    ColumnDeclaration, ColumnSortDir, EnumOption, MAX_SCHEMA_DEPTH,
    MIN_SUPPORTED_PLUGIN_API_VERSION, ManifestError, PluginKind, PluginManifest, PluginSource,
    PreviewMatcher, ProcessPolicy, ProcessScope, SearchManifest, SettingFieldKind,
    SettingFieldSchema, SidebarManifest, SidebarSectionDeclaration, UnixHttpPolicy,
    validate_unix_http_host, validate_unix_http_path, validate_unix_http_socket_path,
};
pub use messages::{
    ExtraMessages, LOCALES_DIR, MAX_LOCALE_FILE_BYTES, MAX_LOCALE_FILES, locale_of_file,
};
pub use preview::{
    InfoEntry, PanelCtx, PanelPreview, PluginFindStatus, PluginKeyEvent, PluginPreviewOutput,
    PreviewBadge, PreviewCtx, PreviewFileInfo, PreviewViewportCtx, SimpleAction, SimpleImage,
    SimplePreview,
};
pub use search::{
    MAX_SEARCH_LABEL_BYTES, MAX_SEARCH_LOCATION_BYTES, MAX_SEARCH_PATH_BYTES, MAX_SEARCH_RESULTS,
    MAX_SEARCH_SNIPPET_BYTES, MAX_SEARCH_TARGET_LINE, MAX_SEARCH_TARGET_PAGE,
    MAX_SEARCH_TARGET_TIME, SearchResponse, SearchResult, SearchTarget, is_control_or_bidi_char,
};
pub use sidebar::{
    MAX_ALLOWED_UNIX_HTTP_PATHS, MAX_ALLOWED_UNIX_SOCKETS, MAX_SIDEBAR_ACTION_ID_BYTES,
    MAX_SIDEBAR_ACTION_LABEL_BYTES, MAX_SIDEBAR_ACTIONS_PER_ITEM, MAX_SIDEBAR_BADGE_TEXT_BYTES,
    MAX_SIDEBAR_COPY_TEXT_BYTES, MAX_SIDEBAR_ITEM_ID_BYTES, MAX_SIDEBAR_ITEMS_PER_SECTION,
    MAX_SIDEBAR_LABEL_BYTES, MAX_SIDEBAR_MATCH_URIS_PER_ITEM, MAX_SIDEBAR_REFRESH_INTERVAL_MS,
    MAX_SIDEBAR_SECTION_ID_BYTES, MAX_SIDEBAR_SECTION_TITLE_BYTES, MAX_SIDEBAR_SECTIONS_GLOBAL,
    MAX_SIDEBAR_SECTIONS_PER_PLUGIN, MAX_SIDEBAR_STATUS_TEXT_BYTES, MAX_SIDEBAR_SUBTITLE_BYTES,
    MAX_SIDEBAR_URI_BYTES, MAX_UNIX_HTTP_BODY_BYTES, MAX_UNIX_HTTP_CALLS_PER_HOOK,
    MAX_UNIX_HTTP_HOST_BYTES, MAX_UNIX_HTTP_PATH_BYTES, MAX_UNIX_HTTP_SOCKET_BYTES,
    MIN_SIDEBAR_REFRESH_INTERVAL_MS, SidebarActionCtx, SidebarActionKind, SidebarActionResult,
    SidebarBadge, SidebarItem, SidebarItemAction, SidebarRefreshCtx, SidebarRefreshTrigger,
    SidebarSectionUpdate, SidebarSnapshot, is_valid_sidebar_action_id, is_valid_sidebar_item_id,
    validate_plugin_navigation_uri,
};
pub use unix_http_query::{
    MAX_UNIX_HTTP_QUERY_ENCODED_BYTES, MAX_UNIX_HTTP_QUERY_KEY_BYTES, MAX_UNIX_HTTP_QUERY_PAIRS,
    MAX_UNIX_HTTP_QUERY_VALUE_BYTES, encode_unix_http_query,
};
pub use view_node::{
    ActionBinding, ActionRef, Align, BadgeTone, ButtonVariant, CanvasOp, CanvasPoint, ChoiceOption,
    EdgeInsets, FontWeight, IconSource, ImageFit, ImageSource, Justify, NodeProps, NodeStyle,
    ScrollAxis, SliderTick, TextAlign, ViewNode,
};
