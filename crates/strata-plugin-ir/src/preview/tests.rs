// SPDX-License-Identifier: MIT

use crate::view_node::{ActionRef, BadgeTone, ButtonVariant, ImageFit, ImageSource, ViewNode};

use super::{
    InfoEntry, PanelCtx, PanelPreview, PluginFindStatus, PluginKeyEvent, PluginPreviewOutput,
    PreviewBadge, PreviewCtx, PreviewFileInfo, PreviewViewportCtx, SimpleAction, SimpleImage,
    SimplePreview,
};

#[test]
fn preview_outputs_and_contexts_roundtrip_json() {
    let simple = PluginPreviewOutput::Simple(SimplePreview {
        image: Some(SimpleImage {
            source: ImageSource::PngBytes(vec![137, 80, 78, 71]),
            fit: ImageFit::Contain,
            zoomable: true,
            caption: Some("Specimen".into()),
        }),
        header_details: vec!["1024 × 1024".into(), "OpenType".into()],
        badges: vec![PreviewBadge {
            label: "v2.0".into(),
            tone: BadgeTone::Accent,
            icon: None,
        }],
        info: vec![InfoEntry {
            label: "FAMILY".into(),
            value: "JetBrains Mono".into(),
            monospace: false,
            copyable: true,
        }],
        notices: vec!["Half resolution".into()],
        actions: vec![SimpleAction {
            label: "Copy".into(),
            icon: Some("copy".into()),
            action: ActionRef::new("copy_meta"),
            variant: ButtonVariant::Default,
        }],
    });

    let encoded = serde_json::to_string(&simple).expect("serialize simple");
    let decoded: PluginPreviewOutput = serde_json::from_str(&encoded).expect("deserialize simple");
    assert_eq!(decoded, simple);

    let panel = PluginPreviewOutput::Panel(Box::new(PanelPreview {
        node: ViewNode::Text {
            props: Default::default(),
            text: "Hello".into(),
            align: Default::default(),
            selectable: true,
        },
        header_details: vec!["10 pages".into()],
        searchable: true,
        wrap: Some(true),
        busy: None,
        captures_left_key: true,
    }));

    let panel_json = serde_json::to_string(&panel).expect("serialize panel");
    let panel_decoded: PluginPreviewOutput =
        serde_json::from_str(&panel_json).expect("deserialize panel");
    assert_eq!(panel_decoded, panel);

    let ctx = PreviewCtx {
        file: PreviewFileInfo {
            path: "/tmp/demo.ttf".into(),
            name: "demo.ttf".into(),
            stem: "demo".into(),
            extension: Some("ttf".into()),
            mime: "font/ttf".into(),
            size: 4096,
            modified_unix: Some(1_700_000_000),
            is_symlink: false,
        },
        config: serde_json::Map::from_iter([("font_size".into(), serde_json::json!(24))]),
        viewport: PreviewViewportCtx::default(),
    };
    let ctx_json = serde_json::to_string(&ctx).expect("serialize ctx");
    let ctx_decoded: PreviewCtx = serde_json::from_str(&ctx_json).expect("deserialize ctx");
    assert_eq!(ctx_decoded, ctx);

    let panel_ctx = PanelCtx {
        viewport: PreviewViewportCtx::default(),
        config: ctx.config,
        find_query: Some("hello".into()),
        wrap: true,
    };
    let pctx_decoded: PanelCtx =
        serde_json::from_str(&serde_json::to_string(&panel_ctx).expect("ser")).expect("de");
    assert_eq!(pctx_decoded, panel_ctx);

    let find = PluginFindStatus {
        current: Some(2),
        total: 5,
    };
    let find_decoded: PluginFindStatus =
        serde_json::from_str(&serde_json::to_string(&find).expect("ser")).expect("de");
    assert_eq!(find_decoded, find);

    let key = PluginKeyEvent {
        key: "PageDown".into(),
        ctrl: true,
        alt: false,
        shift: false,
        super_key: false,
    };
    let key_decoded: PluginKeyEvent =
        serde_json::from_str(&serde_json::to_string(&key).expect("ser")).expect("de");
    assert_eq!(key_decoded, key);
}
