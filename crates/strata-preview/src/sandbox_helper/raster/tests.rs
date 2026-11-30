// SPDX-License-Identifier: MIT

use std::io::Cursor;

use image::{
    ExtendedColorType, ImageEncoder as _, ImageFormat, RgbImage, codecs::webp::WebPEncoder,
};

use super::{image_dimensions, read_png_dimensions, read_webp_dimensions, render_webp};
use crate::{
    sandbox::{browser::wire::Operation, metadata::MediaMetadata},
    sandbox_helper::{browser_render, run},
};

fn exif_orientation_chunk(orientation: u8) -> Vec<u8> {
    let mut exif = [
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ];
    exif[18] = orientation;
    exif.to_vec()
}

fn encode_webp(width: u32, height: u32, exif: Option<Vec<u8>>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = WebPEncoder::new_lossless(&mut bytes);
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif).expect("set EXIF metadata");
    }
    encoder
        .write_image(
            &vec![0x7f; (width * height * 3) as usize],
            width,
            height,
            ExtendedColorType::Rgb8,
        )
        .expect("encode lossless WebP");
    bytes
}

#[test]
fn webp_dimensions_match_oriented_render_across_all_exif_orientations() {
    let directory = tempfile::tempdir().expect("webp fixtures");
    let cases = [
        (1, (60, 40)),
        (2, (60, 40)),
        (3, (60, 40)),
        (4, (60, 40)),
        (5, (40, 60)),
        (6, (40, 60)),
        (7, (40, 60)),
        (8, (40, 60)),
    ];

    for (orientation, expected) in cases {
        let bytes = encode_webp(60, 40, Some(exif_orientation_chunk(orientation)));
        assert_eq!(
            read_webp_dimensions(Cursor::new(&bytes)),
            Some(expected),
            "read_webp_dimensions for EXIF orientation {orientation}"
        );

        let path = directory.path().join(format!("orient-{orientation}.webp"));
        std::fs::write(&path, &bytes).expect("write webp fixture");

        assert_eq!(
            image_dimensions(&path),
            Some(expected),
            "image_dimensions for EXIF orientation {orientation}"
        );

        let rendered = render_webp(&path, 800).expect("render webp");
        assert_eq!(
            read_png_dimensions(&mut Cursor::new(&rendered)),
            Some(expected),
            "render_webp for EXIF orientation {orientation}"
        );

        for operation in [Operation::ImageMetadata, Operation::Image] {
            let response = browser_render(&path, operation);
            let metadata: serde_json::Value =
                serde_json::from_slice(&response.metadata).expect("browser metadata JSON");
            assert_eq!(
                metadata["streams"][0]["width"], expected.0,
                "{operation:?} width for EXIF orientation {orientation}"
            );
            assert_eq!(
                metadata["streams"][0]["height"], expected.1,
                "{operation:?} height for EXIF orientation {orientation}"
            );
            if operation == Operation::Image {
                assert_eq!(
                    read_png_dimensions(&mut Cursor::new(&response.png)),
                    Some(expected),
                    "browser thumbnail dimensions for EXIF orientation {orientation}"
                );
            }
        }
    }
}

#[test]
fn webp_without_or_with_malformed_exif_reports_stored_dimensions() {
    let directory = tempfile::tempdir().expect("webp fixtures");
    for (name, exif) in [
        ("no-exif.webp", None),
        ("malformed-exif.webp", Some(b"not-a-tiff-header".to_vec())),
    ] {
        let bytes = encode_webp(60, 40, exif);
        let path = directory.path().join(name);
        std::fs::write(&path, &bytes).expect("write webp fixture");

        assert_eq!(image_dimensions(&path), Some((60, 40)), "{name}");
        let rendered = render_webp(&path, 800).expect("render webp");
        assert_eq!(
            read_png_dimensions(&mut Cursor::new(&rendered)),
            Some((60, 40)),
            "{name}"
        );
    }
}

fn write_png(path: &std::path::Path, width: u32, height: u32) {
    let mut bytes = Vec::new();
    RgbImage::new(width, height)
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encode png");
    std::fs::write(path, bytes).expect("write png fixture");
}

#[test]
fn preview_image_reports_oriented_source_dimensions_separately_from_downscaled_png() {
    let directory = tempfile::tempdir().expect("preview dimension fixtures");
    let wide = directory.path().join("wide_pano.png");
    let tall = directory.path().join("tall_strip.png");
    let small = directory.path().join("small.png");
    let rotated_webp = directory.path().join("rotated.webp");
    let large_svg = directory.path().join("large.svg");
    let small_svg = directory.path().join("small.svg");

    write_png(&wide, 2400, 200);
    write_png(&tall, 200, 2400);
    write_png(&small, 120, 80);
    std::fs::write(
        &rotated_webp,
        encode_webp(2400, 200, Some(exif_orientation_chunk(6))),
    )
    .expect("write rotated webp");
    std::fs::write(
        &large_svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="400"><rect width="1600" height="400"/></svg>"#,
    )
    .expect("write large svg");
    std::fs::write(
        &small_svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80"/></svg>"#,
    )
    .expect("write small svg");

    let cases = [
        ("wide_pano.png", &wide, (800, 67), (2400, 200)),
        ("tall_strip.png", &tall, (67, 800), (200, 2400)),
        ("small.png", &small, (120, 80), (120, 80)),
        ("rotated.webp", &rotated_webp, (67, 800), (200, 2400)),
        ("large.svg", &large_svg, (800, 200), (1600, 400)),
        ("small.svg", &small_svg, (120, 80), (120, 80)),
    ];

    for (label, path, expected_png, expected_source) in cases {
        let response = browser_render(path, Operation::PreviewImage);
        assert_eq!(
            read_png_dimensions(&mut Cursor::new(&response.png)),
            Some(expected_png),
            "rendered preview PNG size for {label}"
        );
        let metadata = MediaMetadata::from_json(&response.metadata, true)
            .unwrap_or_else(|err| panic!("preview metadata for {label}: {err}"));
        assert_eq!(
            metadata.dimensions,
            Some(expected_source),
            "source dimensions for {label}"
        );
    }
}

#[test]
fn one_shot_preview_image_writes_source_dimensions_to_result_meta() {
    let directory = tempfile::tempdir().expect("one-shot preview fixtures");
    for (name, width, height, expected_png) in [
        ("wide_pano.png", 2400, 200, (800, 67)),
        ("tall_strip.png", 200, 2400, (67, 800)),
        ("small.png", 120, 80, (120, 80)),
    ] {
        let input = directory.path().join(name);
        write_png(&input, width, height);
        let out_dir = tempfile::tempdir().expect("output directory");
        let output = out_dir.path().join("result.png");
        let args = [
            "preview-image".to_owned(),
            input.to_string_lossy().into_owned(),
            output.to_string_lossy().into_owned(),
            "0".to_owned(),
            "software".to_owned(),
        ];
        run(&args).unwrap_or_else(|err| panic!("one-shot preview-image for {name}: {err}"));

        let png = std::fs::read(&output).expect("read rendered png");
        assert_eq!(
            read_png_dimensions(&mut Cursor::new(&png)),
            Some(expected_png),
            "one-shot PNG dimensions for {name}"
        );
        let meta =
            std::fs::read_to_string(out_dir.path().join("result.meta")).expect("read result.meta");
        assert_eq!(
            meta,
            format!("{width} {height}"),
            "one-shot result.meta for {name}"
        );
    }
}
