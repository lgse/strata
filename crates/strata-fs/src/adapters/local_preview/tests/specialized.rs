// SPDX-License-Identifier: MIT

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::{
    model::{Location, MetadataValue},
    services::{ModelEncoding, ModelMesh, ModelPalette, ModelView, PreviewRequestId},
};

#[test]
fn covers_models_gcode_routes_and_pdf_helper_dispatch_and_cache() {
    with_default_main_context(|provider, ctx| {
        let dir = tempfile::tempdir().expect("dir");

        // Cover previews dispatch via PreviewCover.
        let cbz = dir.path().join("s.cbz");
        fs::write(&cbz, b"f").expect("w");
        let mut req = preview_request(Location::local(&cbz), "s.cbz");
        req.entry.modified_unix_seconds = MetadataValue::Known(1);
        let ev = load_until_first_event(provider, ctx, req, |_, op, _, _, _| {
            assert_eq!(
                op,
                ParseOperation::PreviewCover(crate::sandbox::CoverFormat::Cbz)
            );
            Ok(parse_output(vec![1, 2, 3], 0, 0))
        });
        assert!(matches!(
            ev.as_slice(),
            [PreviewEvent::Ready(Preview {
                content: PreviewContent::Rasterized { .. },
                ..
            })]
        ));

        // 3D models cache strictly by (size, palette, view).
        let model = dir.path().join("s.3mf");
        fs::write(&model, b"m").expect("w");
        let calls = Arc::new(AtomicUsize::new(0));
        for (w, accent, view, expected) in [
            (200, 0xff0000, ModelView::FrontLeft, 1),
            (200, 0xff0000, ModelView::FrontLeft, 1),
            (200, 0x00ff00, ModelView::FrontLeft, 2),
            (300, 0x00ff00, ModelView::FrontLeft, 3),
            (200, 0xff0000, ModelView::FrontRight, 4),
        ] {
            let mut req = preview_request(Location::local(&model), "s.3mf");
            req.id = PreviewRequestId(expected as u64);
            req.entry.modified_unix_seconds = MetadataValue::Known(1);
            req.media_size = MediaPreviewSize::new(w, 200);
            req.model_palette = ModelPalette {
                accent,
                surface: 0x101010,
            };
            req.model_view = view;
            let c = calls.clone();
            let ev = load_until_first_event(provider, ctx, req, move |_, op, _, _, _| {
                assert!(
                    matches!(op, ParseOperation::PreviewModel(r) if r.format == ModelFormat::ThreeMf && r.view == view)
                );
                c.fetch_add(1, Ordering::SeqCst);
                Ok(crate::sandbox::ParseOutput {
                    model_mesh: Some(ModelMesh {
                        view,
                        encoding: ModelEncoding::ThreeMf,
                        triangles: 17,
                    }),
                    ..parse_output(vec![1], 0, 0)
                })
            });
            assert!(
                matches!(ev.as_slice(), [PreviewEvent::Ready(Preview { content: PreviewContent::Model { mesh: Some(m), .. }, .. })] if m.view == view)
            );
            assert_eq!(calls.load(Ordering::SeqCst), expected);
        }

        // G-code without thumbnail falls back to text for plain, fails for binary.
        for (name, bytes, is_text) in [
            ("p.gcode", b"; h\nG1 X0 ; MARKER\n".as_slice(), true),
            ("p.bgcode", b"; b\n\0MARKER\n", false),
        ] {
            let p = dir.path().join(name);
            fs::write(&p, bytes).expect("w");
            let mut req = preview_request(Location::local(&p), name);
            req.entry.modified_unix_seconds = MetadataValue::Known(1);
            let ev = load_until_first_event(provider, ctx, req, |_, _, _, _, _| {
                Err(crate::services::model_preview::NO_GCODE_THUMBNAIL.into())
            });
            if is_text {
                assert!(
                    matches!(ev.as_slice(), [PreviewEvent::Ready(Preview { content: PreviewContent::Text { content, .. }, .. })] if content.contains("MARKER"))
                );
            } else {
                assert!(
                    matches!(ev.as_slice(), [PreviewEvent::Failed { message, .. }] if message == crate::services::model_preview::NO_GCODE_THUMBNAIL)
                );
            }
        }

        // GPX route requests cache by palette.
        let gpx = dir.path().join("s.GPX");
        fs::write(&gpx, b"<gpx/>").expect("w");
        let rc = Arc::new(AtomicUsize::new(0));
        for (accent, exp) in [(0xff0000, 1), (0xff0000, 1), (0x00ff00, 2)] {
            let mut req = preview_request(Location::local(&gpx), "s.GPX");
            req.entry.modified_unix_seconds = MetadataValue::Known(1);
            req.model_palette = ModelPalette {
                accent,
                surface: 0x101010,
            };
            let c = rc.clone();
            let ev = load_until_first_event(provider, ctx, req, move |_, op, _, _, _| {
                assert!(
                    matches!(op, ParseOperation::PreviewRoute(r) if r.format == RouteFormat::Gpx)
                );
                c.fetch_add(1, Ordering::SeqCst);
                let png = resvg::tiny_skia::Pixmap::new(
                    crate::services::route_preview::ROUTE_WIDTH,
                    crate::services::route_preview::ROUTE_HEIGHT,
                )
                .expect("pixmap")
                .encode_png()
                .expect("png");
                let s = |pos, d, st| crate::services::route_preview::RouteSample {
                    position: pos,
                    distance_m: d,
                    elevation_y: None,
                    starts_segment: st,
                };
                let p = RoutePreview {
                    png,
                    profile: None,
                    distance_m: 1000.0,
                    duration_seconds: None,
                    elevation: None,
                    points: 2,
                    samples: vec![s([0.0, 0.0], 0.0, true), s([1.0, 1.0], 1000.0, false)],
                };
                Ok(parse_output(serde_json::to_vec(&p).expect("json"), 0, 0))
            });
            assert!(
                matches!(ev.as_slice(), [PreviewEvent::Ready(Preview { content: PreviewContent::Route { preview }, .. })] if preview.distance_m == 1000.0)
            );
            assert_eq!(rc.load(Ordering::SeqCst), exp);
        }
    });

    // PDF render budget + helper page rendering & selectable text layer.
    assert_eq!(
        pdf_render_size(MediaPreviewSize::new(2_000, 480)),
        PdfRenderSize::new(MediaPreviewSize::MAX_EDGE, 1_800)
    );
    let dir = tempfile::tempdir().expect("dir");
    let pdf = dir.path().join("doc.pdf");
    let surf = cairo::PdfSurface::new(612.0, 792.0, &pdf).expect("pdf");
    let c = cairo::Context::new(&surf).expect("c");
    c.set_font_size(24.0);
    c.move_to(72.0, 96.0);
    c.show_text("selectable helper text").expect("t");
    c.show_page().expect("p1");
    c.show_page().expect("p2");
    drop(c);
    surf.finish();
    let out_png = dir.path().join("result.png");
    crate::sandbox_helper::run(&[
        "preview-pdf".into(),
        pdf.to_string_lossy().into_owned(),
        out_png.to_string_lossy().into_owned(),
        "0:640x800".into(),
        "software".into(),
    ])
    .expect("pdf");
    assert!(
        fs::read(&out_png)
            .expect("png")
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("result.meta")).expect("meta"),
        "0 2"
    );
    let layer: crate::services::PdfTextLayer =
        serde_json::from_slice(&fs::read(dir.path().join("result.text")).expect("t")).expect("j");
    assert!(
        layer.text.trim_end_matches('\n') == "selectable helper text"
            && layer.glyphs.len() == layer.text.chars().count()
    );
}
