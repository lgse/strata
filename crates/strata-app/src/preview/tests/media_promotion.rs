// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use rune::{Key, Mods, Tx};
use strata_components::media_player::{AudioTags, Chapter, Details, MediaKind, MediaState};
use strata_core::model::Location;
use strata_fs::services::{MediaPreviewSize, PreviewContent, SandboxedMedia};
use strata_preview::{
    media::{Header, storyboard as preview_storyboard},
    sandbox::{
        MediaPreviewBackend, ParseOperation,
        media::{BUSY_ERROR, PeaksEvent, Session, StoryboardEvent, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, focused_key, press,
    provider::{Recorded, install, listed_with},
    select, space,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::media::{
        MEDIA_KEY, MockPeaks, MockStoryboard, PARSE_AUDIO_DETAILS, PARSE_VIDEO_DETAILS,
        START_DECODER, START_PEAKS, START_STORYBOARD, clear_audio_details_cache, clear_peaks_cache,
        clear_storyboard_cache, clear_video_details_cache,
    },
    test_support::{PATIENCE, hosted},
};

thread_local! {
    static DECODER_GATE: AtomicBool = const { AtomicBool::new(false) };
    static SPAWN_AUDIO_ONLY: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    static STORYBOARD_STARTS: AtomicUsize = const { AtomicUsize::new(0) };
    static PEAKS_STARTS: AtomicUsize = const { AtomicUsize::new(0) };
}

fn state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn shows(host: &mut Offscreen, done: impl Fn(&MediaState) -> bool, what: &str) {
    let shown = host.run_until(PATIENCE, |host| state(host).is_some_and(&done));
    assert!(
        shown,
        "the media player: {what}: {:?}",
        state(host).map(|s| (
            s.clip().kind,
            s.has_frame(),
            s.art().is_some(),
            s.details().clone(),
            s.error().map(|e| e.detail.clone()),
        ))
    );
}

fn has_element(host: &mut Offscreen, key: &str) -> bool {
    host.runtime()
        .elements()
        .iter()
        .any(|element| element.key.as_deref() == Some(key))
}

fn solid_png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .expect("encode png");
    out.into_inner()
}

fn sandboxed(path: PathBuf) -> PreviewContent {
    PreviewContent::SandboxedMedia {
        media: SandboxedMedia {
            path,
            size: MediaPreviewSize::new(320, 180),
            backend: MediaPreviewBackend::Software,
            input_owner: None,
            audio_only: false,
        },
    }
}

fn open(
    host: &mut Offscreen,
    files: &[(&str, &str)],
    name: &str,
    content_type: &str,
) -> (Recorded, tempfile::TempDir) {
    let provider = Recorded::default();
    install(host, &provider);
    let folder = listed_with(host, files);
    disable_auto_preview(host);
    select(host, &Location::local(folder.path().join(name)));
    focus_view(host);
    space(host);
    provider.wait_for(host, 0);
    provider.answer_as(0, content_type, sandboxed(folder.path().join(name)));
    (provider, folder)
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

fn gated_video_ogg(source: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    if !DECODER_GATE.with(|open| open.load(Ordering::Acquire)) {
        return Err(BUSY_ERROR.to_owned());
    }
    SPAWN_AUDIO_ONLY.with_borrow_mut(|flags| flags.push(source.audio_only));
    fixtures::stream(Header {
        width: 64,
        height: 48,
        audio: true,
        duration_us: 15_000_000,
        start_tick,
        raw_video: false,
    })
}

fn pure_audio_stream(source: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    SPAWN_AUDIO_ONLY.with_borrow_mut(|flags| flags.push(source.audio_only));
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 15_000_000,
        start_tick,
        raw_video: false,
    })
}

fn mock_storyboard(_: SandboxedMedia, _: u32) -> Option<MockStoryboard> {
    STORYBOARD_STARTS.with(|count| count.fetch_add(1, Ordering::AcqRel));
    let (sender, receiver) = mpsc::channel();
    let sheet = preview_storyboard::Sheet {
        width: 64,
        height: 48,
        count: 4,
        duration_us: 15_000_000,
    };
    let _ = sender.send(StoryboardEvent::Sheet(sheet));
    let _ = sender.send(StoryboardEvent::Finished);
    Some(MockStoryboard::new(
        receiver,
        Arc::new(AtomicBool::new(false)),
    ))
}

fn mock_peaks(_: SandboxedMedia) -> Option<MockPeaks> {
    PEAKS_STARTS.with(|count| count.fetch_add(1, Ordering::AcqRel));
    let (sender, receiver) = mpsc::channel();
    let _ = sender.send(PeaksEvent::Finished);
    Some(MockPeaks::new(receiver, Arc::new(AtomicBool::new(false))))
}

#[test]
fn audio_typed_container_with_video_stream_promotes_to_video_view() {
    hosted(
        MODULE,
        "media_promotion::audio_typed_container_with_video_stream_promotes_to_video_view",
        |mut host| {
            let _hooks = Hooks;
            DECODER_GATE.with(|open| open.store(false, Ordering::Release));
            SPAWN_AUDIO_ONLY.with_borrow_mut(Vec::clear);
            STORYBOARD_STARTS.with(|count| count.store(0, Ordering::Release));
            PEAKS_STARTS.with(|count| count.store(0, Ordering::Release));
            START_DECODER.set(Some(gated_video_ogg));
            START_STORYBOARD.set(Some(mock_storyboard));
            START_PEAKS.set(Some(mock_peaks));

            let cover = solid_png([20, 120, 220]);
            PARSE_AUDIO_DETAILS.replace(Some(Arc::new(move |_, op, _| match op {
                ParseOperation::AudioTags => {
                    Some(br#"{"format":{"tags":{"title":"Ogg Clip","artist":"Tester"}}}"#.to_vec())
                }
                ParseOperation::AudioCover => Some(cover.clone()),
                _ => None,
            })));
            PARSE_VIDEO_DETAILS.replace(Some(Arc::new(|_, op, _| {
                (op == ParseOperation::MediaMetadata).then(|| {
                    br#"{
                        "streams": [
                            {"codec_type": "video", "codec_name": "theora", "width": 64, "height": 48},
                            {"codec_type": "audio", "codec_name": "vorbis", "channels": 2}
                        ],
                        "chapters": [
                            {"start_time": "0", "end_time": "5", "tags": {"title": "Opening"}},
                            {"start_time": "5", "end_time": "15", "tags": {"title": "Scene Two"}}
                        ],
                        "format": {"duration": "15"}
                    }"#
                    .to_vec()
                })
            })));

            let (_provider, _folder) =
                open(&mut host, &[("clip.ogg", "OggS")], "clip.ogg", "audio/ogg");

            // While waiting for the decoder, the audio view shows tags and cover art.
            shows(
                &mut host,
                |s| {
                    s.clip().kind == MediaKind::Audio
                        && s.art().is_some()
                        && s.tags().title.as_deref() == Some("Ogg Clip")
                },
                "initial audio view with tags and artwork before prepare",
            );

            // Focus the audio player body before promotion so focus handoff is exercised.
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus(MEDIA_KEY.to_owned(), true);
            });
            while host.turn() {}
            assert_eq!(focused_key(&mut host).as_deref(), Some(MEDIA_KEY));

            // Allow the decoder to prepare with a real video stream.
            DECODER_GATE.with(|open| open.store(true, Ordering::Release));
            shows(
                &mut host,
                |s| {
                    s.clip().kind == MediaKind::Video
                        && s.has_frame()
                        && matches!(s.details(), Details::Ready(_))
                },
                "promoted video view with frame and probed video details",
            );
            let storyboard_started = host.run_until(PATIENCE, |_| {
                STORYBOARD_STARTS.with(|count| count.load(Ordering::Acquire)) > 0
            });
            assert!(storyboard_started, "promoted video requests a storyboard");
            while host.turn() {}

            let media = state(&host).expect("media state");
            assert_eq!(media.clip().kind, MediaKind::Video);
            assert!(
                media.art().is_none(),
                "audio cover art cleared on promotion"
            );
            assert_eq!(
                media.tags(),
                &AudioTags::default(),
                "audio tags cleared on promotion"
            );
            assert_eq!(
                media.chapters(),
                &[
                    Chapter {
                        start: Duration::ZERO,
                        title: "Opening".into(),
                    },
                    Chapter {
                        start: Duration::from_secs(5),
                        title: "Scene Two".into(),
                    },
                ]
            );
            assert!(
                has_element(&mut host, "preview-media-frame"),
                "video frame surface is mounted after promotion"
            );
            assert!(
                !has_element(&mut host, "preview-media-spectrum"),
                "audio spectrum is removed after promotion"
            );
            assert!(
                !has_element(&mut host, "preview-media-record"),
                "audio record art is removed after promotion"
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("preview-media-frame"),
                "keyboard focus transfers from audio root to video frame"
            );

            // Initial probe used audio_only=true (SkipArtwork); seeking after promotion clears it.
            assert_eq!(
                SPAWN_AUDIO_ONLY.with_borrow(|flags| flags.first().copied()),
                Some(true),
                "initial probe skips attached cover art"
            );
            let spawns_before_seek = SPAWN_AUDIO_ONLY.with_borrow(Vec::len);
            press(&mut host, Key::Right, Mods::default());
            let seek_spawned = host.run_until(PATIENCE, |_| {
                SPAWN_AUDIO_ONLY.with_borrow(Vec::len) > spawns_before_seek
            });
            assert!(seek_spawned, "seeking after promotion restarts the decoder");
            assert_eq!(
                SPAWN_AUDIO_ONLY.with_borrow(|flags| flags.last().copied()),
                Some(false),
                "promoted stream clears audio_only for subsequent decodes"
            );
        },
    );
}

#[test]
fn audio_container_without_real_video_stays_in_audio_view() {
    hosted(
        MODULE,
        "media_promotion::audio_container_without_real_video_stays_in_audio_view",
        |mut host| {
            let _hooks = Hooks;
            SPAWN_AUDIO_ONLY.with_borrow_mut(Vec::clear);
            STORYBOARD_STARTS.with(|count| count.store(0, Ordering::Release));
            PEAKS_STARTS.with(|count| count.store(0, Ordering::Release));
            START_DECODER.set(Some(pure_audio_stream));
            START_STORYBOARD.set(Some(mock_storyboard));
            START_PEAKS.set(Some(mock_peaks));

            let cover = solid_png([180, 90, 40]);
            let video_details_calls = Arc::new(AtomicUsize::new(0));
            let calls = video_details_calls.clone();
            PARSE_AUDIO_DETAILS.replace(Some(Arc::new(move |_, op, _| match op {
                ParseOperation::AudioTags => Some(
                    br#"{"format":{"tags":{"title":"Evening Song","artist":"Acoustic"}}}"#.to_vec(),
                ),
                ParseOperation::AudioCover => Some(cover.clone()),
                _ => None,
            })));
            PARSE_VIDEO_DETAILS.replace(Some(Arc::new(move |_, _, _| {
                calls.fetch_add(1, Ordering::AcqRel);
                None
            })));

            let (_provider, _folder) =
                open(&mut host, &[("song.ogg", "OggS")], "song.ogg", "audio/ogg");

            shows(
                &mut host,
                |s| {
                    s.duration() == Some(Duration::from_secs(15))
                        && s.art().is_some()
                        && s.tags().title.as_deref() == Some("Evening Song")
                },
                "pure audio prepared with album art and tags intact",
            );
            let peaks_started = host.run_until(PATIENCE, |_| {
                PEAKS_STARTS.with(|count| count.load(Ordering::Acquire)) > 0
            });
            assert!(peaks_started, "audio preview starts waveform peaks");
            while host.turn() {}

            let media = state(&host).expect("media state");
            assert_eq!(media.clip().kind, MediaKind::Audio);
            assert!(!media.has_frame());
            assert!(media.art().is_some());
            assert_eq!(media.tags().title.as_deref(), Some("Evening Song"));
            assert!(
                !has_element(&mut host, "preview-media-frame"),
                "pure audio does not mount video frame"
            );
            assert_eq!(
                STORYBOARD_STARTS.with(|count| count.load(Ordering::Acquire)),
                0,
                "pure audio never starts a video storyboard"
            );
            assert_eq!(
                video_details_calls.load(Ordering::Acquire),
                0,
                "pure audio never probes video details"
            );
        },
    );
}
