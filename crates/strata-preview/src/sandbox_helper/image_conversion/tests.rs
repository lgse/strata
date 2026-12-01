// SPDX-License-Identifier: MIT

use super::*;
use image::{GenericImageView, Rgba, RgbaImage};

#[test]
fn image_conversion_handles_formats_alpha_exif_icc_passthrough_and_rejections() {
    let dir = tempfile::tempdir().expect("dir");
    let (inp, out) = (
        dir.path().join("misleading.svg"),
        dir.path().join("output.png"),
    );

    for kind in [ImageKind::Jpeg, ImageKind::WebP] {
        let mut px = RgbaImage::from_pixel(23, 17, Rgba([255, 0, 0, 255]));
        px.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        let img = if kind == ImageKind::Jpeg {
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(px).to_rgb8())
        } else {
            DynamicImage::ImageRgba8(px)
        };
        img.save_with_format(&inp, kind.format()).expect("save");
        assert_eq!(
            serde_json::from_slice::<ImageKind>(&process(&inp, false).expect("i")).expect("k"),
            kind
        );
        let png = process(&inp, true).expect("c");
        assert_eq!(
            image::guess_format(&png).expect("f"),
            image::ImageFormat::Png
        );
        let dec = image::load_from_memory(&png).expect("d");
        assert_eq!(dec.dimensions(), (23, 17));
        if kind == ImageKind::WebP {
            assert!(dec.get_pixel(0, 0).0[3] == 0 && dec.get_pixel(5, 5) == Rgba([255, 0, 0, 255]));
        }
    }

    DynamicImage::new_rgba8(2, 3)
        .save_with_format(&inp, image::ImageFormat::Png)
        .expect("p");
    assert_eq!(
        process(&inp, true).expect("pass"),
        fs::read(&inp).expect("r")
    );

    let mut b = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new(&mut b);
    enc.set_exif_metadata(vec![
        73, 73, 42, 0, 8, 0, 0, 0, 1, 0, 18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
    ])
    .expect("e");
    enc.set_icc_profile(b"test profile".to_vec()).expect("icc");
    enc.write_image(&[128; 18], 2, 3, image::ExtendedColorType::Rgb8)
        .expect("j");
    fs::write(&inp, b).expect("w");
    let mut dec = image::codecs::png::PngDecoder::new(Cursor::new(process(&inp, true).expect("c")))
        .expect("p");
    assert!(
        dec.dimensions() == (3, 2)
            && dec.icc_profile().expect("icc") == Some(b"test profile".to_vec())
    );

    for space in [b"GRAY", b"CMYK"] {
        let mut prof = vec![0; 40];
        prof[16..20].copy_from_slice(space);
        prof[36..40].copy_from_slice(b"acsp");
        let mut buf = Vec::new();
        let mut e = image::codecs::jpeg::JpegEncoder::new(&mut buf);
        e.set_icc_profile(prof.clone()).expect("icc");
        e.write_image(&[128; 6], 2, 3, image::ExtendedColorType::L8)
            .expect("g");
        fs::write(&inp, buf).expect("w");
        let res = process(&inp, true);
        if space == b"CMYK" {
            assert!(res.expect_err("cmyk").contains("colour profile"));
        } else {
            let mut d =
                image::codecs::png::PngDecoder::new(Cursor::new(res.expect("g"))).expect("p");
            assert!(
                d.color_type() == image::ColorType::L8
                    && d.icc_profile().expect("icc") == Some(prof)
            );
        }
    }

    let mut gif = Vec::new();
    {
        let mut e = image::codecs::gif::GifEncoder::new(&mut gif);
        for c in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            e.encode_frame(image::Frame::new(RgbaImage::from_pixel(2, 3, Rgba(c))))
                .expect("f");
        }
    }
    let anim_webp = vec![
        82, 73, 70, 70, 132, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 88, 10, 0, 0, 0, 2, 0, 0, 0, 1,
        0, 0, 2, 0, 0, 65, 78, 73, 77, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 65, 78, 77, 70, 40, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 100, 0, 0, 2, 86, 80, 56, 76, 15, 0, 0, 0, 47, 1, 128,
        0, 0, 7, 16, 253, 143, 254, 7, 34, 162, 255, 1, 0, 65, 78, 77, 70, 40, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 1, 0, 0, 2, 0, 0, 100, 0, 0, 0, 86, 80, 56, 76, 15, 0, 0, 0, 47, 1, 128, 0, 0, 7, 16,
        209, 255, 254, 7, 34, 162, 255, 1, 0,
    ];
    for bytes in [gif, anim_webp] {
        fs::write(&inp, bytes).expect("w");
        assert!(process(&inp, true).expect_err("anim").contains("Animated"));
    }
    for bad in [
        b"<html>e</html>".as_slice(),
        b"<svg/>",
        b"II*\0TIFF",
        b"\xff\xd8\xffbad",
    ] {
        fs::write(&inp, bad).expect("w");
        assert!(run(&inp, &out, true).is_err() && !out.exists());
    }
    fs::File::create(&inp)
        .expect("s")
        .set_len(MAX_INPUT_BYTES + 1)
        .expect("l");
    assert!(process(&inp, true).expect_err("sz").contains("32 MiB"));

    let mut huge = Vec::new();
    image::codecs::gif::GifEncoder::new(&mut huge)
        .encode_frame(image::Frame::new(RgbaImage::from_pixel(
            1,
            1,
            Rgba([0, 0, 0, 255]),
        )))
        .expect("g");
    huge[6..8].copy_from_slice(&5000u16.to_le_bytes());
    huge[8..10].copy_from_slice(&5000u16.to_le_bytes());
    fs::write(&inp, huge).expect("w");
    assert!(process(&inp, true).expect_err("px").contains("megapixel"));
}
