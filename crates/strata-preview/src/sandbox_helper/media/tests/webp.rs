// SPDX-License-Identifier: MIT

use super::super::webp::{MAX_RIFF_CHUNKS, is_animated_webp_file, scan_cycle_duration_us_from};
use super::*;
use image::{ColorType, ImageEncoder, Rgba, RgbaImage, codecs::webp::WebPEncoder};

fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn riff_webp(body: &[u8]) -> Vec<u8> {
    [
        b"RIFF".as_slice(),
        &((4 + body.len()) as u32).to_le_bytes(),
        b"WEBP",
        body,
    ]
    .concat()
}

fn anim_webp(w: u32, h: u32, frames: &[([u8; 4], u32)]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut vp8x = [0u8; 10];
    vp8x[0] = 0x12;
    vp8x[4..7].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
    vp8x[7..10].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
    chunk(&mut body, b"VP8X", &vp8x);
    chunk(&mut body, b"ANIM", &[0; 6]);
    for (rgba, ms) in frames {
        let mut wp = Vec::new();
        let img = RgbaImage::from_pixel(w, h, Rgba(*rgba));
        WebPEncoder::new_lossless(&mut wp)
            .write_image(img.as_raw(), w, h, ColorType::Rgba8.into())
            .expect("vp8l");
        let mut anmf = [0u8; 16].to_vec();
        anmf[6..9].copy_from_slice(&(w - 1).to_le_bytes()[..3]);
        anmf[9..12].copy_from_slice(&(h - 1).to_le_bytes()[..3]);
        anmf[12..15].copy_from_slice(&ms.to_le_bytes()[..3]);
        anmf[15] = 0x02;
        anmf.extend_from_slice(&wp[12..]);
        chunk(&mut body, b"ANMF", &anmf);
    }
    riff_webp(&body)
}

#[test]
fn animated_webp_playback_backpressure_rejections_and_riff_chunk_cap() {
    let dir = tempfile::tempdir().expect("dir");
    let short = dir.path().join("s.webp");
    std::fs::write(
        &short,
        anim_webp(16, 12, &[([255, 0, 0, 255], 500), ([0, 0, 255, 255], 500)]),
    )
    .expect("w");
    let (h, f, end) = decoded(&short, "160x90", 0);
    assert!(
        h.width == 16
            && h.height == 12
            && h.duration_us == 30_000_000
            && f.len() == 900
            && end == 30_000_000
    );
    assert!(
        f[0].pixels == f[30].pixels
            && f[0].pixels[..4] == [255, 0, 0, 255]
            && f[15].pixels[..4] == [0, 0, 255, 255]
    );
    assert_eq!(decoded(&short, "160x90", 765).1[0].pixels, f[15].pixels);
    assert!(is_animated_webp_file(&short));
    assert_eq!(
        run_storyboard(&short, &dir.path().join("sb"), 160).expect_err("sb"),
        "Animations have no storyboard"
    );
    assert_stops_on_close(&short);

    let wide = dir.path().join("w.webp");
    std::fs::write(
        &wide,
        anim_webp(64, 32, &[([255, 128, 0, 255], 0), ([0, 128, 255, 255], 0)]),
    )
    .expect("w");
    let (dh, df, _) = decoded(&wide, "32x32", 0);
    assert!((dh.width, dh.height) == (32, 16) && df[0].pixels != df[3].pixels);

    let corrupt = [
        b"RIFF".as_slice(),
        &22u32.to_le_bytes(),
        b"WEBP",
        b"VP8X",
        &10u32.to_le_bytes(),
        &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ]
    .concat();
    let mut huge = anim_webp(8, 8, &[([255, 0, 0, 255], 100)]);
    huge[24..27].copy_from_slice(&9_999u32.to_le_bytes()[..3]);
    huge[27..30].copy_from_slice(&9_999u32.to_le_bytes()[..3]);
    for (n, b) in [("c.webp", corrupt.as_slice()), ("h.webp", huge.as_slice())] {
        let p = dir.path().join(n);
        std::fs::write(&p, b).expect("w");
        let mut out = Vec::new();
        assert!(stream_sw(&p, "520x800", 0, &mut out).is_err() && out.is_empty());
    }

    let mut junk = Vec::new();
    for _ in 0..(MAX_RIFF_CHUNKS + 100) {
        chunk(&mut junk, b"JUNK", &[]);
    }
    let jb = riff_webp(&junk);
    let mut cur = Cursor::new(jb.as_slice());
    let err = scan_cycle_duration_us_from(&mut cur).expect_err("cap");
    assert!(
        err.kind() == io::ErrorKind::InvalidData
            && cur.position() == 12 + 8 * (u64::from(MAX_RIFF_CHUNKS) + 1)
    );

    let mut padded = anim_webp(8, 8, &[([255, 0, 0, 255], 100)]);
    for _ in 0..MAX_RIFF_CHUNKS {
        chunk(&mut padded, b"JUNK", &[]);
    }
    let plen = (padded.len() - 8) as u32;
    padded[4..8].copy_from_slice(&plen.to_le_bytes());
    let pp = dir.path().join("pad.webp");
    std::fs::write(&pp, &padded).expect("w");
    let mut out = Vec::new();
    assert!(
        stream_sw(&pp, "160x90", 0, &mut out)
            .expect_err("cap")
            .to_string()
            .contains("maximum RIFF chunk count")
            && out.is_empty()
    );

    let mut at_cap = Vec::new();
    for _ in 0..(MAX_RIFF_CHUNKS - 2) {
        chunk(&mut at_cap, b"JUNK", &[]);
    }
    chunk(&mut at_cap, b"EXIF", b"odd-exif-bytes!");
    let mut anmf = [0u8; 24];
    anmf[12..15].copy_from_slice(&250u32.to_le_bytes()[..3]);
    chunk(&mut at_cap, b"ANMF", &anmf);
    assert_eq!(
        scan_cycle_duration_us_from(&mut Cursor::new(riff_webp(&at_cap).as_slice())).expect("cap"),
        250_000
    );
}
