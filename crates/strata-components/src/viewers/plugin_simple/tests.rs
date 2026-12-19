// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Pixels, Runtime, col};
use serde_json::json;
use strata_kit::look::Look;
use strata_plugin_ir::{
    ActionRef, BadgeTone, ButtonVariant, ImageFit, ImageSource, InfoEntry, PreviewBadge,
    SimpleAction, SimpleImage, SimplePreview,
};

use super::{PluginSimpleIntent, PluginSimpleLabels, PluginSimpleState, PluginSimpleView};

struct Host {
    preview: SimplePreview,
    state: PluginSimpleState,
    intents: Vec<PluginSimpleIntent>,
    look: Look,
}

fn view(h: &Host, cx: &mut Cx<Host>) -> El {
    col().w_full().h_full().child(
        PluginSimpleView::new(&h.preview, |h: &Host| &h.state, |h: &mut Host| &mut h.state)
            .key("simple")
            .labels(PluginSimpleLabels {
                copy_value: "Copy field".into(),
                image_alt: "Specimen".into(),
                ..PluginSimpleLabels::default()
            })
            .on_intent(|h, intent, _tx| h.intents.push(intent))
            .build(h, &h.look, cx),
    )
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
        .unwrap_or_else(|| panic!("missing element {key:?}"));
    let [x, y, w, h] = info.rect;
    rt.pointer_down(x + w * 0.5, y + h * 0.5);
    rt.pointer_up(x + w * 0.5, y + h * 0.5);
    step(rt);
}

fn sample_rgba_pixels(w: u32, h: u32) -> Pixels {
    let px = Pixels::new();
    let rgba = [0x66, 0xaa, 0xee, 0xcc].repeat((w * h) as usize);
    px.set(w, h, rgba);
    px
}

#[test]
fn image_and_metadata_mode_renders_viewport_and_emits_copy_and_action_intents() {
    let preview = SimplePreview {
        image: Some(SimpleImage {
            source: ImageSource::Rgba {
                width: 8,
                height: 8,
                bytes: vec![0xff; 8 * 8 * 4],
            },
            fit: ImageFit::Contain,
            zoomable: true,
            caption: Some("Specimen · 1024 × 512".into()),
        }),
        header_details: vec!["1024 × 512".into()],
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
                value: "5f3c9e7d1a08b462".into(),
                monospace: true,
                copyable: true,
            },
        ],
        notices: vec!["Preview rendered at half resolution".into()],
        actions: vec![SimpleAction {
            label: "Copy metadata".into(),
            icon: Some("copy".into()),
            action: ActionRef::with_payload("copy_meta", json!({ "format": "json" })),
            variant: ButtonVariant::Primary,
        }],
    };

    let mut state = PluginSimpleState::new();
    state.set_image(sample_rgba_pixels(8, 8), [8, 8], true);

    let host = Host {
        preview,
        state,
        intents: Vec::new(),
        look: Look::fallback(true),
    };
    let mut rt = Runtime::new(host, view, (520.0, 640.0), Env::new(true, 1.0));
    rt.frame(0.0);
    step(&mut rt);

    let elements = rt.elements();
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("simple-img-picture"))
    );
    assert!(
        elements
            .iter()
            .all(|e| e.key.as_deref() != Some("simple-img-dimensions")),
        "the plugin says what its picture shows; the decoded size is not drawn under it"
    );
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("simple-badge-0"))
    );
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("simple-notice-0"))
    );
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("simple-info-1-copy"))
    );
    assert!(
        elements
            .iter()
            .all(|e| e.key.as_deref() != Some("simple-info-0-copy"))
    );

    click_key(&mut rt, "simple-info-1-copy");
    assert_eq!(
        rt.state.intents.last(),
        Some(&PluginSimpleIntent::CopyValue("5f3c9e7d1a08b462".into()))
    );

    click_key(&mut rt, "simple-action-0");
    assert_eq!(
        rt.state.intents.last(),
        Some(&PluginSimpleIntent::Action {
            handler: "copy_meta".into(),
            payload: json!({ "format": "json" }),
        })
    );
}

#[test]
fn metadata_only_mode_renders_full_body_without_image_area() {
    let preview = SimplePreview {
        image: None,
        header_details: vec!["X.509 Certificate".into()],
        badges: vec![
            PreviewBadge {
                label: "Valid".into(),
                tone: BadgeTone::Success,
                icon: Some("success".into()),
            },
            PreviewBadge {
                label: "RSA-2048".into(),
                tone: BadgeTone::Muted,
                icon: None,
            },
        ],
        info: vec![
            InfoEntry {
                label: "SUBJECT".into(),
                value: "CN=example.com".into(),
                monospace: false,
                copyable: true,
            },
            InfoEntry {
                label: "FINGERPRINT".into(),
                value: "DE:AD:BE:EF".into(),
                monospace: true,
                copyable: true,
            },
        ],
        notices: Vec::new(),
        actions: vec![SimpleAction {
            label: "Export PEM".into(),
            icon: None,
            action: ActionRef::new("export_pem"),
            variant: ButtonVariant::Default,
        }],
    };

    let host = Host {
        preview,
        state: PluginSimpleState::new(),
        intents: Vec::new(),
        look: Look::fallback(false),
    };
    let mut rt = Runtime::new(host, view, (480.0, 520.0), Env::new(false, 1.0));
    rt.frame(0.0);
    step(&mut rt);

    let elements = rt.elements();
    assert!(
        elements
            .iter()
            .all(|e| e.key.as_deref() != Some("simple-image-area"))
    );
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("simple-meta"))
    );

    click_key(&mut rt, "simple-info-0-copy");
    assert_eq!(
        rt.state.intents.last(),
        Some(&PluginSimpleIntent::CopyValue("CN=example.com".into()))
    );

    click_key(&mut rt, "simple-action-0");
    assert_eq!(
        rt.state.intents.last(),
        Some(&PluginSimpleIntent::Action {
            handler: "export_pem".into(),
            payload: serde_json::Value::Null,
        })
    );
}
