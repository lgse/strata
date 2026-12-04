// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn image_detection_bmp_validation_filename_clamping_and_cancellation() {
    let dir = tempfile::tempdir().expect("dir");
    let p = dir.path().join("photo.PNG");
    for (b, exp) in [
        (b"\xff\xd8\xffdata".as_slice(), Some(ImageKind::Jpeg)),
        (b"GIF89a", Some(ImageKind::Gif)),
        (b"<html>error</html>", None),
        (b"II*\0TIFF", None),
        (b"Bitmap notes", None),
        (b"BMW", None),
    ] {
        fs::write(&p, b).expect("w");
        assert_eq!(detect(&p), exp);
    }

    let mut bmp = [0u8; 32];
    bmp[..2].copy_from_slice(b"BM");
    for (sz, exp) in [
        (12u32, Some(ImageKind::Bmp)),
        (40, Some(ImageKind::Bmp)),
        (52, Some(ImageKind::Bmp)),
        (56, Some(ImageKind::Bmp)),
        (108, Some(ImageKind::Bmp)),
        (124, Some(ImageKind::Bmp)),
        (0, None),
        (13, None),
        (128, None),
    ] {
        bmp[14..18].copy_from_slice(&sz.to_le_bytes());
        fs::write(&p, bmp).expect("w");
        assert_eq!(detect(&p), exp, "DIB {sz}");
    }
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    for i in 6..10 {
        bmp[i] = 1;
        fs::write(&p, bmp).expect("w");
        assert_eq!(detect(&p), None);
        bmp[i] = 0;
    }
    fs::write(&p, &bmp[..17]).expect("w");
    assert_eq!(detect(&p), None);

    let long_in = dir.path().join(format!("{}.x", "€".repeat(84)));
    let long_out = with_extension(&long_in, "png");
    fs::write(&long_out, b"PNG").expect("w");
    assert!(
        long_out.parent() == long_in.parent()
            && long_out.extension().and_then(|e| e.to_str()) == Some("png")
    );

    let (inp, out) = (dir.path().join("in.jpg"), dir.path().join("out.png"));
    fs::write(&inp, b"\xff\xd8\xff").expect("w");
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(
        convert(&inp, &out, &cancel)
            .expect_err("c")
            .contains("Preview cancelled")
            && inp.exists()
    );
}
