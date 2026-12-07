// SPDX-License-Identifier: MIT

use serde::{Deserialize, Serialize};

/// Declarative action reference attached to interactive `ViewNode` events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionRef {
    /// Action handler identifier passed to `M.on_action(state, action_id, payload)`.
    pub handler: String,
    /// Optional structured JSON payload forwarded with the action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
}

impl ActionRef {
    /// Creates an [`ActionRef`] with no payload.
    #[must_use]
    pub fn new(handler: impl Into<String>) -> Self {
        Self {
            handler: handler.into(),
            payload: None,
        }
    }

    /// Creates an [`ActionRef`] with a structured payload.
    #[must_use]
    pub fn with_payload(handler: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            handler: handler.into(),
            payload: Some(payload),
        }
    }
}

/// Interactive event bindings and reconciliation metadata shared across `ViewNode` variants.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActionBinding {
    /// Optional stable reconciliation key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Optional tooltip string (rendered only on icon-only controls per Strata policy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_press: Option<ActionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_secondary_press: Option<ActionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_double_press: Option<ActionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_wheel: Option<ActionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_hover_change: Option<ActionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_drag: Option<ActionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_key: Option<ActionRef>,
}

/// Four-sided padding or margin in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct EdgeInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl EdgeInsets {
    /// Uniform insets on all four sides.
    #[must_use]
    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    /// Symmetric vertical and horizontal insets.
    #[must_use]
    pub const fn symmetric(vertical: f32, horizontal: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }
}

/// Cross-axis alignment for layout containers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

/// Main-axis distribution for layout containers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Scroll direction for [`ViewNode::Scroll`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScrollAxis {
    #[default]
    Vertical,
    Horizontal,
    Both,
}

/// Font weight hint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FontWeight {
    Thin,
    Light,
    #[default]
    Normal,
    Medium,
    SemiBold,
    Bold,
    ExtraBold,
}

/// Horizontal text alignment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Image scaling fit mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageFit {
    #[default]
    Contain,
    ScaleDown,
    Cover,
    Fill,
    None,
}

/// Visual button emphasis variant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ButtonVariant {
    #[default]
    Default,
    Primary,
    Ghost,
    Danger,
    Pill,
}

/// Semantic visual tone for badges and status pills.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BadgeTone {
    #[default]
    Default,
    Muted,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Icon content source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum IconSource {
    /// Named Lucide or Catppuccin icon resolved through `strata_kit::Look`.
    Named(String),
    /// Unicode glyph rendered with a font.
    Glyph(String),
    /// Raw SVG markup.
    Svg(String),
}

/// Image pixel/file source for [`ViewNode::Image`], [`ViewNode::ImageViewport`], and `SimpleImage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ImageSource {
    /// Local filesystem path.
    Path(String),
    /// Encoded image bytes (PNG, JPEG, WebP, etc.).
    PngBytes(Vec<u8>),
    /// Raw premultiplied/unpremultiplied RGBA8 pixel buffer (`width * height * 4` bytes).
    Rgba {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    },
}

/// Option entry for [`ViewNode::Dropdown`] and [`ViewNode::Segmented`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub disabled: bool,
}

/// Tick mark rendered along a [`ViewNode::Slider`] track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SliderTick {
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// 2D point for vector canvas primitives.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CanvasPoint {
    pub x: f32,
    pub y: f32,
}

/// 2D drawing operations for [`ViewNode::Canvas`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CanvasOp {
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke_width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radius: Option<f32>,
    },
    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke_width: Option<f32>,
    },
    Arc {
        cx: f32,
        cy: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke_width: Option<f32>,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stroke: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke_width: Option<f32>,
    },
    Polyline {
        points: Vec<CanvasPoint>,
        stroke: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke_width: Option<f32>,
        #[serde(default)]
        closed: bool,
    },
    Polygon {
        points: Vec<CanvasPoint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke_width: Option<f32>,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font_size: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font_family: Option<String>,
        #[serde(default)]
        align: TextAlign,
    },
    Pixels {
        x: f32,
        y: f32,
        width: u32,
        height: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draw_width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draw_height: Option<f32>,
        /// Raw RGBA8 pixel data (`width * height * 4` bytes).
        rgba: Vec<u8>,
    },
}

/// Styling properties applicable to any `ViewNode`.
///
/// Colors should use semantic `strata_kit::Look` token names (e.g. `"text_base"`,
/// `"text_muted"`, `"accent"`, `"bg_base"`, `"surface"`, `"surface_muted"`,
/// `"border"`, `"border_muted"`, `"danger"`, `"success"`, `"warning"`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flex: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding: Option<EdgeInsets>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<EdgeInsets>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify: Option<Justify>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover_bg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover_border: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<FontWeight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monospace: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ellipsize: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_index: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translate_x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translate_y: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotate_deg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press_scale: Option<f32>,
}

/// Common style and event bindings carried by every `ViewNode`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeProps {
    #[serde(default)]
    pub style: NodeStyle,
    #[serde(default)]
    pub events: ActionBinding,
}

const fn default_flex() -> f32 {
    1.0
}

/// Pure-Rust declarative UI tree lowered from Luau `ui.*` constructors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum ViewNode {
    // --- Core Layout ---
    Row {
        #[serde(default)]
        props: NodeProps,
        #[serde(default)]
        children: Vec<ViewNode>,
    },
    Col {
        #[serde(default)]
        props: NodeProps,
        #[serde(default)]
        children: Vec<ViewNode>,
    },
    Stack {
        #[serde(default)]
        props: NodeProps,
        #[serde(default)]
        children: Vec<ViewNode>,
    },
    Box {
        #[serde(default)]
        props: NodeProps,
        #[serde(default)]
        children: Vec<ViewNode>,
    },
    Scroll {
        #[serde(default)]
        props: NodeProps,
        #[serde(default)]
        axis: ScrollAxis,
        #[serde(default)]
        children: Vec<ViewNode>,
    },
    Grid {
        #[serde(default)]
        props: NodeProps,
        columns: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        row_gap: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        col_gap: Option<f32>,
        #[serde(default)]
        children: Vec<ViewNode>,
    },
    Spacer {
        #[serde(default)]
        props: NodeProps,
        #[serde(default = "default_flex")]
        flex: f32,
    },

    // --- Display & Strata Preview Primitives ---
    Text {
        #[serde(default)]
        props: NodeProps,
        text: String,
        #[serde(default)]
        align: TextAlign,
        #[serde(default)]
        selectable: bool,
    },
    Icon {
        #[serde(default)]
        props: NodeProps,
        source: IconSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    Image {
        #[serde(default)]
        props: NodeProps,
        source: ImageSource,
        #[serde(default)]
        fit: ImageFit,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
    },
    ImageViewport {
        #[serde(default)]
        props: NodeProps,
        source: ImageSource,
        #[serde(default)]
        fit: ImageFit,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
        #[serde(default)]
        checkerboard: bool,
    },
    CodeBlock {
        #[serde(default)]
        props: NodeProps,
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        #[serde(default)]
        line_numbers: bool,
        #[serde(default)]
        wrap: bool,
    },
    Canvas {
        #[serde(default)]
        props: NodeProps,
        width: f32,
        height: f32,
        #[serde(default)]
        ops: Vec<CanvasOp>,
    },
    InfoRow {
        #[serde(default)]
        props: NodeProps,
        label: String,
        value: String,
        #[serde(default)]
        monospace: bool,
        #[serde(default)]
        copyable: bool,
    },
    Badge {
        #[serde(default)]
        props: NodeProps,
        label: String,
        #[serde(default)]
        tone: BadgeTone,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
    },
    SectionHeader {
        #[serde(default)]
        props: NodeProps,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
    },
    Separator {
        #[serde(default)]
        props: NodeProps,
        #[serde(default)]
        vertical: bool,
    },
    Progress {
        #[serde(default)]
        props: NodeProps,
        #[serde(default)]
        value: f32,
        #[serde(default)]
        indeterminate: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },

    // --- Interactive Controls ---
    Button {
        #[serde(default)]
        props: NodeProps,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default)]
        variant: ButtonVariant,
        #[serde(default)]
        disabled: bool,
        #[serde(default)]
        active: bool,
    },
    Toggle {
        #[serde(default)]
        props: NodeProps,
        checked: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_change: Option<ActionRef>,
    },
    Slider {
        #[serde(default)]
        props: NodeProps,
        value: f64,
        min: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        #[serde(default)]
        ticks: Vec<SliderTick>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_change: Option<ActionRef>,
    },
    Dropdown {
        #[serde(default)]
        props: NodeProps,
        value: String,
        #[serde(default)]
        options: Vec<ChoiceOption>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_change: Option<ActionRef>,
    },
    Segmented {
        #[serde(default)]
        props: NodeProps,
        value: String,
        #[serde(default)]
        options: Vec<ChoiceOption>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_change: Option<ActionRef>,
    },
    TextField {
        #[serde(default)]
        props: NodeProps,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default)]
        multiline: bool,
        #[serde(default)]
        secret: bool,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_change: Option<ActionRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_submit: Option<ActionRef>,
    },
    NumberField {
        #[serde(default)]
        props: NodeProps,
        value: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_change: Option<ActionRef>,
    },
    MenuRow {
        #[serde(default)]
        props: NodeProps,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shortcut: Option<String>,
        #[serde(default)]
        active: bool,
        #[serde(default)]
        disabled: bool,
    },
}

#[cfg(test)]
mod tests;
