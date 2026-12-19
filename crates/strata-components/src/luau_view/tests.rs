// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::{Cx, El, Env, ImageCache, Key, KeyEvent, Mods, Runtime, TextEdit, col, text_input};
use serde_json::json;
use strata_kit::look::Look;
use strata_kit::theme::Rgba8;
use strata_plugin_ir::{
    ActionBinding, ActionRef, BadgeTone, ButtonVariant, CanvasOp, CanvasPoint, ChoiceOption,
    EdgeInsets, IconSource, ImageFit, ImageSource, NodeProps, NodeStyle, ScrollAxis, SliderTick,
    TextAlign, ViewNode,
};

use super::canvas::{CanvasLayer, build_vector_shape, partition_canvas_layers};
use super::state::validate_encoded_image;
use super::style::{resolve_color, resolve_named_icon};
use super::{LuauView, LuauViewIntent, LuauViewState};

struct Host {
    node: ViewNode,
    state: LuauViewState,
    intents: Vec<LuauViewIntent>,
    look: Look,
    last_has_focused_input: bool,
    left_to_host: Vec<Key>,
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
        left_to_host: Vec::new(),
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

    let literal = |token: &str| resolve_color(token, &dark).map(Rgba8::from_color);
    let translucent = |r, g, b, a| Some(Rgba8 { r, g, b, a });
    assert_eq!(literal("#ff880080"), translucent(0xff, 0x88, 0x00, 0x80));
    assert_eq!(literal("#808080"), Some(Rgba8::rgb(0x80, 0x80, 0x80)));
    assert_eq!(literal("#f80"), Some(Rgba8::rgb(0xff, 0x88, 0x00)));
    assert_eq!(
        literal("rgba(10, 20, 30, 0.5)"),
        translucent(10, 20, 30, 128)
    );
    for unknown in ["not_a_token", "red", "#a\u{e9}123", "#12345", "rgb(1, 2)"] {
        assert_eq!(literal(unknown), None, "{unknown}");
    }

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
fn key_node_hears_every_key_and_leaves_navigation_and_shortcuts_to_the_host() {
    let keyed = ViewNode::Col {
        props: NodeProps {
            style: NodeStyle::default(),
            events: ActionBinding {
                key: Some("keys".into()),
                on_key: Some(ActionRef::new("nav")),
                ..ActionBinding::default()
            },
        },
        children: vec![ViewNode::Text {
            props: NodeProps::default(),
            text: "Rows".into(),
            align: TextAlign::Left,
            selectable: false,
        }],
    };
    let next_stop = ViewNode::Button {
        props: props_with_key("next-stop"),
        label: Some("Next".into()),
        icon: None,
        variant: ButtonVariant::Default,
        disabled: false,
        active: false,
    };
    let mut rt = mount(
        ViewNode::Col {
            props: NodeProps::default(),
            children: vec![keyed, next_stop],
        },
        true,
    );
    rt.on_key = Some(|h, ev, _tx| {
        h.left_to_host.push(ev.key.clone());
        false
    });
    click_key(&mut rt, "keys");

    let ctrl = Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    };
    let while_focused = [
        (Key::Down, Mods::default()),
        (Key::Text("j".into()), Mods::default()),
        (Key::Escape, Mods::default()),
        (Key::Command('w'), ctrl),
        (Key::Function(2), Mods::default()),
        (Key::Tab, Mods::default()),
    ];
    let after_tab = (Key::Down, Mods::default());
    for (key, mods) in while_focused.iter().cloned().chain([after_tab]) {
        rt.key(KeyEvent { key, mods });
        step(&mut rt);
    }

    let heard = rt
        .state
        .intents
        .iter()
        .filter(|intent| matches!(intent, LuauViewIntent::KeyPressed(_)))
        .count();
    assert_eq!(heard, while_focused.len(), "Tab moved focus off the node");
    assert_eq!(
        rt.state.left_to_host,
        [Key::Escape, Key::Command('w'), Key::Function(2), Key::Down]
    );
}

#[test]
fn text_and_number_fields_leave_the_data_device_to_the_drop_shim() {
    let node = ViewNode::Col {
        props: NodeProps::default(),
        children: vec![
            ViewNode::TextField {
                props: props_with_key("tf-drag"),
                value: "name".into(),
                placeholder: None,
                multiline: false,
                secret: false,
                disabled: false,
                on_change: None,
                on_submit: None,
            },
            ViewNode::NumberField {
                props: props_with_key("nf-drag"),
                value: 10.0,
                min: None,
                max: None,
                step: None,
                unit: None,
                disabled: false,
                on_change: None,
            },
        ],
    };
    let mut rt = mount(node, true);
    // As a windowed host: no field counts as a drag source without it.
    rt.set_os_drag(true);
    step(&mut rt);

    assert!(!rt.core().has_drop_targets() && !rt.core().has_drag_out());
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
            .all(|e| e.key.as_deref() != Some("vp-page-dimensions")),
        "the plugin lays out its own captions; the decoded size is not drawn under the picture"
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

#[test]
fn sync_prunes_stale_state_and_reconciles_ranges() {
    let cache = Arc::new(ImageCache::new(Arc::new(|| {})));
    let rgba = [0x11, 0x22, 0x33, 0xff].repeat(4);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#000"/></svg>"##;
    let initial = ViewNode::Scroll {
        props: props_with_key("scr-1"),
        axis: ScrollAxis::Both,
        children: vec![
            ViewNode::TextField {
                props: props_with_key("tf-old"),
                value: "hello".into(),
                placeholder: None,
                multiline: false,
                secret: false,
                disabled: false,
                on_change: None,
                on_submit: None,
            },
            ViewNode::NumberField {
                props: props_with_key("nf-keep"),
                value: 4.0,
                min: Some(0.0),
                max: Some(10.0),
                step: Some(1.0),
                unit: Some("px".into()),
                disabled: false,
                on_change: None,
            },
            ViewNode::Slider {
                props: props_with_key("sl-keep"),
                value: 50.0,
                min: 0.0,
                max: 100.0,
                step: Some(10.0),
                unit: None,
                ticks: Vec::new(),
                disabled: false,
                on_change: None,
            },
            ViewNode::Dropdown {
                props: props_with_key("dd-old"),
                value: "a".into(),
                options: vec![ChoiceOption {
                    value: "a".into(),
                    label: "A".into(),
                    icon: None,
                    disabled: false,
                }],
                placeholder: None,
                disabled: false,
                on_change: None,
            },
            ViewNode::ImageViewport {
                props: props_with_key("vp-old"),
                source: ImageSource::Rgba {
                    width: 2,
                    height: 2,
                    bytes: rgba,
                },
                fit: ImageFit::Contain,
                caption: None,
                checkerboard: false,
            },
            ViewNode::Icon {
                props: props_with_key("svg-old"),
                source: IconSource::Svg(svg.into()),
                size: Some(16.0),
                color: None,
            },
        ],
    };

    let mut st = LuauViewState::new();
    st.sync(&initial, "root", Some(&cache), None);
    st.open_dropdown = Some("dd-old".into());
    st.focused_input = Some("tf-old-input".into());
    assert!(st.text_edits.contains_key("tf-old"));
    assert!(st.scroll_bars.contains_key("scr-1-v"));
    assert!(st.scroll_bars.contains_key("scr-1-h"));
    assert!(st.viewports.contains_key("vp-old"));
    assert!(st.pixels_cache.contains_key("vp-old"));
    assert!(st.svg_icons.contains_key("svg-old"));

    let updated = ViewNode::Col {
        props: NodeProps::default(),
        children: vec![
            ViewNode::NumberField {
                props: props_with_key("nf-keep"),
                value: 25.0,
                min: Some(5.0),
                max: Some(50.0),
                step: Some(5.0),
                unit: Some("pt".into()),
                disabled: false,
                on_change: None,
            },
            ViewNode::Slider {
                props: props_with_key("sl-keep"),
                value: 120.0,
                min: 10.0,
                max: 200.0,
                step: Some(20.0),
                unit: None,
                ticks: Vec::new(),
                disabled: false,
                on_change: None,
            },
        ],
    };
    st.sync(&updated, "root", Some(&cache), None);

    assert!(st.text_edits.is_empty());
    assert!(st.scroll_bars.is_empty());
    assert!(st.viewports.is_empty());
    assert!(st.pixels_cache.is_empty());
    assert!(st.svg_icons.is_empty());
    assert_eq!(st.open_dropdown, None);
    assert_eq!(st.focused_input, None);

    let nf = st
        .number_fields
        .get("nf-keep")
        .expect("retained number field");
    assert_eq!(
        (nf.range().min(), nf.range().max(), nf.unit()),
        (5.0, 50.0, "pt")
    );
    assert_eq!(nf.value(), 25.0);

    let sl = st.sliders.get("sl-keep").expect("retained slider");
    assert_eq!((sl.range().min(), sl.range().max()), (10.0, 200.0));
    assert_eq!(sl.value(), 120.0);
}

#[test]
fn has_focused_text_input_ignores_external_inputs() {
    struct DualHost {
        external: TextEdit,
        node: ViewNode,
        state: LuauViewState,
        look: Look,
        plugin_focused: bool,
        focused_key: Option<String>,
    }
    fn dual_view(h: &DualHost, cx: &mut Cx<DualHost>) -> El {
        col()
            .w_full()
            .h_full()
            .child(
                text_input(&h.external, h.look.kit.ty.ui)
                    .single_line()
                    .key("external-search")
                    .label("External search")
                    .w(200.0)
                    .h(32.0)
                    .on_edit(|h: &mut DualHost| &mut h.external),
            )
            .child(
                col().w_full().grow(1.0).child(
                    LuauView::new(
                        &h.node,
                        |h: &DualHost| &h.state,
                        |h: &mut DualHost| &mut h.state,
                    )
                    .key("panel")
                    .build(h, &h.look, cx),
                ),
            )
    }

    let node = ViewNode::Col {
        props: NodeProps::default(),
        children: vec![ViewNode::TextField {
            props: props_with_key("owned-tf"),
            value: String::new(),
            placeholder: None,
            multiline: false,
            secret: false,
            disabled: false,
            on_change: None,
            on_submit: None,
        }],
    };
    let mut state = LuauViewState::new();
    state.sync(&node, "panel", None, None);
    let host = DualHost {
        external: TextEdit::new(""),
        node,
        state,
        look: Look::fallback(true),
        plugin_focused: false,
        focused_key: None,
    };
    let mut rt = Runtime::new(host, dual_view, (400.0, 300.0), Env::new(true, 1.0));
    rt.on_key = Some(|h, _ev, tx| {
        h.focused_key = tx.focused().map(str::to_owned);
        h.plugin_focused = h.state.has_focused_text_input(tx);
        false
    });
    rt.frame(0.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }

    let ext = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("external-search"))
        .expect("external input mounted");
    rt.pointer_down(ext.rect[0] + 10.0, ext.rect[1] + 10.0);
    rt.pointer_up(ext.rect[0] + 10.0, ext.rect[1] + 10.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.external.focused);
    rt.key(KeyEvent {
        key: Key::Function(5),
        mods: Mods::default(),
    });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.focused_key.as_deref(), Some("external-search"));
    assert!(!rt.state.plugin_focused);

    let owned = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("owned-tf-input"))
        .expect("owned input mounted");
    rt.pointer_down(owned.rect[0] + 10.0, owned.rect[1] + 10.0);
    rt.pointer_up(owned.rect[0] + 10.0, owned.rect[1] + 10.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    rt.key(KeyEvent {
        key: Key::Function(5),
        mods: Mods::default(),
    });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.focused_key.as_deref(), Some("owned-tf-input"));
    assert!(rt.state.plugin_focused);
}

#[test]
fn dropdown_floating_popover_dismisses_on_escape_and_outside_click() {
    let node = ViewNode::Col {
        props: NodeProps {
            style: NodeStyle {
                padding: Some(EdgeInsets::all(12.0)),
                ..NodeStyle::default()
            },
            events: ActionBinding::default(),
        },
        children: vec![ViewNode::Dropdown {
            props: props_with_key("dd-pop"),
            value: "one".into(),
            options: vec![
                ChoiceOption {
                    value: "one".into(),
                    label: "One".into(),
                    icon: None,
                    disabled: false,
                },
                ChoiceOption {
                    value: "two".into(),
                    label: "Two".into(),
                    icon: None,
                    disabled: false,
                },
            ],
            placeholder: None,
            disabled: false,
            on_change: Some(ActionRef::new("pick")),
        }],
    };
    let mut rt = mount(node, true);

    click_key(&mut rt, "dd-pop-trigger");
    assert_eq!(rt.state.state.open_dropdown.as_deref(), Some("dd-pop"));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("dd-pop-scrim"))
    );

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    step(&mut rt);
    assert_eq!(rt.state.state.open_dropdown, None);

    click_key(&mut rt, "dd-pop-trigger");
    assert_eq!(rt.state.state.open_dropdown.as_deref(), Some("dd-pop"));
    rt.pointer_down(600.0, 440.0);
    rt.pointer_up(600.0, 440.0);
    step(&mut rt);
    assert_eq!(rt.state.state.open_dropdown, None);
}

#[test]
fn number_field_blur_commits_typed_value_and_emits_on_change() {
    let node = ViewNode::Col {
        props: NodeProps {
            style: NodeStyle {
                padding: Some(EdgeInsets::all(12.0)),
                gap: Some(12.0),
                ..NodeStyle::default()
            },
            events: ActionBinding::default(),
        },
        children: vec![
            ViewNode::NumberField {
                props: props_with_key("nf-blur"),
                value: 10.0,
                min: Some(0.0),
                max: Some(100.0),
                step: Some(1.0),
                unit: None,
                disabled: false,
                on_change: Some(ActionRef::new("set_num")),
            },
            ViewNode::Button {
                props: props_with_key("btn-other"),
                label: Some("Blur target".into()),
                icon: None,
                variant: ButtonVariant::Default,
                disabled: false,
                active: false,
            },
        ],
    };
    let mut rt = mount(node, true);

    click_key(&mut rt, "nf-blur-input");
    rt.update(|h, _| {
        let nf = h
            .state
            .number_fields
            .get_mut("nf-blur")
            .expect("number field exists");
        nf.edit_mut().replace_text("42");
        nf.edited();
    });
    step(&mut rt);

    click_key(&mut rt, "btn-other");
    assert_eq!(
        rt.state.intents.last(),
        Some(&LuauViewIntent::Action {
            handler: "set_num".into(),
            payload: json!({ "value": 42.0 }),
        })
    );
}

#[test]
fn encoded_png_enforces_ihdr_limits_and_completes_async_decode_in_poll() {
    let mut bomb = Vec::from([137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13]);
    bomb.extend_from_slice(b"IHDR");
    bomb.extend_from_slice(&99_999u32.to_be_bytes());
    bomb.extend_from_slice(&99_999u32.to_be_bytes());
    assert!(!validate_encoded_image(&bomb));

    let cache = Arc::new(ImageCache::new(Arc::new(|| {})));
    let bomb_node = ViewNode::ImageViewport {
        props: props_with_key("vp-bomb"),
        source: ImageSource::PngBytes(bomb),
        fit: ImageFit::Contain,
        caption: None,
        checkerboard: false,
    };
    let mut st = LuauViewState::new();
    st.sync(&bomb_node, "root", Some(&cache), None);
    assert!(!st.image_handles.contains_key("vp-bomb"));
    assert!(!st.pixels_cache.contains_key("vp-bomb"));

    // Valid 1×1 white RGBA PNG (standard CRC-checked minimal PNG).
    let png_1x1: Vec<u8> = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8,
        0x0f, 0x04, 0x00, 0x09, 0xfb, 0x03, 0xfd, 0xfb, 0x5e, 0x6b, 0x2b, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    assert!(validate_encoded_image(&png_1x1));
    let good_node = ViewNode::ImageViewport {
        props: props_with_key("vp-png"),
        source: ImageSource::PngBytes(png_1x1),
        fit: ImageFit::Contain,
        caption: None,
        checkerboard: false,
    };
    st.sync(&good_node, "root", Some(&cache), None);
    let (_, handle) = st.image_handles.get("vp-png").expect("handle queued");
    assert_eq!(handle.wait(), Ok([1, 1]));

    let mut rt = mount(
        ViewNode::Col {
            props: NodeProps::default(),
            children: Vec::new(),
        },
        true,
    );
    rt.state.state = st;
    let mut polled = false;
    rt.update(|h, tx| polled = h.state.poll(tx));
    assert!(polled);
    assert_eq!(
        rt.state.state.pixels_cache.get("vp-png").map(|e| e.2),
        Some([1, 1])
    );
    assert_eq!(
        rt.state
            .state
            .viewports
            .get("vp-png")
            .and_then(|vp| vp.content()),
        Some([1.0, 1.0])
    );
}

#[test]
fn extreme_and_non_finite_numeric_inputs_render_without_panic() {
    let node = ViewNode::Col {
        props: NodeProps {
            style: NodeStyle {
                padding: Some(EdgeInsets {
                    top: f32::NAN,
                    right: f32::INFINITY,
                    bottom: -10.0,
                    left: 4.0,
                }),
                margin: Some(EdgeInsets {
                    top: f32::NEG_INFINITY,
                    right: f32::NAN,
                    bottom: 0.0,
                    left: 0.0,
                }),
                ..NodeStyle::default()
            },
            events: ActionBinding::default(),
        },
        children: vec![
            ViewNode::Slider {
                props: props_with_key("sl-wild"),
                value: f64::NAN,
                min: f64::NEG_INFINITY,
                max: f64::INFINITY,
                step: Some(0.0),
                unit: Some("%".into()),
                ticks: vec![SliderTick {
                    value: f64::NAN,
                    label: None,
                }],
                disabled: false,
                on_change: None,
            },
            ViewNode::NumberField {
                props: props_with_key("nf-wild"),
                value: f64::INFINITY,
                min: Some(1.0e300),
                max: Some(-1.0e300),
                step: Some(f64::NAN),
                unit: None,
                disabled: false,
                on_change: None,
            },
            ViewNode::Grid {
                props: props_with_key("grid-wild"),
                columns: u32::MAX,
                row_gap: Some(f32::NAN),
                col_gap: Some(f32::INFINITY),
                children: vec![ViewNode::Spacer {
                    props: NodeProps::default(),
                    flex: f32::NAN,
                }],
            },
            ViewNode::Canvas {
                props: props_with_key("cv-wild"),
                width: 120.0,
                height: 60.0,
                ops: vec![
                    CanvasOp::Arc {
                        cx: 30.0,
                        cy: 30.0,
                        radius: 20.0,
                        start_angle: -1.0e38,
                        end_angle: 1.0e38,
                        fill: Some("accent".into()),
                        stroke: Some("text_base".into()),
                        stroke_width: Some(f32::NAN),
                    },
                    CanvasOp::Text {
                        x: 10.0,
                        y: 10.0,
                        text: "Clamped".into(),
                        color: Some("text_base".into()),
                        font_size: Some(99999.0),
                        font_family: None,
                        align: TextAlign::Left,
                    },
                ],
            },
        ],
    };

    let rt = mount(node, true);
    let mounted: Vec<_> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    for key in ["sl-wild", "nf-wild", "grid-wild", "cv-wild"] {
        assert!(mounted.iter().any(|k| k == key), "{key}");
    }
}
