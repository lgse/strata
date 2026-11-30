// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_components::media_player::Chapter;
use strata_preview::sandbox::metadata::{Chapter as SandboxedChapter, MediaMetadata};

use super::video_details;

#[test]
fn video_details_maps_sorts_and_sanitizes_chapters_from_metadata() {
    let metadata = MediaMetadata::from_json(
        br#"{
            "streams": [{"codec_type": "video", "codec_name": "h264", "width": 1280, "height": 720}],
            "chapters": [
                {"start_time": "90.5", "end_time": "120", "tags": {"title": "End"}},
                {"start_time": "0", "end_time": "30", "tags": {"title": " Intro\u202e\n  reel "}},
                {"start_time": "30", "end_time": "90.5"},
                {"start_time": "60", "end_time": "10", "tags": {"title": "Reversed"}},
                {"start_time": "-5", "end_time": "10", "tags": {"title": "Negative"}}
            ],
            "format": {"duration": "120"}
        }"#,
        false,
    )
    .expect("parse metadata");

    let (details, chapters) = video_details(metadata, 1);
    assert_eq!(details.dimensions, Some((1280, 720)));
    assert_eq!(details.video_codec.as_deref(), Some("h264"));
    assert_eq!(details.sidecar_captions, 1);
    assert_eq!(
        chapters,
        vec![
            Chapter {
                start: Duration::ZERO,
                title: "Intro reel".into(),
            },
            Chapter {
                start: Duration::from_secs(30),
                title: String::new(),
            },
            Chapter {
                start: Duration::from_millis(90_500),
                title: "End".into(),
            },
        ]
    );
}

#[test]
fn non_finite_or_negative_chapter_starts_are_dropped() {
    let metadata = MediaMetadata {
        chapters: vec![
            SandboxedChapter {
                start: f64::NAN,
                end: 10.0,
                title: Some("NaN".into()),
            },
            SandboxedChapter {
                start: -1.0,
                end: 5.0,
                title: Some("Neg".into()),
            },
            SandboxedChapter {
                start: f64::INFINITY,
                end: f64::INFINITY,
                title: Some("Inf".into()),
            },
            SandboxedChapter {
                start: 12.0,
                end: 20.0,
                title: Some("Valid".into()),
            },
        ],
        ..MediaMetadata::default()
    };

    let (_, chapters) = video_details(metadata, 0);
    assert_eq!(
        chapters,
        vec![Chapter {
            start: Duration::from_secs(12),
            title: "Valid".into(),
        }]
    );
}
