// SPDX-License-Identifier: MIT

use serde::{Deserialize, Serialize};

use crate::view_node::{ActionRef, BadgeTone, ButtonVariant, ImageFit, ImageSource, ViewNode};

const fn default_true() -> bool {
    true
}

/// Image specification for a Tier 1 [`SimplePreview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleImage {
    pub source: ImageSource,
    #[serde(default)]
    pub fit: ImageFit,
    /// When `true`, Strata mounts its native zoom/pan `ImageView`.
    #[serde(default = "default_true")]
    pub zoomable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

/// Pill badge rendered in a Tier 1 [`SimplePreview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewBadge {
    pub label: String,
    #[serde(default)]
    pub tone: BadgeTone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Structured key-value metadata row rendered in a Tier 1 [`SimplePreview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfoEntry {
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub monospace: bool,
    #[serde(default)]
    pub copyable: bool,
}

/// Quick action button displayed in a Tier 1 [`SimplePreview`] footer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimpleAction {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub action: ActionRef,
    #[serde(default)]
    pub variant: ButtonVariant,
}

/// Tier 1 declarative preview descriptor requiring zero manual layout.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SimplePreview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<SimpleImage>,
    #[serde(default)]
    pub header_details: Vec<String>,
    #[serde(default)]
    pub badges: Vec<PreviewBadge>,
    #[serde(default)]
    pub info: Vec<InfoEntry>,
    #[serde(default)]
    pub notices: Vec<String>,
    #[serde(default)]
    pub actions: Vec<SimpleAction>,
}

/// Tier 2 interactive panel preview output backed by a [`ViewNode`] tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelPreview {
    pub node: ViewNode,
    #[serde(default)]
    pub header_details: Vec<String>,
    #[serde(default)]
    pub searchable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<String>,
    #[serde(default)]
    pub captures_left_key: bool,
}

impl PanelPreview {
    /// Wraps a bare [`ViewNode`] in a [`PanelPreview`] with default drawer metadata.
    #[must_use]
    pub fn from_node(node: ViewNode) -> Self {
        Self {
            node,
            header_details: Vec::new(),
            searchable: false,
            wrap: None,
            busy: None,
            captures_left_key: false,
        }
    }
}

/// Result returned when opening a file preview through a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tier", rename_all = "snake_case")]
pub enum PluginPreviewOutput {
    /// Tier 1 native-layout preview.
    Simple(SimplePreview),
    /// Tier 2 interactive `ViewNode` panel.
    Panel(Box<PanelPreview>),
    /// Plugin declined this file; fall through to the next candidate or built-in viewer.
    Fallback,
}

/// Metadata describing the currently previewed file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewFileInfo {
    pub path: String,
    pub name: String,
    pub stem: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    pub mime: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_unix: Option<i64>,
    #[serde(default)]
    pub is_symlink: bool,
}

/// Viewport and appearance context passed to preview callbacks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewViewportCtx {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub reduce_motion: bool,
    pub is_light: bool,
    pub unit_system: String,
}

impl Default for PreviewViewportCtx {
    fn default() -> Self {
        Self {
            width: 480.0,
            height: 640.0,
            scale: 1.0,
            reduce_motion: false,
            is_light: false,
            unit_system: "iec".to_owned(),
        }
    }
}

/// Context passed to `M.preview(ctx)` and `M.open(ctx)`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PreviewCtx {
    pub file: PreviewFileInfo,
    #[serde(default)]
    pub config: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub viewport: PreviewViewportCtx,
}

/// Context passed to `M.render(state, panel_ctx)` and interactive panel callbacks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PanelCtx {
    #[serde(default)]
    pub viewport: PreviewViewportCtx,
    #[serde(default)]
    pub config: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub find_query: Option<String>,
    #[serde(default)]
    pub wrap: bool,
}

/// Search match status returned by `M.on_find` / `M.on_find_step`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginFindStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<usize>,
    pub total: usize,
}

/// Keyboard event forwarded to `M.on_key(state, key)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginKeyEvent {
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub super_key: bool,
}

#[cfg(test)]
mod tests;
