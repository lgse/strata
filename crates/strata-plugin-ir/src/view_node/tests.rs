// SPDX-License-Identifier: MIT

use super::{
    ActionBinding, ActionRef, Align, BadgeTone, ButtonVariant, CanvasOp, CanvasPoint, ChoiceOption,
    EdgeInsets, FontWeight, IconSource, ImageFit, ImageSource, Justify, NodeProps, NodeStyle,
    ScrollAxis, SliderTick, TextAlign, ViewNode,
};

#[test]
fn view_node_tree_and_canvas_ops_roundtrip_json() {
    let tree = ViewNode::Col {
        props: NodeProps {
            style: NodeStyle {
                flex: Some(1.0),
                padding: Some(EdgeInsets::symmetric(8.0, 12.0)),
                align: Some(Align::Stretch),
                justify: Some(Justify::SpaceBetween),
                bg: Some("surface".into()),
                font_weight: Some(FontWeight::Medium),
                ..NodeStyle::default()
            },
            events: ActionBinding {
                key: Some("root".into()),
                on_press: Some(ActionRef::with_payload(
                    "select",
                    serde_json::json!({ "row": 2 }),
                )),
                ..ActionBinding::default()
            },
        },
        children: vec![
            ViewNode::SectionHeader {
                props: NodeProps::default(),
                title: "Header".into(),
                subtitle: Some("Details".into()),
            },
            ViewNode::Row {
                props: NodeProps::default(),
                children: vec![
                    ViewNode::Badge {
                        props: NodeProps::default(),
                        label: "Valid".into(),
                        tone: BadgeTone::Success,
                        icon: Some("check".into()),
                    },
                    ViewNode::Spacer {
                        props: NodeProps::default(),
                        flex: 1.0,
                    },
                    ViewNode::Button {
                        props: NodeProps::default(),
                        label: Some("Copy".into()),
                        icon: Some("copy".into()),
                        variant: ButtonVariant::Primary,
                        disabled: false,
                        active: false,
                    },
                ],
            },
            ViewNode::ImageViewport {
                props: NodeProps::default(),
                source: ImageSource::Rgba {
                    width: 2,
                    height: 1,
                    bytes: vec![255, 0, 0, 255, 0, 255, 0, 255],
                },
                fit: ImageFit::ScaleDown,
                caption: Some("Specimen".into()),
                checkerboard: true,
            },
            ViewNode::CodeBlock {
                props: NodeProps::default(),
                code: "SELECT * FROM items;".into(),
                language: Some("sql".into()),
                line_numbers: true,
                wrap: false,
            },
            ViewNode::Canvas {
                props: NodeProps::default(),
                width: 120.0,
                height: 60.0,
                ops: vec![
                    CanvasOp::Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 120.0,
                        height: 60.0,
                        fill: Some("#112233".into()),
                        stroke: None,
                        stroke_width: None,
                        radius: Some(4.0),
                    },
                    CanvasOp::Circle {
                        cx: 30.0,
                        cy: 30.0,
                        radius: 10.0,
                        fill: Some("accent".into()),
                        stroke: None,
                        stroke_width: None,
                    },
                    CanvasOp::Arc {
                        cx: 60.0,
                        cy: 30.0,
                        radius: 12.0,
                        start_angle: 0.0,
                        end_angle: std::f32::consts::PI,
                        fill: None,
                        stroke: Some("text_base".into()),
                        stroke_width: Some(2.0),
                    },
                    CanvasOp::Line {
                        x1: 0.0,
                        y1: 0.0,
                        x2: 120.0,
                        y2: 60.0,
                        stroke: "border".into(),
                        stroke_width: Some(1.0),
                    },
                    CanvasOp::Polyline {
                        points: vec![
                            CanvasPoint { x: 0.0, y: 10.0 },
                            CanvasPoint { x: 20.0, y: 30.0 },
                        ],
                        stroke: "accent".into(),
                        stroke_width: Some(1.5),
                        closed: false,
                    },
                    CanvasOp::Polygon {
                        points: vec![
                            CanvasPoint { x: 0.0, y: 0.0 },
                            CanvasPoint { x: 10.0, y: 0.0 },
                            CanvasPoint { x: 5.0, y: 10.0 },
                        ],
                        fill: Some("success".into()),
                        stroke: None,
                        stroke_width: None,
                    },
                    CanvasOp::Text {
                        x: 4.0,
                        y: 12.0,
                        text: "Entropy".into(),
                        color: Some("text_muted".into()),
                        font_size: Some(11.0),
                        font_family: None,
                        align: TextAlign::Left,
                    },
                    CanvasOp::Pixels {
                        x: 80.0,
                        y: 10.0,
                        width: 1,
                        height: 1,
                        draw_width: Some(8.0),
                        draw_height: Some(8.0),
                        rgba: vec![0, 0, 255, 255],
                    },
                ],
            },
            ViewNode::Scroll {
                props: NodeProps::default(),
                axis: ScrollAxis::Vertical,
                children: vec![
                    ViewNode::InfoRow {
                        props: NodeProps::default(),
                        label: "SHA-256".into(),
                        value: "deadbeef".into(),
                        monospace: true,
                        copyable: true,
                    },
                    ViewNode::Icon {
                        props: NodeProps::default(),
                        source: IconSource::Named("file-code".into()),
                        size: Some(16.0),
                        color: Some("accent".into()),
                    },
                    ViewNode::Slider {
                        props: NodeProps::default(),
                        value: 100.0,
                        min: 50.0,
                        max: 300.0,
                        step: Some(25.0),
                        unit: Some("%".into()),
                        ticks: vec![SliderTick {
                            value: 100.0,
                            label: Some("100%".into()),
                        }],
                        disabled: false,
                        on_change: Some(ActionRef::new("zoom")),
                    },
                    ViewNode::Dropdown {
                        props: NodeProps::default(),
                        value: "users".into(),
                        options: vec![ChoiceOption {
                            value: "users".into(),
                            label: "users".into(),
                            icon: None,
                            disabled: false,
                        }],
                        placeholder: Some("Table".into()),
                        disabled: false,
                        on_change: Some(ActionRef::new("select_table")),
                    },
                ],
            },
        ],
    };

    let serialized = serde_json::to_string(&tree).expect("serialize ViewNode");
    let deserialized: ViewNode = serde_json::from_str(&serialized).expect("deserialize ViewNode");
    assert_eq!(deserialized, tree);
}
