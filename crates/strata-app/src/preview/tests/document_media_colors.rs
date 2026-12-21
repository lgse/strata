// SPDX-License-Identifier: MIT

use rune::Pixels;
use strata_components::{
    code_view::{
        CodeState,
        highlight::{Highlighter, Theme},
    },
    document_view::MediaState,
    preview_drawer::DocumentView,
};
use strata_fs::services::{DocumentLayout, DocumentMedia, DocumentUnit, DocumentUnitKind};
use strata_kit::{
    look::Look,
    theme::{Library, Rgba8},
};

use super::{
    super::{
        document::{
            DiagramPalette, DocumentSpec, RenderedDocument, diagram_palette, tint_diagram_rgba,
        },
        viewer::{RenderedBody, Viewer},
    },
    provider::switch_theme,
};
use crate::{
    App,
    slots::{Inbox, Later},
};

fn theme_look(id: &str) -> Look {
    Library::new(Vec::new()).resolve(Some(id)).look()
}
fn sample_rgba() -> Vec<u8> {
    vec![
        0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 96, 220, 40, 30, 255,
    ]
}
fn px(rgba: &[u8], i: usize) -> [u8; 4] {
    rgba[i * 4..i * 4 + 4].try_into().unwrap()
}
fn rgb(c: Rgba8, a: u8) -> [u8; 4] {
    [c.r, c.g, c.b, a]
}
fn ready_px(doc: &RenderedDocument, u: usize) -> &Pixels {
    match doc.state.media(u) {
        MediaState::Ready(p) => p,
        other => panic!("unit {u}: {other:?}"),
    }
}

fn mixed_doc(
    look: &Look,
    later: Later<App>,
) -> (RenderedDocument, Vec<super::super::document::MediaTask>) {
    let unit = |source, alt: &str| DocumentUnit {
        kind: DocumentUnitKind::Media {
            source,
            list_depth: None,
        },
        text: alt.to_owned(),
        copy_text: String::new(),
        spans: Vec::new(),
        wrap: true,
        first: true,
        last: true,
    };
    RenderedDocument::new_without_pump(DocumentSpec {
        layout: DocumentLayout {
            units: vec![
                unit(
                    DocumentMedia::Math {
                        source: "E = mc^2".into(),
                        display: true,
                    },
                    "E = mc^2",
                ),
                unit(
                    DocumentMedia::Mermaid("flowchart LR\nA --> B".into()),
                    "Mermaid",
                ),
                unit(DocumentMedia::Image("photo.png".into()), "Photo"),
            ],
        },
        warnings: Vec::new(),
        wrap: Some(true),
        source_available: true,
        document_path: None,
        blocks: Highlighter::new(Theme::new(look.syntax, look.syntax_extra.preprocessor)).blocks(),
        later,
        image_cache: None,
        palette: diagram_palette(look),
    })
}

fn assert_tinted(doc: &RenderedDocument, p: DiagramPalette, sample: &[u8]) {
    assert!(!doc.has_active_media_tasks());
    for u in 0..2 {
        let r = ready_px(doc, u).rgba();
        assert_eq!(
            (px(&r, 0), px(&r, 1), px(&r, 2)[3], px(&r, 3)),
            (rgb(p.text, 255), rgb(p.surface, 255), 0, rgb(p.text, 96))
        );
    }
    assert_eq!(ready_px(doc, 2).rgba(), sample);
}

#[test]
fn diagram_luminance_remap_and_document_sync_tint_diagrams_only() {
    let (dark_look, light_look) = (
        theme_look("catppuccin-mocha"),
        theme_look("catppuccin-latte"),
    );
    let (dark, light) = (diagram_palette(&dark_look), diagram_palette(&light_look));
    let out = tint_diagram_rgba(&[0, 255, 0, 255], dark);
    let ch = |t: u8, s: u8| {
        (f32::from(t) + 0.7152 * (f32::from(s) - f32::from(t)))
            .clamp(0.0, 255.0)
            .round() as u8
    };
    assert_eq!(
        px(&out, 0),
        [
            ch(dark.text.r, dark.surface.r),
            ch(dark.text.g, dark.surface.g),
            ch(dark.text.b, dark.surface.b),
            255
        ]
    );
    assert!(dark != light);

    let (mut doc, tasks) = mixed_doc(&dark_look, Inbox::new().later());
    let sample = sample_rgba();
    let id = doc.id();
    for t in &tasks {
        assert!(doc.on_media_ready(id, t, Ok((5, 1, sample.clone())), &dark_look));
    }
    let dark_sigs: Vec<_> = (0..3).map(|u| ready_px(&doc, u).signature()).collect();
    assert_tinted(&doc, dark, &sample);

    assert!(doc.sync_theme(&light_look) && !doc.sync_theme(&light_look));
    assert_tinted(&doc, light, &sample);
    for (u, &(oid, ogen)) in dark_sigs.iter().enumerate().take(2) {
        let sig = ready_px(&doc, u).signature();
        assert!(sig.0 == oid && sig.1 > ogen);
    }
    assert_eq!(ready_px(&doc, 2).signature(), dark_sigs[2]);
}

hosted_test!(
    live_theme_switch_in_app_updates_open_document_media_without_sandbox,
    |h| {
        let sample = sample_rgba();
        switch_theme(&mut h, "catppuccin-mocha");
        let dark = diagram_palette(&h.app().look);
        let s = sample.clone();
        h.runtime().update(move |a, _| {
            let (doc, tasks) = mixed_doc(&a.look, a.preview.loader.later.clone());
            let id = doc.id();
            a.preview.viewer = Viewer::document(
                DocumentView::Rendered,
                Some(RenderedBody::Document(Box::new(doc))),
                CodeState::new("# source"),
                false,
            );
            for t in &tasks {
                assert!(
                    a.preview
                        .viewer
                        .on_media_ready(id, t, Ok((5, 1, s.clone())), &a.look)
                );
            }
        });
        while h.turn() {}

        let check = |a: &App, exp| {
            let Viewer::Document(v) = &a.preview.viewer else {
                panic!("Document")
            };
            assert_tinted(v.rendered_document_for_test().unwrap(), exp, &sample);
        };
        check(h.app(), dark);
        switch_theme(&mut h, "catppuccin-latte");
        check(h.app(), diagram_palette(&h.app().look));
        h.runtime()
            .update(|a, _| assert!(a.preview.viewer.show_view(DocumentView::Source)));
        while h.turn() {}
        switch_theme(&mut h, "catppuccin-mocha");
        h.runtime()
            .update(|a, _| assert!(a.preview.viewer.show_view(DocumentView::Rendered)));
        while h.turn() {}
        check(h.app(), dark);
    }
);
