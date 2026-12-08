// SPDX-License-Identifier: MIT

//! Pure data intermediate representation for Strata Luau plugins.
//!
//! This crate intentionally stays free of Rune, GLib, C++, and runtime I/O crates
//! so that `strata-luau`, `strata-components`, `strata-desktop`, `strata-gallery`,
//! and `strata-app` can share manifest, preview, health, and declarative UI types.

pub mod annotations;
pub mod health;
pub mod manifest;
pub mod preview;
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
pub use manifest::{
    AnnotationMatcher, AnnotationsManifest, CURRENT_PLUGIN_API_VERSION, Capability, ColumnAlign,
    ColumnDeclaration, ColumnSortDir, EnumOption, MAX_SCHEMA_DEPTH,
    MIN_SUPPORTED_PLUGIN_API_VERSION, ManifestError, PluginKind, PluginManifest, PluginSource,
    PreviewMatcher, ProcessPolicy, ProcessScope, SettingFieldKind, SettingFieldSchema,
};
pub use preview::{
    InfoEntry, PanelCtx, PanelPreview, PluginFindStatus, PluginKeyEvent, PluginPreviewOutput,
    PreviewBadge, PreviewCtx, PreviewFileInfo, PreviewViewportCtx, SimpleAction, SimpleImage,
    SimplePreview,
};
pub use view_node::{
    ActionBinding, ActionRef, Align, BadgeTone, ButtonVariant, CanvasOp, CanvasPoint, ChoiceOption,
    EdgeInsets, FontWeight, IconSource, ImageFit, ImageSource, Justify, NodeProps, NodeStyle,
    ScrollAxis, SliderTick, TextAlign, ViewNode,
};
