// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use rune::Key;
use strata_components::media_player::{AudioTags, Details, MediaKind};
use strata_core::model::Location;
use strata_fs::services::SandboxedMedia;
use strata_preview::{
    media::storyboard as preview_storyboard,
    sandbox::{
        ParseOperation,
        media::{BUSY_ERROR, PeaksEvent, Session, StoryboardEvent},
    },
};

use super::{media_state as state, open_media as open, wait_media as shows, *};
use crate::{
    preview::media::{
        MEDIA_KEY, MockPeaks, MockStoryboard, PARSE_AUDIO_DETAILS, PARSE_VIDEO_DETAILS,
        START_DECODER, START_PEAKS, START_STORYBOARD, clear_audio_details_cache, clear_peaks_cache,
        clear_storyboard_cache, clear_video_details_cache,
    },
    test_support::PATIENCE,
};

thread_local! {
    static DECODER_GATE: AtomicBool = const { AtomicBool::new(false) };
    static SPAWN_AUDIO_ONLY: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    static SB_STARTS: AtomicUsize = const { AtomicUsize::new(0) };
    static PEAKS_STARTS: AtomicUsize = const { AtomicUsize::new(0) };
}

struct Hooks;
impl Drop for Hooks {
    fn drop(&mut self) {
        START_DECODER.set(None);
        START_STORYBOARD.set(None);
        START_PEAKS.set(None);
        PARSE_AUDIO_DETAILS.replace(None);
        PARSE_VIDEO_DETAILS.replace(None);
        clear_audio_details_cache();
        clear_video_details_cache();
        clear_storyboard_cache();
        clear_peaks_cache();
    }
}

fn gated_video_ogg(s: SandboxedMedia, t: u32) -> Result<Session, String> {
    if !DECODER_GATE.with(|g| g.load(Ordering::Acquire)) {
        return Err(BUSY_ERROR.to_owned());
    }
    SPAWN_AUDIO_ONLY.with_borrow_mut(|f| f.push(s.audio_only));
    make_stream(64, 48, true, 15_000_000, t)
}
fn pure_audio_stream(s: SandboxedMedia, t: u32) -> Result<Session, String> {
    SPAWN_AUDIO_ONLY.with_borrow_mut(|f| f.push(s.audio_only));
    make_stream(0, 0, true, 15_000_000, t)
}
fn mock_sb(_: SandboxedMedia, _: u32) -> Option<MockStoryboard> {
    SB_STARTS.with(|c| c.fetch_add(1, Ordering::AcqRel));
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(StoryboardEvent::Sheet(preview_storyboard::Sheet {
        width: 64,
        height: 48,
        count: 4,
        duration_us: 15_000_000,
    }));
    let _ = tx.send(StoryboardEvent::Finished);
    Some(MockStoryboard::new(rx, Arc::new(AtomicBool::new(false))))
}
fn mock_peaks(_: SandboxedMedia) -> Option<MockPeaks> {
    PEAKS_STARTS.with(|c| c.fetch_add(1, Ordering::AcqRel));
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(PeaksEvent::Finished);
    Some(MockPeaks::new(rx, Arc::new(AtomicBool::new(false))))
}

hosted_test!(
    audio_typed_container_promotes_only_when_real_video_stream_present,
    |h| {
        let _hooks = Hooks;
        DECODER_GATE.with(|g| g.store(false, Ordering::Release));
        SPAWN_AUDIO_ONLY.with_borrow_mut(Vec::clear);
        SB_STARTS.with(|c| c.store(0, Ordering::Release));
        PEAKS_STARTS.with(|c| c.store(0, Ordering::Release));
        START_DECODER.set(Some(gated_video_ogg));
        START_STORYBOARD.set(Some(mock_sb));
        START_PEAKS.set(Some(mock_peaks));

        let cover = png_rgba(4, 4, [20, 120, 220, 255]);
        let vcalls = Arc::new(AtomicUsize::new(0));
        let vc = vcalls.clone();
        PARSE_AUDIO_DETAILS.replace(Some(Arc::new(move |path, op, _| {
            let title = if path.file_name().and_then(|n| n.to_str()) == Some("clip.ogg") {
                "Ogg Clip"
            } else {
                "Evening Song"
            };
            match op {
                ParseOperation::AudioTags => Some(
                    format!(r#"{{"format":{{"tags":{{"title":"{title}","artist":"Tester"}}}}}}"#)
                        .into_bytes(),
                ),
                ParseOperation::AudioCover => Some(cover.clone()),
                _ => None,
            }
        })));
        PARSE_VIDEO_DETAILS.replace(Some(Arc::new(move |_, op, _| {
            if op != ParseOperation::MediaMetadata { return None; }
            vc.fetch_add(1, Ordering::AcqRel);
            Some(br#"{"streams":[{"codec_type":"video","codec_name":"theora","width":64,"height":48},{"codec_type":"audio","codec_name":"vorbis","channels":2}],"chapters":[{"start_time":"0","end_time":"5","tags":{"title":"Opening"}}],"format":{"duration":"15"}}"#.to_vec())
        })));

        let (p, dir) = open(
            &mut h,
            &[("clip.ogg", "OggS"), ("song.ogg", "OggS")],
            "clip.ogg",
            "audio/ogg",
        );

        // 1. Ogg with video promotes from audio view, moves focus, loads storyboard/chapters, clears audio_only on seek.
        shows(
            &mut h,
            |s| {
                s.clip().kind == MediaKind::Audio
                    && s.art().is_some()
                    && s.tags().title.as_deref() == Some("Ogg Clip")
            },
            "audio",
        );
        focus_key(&mut h, MEDIA_KEY);

        DECODER_GATE.with(|g| g.store(true, Ordering::Release));
        shows(
            &mut h,
            |s| {
                s.clip().kind == MediaKind::Video
                    && s.has_frame()
                    && matches!(s.details(), Details::Ready(_))
            },
            "promoted",
        );
        assert!(
            h.run_until(PATIENCE, |_| SB_STARTS.with(|c| c.load(Ordering::Acquire))
                > 0)
        );
        while h.turn() {}

        let m = state(&h).unwrap();
        assert!(
            m.art().is_none()
                && m.tags() == &AudioTags::default()
                && m.chapters().len() == 1
                && m.chapters()[0].title == "Opening"
                && has_element_key(&h, "preview-media-frame")
                && !has_element_key(&h, "preview-media-spectrum")
                && focused_key(&h).as_deref() == Some("preview-media-frame")
                && SPAWN_AUDIO_ONLY.with_borrow(|f| f.first().copied()) == Some(true)
        );
        let before = SPAWN_AUDIO_ONLY.with_borrow(Vec::len);
        key(&mut h, Key::Right);
        assert!(
            h.run_until(PATIENCE, |_| SPAWN_AUDIO_ONLY.with_borrow(Vec::len)
                > before)
        );
        assert_eq!(
            SPAWN_AUDIO_ONLY.with_borrow(|f| f.last().copied()),
            Some(false)
        );

        // 2. Pure audio ogg stays in audio view without video details or storyboard.
        let (sb0, vc0) = (
            SB_STARTS.with(|c| c.load(Ordering::Acquire)),
            vcalls.load(Ordering::Acquire),
        );
        START_DECODER.set(Some(pure_audio_stream));
        select(&mut h, &Location::local(dir.path().join("song.ogg")));
        answer_media(&mut h, &p, 1, "song.ogg", "audio/ogg", false);
        shows(
            &mut h,
            |s| {
                s.clip().kind == MediaKind::Audio
                    && s.duration() == Some(Duration::from_secs(15))
                    && s.art().is_some()
            },
            "pure",
        );
        assert!(h.run_until(
            PATIENCE,
            |_| PEAKS_STARTS.with(|c| c.load(Ordering::Acquire)) > 0
        ));
        while h.turn() {}
        assert!(
            !state(&h).unwrap().has_frame()
                && !has_element_key(&h, "preview-media-frame")
                && SB_STARTS.with(|c| c.load(Ordering::Acquire)) == sb0
                && vcalls.load(Ordering::Acquire) == vc0
        );
    }
);
