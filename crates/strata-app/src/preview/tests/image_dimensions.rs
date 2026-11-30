// SPDX-License-Identifier: MIT

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use rune::Tx;
use strata_core::model::Location;
use strata_fs::services::{Preview, PreviewContent, PreviewRequestId};
use strata_preview::sandbox_helper;

use super::{MODULE, disable_auto_preview, focus_view, select};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, hosted},
};

fn write_png(path: &std::path::Path, width: u32, height: u32) {
    let image = RgbaImage::from_pixel(width, height, Rgba([64, 140, 220, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encode png");
    std::fs::write(path, bytes).expect("write png");
}

fn render_preview_image(path: &std::path::Path) -> (Vec<u8>, Option<(u32, u32)>) {
    let out_dir = tempfile::tempdir().expect("preview helper output directory");
    let output = out_dir.path().join("result.png");
    let args = [
        "preview-image".to_owned(),
        path.to_string_lossy().into_owned(),
        output.to_string_lossy().into_owned(),
        "0".to_owned(),
        "software".to_owned(),
    ];
    sandbox_helper::run(&args).expect("run preview-image helper");
    let png = std::fs::read(&output).expect("read rendered png");
    let source_size = std::fs::read_to_string(out_dir.path().join("result.meta"))
        .ok()
        .and_then(|text| {
            let mut parts = text
                .split_whitespace()
                .filter_map(|p| p.parse::<u32>().ok());
            Some((parts.next()?, parts.next()?))
        });
    (png, source_size)
}

fn caption_dimensions(host: &mut Offscreen) -> Option<String> {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some("preview-image-dimensions"))
        .and_then(|el| el.text)
}

fn picture_description(host: &mut Offscreen) -> Option<String> {
    host.runtime()
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == rune::accesskit::Role::Image
                && node.author_id() == Some("preview-image-picture")
        })
        .and_then(|(_, node)| node.description().map(str::to_owned))
}

fn show_rasterized(
    host: &mut Offscreen,
    path: &std::path::Path,
    content_type: &str,
    png: Vec<u8>,
    source_size: Option<(u32, u32)>,
) {
    select(host, &Location::local(path));
    focus_view(host);
    let content_type = content_type.to_owned();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        let (_, _, entry) = app.browser.focused_item().expect("selected preview entry");
        app.preview.current = Some(entry.clone());
        app.preview.current_depth = Some(0);
        app.preview.enabled = true;
        app.preview.drawer.open(&app.look, tx);
        super::super::load::render_ready(
            app,
            Preview {
                request_id: PreviewRequestId(1),
                entry,
                content_type,
                content: PreviewContent::Rasterized { png, source_size },
            },
            tx,
        );
    });
    while host.turn() {}
}

#[test]
fn preview_drawer_reports_source_dimensions_for_downscaled_small_and_fallback_images() {
    hosted(
        MODULE,
        "image_dimensions::preview_drawer_reports_source_dimensions_for_downscaled_small_and_fallback_images",
        |mut host| {
            let folder = fixture();
            let wide_path = folder.path().join("wide_pano.png");
            let tall_path = folder.path().join("tall_strip.png");
            let small_path = folder.path().join("small.png");
            let svg_path = folder.path().join("badge.svg");

            write_png(&wide_path, 2400, 200);
            write_png(&tall_path, 200, 2400);
            write_png(&small_path, 120, 80);
            std::fs::write(
                &svg_path,
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80"/></svg>"#,
            )
            .expect("write badge.svg");

            host.app().open(Location::local(folder.path()));
            let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, counted));
            while host.turn() {}
            disable_auto_preview(&mut host);

            for (name, path, expected_png, expected_label) in [
                ("wide_pano.png", &wide_path, (800, 67), "2400 × 200"),
                ("tall_strip.png", &tall_path, (67, 800), "200 × 2400"),
                ("small.png", &small_path, (120, 80), "120 × 80"),
            ] {
                let (png, source_size) = render_preview_image(path);
                assert_eq!(
                    strata_preview::sandbox::png_dimensions(&png),
                    Some(expected_png),
                    "sandbox preview PNG size for {name}"
                );
                show_rasterized(&mut host, path, "image/png", png, source_size);
                assert_eq!(
                    caption_dimensions(&mut host).as_deref(),
                    Some(expected_label),
                    "preview caption for {name}"
                );
                assert_eq!(
                    picture_description(&mut host).as_deref(),
                    Some(expected_label),
                    "AccessKit description for {name}"
                );
            }

            // SVG / raster delivered without source_size falls back cleanly to decoded PNG size.
            let (svg_png, _) = render_preview_image(&svg_path);
            show_rasterized(&mut host, &svg_path, "image/svg+xml", svg_png, None);
            assert_eq!(
                caption_dimensions(&mut host).as_deref(),
                Some("120 × 80"),
                "preview caption fallback for badge.svg"
            );
            assert_eq!(
                picture_description(&mut host).as_deref(),
                Some("120 × 80"),
                "AccessKit description fallback for badge.svg"
            );
        },
    );
}
