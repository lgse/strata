// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use serde_json::json;
use strata_kit::look::Look;
use strata_plugin_ir::{
    ActionBinding, ActionRef, BadgeTone, ButtonVariant, CanvasOp, CanvasPoint, ChoiceOption,
    EdgeInsets, IconSource, ImageFit, ImageSource, NodeProps, NodeStyle, ScrollAxis, SliderTick,
    TextAlign, ViewNode,
};

use super::canvas::{CanvasLayer, build_vector_shape, partition_canvas_layers};
use super::style::{resolve_color, resolve_named_icon};
use super::{LuauView, LuauViewIntent, LuauViewState};

struct Host {
    node: ViewNode,
    state: LuauViewState,
    intents: Vec<LuauViewIntent>,
    look: Look,
    last_has_focused_input: bool,
}

fn view(h: &Host, cx: &mut Cx<Host>) -> El {
    col().w_full().h_full().child(
        LuauView::new(&h.node, |h: &Host| &h.state, |h: &mut Host| &mut h.state)
            .key("panel")
            .on_intent(|h, intent, _tx| h.intents.push(intent))
            .build(h, &h.look, cx),
    )
}

fn mount(node: ViewNode, dark: bool) -> Runtime<Host> {
    let mut state = LuauViewState::new();
    state.sync(&node, "panel", None, None);
    let host = Host {
        node,
        state,
        intents: Vec::new(),
        look: Look::fallback(dark),
        last_has_focused_input: false,
    };
    let mut rt = Runtime::new(host, view, (640.0, 480.0), Env::new(dark, 1.0));
    rt.frame(0.0);
    step(&mut rt);
    rt
}

fn step(rt: &mut Runtime<Host>) {
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn click_key(rt: &mut Runtime<Host>, key: &str) {
    let info = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element with key {key:?}"));
    let [x, y, w, h] = info.rect;
    rt.pointer_down(x + w * 0.5, y + h * 0.5);
    rt.pointer_up(x + w * 0.5, y + h * 0.5);
    step(rt);
}

fn props_with_key(key: &str) -> NodeProps {
    NodeProps {
        style: NodeStyle::default(),
        events: ActionBinding {
            key: Some(key.to_owned()),
            ..ActionBinding::default()
        },
    }
}

#[test]
fn semantic_color_tokens_follow_theme_and_parse_data_viz_colors() {
    let dark = Look::fallback(true);
    let light = Look::fallback(false);

    assert_eq!(
        resolve_color("text_base", &dark),
        Some(dark.kit.c.text_base)
    );
    assert_eq!(
        resolve_color("text_muted", &dark),
        Some(dark.kit.c.text_muted)
    );
    assert_eq!(resolve_color("accent", &dark), Some(dark.kit.c.bg_accent));
    assert_eq!(resolve_color("bg_base", &dark), Some(dark.kit.c.bg_base));
    assert_eq!(resolve_color("surface", &dark), Some(dark.kit.c.layer_01));
    assert_eq!(resolve_color("surface_muted", &dark), Some(dark.fill.muted));
    assert_eq!(resolve_color("border", &dark), Some(dark.kit.c.border_base));
    assert_eq!(resolve_color("danger", &dark), Some(dark.kit.c.danger.fg));
    assert_eq!(resolve_color("success", &dark), Some(dark.kit.c.success.fg));
    assert_eq!(resolve_color("warning", &dark), Some(dark.kit.c.warning.fg));
    assert_eq!(
        resolve_color("transparent", &dark),
        Some(rune::Color::TRANSPARENT)
    );
    assert_ne!(
        resolve_color("bg_base", &dark),
        resolve_color("bg_base", &light)
    );

    let hex = resolve_color("#ff880080", &dark).expect("valid 8-digit hex");
    assert!((hex.r - 1.0).abs() < 1e-3 && (hex.a - 128.0 / 255.0).abs() < 1e-3);

    let rgba = resolve_color("rgba(10, 20, 30, 0.5)", &dark).expect("valid rgba()");
    assert!((rgba.b - 30.0 / 255.0).abs() < 1e-3 && (rgba.a - 0.5).abs() < 1e-3);
    assert!(resolve_color("not_a_token", &dark).is_none());

    assert!(resolve_named_icon("puzzle", &dark).is_some());
    assert!(resolve_named_icon("zoom-in", &dark).is_some());
    assert!(resolve_named_icon("copy", &dark).is_some());
}

#[test]
fn interactive_controls_emit_typed_intents() {
    let mut btn_props = props_with_key("btn-next");
    btn_props.events.on_press = Some(ActionRef::with_payload("next_page", json!({ "delta": 1 })));

    let node = ViewNode::Col {
        props: NodeProps {
            style: NodeStyle {
                padding: Some(EdgeInsets::all(12.0)),
                gap: Some(8.0),
                ..NodeStyle::default()
            },
            events: ActionBinding::default(),
        },
        children: vec![
            ViewNode::Button {
                props: btn_props,
                label: Some("Next".into()),
                icon: None,
                variant: ButtonVariant::Primary,
                disabled: false,
                active: false,
            },
            ViewNode::Toggle {
                props: props_with_key("tog-wrap"),
                checked: false,
                label: Some("Word wrap".into()),
                disabled: false,
                on_change: Some(ActionRef::new("set_wrap")),
            },
            ViewNode::Slider {
                props: props_with_key("sld-zoom"),
                value: 100.0,
                min: 50.0,
                max: 200.0,
                step: Some(25.0),
                unit: Some("%".into()),
                ticks: vec![SliderTick {
                    value: 100.0,
                    label: None,
                }],
                disabled: false,
                on_change: Some(ActionRef::new("set_zoom")),
            },
            ViewNode::Dropdown {
                props: props_with_key("dd-fmt"),
                value: "hex".into(),
                options: vec![
                    ChoiceOption {
                        value: "hex".into(),
                        label: "Hex".into(),
                        icon: None,
                        disabled: false,
                    },
                    ChoiceOption {
                        value: "ascii".into(),
                        label: "ASCII".into(),
                        icon: None,
                        disabled: false,
                    },
                ],
                placeholder: None,
                disabled: false,
                on_change: Some(ActionRef::new("set_fmt")),
            },
            ViewNode::Segmented {
                props: props_with_key("seg-view"),
                value: "rows".into(),
                options: vec![
                    ChoiceOption {
                        value: "rows".into(),
                        label: "Rows".into(),
                        icon: None,
                        disabled: false,
                    },
                    ChoiceOption {
                        value: "schema".into(),
                        label: "Schema".into(),
                        icon: None,
                        disabled: false,
                    },
                ],
                disabled: false,
                on_change: Some(ActionRef::new("set_tab")),
            },
            ViewNode::InfoRow {
                props: props_with_key("info-hash"),
                label: "SHA-256".into(),
                value: "deadbeef".into(),
                monospace: true,
                copyable: true,
            },
            ViewNode::NumberField {
                props: props_with_key("num-cols"),
                value: 16.0,
                min: Some(8.0),
                max: Some(32.0),
                step: Some(4.0),
                unit: Some("B".into()),
                disabled: false,
                on_change: Some(ActionRef::new("set_cols")),
            },
        ],
    };

    let mut rt = mount(node, true);

    click_key(&mut rt, "btn-next");
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "next_page".into(),
            payload: json!({ "delta": 1 }),
        })
    );

    click_key(&mut rt, "tog-wrap-switch");
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "set_wrap".into(),
            payload: json!({ "checked": true }),
        })
    );

    // Dropdown opens on trigger click, selects option and closes.
    click_key(&mut rt, "dd-fmt-trigger");
    assert_eq!(rt.state.state.open_dropdown.as_deref(), Some("dd-fmt"));
    click_key(&mut rt, "dd-fmt-opt-1");
    assert_eq!(rt.state.state.open_dropdown, None);
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "set_fmt".into(),
            payload: json!({ "value": "ascii" }),
        })
    );

    click_key(&mut rt, "seg-view-seg-1");
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "set_tab".into(),
            payload: json!({ "value": "schema" }),
        })
    );

    click_key(&mut rt, "info-hash-copy");
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::CopyText("deadbeef".into()))
    );

    click_key(&mut rt, "num-cols-inc");
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "set_cols".into(),
            payload: json!({ "value": 20.0 }),
        })
    );

    // Step slider via keyboard right arrow when focused.
    rt.update(|_, tx| tx.focus("sld-zoom", true));
    step(&mut rt);
    rt.key(KeyEvent {
        key: Key::Right,
        mods: Mods::default(),
    });
    step(&mut rt);
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "set_zoom".into(),
            payload: json!({ "value": 125.0, "phase": "commit" }),
        })
    );
}

#[test]
fn text_field_tracks_focus_and_emits_change_and_submit() {
    let node = ViewNode::Col {
        props: NodeProps::default(),
        children: vec![ViewNode::TextField {
            props: props_with_key("tf-jump"),
            value: String::new(),
            placeholder: Some("0x0000".into()),
            multiline: false,
            secret: false,
            disabled: false,
            on_change: Some(ActionRef::new("jump_edit")),
            on_submit: Some(ActionRef::new("jump_go")),
        }],
    };

    let mut rt = mount(node, true);
    rt.update(|h, tx| {
        h.last_has_focused_input = h.state.has_focused_text_input(tx);
    });
    assert!(!rt.state.last_has_focused_input);

    click_key(&mut rt, "tf-jump-input");
    rt.update(|h, tx| {
        h.last_has_focused_input = h.state.has_focused_text_input(tx);
    });
    assert!(rt.state.last_has_focused_input);

    rt.key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods::default(),
    });
    step(&mut rt);
    assert!(rt.state.intents.contains(&LuauViewIntent::Action {
        handler: "jump_edit".into(),
        payload: json!({ "value": "a" }),
    }));

    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    step(&mut rt);
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "jump_go".into(),
            payload: json!({ "value": "a" }),
        })
    );
}

#[test]
fn canvas_all_eight_ops_partition_and_render_without_panic() {
    let ops = vec![
        CanvasOp::Rect {
            x: 4.0,
            y: 4.0,
            width: 80.0,
            height: 40.0,
            fill: Some("surface_muted".into()),
            stroke: Some("border".into()),
            stroke_width: Some(1.0),
            radius: Some(4.0),
        },
        CanvasOp::Circle {
            cx: 40.0,
            cy: 24.0,
            radius: 12.0,
            fill: Some("#44aaee".into()),
            stroke: Some("accent".into()),
            stroke_width: Some(1.5),
        },
        CanvasOp::Arc {
            cx: 120.0,
            cy: 40.0,
            radius: 20.0,
            start_angle: 0.0,
            end_angle: 2.0,
            fill: Some("success".into()),
            stroke: Some("text_base".into()),
            stroke_width: Some(2.0),
        },
        CanvasOp::Text {
            x: 10.0,
            y: 50.0,
            text: "Histogram".into(),
            color: Some("text_muted".into()),
            font_size: Some(11.0),
            font_family: Some("mono".into()),
            align: TextAlign::Left,
        },
        CanvasOp::Pixels {
            x: 100.0,
            y: 60.0,
            width: 2,
            height: 2,
            draw_width: Some(16.0),
            draw_height: Some(16.0),
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        },
        CanvasOp::Line {
            x1: 0.0,
            y1: 90.0,
            x2: 200.0,
            y2: 90.0,
            stroke: "border".into(),
            stroke_width: Some(1.0),
        },
        CanvasOp::Polyline {
            points: vec![
                CanvasPoint { x: 0.0, y: 80.0 },
                CanvasPoint { x: 50.0, y: 60.0 },
                CanvasPoint { x: 100.0, y: 75.0 },
            ],
            stroke: "accent".into(),
            stroke_width: Some(2.0),
            closed: false,
        },
        CanvasOp::Polygon {
            points: vec![
                CanvasPoint { x: 140.0, y: 80.0 },
                CanvasPoint { x: 160.0, y: 50.0 },
                CanvasPoint { x: 180.0, y: 80.0 },
            ],
            fill: Some("warning".into()),
            stroke: Some("text_base".into()),
            stroke_width: Some(1.0),
        },
    ];

    let layers = partition_canvas_layers(&ops);
    assert_eq!(
        layers,
        vec![
            CanvasLayer::VectorBatch { start: 0, end: 3 },
            CanvasLayer::Text(3),
            CanvasLayer::Pixels(4),
            CanvasLayer::VectorBatch { start: 5, end: 8 },
        ]
    );

    let look = Look::fallback(true);
    let shape = build_vector_shape(220.0, 120.0, &ops[0..3], &look);
    assert!(!shape.is_empty());

    let node = ViewNode::Canvas {
        props: props_with_key("hist-canvas"),
        width: 220.0,
        height: 120.0,
        ops,
    };
    let rt = mount(node, true);
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    assert!(keys.iter().any(|k| k == "hist-canvas"));
    assert!(keys.iter().any(|k| k == "hist-canvas-txt-3"));
    assert!(keys.iter().any(|k| k == "hist-canvas-px-4"));
}

#[test]
fn image_viewport_code_block_and_layout_variants_mount_cleanly() {
    let rgba = [0x33, 0x99, 0xee, 0xff].repeat(16);
    let node = ViewNode::Scroll {
        props: props_with_key("main-scroll"),
        axis: ScrollAxis::Vertical,
        children: vec![
            ViewNode::SectionHeader {
                props: props_with_key("hdr"),
                title: "PREVIEW".into(),
                subtitle: Some("Interactive sample".into()),
            },
            ViewNode::Row {
                props: NodeProps::default(),
                children: vec![
                    ViewNode::Badge {
                        props: props_with_key("bdg"),
                        label: "Active".into(),
                        tone: BadgeTone::Success,
                        icon: Some("puzzle".into()),
                    },
                    ViewNode::Icon {
                        props: props_with_key("ico"),
                        source: IconSource::Named("copy".into()),
                        size: Some(16.0),
                        color: Some("accent".into()),
                    },
                    ViewNode::Spacer {
                        props: NodeProps::default(),
                        flex: 1.0,
                    },
                ],
            },
            ViewNode::Separator {
                props: NodeProps::default(),
                vertical: false,
            },
            ViewNode::Progress {
                props: props_with_key("prog"),
                value: 0.65,
                indeterminate: false,
                label: Some("Indexing".into()),
            },
            ViewNode::ImageViewport {
                props: NodeProps {
                    style: NodeStyle {
                        height: Some(160.0),
                        ..NodeStyle::default()
                    },
                    events: ActionBinding {
                        key: Some("vp-page".into()),
                        ..ActionBinding::default()
                    },
                },
                source: ImageSource::Rgba {
                    width: 4,
                    height: 4,
                    bytes: rgba,
                },
                fit: ImageFit::Contain,
                caption: Some("Page 1".into()),
                checkerboard: true,
            },
            ViewNode::CodeBlock {
                props: props_with_key("cb-sql"),
                code: "SELECT id, name\nFROM items;".into(),
                language: Some("sql".into()),
                line_numbers: true,
                wrap: true,
            },
        ],
    };

    let mut rt = mount(node, false);
    assert!(rt.state.state.pixels_cache.contains_key("vp-page"));
    assert!(rt.state.state.viewports.contains_key("vp-page"));

    let elements = rt.elements();
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("vp-page-picture"))
    );
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("cb-sql-gutter"))
    );
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("cb-sql-code"))
    );
    assert!(elements.iter().any(|e| e.role == "progressbar"));

    rt.state.state.reset();
    assert!(rt.state.state.pixels_cache.is_empty());
    assert!(rt.state.state.viewports.is_empty());
}
