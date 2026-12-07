// SPDX-License-Identifier: MIT

//! Pure data intermediate representation for Strata Luau plugins.
//!
//! This crate intentionally stays free of Rune, GLib, C++, and runtime I/O crates
//! so that `strata-luau`, `strata-components`, `strata-desktop`, `strata-gallery`,
//! and `strata-app` can share manifest, preview, health, and declarative UI types.

pub mod health;
pub mod manifest;
pub mod preview;
pub mod view_node;

pub use health::{PluginDescriptor, PluginHealth, PluginMetrics};
pub use manifest::{
    CURRENT_PLUGIN_API_VERSION, Capability, EnumOption, MAX_SCHEMA_DEPTH,
    MIN_SUPPORTED_PLUGIN_API_VERSION, ManifestError, PluginKind, PluginManifest, PluginSource,
    PreviewMatcher, SettingFieldKind, SettingFieldSchema,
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
