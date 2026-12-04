// SPDX-License-Identifier: MIT

use super::*;

fn ascii(v: &str) -> Value {
    Value::Ascii(vec![v.as_bytes().to_vec()])
}
fn rats(v: &[(u32, u32)]) -> Value {
    Value::Rational(
        v.iter()
            .map(|&(num, denom)| exif::Rational { num, denom })
            .collect(),
    )
}

fn encode(fields: Vec<(Tag, Value)>, le: bool) -> Vec<u8> {
    let fs: Vec<_> = fields
        .into_iter()
        .map(|(tag, value)| exif::Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        })
        .collect();
    let mut w = exif::experimental::Writer::new();
    for f in &fs {
        w.push_field(f);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    w.write(&mut out, le).expect("exif");
    out.into_inner()
}

#[test]
fn identify_exif_gps_and_dng_crop_metadata() {
    let m = parse_identify(
        "Camera: Canon EOS R5 ID: 0x123\nEXIF:\n\tLens: RF 50mm F1.8\nMakernotes:\n\tLens: \nISO speed: 400\nShutter: 1/125.0\nFocal length: 50.0 mm\nThumb size: 160 x 120\nImage size: 6000 x 4000\nOutput size: 4000 x 6000\nImage flip: 6\n",
    );
    assert!(
        m.dimensions == Some((4000, 6000))
            && m.camera.as_deref() == Some("Canon EOS R5")
            && m.lens.as_deref() == Some("RF 50mm F1.8")
    );
    assert!(m.focal_length == Some(50.0) && m.shutter_speed == Some(0.008) && m.iso == Some(400.0));
    assert_eq!(
        parse_identify("Thumb size: 160 x 120\n"),
        RawMetadata::default()
    );
    let dc =
        parse_identify("Camera: Nikon Nikon D850\nOutput size: 4000 x 6000\nShutter: 2.0 sec\n");
    assert!(dc.camera.as_deref() == Some("Nikon D850") && dc.shutter_speed == Some(2.0));
    assert_eq!(
        parse_identify("Camera: Nikon NikonX D850\n")
            .camera
            .as_deref(),
        Some("Nikon NikonX D850")
    );

    for (v, h, lat, exp) in [
        ([(12, 1), (30, 1), (0, 1)], "N", true, Some(12.5)),
        ([(180, 1), (0, 1), (0, 1)], "E", false, Some(180.0)),
        ([(1, 0), (0, 1), (0, 1)], "N", true, None),
        ([(90, 1), (0, 1), (1, 1)], "N", true, None),
        ([(0, 1), (0, 1), (0, 1)], "E", true, None),
    ] {
        assert_eq!(coordinate(&rats(&v), h, lat), exp);
    }

    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("m.dng");
    for le in [true, false] {
        let bytes = encode(
            vec![
                (Tag::ImageWidth, Value::Long(vec![6000])),
                (Tag::ImageLength, Value::Long(vec![4000])),
                (Tag::Orientation, Value::Short(vec![6])),
                (Tag::Make, ascii("Canon")),
                (Tag::Model, ascii("Canon EOS R5")),
                (Tag::LensModel, ascii("RF 50mm F1.8")),
                (Tag::FocalLength, rats(&[(50, 1)])),
                (Tag::ExposureTime, rats(&[(1, 125)])),
                (Tag::PhotographicSensitivity, Value::Short(vec![400])),
                (Tag::GPSLatitude, rats(&[(37, 1), (30, 1), (0, 1)])),
                (Tag::GPSLatitudeRef, ascii("S")),
                (Tag::GPSLongitude, rats(&[(122, 1), (15, 1), (0, 1)])),
                (Tag::GPSLongitudeRef, ascii("W")),
            ],
            le,
        );
        std::fs::write(&path, bytes).expect("w");
        let r = RawMetadata::from_json(&read(&path).expect("r")).expect("j");
        assert!(
            r.dimensions == Some((4000, 6000))
                && r.camera.as_deref() == Some("Canon EOS R5")
                && r.gps == Some((-37.5, -122.25))
        );
    }

    let parse = |fs| parse_exif(&exif::Reader::new().read_raw(encode(fs, true)).expect("e"));
    let mut fs = vec![
        (Tag::ImageWidth, Value::Long(vec![160])),
        (Tag::ImageLength, Value::Long(vec![120])),
        (NEW_SUBFILE_TYPE, Value::Long(vec![1])),
        (Tag::PhotographicSensitivity, Value::Short(vec![65535])),
    ];
    assert_eq!(parse(fs.clone()).dimensions, None);
    fs.extend([
        (Tag::PixelXDimension, Value::Long(vec![6032])),
        (Tag::PixelYDimension, Value::Long(vec![4032])),
    ]);
    assert_eq!(parse(fs.clone()).dimensions, Some((6032, 4032)));
    fs.extend([
        (DEFAULT_CROP_SIZE, rats(&[(6000, 1), (4000, 1)])),
        (Tag::ISOSpeed, Value::Long(vec![102400])),
        (Tag::Orientation, Value::Short(vec![8])),
    ]);
    let c = parse(fs);
    assert!(c.dimensions == Some((4000, 6000)) && c.iso == Some(102400.0));

    let broken = dir.path().join("b.nef");
    std::fs::write(&broken, b"not RAW").expect("w");
    assert_eq!(
        RawMetadata::from_json(&read(&broken).expect("r")).expect("j"),
        RawMetadata::default()
    );
}
