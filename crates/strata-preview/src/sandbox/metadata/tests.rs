// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn media_metadata_and_audio_tags_parse_sanitize_and_cap_fields() {
    let v = MediaMetadata::from_json(
        br#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1920,"height":1080,"avg_frame_rate":"30000/1001","side_data_list":[{"rotation":-90}]},{"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}],"format":{"duration":"125.5","bit_rate":"2500000"}}"#,
        false,
    ).expect("v");
    assert!(
        v.dimensions == Some((1080, 1920))
            && v.duration == Some(125.5)
            && v.bitrate == Some(2_500_000.0)
    );
    assert!(
        v.video_codec.as_deref() == Some("h264")
            && v.audio_codec.as_deref() == Some("aac")
            && v.channels == Some(2)
    );
    assert!((v.frame_rate.expect("fps") - 29.97003).abs() < 0.00001);

    let cov = MediaMetadata::from_json(br#"{"streams":[{"codec_type":"video","codec_name":"mjpeg","width":600,"height":600,"disposition":{"attached_pic":1}},{"codec_type":"audio","codec_name":"flac","duration":"20.25"}]}"#, false).expect("cov");
    assert!(
        cov.dimensions.is_none()
            && cov.video_codec.is_none()
            && cov.audio_codec.as_deref() == Some("flac")
            && cov.duration == Some(20.25)
    );

    let mut multi = serde_json::json!({"streams":[{"codec_type":"video","duration":"2"},{"codec_type":"audio","duration":"10"},{"codec_type":"subtitle","duration":"30"},{"codec_type":"video","duration":"100","disposition":{"attached_pic":1}}]});
    for (dur, exp) in [("N/A", 10.0), ("999999999999", 10.0), ("12", 12.0)] {
        multi["format"] = serde_json::json!({"duration": dur});
        assert_eq!(
            MediaMetadata::from_json(&serde_json::to_vec(&multi).expect("j"), false)
                .expect("p")
                .duration,
            Some(exp)
        );
    }

    let still = MediaMetadata::from_json(br#"{"streams":[{"codec_type":"video","width":4000,"height":3000,"codec_name":"png","avg_frame_rate":"25/1"}],"format":{"duration":"0.04"}}"#, true).expect("s");
    assert_eq!(
        still,
        MediaMetadata {
            dimensions: Some((4000, 3000)),
            ..Default::default()
        }
    );

    for bad in [b"bad".as_slice(), b"{}", b"{\"streams\":null}"] {
        assert!(MediaMetadata::from_json(bad, false).is_err());
    }
    assert!(MediaMetadata::from_json(&vec![b' '; MAX_METADATA_BYTES as usize + 1], false).is_err());
    let san = MediaMetadata::from_json(br#"{"streams":[{"codec_type":"video","width":0,"height":1080,"codec_name":"<bad>\n","avg_frame_rate":"1/0"},{"codec_type":"audio","sample_rate":"NaN","channels":0}],"format":{"duration":"inf","bit_rate":"-1"}}"#, false).expect("san");
    assert_eq!(san, MediaMetadata::default());

    let hdr = MediaMetadata::from_json(
        br#"{"streams":[{"codec_type":"video","codec_name":"hevc","width":3840,"height":2160,"pix_fmt":"yuv420p10le","color_transfer":"smpte2084"},{"codec_type":"audio","channels":6,"channel_layout":"5.1(side)"},{"codec_type":"subtitle","tags":{"LANGUAGE":"ENG"}},{"codec_type":"subtitle","tags":{"language":"und"}}],"chapters":[{"start_time":"0","end_time":"60.5","tags":{"title":" Intro\u202e\n  reel "}},{"start_time":"60.5","end_time":"10"},{"start_time":"-1","end_time":"5"},{"start_time":"120","end_time":"180"}],"format":{"duration":"180"}}"#,
        false,
    ).expect("hdr");
    assert!(
        hdr.pixel_format.as_deref() == Some("yuv420p10le")
            && hdr.color_transfer.as_deref() == Some("smpte2084")
            && hdr.channel_layout.as_deref() == Some("5.1(side)")
    );
    assert_eq!(
        hdr.chapters,
        [
            Chapter {
                start: 0.0,
                end: 60.5,
                title: Some("Intro reel".into())
            },
            Chapter {
                start: 120.0,
                end: 180.0,
                title: None
            }
        ]
    );
    assert_eq!(
        hdr.subtitle_tracks,
        [
            SubtitleTrack {
                language: Some("eng".into())
            },
            SubtitleTrack { language: None }
        ]
    );

    let many: Vec<_> = (0..MAX_CHAPTERS + 5)
        .map(|i| serde_json::json!({"start_time": i, "end_time": i + 1}))
        .collect();
    let capped = MediaMetadata::from_json(
        &serde_json::to_vec(&serde_json::json!({"streams":[],"chapters":many,"format":{}}))
            .expect("j"),
        false,
    )
    .expect("m");
    assert_eq!(capped.chapters.len(), MAX_CHAPTERS);

    let mp3 = AudioTags::from_json(br#"{"streams":[{}],"format":{"tags":{"title":"Night Drive","artist":"Layers","album":"OST","track":"3/12"}}}"#).expect("mp3");
    assert!(
        mp3.title.as_deref() == Some("Night Drive")
            && mp3.artist.as_deref() == Some("Layers")
            && mp3.track == Some(3)
            && mp3.track_total == Some(12)
    );
    let opus = AudioTags::from_json(br#"{"streams":[{"tags":{"TITLE":"Night","ALBUM_ARTIST":"Various","track":"03","TRACKTOTAL":"12"}}],"format":{}}"#).expect("opus");
    assert!(
        opus.artist.as_deref() == Some("Various")
            && opus.track == Some(3)
            && opus.track_total == Some(12)
    );
    let dirty = AudioTags::from_json(serde_json::json!({"format":{"tags":{"title":"\u{202e}evil\u{7}  name\n","artist":"  ","album":"x".repeat(500),"track":"0/12"}},"streams":[]}).to_string().as_bytes()).expect("d");
    assert!(
        dirty.title.as_deref() == Some("evil name")
            && dirty.artist.is_none()
            && dirty.track.is_none()
    );
    let alb = dirty.album.expect("alb");
    assert!(alb.chars().count() == 200 && alb.ends_with('…'));
    let low =
        AudioTags::from_json(br#"{"format":{"tags":{"track":"9/4"}},"streams":[]}"#).expect("low");
    assert!(low.track == Some(9) && low.track_total.is_none());
}
