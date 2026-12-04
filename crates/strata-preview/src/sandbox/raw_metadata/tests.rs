// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn raw_metadata_round_trips_sanitizes_and_matches_extensions() {
    let meta = RawMetadata {
        dimensions: Some((4000, 6000)),
        camera: Some("Canon EOS R5".into()),
        lens: Some("RF 50mm F1.8".into()),
        focal_length: Some(50.0),
        shutter_speed: Some(1.0 / 125.0),
        iso: Some(400.0),
        gps: Some((-37.5, -122.25)),
    };
    assert_eq!(
        RawMetadata::from_json(&serde_json::to_vec(&meta).expect("j")).expect("p"),
        meta
    );
    assert_eq!(
        RawMetadata::from_json(b"{}").expect("e"),
        RawMetadata::default()
    );
    assert_eq!(
        RawMetadata::from_json(br#"{"gps":[0,0],"owner":"private"}"#)
            .expect("z")
            .gps,
        Some((0.0, 0.0))
    );

    for bad in [
        b"null".as_slice(),
        b"[]",
        b"not json",
        br#"{"gps":[1]}"#,
        br#"{"iso":"400"}"#,
    ] {
        assert!(RawMetadata::from_json(bad).is_err());
    }
    assert!(RawMetadata::from_json(&vec![b' '; MAX_METADATA_BYTES as usize + 1]).is_err());
    for inv in [
        serde_json::json!({"dimensions":[0,100],"camera":"\u{001b}[31m","lens":"\u{202e}spoof","focal_length":-1,"shutter_speed":0,"iso":100_000_001,"gps":[91,0]}),
        serde_json::json!({"dimensions":[1_000_001,100],"camera":" ","lens":"x".repeat(257),"focal_length":100_001,"shutter_speed":604_801,"iso":-1,"gps":[0,181]}),
    ] {
        assert_eq!(
            RawMetadata::from_json(&serde_json::to_vec(&inv).expect("j")).expect("s"),
            RawMetadata::default()
        );
    }
    for (n, e) in [
        ("a.NEF", true),
        ("a.cR3", true),
        ("a.3fr", true),
        ("a.x3f", true),
        ("a.DNG", true),
        ("a.jpg", false),
        ("a.tiff", false),
        ("a.dng.jpg", false),
        ("dng", false),
        ("", false),
    ] {
        assert_eq!(is_raw(Path::new(n)), e, "{n}");
    }
}
