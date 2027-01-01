// SPDX-License-Identifier: MIT

mod isobmff;

use std::{
    ffi::OsString,
    process::Command,
    time::{Duration, Instant},
};
#[cfg(feature = "previews")]
use std::{io::Write, path::Path};

use super::{
    bounded_output, bounded_output_with_timeout, exceeds_decoded_frame_budget, read_exif_thumbnail,
    read_limited, read_png_dimensions, render_camera_raw, render_camera_raw_preview,
    render_imagemagick, render_raw, run, scale_embedded_thumbnail,
};
#[cfg(feature = "previews")]
use super::{extract_text_with_duration_limit, extract_text_with_limit, svg_source};
use crate::sandbox::browser::wire::Operation;

#[cfg(not(feature = "rar"))]
#[test]
fn rar_disabled_helper_rejects_extraction_without_reading_input() {
    let args = ["extract-rar".to_owned(), "/missing/archive.rar".to_owned()];
    assert_eq!(
        run(&args).expect_err("disabled"),
        "RAR support is disabled in this build."
    );
}

#[cfg(feature = "previews")]
fn run_helper(op: &str, input: &Path, output: &Path, val: &str) -> Result<(), String> {
    let args: Vec<String> = [
        op,
        &input.to_string_lossy(),
        &output.to_string_lossy(),
        val,
        "software",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    run(&args)
}

fn png_size(png: &[u8]) -> Option<(i32, i32)> {
    read_png_dimensions(&mut std::io::Cursor::new(png))
}

fn pix(w: i32, h: i32, fmt: &str) -> Vec<u8> {
    gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, w, h)
        .expect("pb")
        .save_to_bufferv(fmt, &[])
        .expect(fmt)
}

fn imagemagick() -> Option<&'static str> {
    ["magick", "convert"].into_iter().find(|t| {
        Command::new(t)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

fn has_im() -> bool {
    imagemagick().is_some()
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[test]
fn imagemagick_renders_one_image_from_extensionless_layered_and_animated_input() {
    let Some(executable) = imagemagick() else {
        return;
    };
    let directory = tempfile::tempdir().expect("fixture directory");
    for format in ["psd", "gif"] {
        let path = directory.path().join(format);
        let mut output = OsString::from(format!("{format}:"));
        output.push(&path);
        let status = Command::new(executable)
            .args(["-size", "60x40", "xc:red", "-size", "60x40", "xc:blue"])
            .arg(&output)
            .status()
            .expect("run ImageMagick");
        assert!(status.success(), "ImageMagick writes the {format} fixture");

        let thumbnail = render_imagemagick(&path, 256).expect("thumbnail");
        assert_eq!(png_size(&thumbnail), Some((60, 40)), "{format}");
        // Without the first-image selector ImageMagick emits one PNG per layer or frame.
        let png_count = thumbnail
            .windows(PNG_SIGNATURE.len())
            .filter(|window| *window == PNG_SIGNATURE)
            .count();
        assert_eq!(png_count, 1, "{format} renders only its first image");
    }
}

fn flat_gray_jpeg(w: u16, h: u16) -> Vec<u8> {
    let tbl = |c: u8| [&[0xff, 0xc4, 0, 20, c, 1][..], &[0; 16]].concat();
    let mut j = [
        &[0xff, 0xd8, 0xff, 0xdb, 0, 67, 0][..],
        &[1; 64],
        &[0xff, 0xc0, 0, 11, 8],
        &h.to_be_bytes(),
        &w.to_be_bytes(),
        &[1, 1, 0x11, 0],
    ]
    .concat();
    j.extend(tbl(0x00));
    j.extend(tbl(0x10));
    j.extend_from_slice(&[0xff, 0xda, 0, 8, 1, 1, 0, 0, 63, 0]);
    let blocks = usize::from(w).div_ceil(8) * usize::from(h).div_ceil(8);
    j.resize(j.len() + (blocks * 2).div_ceil(8), 0);
    j.extend_from_slice(&[0xff, 0xd9]);
    j
}

fn with_exif_thumb(main: &[u8], tw: i32, th: i32) -> Vec<u8> {
    let mut tb = pix(
        if tw > 1000 { 32 } else { tw },
        if th > 1000 { 24 } else { th },
        "jpeg",
    );
    if tw > 1000 {
        let i = tb.windows(2).position(|m| m == [0xff, 0xc0]).expect("sof0");
        tb[i + 5..i + 7].copy_from_slice(&(th as u16).to_be_bytes());
        tb[i + 7..i + 9].copy_from_slice(&(tw as u16).to_be_bytes());
    }
    let f = exif::Field {
        tag: exif::Tag::Orientation,
        ifd_num: exif::In::PRIMARY,
        value: exif::Value::Short(vec![1]),
    };
    let mut w = exif::experimental::Writer::new();
    w.push_field(&f);
    w.set_jpeg(&tb, exif::In::THUMBNAIL);
    let mut cur = std::io::Cursor::new(Vec::new());
    w.write(&mut cur, true).expect("exif");
    let tiff = cur.into_inner();
    [
        &[0xff, 0xd8, 0xff, 0xe1][..],
        &((8 + tiff.len()) as u16).to_be_bytes(),
        b"Exif\0\0",
        &tiff,
        &main[2..],
    ]
    .concat()
}

#[test]
fn command_probe_requires_success_before_timeout() -> std::io::Result<()> {
    let probe = super::run_command_with_timeout;
    let limit = Duration::from_secs(2);
    assert!(probe(&mut Command::new("true"), limit)?);
    assert!(!probe(&mut Command::new("false"), limit)?);
    assert!(!probe(
        Command::new("sleep").arg("5"),
        Duration::from_millis(50)
    )?);
    Ok(())
}

#[test]
fn bounded_io_and_pdf_operations_enforce_limits_timeouts_and_passwords() {
    let t0 = Instant::now();
    assert!(
        bounded_output_with_timeout(
            Command::new("sleep").arg("5"),
            1024,
            Duration::from_millis(50)
        )
        .expect("r")
        .is_none()
    );
    assert!(t0.elapsed() < Duration::from_secs(2));
    assert!(
        bounded_output_with_timeout(
            Command::new("sh").args(["-c", "head -c 1025 /dev/zero"]),
            1024,
            Duration::from_secs(1)
        )
        .is_err()
    );
    let noisy = bounded_output(
        Command::new("sh").args(["-c", "head -c 65536 /dev/zero >&2; printf ok"]),
        2,
    )
    .expect("ok");
    assert!(noisy.stdout == b"ok" && noisy.stderr.is_empty());

    let dir = tempfile::tempdir().expect("dir");
    let f = dir.path().join("f");
    std::fs::write(&f, b"1234").expect("w");
    assert_eq!(
        read_limited(std::fs::File::open(&f).expect("o"), 4).expect("ok"),
        b"1234"
    );
    std::fs::write(&f, vec![0_u8; 1025]).expect("w");
    assert!(read_limited(std::fs::File::open(&f).expect("o"), 1024).is_err());

    #[cfg(feature = "previews")]
    {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/documents");
        let locked_pdf = fixtures.join("password-protected.pdf");
        let out = dir.path().join("result.png");
        assert!(
            run_helper("preview-pdf", &locked_pdf, &out, "0:640x800").is_err() && !out.exists()
        );
        serde_json::from_slice::<crate::sandbox::PdfPreviewError>(
            &std::fs::read(dir.path().join("result.error")).expect("e"),
        )
        .expect("v");
        assert!(
            super::browser_render(&locked_pdf, Operation::Pdf)
                .png
                .is_empty()
        );
        assert!(
            !super::browser_render(&fixtures.join("owner-restricted.pdf"), Operation::Pdf)
                .png
                .is_empty()
        );

        let multi = dir.path().join("multi.pdf");
        let surf = cairo::PdfSurface::new(612.0, 792.0, &multi).expect("pdf");
        {
            let ctx = cairo::Context::new(&surf).expect("ctx");
            let pages: [&[&str]; 3] = [&["First alpha"], &[], &["Third needle", "hyph-", "enated"]];
            for lines in pages {
                for (row, t) in lines.iter().enumerate() {
                    ctx.set_font_size(18.0);
                    ctx.move_to(72.0, 96.0 + 30.0 * row as f64);
                    ctx.show_text(t).expect("t");
                }
                ctx.show_page().expect("p");
            }
        }
        surf.finish();
        let json = dir.path().join("result.json");
        run_helper("preview-pdf-text", &multi, &json, "0").expect("text");
        let idx = crate::services::PdfTextIndex::from_json(&std::fs::read(&json).expect("r"))
            .expect("idx");
        assert!(!idx.truncated && idx.pages.len() == 3 && idx.pages[1].is_none());
        assert!(
            idx.pages[0]
                .as_deref()
                .is_some_and(|t| t.contains("First alpha"))
        );
        let cap =
            extract_text_with_limit(&multi, &json, idx.pages[0].as_ref().expect("p0").len() + 4)
                .expect("cap");
        assert!(cap.truncated && cap.pages == vec![idx.pages[0].clone(), None]);
        let timed = extract_text_with_duration_limit(&multi, &json, Duration::ZERO).expect("timed");
        assert!(timed.truncated && timed.pages == vec![idx.pages[0].clone()]);

        run_helper("preview-pdf", &multi, &out, "9:640x800").expect("page");
        let meta = std::fs::read_to_string(dir.path().join("result.meta")).expect("meta");
        assert_eq!(meta.trim(), "2 3");
        let png = png_size(&std::fs::read(&out).expect("png")).expect("size");
        let layer: crate::services::PdfTextLayer =
            serde_json::from_slice(&std::fs::read(dir.path().join("result.text")).expect("text"))
                .expect("layer");
        assert!(layer.text.contains("Third needle"));
        // Selection and search must read the same text, or a find's hits land on the wrong glyphs.
        assert_eq!(Some(layer.text.as_str()), idx.pages[2].as_deref());
        assert_eq!(layer.glyphs.len(), layer.text.chars().count());
        assert_eq!((layer.width as i32, layer.height as i32), png);
        assert!(layer.glyphs.iter().all(|&[x0, y0, x1, y1]| {
            0.0 <= x0
                && x0 <= x1
                && x1 <= layer.width
                && 0.0 <= y0
                && y0 <= y1
                && y1 <= layer.height
        }));
    }
}

#[test]
fn oversized_frames_exif_thumbnails_svg_and_raw_fallbacks() {
    assert!(
        !exceeds_decoded_frame_budget(10000, 10000) && exceeds_decoded_frame_budget(18354, 23598)
    );
    let base_jpg = pix(80, 60, "jpeg");
    let tiff = [
        b"MM\0\x2a\0\0\0\x08".as_slice(),
        &[0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0],
    ]
    .concat();
    let oriented = [
        &[0xff, 0xd8, 0xff, 0xe1][..],
        &((8 + tiff.len()) as u16).to_be_bytes(),
        b"Exif\0\0",
        &tiff,
        &base_jpg[2..],
    ]
    .concat();
    assert_eq!(
        png_size(&scale_embedded_thumbnail(&oriented, 800).expect("o")),
        Some((60, 80))
    );

    let dir = tempfile::tempdir().expect("dir");
    let mut bad_png = pix(10, 10, "png");
    bad_png[16..20].copy_from_slice(&18354u32.to_be_bytes());
    bad_png[20..24].copy_from_slice(&23598u32.to_be_bytes());
    let bp = dir.path().join("big.png");
    std::fs::write(&bp, bad_png).expect("w");
    assert!(
        render_raw(&bp, 256)
            .expect_err("raw")
            .contains("decoded frame budget")
    );
    let resp = super::browser_render(&bp, Operation::Image);
    let meta: serde_json::Value = serde_json::from_slice(&resp.metadata).expect("json");
    assert!(resp.png.is_empty() && meta["streams"][0]["width"] == 18354);

    let big_jpg = flat_gray_jpeg(12000, 12000);
    let wt = dir.path().join("wt.jpg");
    std::fs::write(&wt, with_exif_thumb(&big_jpg, 320, 240)).expect("w");
    let th = render_raw(&wt, 256).expect("th");
    assert!(png_size(&th) == Some((256, 192)) && read_exif_thumbnail(&wt, 256) == Some(th));
    assert_eq!(
        png_size(&super::browser_render(&wt, Operation::PreviewImage).png),
        Some(if has_im() { (800, 800) } else { (320, 240) })
    );

    let huge = dir.path().join("huge.jpg");
    std::fs::write(&huge, with_exif_thumb(&big_jpg, 20000, 20000)).expect("w");
    assert!(read_exif_thumbnail(&huge, 256).is_none());
    let norm = dir.path().join("norm.jpg");
    std::fs::write(&norm, with_exif_thumb(&base_jpg, 16, 12)).expect("w");
    assert_eq!(
        png_size(&render_raw(&norm, 256).expect("n")),
        Some((80, 60))
    );

    #[cfg(feature = "previews")]
    {
        let bin = dir.path().join("v.bin");
        std::fs::write(&bin, b"\xef\xbb\xbf<svg width=\"4\" height=\"4\"/>").expect("w");
        assert!(svg_source(&bin).is_some());
        std::fs::write(&bin, b"<svg ".repeat(2 * 1024 * 1024)).expect("w");
        assert!(svg_source(&bin).is_none());
        let svgz = dir.path().join("v.svgz");
        for (data, ok) in [
            (b"<svg width=\"4\" height=\"4\"/>".as_slice(), true),
            (b"\x89PNG nope", false),
        ] {
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            gz.write_all(data).expect("gz");
            std::fs::write(&svgz, gz.finish().expect("fin")).expect("w");
            assert_eq!(svg_source(&svgz).is_some(), ok);
        }
    }

    let arw = dir.path().join("photo.ARW");
    std::fs::write(&arw, b"not raw").expect("w");
    assert!(render_camera_raw(&arw, 800).is_err());

    let gpr = dir.path().join("GOPR0001.GPR");
    std::fs::write(&gpr, pix(40, 30, "tiff")).expect("w");
    assert_eq!(
        png_size(&render_camera_raw(&gpr, 256).expect("t")),
        Some((256, 192))
    );
    assert_eq!(
        png_size(&render_camera_raw_preview(&gpr, 800).expect("p")),
        Some(if has_im() { (40, 30) } else { (800, 600) })
    );
}
