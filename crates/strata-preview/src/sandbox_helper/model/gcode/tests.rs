// SPDX-License-Identifier: MIT

use std::fs;

use resvg::tiny_skia::{Color, Pixmap};

use super::thumbnail;
use crate::services::model_preview::{MAX_GCODE_HEADER_BYTES, NO_GCODE_THUMBNAIL};

fn solid(w: u32, h: u32, [r, g, b]: [u8; 3]) -> Vec<u8> {
    let mut img = Pixmap::new(w, h).expect("pm");
    img.fill(Color::from_rgba8(r, g, b, 255));
    img.encode_png().expect("png")
}

fn blk(kind: &str, w: u32, h: u32, b: &[u8]) -> String {
    let enc = glib::base64_encode(b);
    let mut s = format!("; {kind} begin {w}x{h} {}\n", enc.len());
    for c in enc.as_bytes().chunks(76) {
        s.push_str("; ");
        s.push_str(std::str::from_utf8(c).expect("b64"));
        s.push('\n');
    }
    s + &format!("; {kind} end\n")
}

fn render(name: &str, b: &[u8]) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().expect("dir");
    let p = dir.path().join(name);
    fs::write(&p, b).expect("w");
    thumbnail(&p, 64, 64, &|_| {})
}

fn red(png: &[u8]) -> u8 {
    Pixmap::decode_png(png)
        .expect("png")
        .pixel(0, 0)
        .expect("px")
        .red()
}

#[test]
fn ascii_and_binary_gcode_thumbnails_select_largest_and_enforce_header_cap() {
    let (r1, g4, r2) = (
        solid(1, 1, [255, 0, 0]),
        solid(4, 4, [0, 255, 0]),
        solid(2, 2, [255, 0, 0]),
    );
    let f = format!(
        "; gen\n{}{}G1 X1 Y2\n{}",
        blk("thumbnail", 1, 1, &r1),
        blk("thumbnail_PNG", 4, 4, &g4),
        blk("thumbnail", 8, 8, &r1)
    );
    let png = render("p.gcode", f.as_bytes()).expect("th");
    assert!(red(&png) == 0 && crate::sandbox::png_dimensions(&png) == Some((4, 4)));

    let crlf = format!(
        "{}{}\r\nG1 X0\r\n",
        blk("thumbnail", 80, 80, b"bad"),
        blk("thumbnail", 2, 2, &r2).replace('\n', "\r\n")
    );
    assert_eq!(red(&render("p.gcode", crlf.as_bytes()).expect("fb")), 255);
    assert_eq!(
        render(
            "late.gcode",
            format!("G1 X0\n{}", blk("thumbnail", 2, 2, &r2)).as_bytes()
        )
        .expect_err("after"),
        NO_GCODE_THUMBNAIL
    );

    let mut jpg = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 6, image::Rgb([20, 40, 60])))
        .write_to(&mut jpg, image::ImageFormat::Jpeg)
        .expect("jpg");
    assert_eq!(
        crate::sandbox::png_dimensions(
            &render(
                "j.gcode",
                blk("thumbnail_JPG", 8, 6, jpg.get_ref()).as_bytes()
            )
            .expect("jpg")
        ),
        Some((8, 6))
    );

    let qoi = [
        b'q', b'o', b'i', b'f', 0, 0, 0, 1, 0, 0, 0, 1, 4, 0, 0xFF, 255, 0, 0, 255, 0, 0, 0, 0, 0,
        0, 0, 1,
    ];
    assert_eq!(
        red(&render("q.gco", blk("thumbnail_QOI", 1, 1, &qoi).as_bytes()).expect("qoi")),
        255
    );

    let thumb = blk("thumbnail", 2, 2, &r2);
    let pad = "; pad\n";
    let late = format!(
        "{}{thumb}",
        pad.repeat((MAX_GCODE_HEADER_BYTES as usize / pad.len()) + 3)
    );
    assert_eq!(
        render("late.gcode", late.as_bytes()).expect_err("cap"),
        NO_GCODE_THUMBNAIL
    );

    let mut early = String::new();
    while early.len() + thumb.len() <= MAX_GCODE_HEADER_BYTES as usize {
        early.push_str(pad);
    }
    early.push_str(&thumb);
    assert!(
        early.len() as u64 > MAX_GCODE_HEADER_BYTES
            && red(&render("edge.gcode", early.as_bytes()).expect("edge")) == 255
    );

    let bg = solid(3, 3, [0, 180, 0]);
    let mut b = b"GCDE".to_vec();
    for s in [
        &1u32.to_le_bytes()[..],
        &1u16.to_le_bytes(),
        &3u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1_000u32.to_le_bytes(),
        &4u32.to_le_bytes(),
        &0u16.to_le_bytes(),
        b"junk",
        &0u32.to_le_bytes(),
    ] {
        b.extend(s);
    }
    for (img, w, h) in [(&r1, 1u16, 1u16), (&bg, 3, 3)] {
        for s in [
            &5u16.to_le_bytes()[..],
            &0u16.to_le_bytes(),
            &(img.len() as u32).to_le_bytes(),
            &0u16.to_le_bytes(),
            &w.to_le_bytes(),
            &h.to_le_bytes(),
            img,
            &0u32.to_le_bytes(),
        ] {
            b.extend(s);
        }
    }
    b.extend([1, 0, 0, 0, 255, 255, 255, 255]);
    let bp = render("p.bgcode", &b).expect("bg");
    assert!(red(&bp) == 0 && crate::sandbox::png_dimensions(&bp) == Some((3, 3)));
}
