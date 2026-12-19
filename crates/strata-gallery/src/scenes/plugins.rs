// SPDX-License-Identifier: MIT

use rune::{Cx, El, KeyEvent, Pixels, Tx, col, row, text};
use rune_kit::Button;
use serde_json::json;
use strata_components::luau_view::{LuauView, LuauViewIntent, LuauViewState};
use strata_components::viewers::plugin_simple::{
    PluginSimpleIntent, PluginSimpleState, PluginSimpleView,
};
use strata_plugin_ir::{
    ActionBinding, ActionRef, Align, BadgeTone, ButtonVariant, CanvasOp, CanvasPoint, ChoiceOption,
    EdgeInsets, ImageFit, ImageSource, InfoEntry, NodeProps, NodeStyle, PreviewBadge, ScrollAxis,
    SimpleAction, SimpleImage, SimplePreview, TextAlign, ViewNode,
};

use crate::{Gallery, Scene};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    SimpleImage,
    SimpleMetadataOnly,
    Panel,
}

pub struct Demo {
    pub mode: Mode,
    pub simple_preview: SimplePreview,
    pub simple_state: PluginSimpleState,
    pub panel_node: ViewNode,
    pub panel_state: LuauViewState,
    pub panel_page: u32,
    pub panel_tab: String,
    pub panel_zoom: f64,
    pub status: String,
    initialized: bool,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            mode: Mode::SimpleImage,
            simple_preview: SimplePreview::default(),
            simple_state: PluginSimpleState::new(),
            panel_node: build_panel_tree(1, "hex", 100.0),
            panel_state: LuauViewState::new(),
            panel_page: 1,
            panel_tab: "hex".into(),
            panel_zoom: 100.0,
            status: "Ready".into(),
            initialized: false,
        }
    }
}

impl Demo {
    fn ensure_init(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.load_mode(self.mode);
    }

    pub fn load_mode(&mut self, mode: Mode) {
        self.initialized = true;
        self.mode = mode;
        match mode {
            Mode::SimpleImage => {
                self.simple_preview = build_simple_image_preview();
                let (px, dims) = sample_specimen_pixels();
                self.simple_state.set_image(px, dims, false);
            }
            Mode::SimpleMetadataOnly => {
                self.simple_preview = build_metadata_only_preview();
                self.simple_state.clear_image();
            }
            Mode::Panel => {
                self.rebuild_panel();
            }
        }
    }

    fn rebuild_panel(&mut self) {
        self.panel_node = build_panel_tree(self.panel_page, &self.panel_tab, self.panel_zoom);
        self.panel_state
            .sync(&self.panel_node, "gallery-plugin-panel", None, None);
    }
}

pub const SCENES: &[Scene] = &[
    ("plugins-simple-light", |g| {
        open_scene(g, false, Mode::SimpleImage)
    }),
    ("plugins-simple-dark", |g| {
        open_scene(g, true, Mode::SimpleImage)
    }),
    ("plugins-panel-light", |g| open_scene(g, false, Mode::Panel)),
    ("plugins-panel-dark", |g| open_scene(g, true, Mode::Panel)),
];

pub const REVIEW: &[Scene] = &[
    ("plugins-metadata-only-light", |g| {
        open_scene(g, false, Mode::SimpleMetadataOnly)
    }),
    ("plugins-metadata-only-dark", |g| {
        open_scene(g, true, Mode::SimpleMetadataOnly)
    }),
];

fn open_scene(g: &mut Gallery, dark: bool, mode: Mode) {
    g.open("plugins", dark);
    g.plugins.load_mode(mode);
}

pub fn view(g: &Gallery, cx: &mut Cx<Gallery>) -> El {
    let look = &g.look;
    let kit = &look.kit;
    let demo = &g.plugins;

    let toolbar = row()
        .w_full()
        .px(look.space.xl)
        .py(look.space.md)
        .gap(look.space.sm)
        .items_center()
        .fill(kit.c.layer_01)
        .border_sides([0.0, 0.0, 1.0, 0.0], kit.c.border_muted)
        .child(
            Button::new("Tier 1: Image + Info")
                .on_press(|g: &mut Gallery| g.plugins.load_mode(Mode::SimpleImage))
                .build(kit)
                .key("plugins-mode-simple"),
        )
        .child(
            Button::new("Tier 1: Metadata Card")
                .on_press(|g: &mut Gallery| g.plugins.load_mode(Mode::SimpleMetadataOnly))
                .build(kit)
                .key("plugins-mode-meta"),
        )
        .child(
            Button::new("Tier 2: LuauView Panel")
                .on_press(|g: &mut Gallery| g.plugins.load_mode(Mode::Panel))
                .build(kit)
                .key("plugins-mode-panel"),
        )
        .child(
            text(demo.status.clone())
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );

    let body = match demo.mode {
        Mode::SimpleImage | Mode::SimpleMetadataOnly => PluginSimpleView::new(
            &demo.simple_preview,
            |g: &Gallery| &g.plugins.simple_state,
            |g: &mut Gallery| &mut g.plugins.simple_state,
        )
        .key("gallery-plugin-simple")
        .on_intent(|g: &mut Gallery, intent: PluginSimpleIntent, _| {
            g.plugins.status = match intent {
                PluginSimpleIntent::CopyValue(v) => format!("Copied: {v}"),
                PluginSimpleIntent::Action { handler, .. } => format!("Simple action: {handler}"),
            };
        })
        .build(g, look, cx),
        Mode::Panel => LuauView::new(
            &demo.panel_node,
            |g: &Gallery| &g.plugins.panel_state,
            |g: &mut Gallery| &mut g.plugins.panel_state,
        )
        .key("gallery-plugin-panel")
        .on_intent(handle_panel_intent)
        .build(g, look, cx),
    };

    col()
        .key("plugins-page")
        .w_full()
        .h_full()
        .child(toolbar)
        .child(col().w_full().grow(1.0).min_h(0.0).child(body))
}

fn handle_panel_intent(g: &mut Gallery, intent: LuauViewIntent, _tx: &mut Tx) {
    match intent {
        LuauViewIntent::CopyText(val) => {
            g.plugins.status = format!("Copied: {val}");
        }
        LuauViewIntent::KeyPressed(ev) => {
            g.plugins.status = format!("Key: {}", ev.key);
        }
        LuauViewIntent::Action { handler, payload } => {
            match handler.as_str() {
                "prev_page" => g.plugins.panel_page = g.plugins.panel_page.saturating_sub(1).max(1),
                "next_page" => g.plugins.panel_page = (g.plugins.panel_page + 1).min(8),
                "set_tab" => {
                    if let Some(tab) = payload.get("value").and_then(|v| v.as_str()) {
                        g.plugins.panel_tab = tab.to_owned();
                    }
                }
                "set_zoom" => {
                    if let Some(z) = payload.get("value").and_then(|v| v.as_f64()) {
                        g.plugins.panel_zoom = z;
                    }
                }
                _ => {}
            }
            g.plugins.status = format!("Action: {handler} ({payload})");
            g.plugins.rebuild_panel();
        }
    }
}

pub fn on_key(_g: &mut Gallery, _key: &KeyEvent, _tx: &mut Tx) -> bool {
    false
}

pub fn poll(g: &mut Gallery, _t: f64, tx: &mut Tx) -> bool {
    let first = !g.plugins.initialized;
    g.plugins.ensure_init();
    g.plugins.panel_state.poll(tx) || first
}

fn sample_specimen_pixels() -> (Pixels, [u32; 2]) {
    let (w, h) = (192u32, 96u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 255) / w) as u8;
            let g = ((y * 255) / h) as u8;
            let b = 180u8;
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    let px = Pixels::new();
    px.set(w, h, rgba);
    (px, [w, h])
}

fn build_simple_image_preview() -> SimplePreview {
    SimplePreview {
        image: Some(SimpleImage {
            source: ImageSource::Path("specimen.png".into()),
            fit: ImageFit::Contain,
            zoomable: true,
            caption: Some("Specimen · 192 × 96".into()),
        }),
        header_details: vec!["192 × 96".into(), "OpenType".into()],
        badges: vec![
            PreviewBadge {
                label: "OpenType".into(),
                tone: BadgeTone::Accent,
                icon: Some("puzzle".into()),
            },
            PreviewBadge {
                label: "Variable".into(),
                tone: BadgeTone::Success,
                icon: None,
            },
        ],
        info: vec![
            InfoEntry {
                label: "FAMILY".into(),
                value: "JetBrains Mono".into(),
                monospace: false,
                copyable: false,
            },
            InfoEntry {
                label: "CHECKSUM".into(),
                value: "e3b0c44298fc1c14".into(),
                monospace: true,
                copyable: true,
            },
        ],
        notices: vec!["Rendered by Tier 1 SimplePreview demo".into()],
        actions: vec![SimpleAction {
            label: "Copy metadata".into(),
            icon: Some("copy".into()),
            action: ActionRef::with_payload("copy_meta", json!({ "source": "gallery" })),
            variant: ButtonVariant::Primary,
        }],
    }
}

fn build_metadata_only_preview() -> SimplePreview {
    SimplePreview {
        image: None,
        header_details: vec!["X.509 Certificate".into()],
        badges: vec![
            PreviewBadge {
                label: "Valid".into(),
                tone: BadgeTone::Success,
                icon: Some("success".into()),
            },
            PreviewBadge {
                label: "SHA-256".into(),
                tone: BadgeTone::Muted,
                icon: None,
            },
        ],
        info: vec![
            InfoEntry {
                label: "SUBJECT".into(),
                value: "CN=strata.example.org".into(),
                monospace: false,
                copyable: true,
            },
            InfoEntry {
                label: "ISSUER".into(),
                value: "CN=Example Root CA".into(),
                monospace: false,
                copyable: false,
            },
            InfoEntry {
                label: "FINGERPRINT".into(),
                value: "4B:2V:D0:FA:9K:Q7:PL:3X".into(),
                monospace: true,
                copyable: true,
            },
        ],
        notices: vec!["Expires in 240 days".into()],
        actions: vec![SimpleAction {
            label: "Copy fingerprint".into(),
            icon: Some("copy".into()),
            action: ActionRef::new("copy_fp"),
            variant: ButtonVariant::Default,
        }],
    }
}

fn build_panel_tree(page: u32, tab: &str, zoom: f64) -> ViewNode {
    ViewNode::Scroll {
        props: NodeProps {
            style: NodeStyle {
                flex: Some(1.0),
                ..NodeStyle::default()
            },
            events: ActionBinding {
                key: Some("panel-scroll".into()),
                ..ActionBinding::default()
            },
        },
        axis: ScrollAxis::Vertical,
        children: vec![ViewNode::Col {
            props: NodeProps {
                style: NodeStyle {
                    padding: Some(EdgeInsets::all(16.0)),
                    gap: Some(12.0),
                    ..NodeStyle::default()
                },
                events: ActionBinding::default(),
            },
            children: vec![
                ViewNode::Row {
                    props: NodeProps {
                        style: NodeStyle {
                            gap: Some(8.0),
                            align: Some(Align::Center),
                            ..NodeStyle::default()
                        },
                        events: ActionBinding::default(),
                    },
                    children: vec![
                        ViewNode::Button {
                            props: NodeProps {
                                events: ActionBinding {
                                    key: Some("btn-prev".into()),
                                    on_press: Some(ActionRef::new("prev_page")),
                                    ..ActionBinding::default()
                                },
                                ..NodeProps::default()
                            },
                            label: Some("Prev".into()),
                            icon: None,
                            variant: ButtonVariant::Default,
                            disabled: page <= 1,
                            active: false,
                        },
                        ViewNode::Text {
                            props: NodeProps {
                                style: NodeStyle {
                                    color: Some("text_muted".into()),
                                    ..NodeStyle::default()
                                },
                                ..NodeProps::default()
                            },
                            text: format!("Page {page} / 8"),
                            align: TextAlign::Left,
                            selectable: false,
                        },
                        ViewNode::Button {
                            props: NodeProps {
                                events: ActionBinding {
                                    key: Some("btn-next".into()),
                                    on_press: Some(ActionRef::new("next_page")),
                                    ..ActionBinding::default()
                                },
                                ..NodeProps::default()
                            },
                            label: Some("Next".into()),
                            icon: None,
                            variant: ButtonVariant::Primary,
                            disabled: page >= 8,
                            active: false,
                        },
                        ViewNode::Spacer {
                            props: NodeProps::default(),
                            flex: 1.0,
                        },
                        ViewNode::Segmented {
                            props: NodeProps {
                                events: ActionBinding {
                                    key: Some("seg-tab".into()),
                                    ..ActionBinding::default()
                                },
                                ..NodeProps::default()
                            },
                            value: tab.to_owned(),
                            options: vec![
                                ChoiceOption {
                                    value: "hex".into(),
                                    label: "Hex".into(),
                                    icon: None,
                                    disabled: false,
                                },
                                ChoiceOption {
                                    value: "sql".into(),
                                    label: "Schema".into(),
                                    icon: None,
                                    disabled: false,
                                },
                            ],
                            disabled: false,
                            on_change: Some(ActionRef::new("set_tab")),
                        },
                    ],
                },
                ViewNode::Slider {
                    props: NodeProps {
                        events: ActionBinding {
                            key: Some("sld-zoom".into()),
                            ..ActionBinding::default()
                        },
                        ..NodeProps::default()
                    },
                    value: zoom,
                    min: 50.0,
                    max: 200.0,
                    step: Some(25.0),
                    unit: Some("%".into()),
                    ticks: Vec::new(),
                    disabled: false,
                    on_change: Some(ActionRef::new("set_zoom")),
                },
                ViewNode::Canvas {
                    props: NodeProps {
                        style: NodeStyle {
                            radius: Some(6.0),
                            border_color: Some("border_muted".into()),
                            border_width: Some(1.0),
                            ..NodeStyle::default()
                        },
                        events: ActionBinding {
                            key: Some("hist-canvas".into()),
                            ..ActionBinding::default()
                        },
                    },
                    width: 420.0,
                    height: 92.0,
                    ops: vec![
                        CanvasOp::Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 420.0,
                            height: 92.0,
                            fill: Some("surface".into()),
                            stroke: None,
                            stroke_width: None,
                            radius: Some(6.0),
                        },
                        CanvasOp::Polyline {
                            points: vec![
                                CanvasPoint { x: 12.0, y: 72.0 },
                                CanvasPoint { x: 96.0, y: 38.0 },
                                CanvasPoint { x: 180.0, y: 54.0 },
                                CanvasPoint { x: 264.0, y: 20.0 },
                                CanvasPoint { x: 348.0, y: 44.0 },
                                CanvasPoint { x: 408.0, y: 28.0 },
                            ],
                            stroke: "accent".into(),
                            stroke_width: Some(2.0),
                            closed: false,
                        },
                        CanvasOp::Text {
                            x: 12.0,
                            y: 8.0,
                            text: "Byte entropy distribution".into(),
                            color: Some("text_muted".into()),
                            font_size: Some(11.0),
                            font_family: Some("mono".into()),
                            align: TextAlign::Left,
                        },
                    ],
                },
                ViewNode::CodeBlock {
                    props: NodeProps {
                        events: ActionBinding {
                            key: Some("demo-code".into()),
                            ..ActionBinding::default()
                        },
                        ..NodeProps::default()
                    },
                    code: if tab == "sql" {
                        "CREATE TABLE plugins (\n  id TEXT PRIMARY KEY,\n  enabled INTEGER NOT NULL\n);".into()
                    } else {
                        "00000000: 7f45 4c46 0201 0100 0000 0000 0000 0000  .ELF............\n00000010: 0300 3e00 0100 0000 4010 0000 0000 0000  ..>.....@......."
                            .into()
                    },
                    language: Some(if tab == "sql" { "sql" } else { "txt" }.into()),
                    line_numbers: true,
                    wrap: true,
                },
            ],
        }],
    }
}
