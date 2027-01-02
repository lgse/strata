// SPDX-License-Identifier: MIT

use std::io::Cursor;

use image::{
    ExtendedColorType, ImageEncoder as _, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage,
    codecs::{gif::GifEncoder, jpeg::JpegEncoder, webp::WebPEncoder},
};

use super::{
    image_dimensions, read_png_dimensions, read_webp_dimensions, render_gif, render_jpeg_thumbnail,
    render_webp,
};
use crate::{
    sandbox::{browser::wire::Operation, metadata::MediaMetadata},
    sandbox_helper::{browser_render, run},
};

fn exif_orient(o: u8) -> Vec<u8> {
    vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, o, 0, 0, 0, 0, 0, 0, 0,
    ]
}

fn webp(w: u32, h: u32, exif: Option<Vec<u8>>) -> Vec<u8> {
    let mut b = Vec::new();
    let mut e = WebPEncoder::new_lossless(&mut b);
    if let Some(ex) = exif {
        e.set_exif_metadata(ex).expect("exif");
    }
    e.write_image(
        &vec![0x7f; (w * h * 3) as usize],
        w,
        h,
        ExtendedColorType::Rgb8,
    )
    .expect("webp");
    b
}

fn png_dim(b: &[u8]) -> Option<(i32, i32)> {
    read_png_dimensions(&mut Cursor::new(b))
}

// Only the stored picture's top-left quarter is red, so the quarter it ends up in names the turn.
fn marked() -> RgbImage {
    let (w, h) = (64, 48);
    RgbImage::from_fn(w, h, |x, y| {
        if x < w / 2 && y < h / 2 {
            Rgb([255, 0, 0])
        } else {
            Rgb([0, 0, 0])
        }
    })
}

fn red_quarter(png: &[u8]) -> &'static str {
    let image = image::load_from_memory_with_format(png, ImageFormat::Png)
        .expect("png")
        .to_rgb8();
    let (w, h) = image.dimensions();
    [
        ("top-left", 1, 1),
        ("top-right", 3, 1),
        ("bottom-left", 1, 3),
        ("bottom-right", 3, 3),
    ]
    .into_iter()
    .find(|&(_, x, y)| {
        let Rgb([red, green, blue]) = *image.get_pixel(x * w / 4, y * h / 4);
        red > 150 && green < 100 && blue < 100
    })
    .map_or("none", |(quarter, _, _)| quarter)
}

fn jpeg(image: &RgbImage, o: u8) -> Vec<u8> {
    let mut b = Vec::new();
    let mut e = JpegEncoder::new_with_quality(&mut b, 95);
    e.set_exif_metadata(exif_orient(o)).expect("exif");
    e.write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        ExtendedColorType::Rgb8,
    )
    .expect("jpeg");
    b
}

// Uncompressed RGB in one strip, which follows the directory and its three bit depths.
fn tiff(image: &RgbImage, o: u8) -> Vec<u8> {
    const ENTRIES: u16 = 10;
    let (w, h) = image.dimensions();
    let depths_at = 8 + 2 + u32::from(ENTRIES) * 12 + 4;
    let strip_at = depths_at + 6;
    let mut b = b"II\x2a\0\x08\0\0\0".to_vec();
    b.extend(ENTRIES.to_le_bytes());
    for (tag, kind, count, value) in [
        (256u16, 3u16, 1u32, w),
        (257, 3, 1, h),
        (258, 3, 3, depths_at),
        (259, 3, 1, 1),
        (262, 3, 1, 2),
        (273, 4, 1, strip_at),
        (274, 3, 1, u32::from(o)),
        (277, 3, 1, 3),
        (278, 3, 1, h),
        (279, 4, 1, w * h * 3),
    ] {
        b.extend(tag.to_le_bytes());
        b.extend(kind.to_le_bytes());
        b.extend(count.to_le_bytes());
        b.extend(value.to_le_bytes());
    }
    b.extend([0, 0, 0, 0, 8, 0, 8, 0, 8, 0]);
    b.extend(image.as_raw());
    b
}

// A striped first frame scales differently in every renderer, so the output bytes identify which
// one ran. Only that frame has a saturated red channel.
fn animated_gif(w: u32, h: u32) -> Vec<u8> {
    let stripes = [Rgba([255, 0, 0, 255]), Rgba([255, 255, 0, 255])];
    let mut frames = vec![RgbaImage::from_fn(w, h, |x, _| stripes[(x % 2) as usize])];
    frames
        .extend([[0, 255, 0, 255], [0, 0, 255, 255]].map(|c| RgbaImage::from_pixel(w, h, Rgba(c))));
    let mut b = Vec::new();
    GifEncoder::new(&mut b)
        .encode_frames(frames.into_iter().map(image::Frame::new))
        .expect("frames");
    b
}

fn split_jpeg(w: u32, h: u32, exif: Option<Vec<u8>>) -> Vec<u8> {
    let pixels = RgbImage::from_fn(w, h, |x, _| {
        image::Rgb(if x < w / 2 {
            [220, 40, 20]
        } else {
            [20, 40, 220]
        })
    });
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 90);
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif).expect("exif");
    }
    encoder.encode_image(&pixels).expect("jpeg");
    out
}

#[test]
fn browser_jpeg_thumbnail_scales_large_odd_widths_without_losing_pixels() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("odd.jpg");
    std::fs::write(&path, split_jpeg(513, 303, None)).expect("w");
    let dimensions = image_dimensions(&path);
    assert_eq!(dimensions, Some((513, 303)));
    assert!(render_jpeg_thumbnail(&path, 256, dimensions).is_some());
    let response = browser_render(&path, Operation::Image);
    let m: serde_json::Value = serde_json::from_slice(&response.metadata).expect("j");
    assert_eq!(m["streams"][0]["width"], 513);
    assert_eq!(m["streams"][0]["height"], 303);
    let thumbnail = image::load_from_memory_with_format(&response.png, ImageFormat::Png)
        .expect("png")
        .to_rgb8();
    assert_eq!((thumbnail.width(), thumbnail.height()), (256, 151));
    let image::Rgb([lr, _, lb]) =
        *thumbnail.get_pixel(thumbnail.width() / 4, thumbnail.height() / 2);
    let image::Rgb([rr, _, rb]) =
        *thumbnail.get_pixel(thumbnail.width() * 3 / 4, thumbnail.height() / 2);
    assert!(
        lr > 150 && lb < 100 && rr < 100 && rb > 150,
        "{lr} {lb} {rr} {rb}"
    );
}

#[test]
fn jpeg_thumbnail_fast_path_bypasses_unscaled_oversized_oriented_and_gray_jpeg() {
    let dir = tempfile::tempdir().expect("dir");
    let small = dir.path().join("small.jpg");
    std::fs::write(&small, split_jpeg(101, 51, None)).expect("w");
    assert!(render_jpeg_thumbnail(&small, 256, image_dimensions(&small)).is_none());
    assert!(render_jpeg_thumbnail(&small, 256, Some((20000, 20000))).is_none());

    let oriented = dir.path().join("oriented.jpg");
    std::fs::write(&oriented, split_jpeg(520, 300, Some(exif_orient(6)))).expect("w");
    let dimensions = image_dimensions(&oriented);
    assert_eq!(dimensions, Some((300, 520)));
    assert!(render_jpeg_thumbnail(&oriented, 256, dimensions).is_none());

    let gray = dir.path().join("gray.jpg");
    image::GrayImage::from_pixel(520, 300, image::Luma([128]))
        .save(&gray)
        .expect("gray JPEG");
    let dimensions = image_dimensions(&gray);
    assert!(render_jpeg_thumbnail(&gray, 256, dimensions).is_none());
    let response = browser_render(&gray, Operation::Image);
    let thumbnail = image::load_from_memory_with_format(&response.png, ImageFormat::Png)
        .expect("gray fallback png")
        .to_rgba8();
    assert_eq!(thumbnail.width().max(thumbnail.height()), 256);
    let Rgba([red, green, blue, _]) =
        *thumbnail.get_pixel(thumbnail.width() / 2, thumbnail.height() / 2);
    assert!(
        red.abs_diff(128) < 20 && green.abs_diff(128) < 20 && blue.abs_diff(128) < 20,
        "{red} {green} {blue}"
    );
}

#[test]
fn extensionless_animated_gif_renders_its_first_frame_with_the_bundled_decoder() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("animated");
    std::fs::write(&path, animated_gif(268, 444)).expect("w");

    let response = browser_render(&path, Operation::Image);
    assert!(
        response.png == render_gif(&path, 256).expect("built-in GIF decode"),
        "browser rendering uses the bundled GIF decoder"
    );
    let thumbnail = image::load_from_memory_with_format(&response.png, ImageFormat::Png)
        .expect("png")
        .to_rgba8();
    assert!(
        thumbnail.width().max(thumbnail.height()) <= 256,
        "{}x{}",
        thumbnail.width(),
        thumbnail.height()
    );
    let Rgba([red, _, blue, alpha]) = *thumbnail.get_pixel(0, 0);
    assert_eq!((red, blue, alpha), (255, 0, 255), "first frame");
}

#[test]
fn jpeg_and_tiff_thumbnails_and_previews_follow_the_recorded_orientation() {
    let dir = tempfile::tempdir().expect("dir");
    let stored = marked();
    for (format, encode) in [
        ("jpg", jpeg as fn(&RgbImage, u8) -> Vec<u8>),
        ("tiff", tiff),
    ] {
        for (o, exp, quarter) in [
            (1u8, (64, 48), "top-left"),
            (3, (64, 48), "bottom-right"),
            (6, (48, 64), "top-right"),
            (8, (48, 64), "bottom-left"),
        ] {
            let p = dir.path().join(format!("o{o}.{format}"));
            std::fs::write(&p, encode(&stored, o)).expect("w");
            assert_eq!(image_dimensions(&p), Some(exp), "{format} o={o}");
            for operation in [Operation::Image, Operation::PreviewImage] {
                let r = browser_render(&p, operation);
                assert_eq!(
                    (
                        png_dim(&r.png),
                        red_quarter(&r.png),
                        MediaMetadata::from_json(&r.metadata, true)
                            .expect("m")
                            .dimensions,
                    ),
                    (Some(exp), quarter, Some((exp.0 as u32, exp.1 as u32))),
                    "{format} o={o} {operation:?}"
                );
            }
        }
    }
}

#[test]
fn webp_orientations_and_preview_image_report_oriented_source_dimensions() {
    let dir = tempfile::tempdir().expect("dir");
    for o in [1u8, 3, 6, 8] {
        let exp = if o <= 4 { (60, 40) } else { (40, 60) };
        let b = webp(60, 40, Some(exif_orient(o)));
        assert_eq!(read_webp_dimensions(Cursor::new(&b)), Some(exp), "o={o}");
        let p = dir.path().join(format!("o{o}.webp"));
        std::fs::write(&p, &b).expect("w");
        assert!(
            image_dimensions(&p) == Some(exp)
                && png_dim(&render_webp(&p, 800).expect("r")) == Some(exp)
        );
        let r = browser_render(&p, Operation::Image);
        let m: serde_json::Value = serde_json::from_slice(&r.metadata).expect("j");
        assert!(
            m["streams"][0]["width"] == exp.0
                && m["streams"][0]["height"] == exp.1
                && png_dim(&r.png) == Some(exp)
        );
    }
    for (n, ex) in [("no.webp", None), ("bad.webp", Some(b"bad-tiff".to_vec()))] {
        let p = dir.path().join(n);
        std::fs::write(&p, webp(60, 40, ex)).expect("w");
        assert!(
            image_dimensions(&p) == Some((60, 40))
                && png_dim(&render_webp(&p, 800).expect("r")) == Some((60, 40))
        );
    }

    let wide = dir.path().join("w.png");
    let mut pb = Vec::new();
    RgbImage::new(2400, 200)
        .write_to(&mut Cursor::new(&mut pb), ImageFormat::Png)
        .expect("png");
    std::fs::write(&wide, pb).expect("w");
    let rot = dir.path().join("rot.webp");
    std::fs::write(&rot, webp(2400, 200, Some(exif_orient(6)))).expect("w");
    let svg = dir.path().join("l.svg");
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="400"><rect width="1600" height="400"/></svg>"#).expect("svg");

    for (p, exp_png, exp_src, zoomed) in [
        (
            &wide,
            (800, 67),
            (2400, 200),
            Some([(1600, 133), (2400, 200)]),
        ),
        (&rot, (67, 800), (200, 2400), None),
        (
            &svg,
            (800, 200),
            (1600, 400),
            Some([(1600, 400), (1600, 400)]),
        ),
    ] {
        let r = browser_render(p, Operation::PreviewImage);
        assert_eq!(png_dim(&r.png), Some(exp_png));
        assert_eq!(
            MediaMetadata::from_json(&r.metadata, true)
                .expect("m")
                .dimensions,
            Some(exp_src)
        );
        let Some([at_1600, at_most]) = zoomed else {
            continue;
        };
        for (operation, value, exp_png) in [
            ("preview-image", "0", exp_png),
            ("preview-image-at", "1", exp_png),
            ("preview-image-at", "1600", at_1600),
            ("preview-image-at", "99999", at_most),
        ] {
            let od = tempfile::tempdir().expect("od");
            let out = od.path().join("result.png");
            let args: Vec<String> = [
                operation,
                &p.to_string_lossy(),
                &out.to_string_lossy(),
                value,
                "software",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect();
            run(&args).expect("run");
            assert_eq!(
                png_dim(&std::fs::read(&out).expect("png")),
                Some(exp_png),
                "{operation} {value}"
            );
            assert_eq!(
                std::fs::read_to_string(od.path().join("result.meta")).expect("m"),
                format!("{} {}", exp_src.0, exp_src.1)
            );
        }
    }
}
