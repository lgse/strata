// SPDX-License-Identifier: MIT

use std::io::Cursor;

use image::{ExtendedColorType, ImageEncoder as _, codecs::webp::WebPEncoder};

use super::{image_dimensions, read_png_dimensions, read_webp_dimensions, render_webp};
use crate::{sandbox::browser::wire::Operation, sandbox_helper::browser_render};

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
