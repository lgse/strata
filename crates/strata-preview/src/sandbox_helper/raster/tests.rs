// SPDX-License-Identifier: MIT

use std::io::Cursor;

use image::{
    ExtendedColorType, ImageEncoder as _, ImageFormat, RgbImage, Rgba, RgbaImage,
    codecs::{gif::GifEncoder, webp::WebPEncoder},
};

use super::{image_dimensions, read_png_dimensions, read_webp_dimensions, render_gif, render_webp};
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
