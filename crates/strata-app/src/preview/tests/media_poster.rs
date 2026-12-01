// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self, Sender},
    },
    time::Duration,
};

use rune::Tx;
use strata_components::{
    media_player::{MediaKind, MediaState},
    thumbnails::Outcome,
};
use strata_core::model::Location;
use strata_fs::services::{MediaPreviewSize, PreviewContent, SandboxedMedia};
use strata_preview::{
    media::{Header, storyboard as preview_storyboard},
    sandbox::{
        MediaPreviewBackend,
        media::{Session, StoryboardEvent, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view,
    provider::{Recorded, install, listed_with},
    select, space,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::media::{
        MEDIA_KEY, MockStoryboard, START_DECODER, START_STORYBOARD, clear_storyboard_cache,
        forget_position, remember_position,
    },
    shell,
    test_support::{PATIENCE, hosted},
    thumbnails::{self, Made},
};

const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";
const MP3: &str = "ID3\u{3}\0\0\0\0\0\0";
const GIF: &str = "GIF89a\u{1}\0\u{1}\0\0\0\0;";

thread_local! {
    static FRAME_GATE: RefCell<Option<mpsc::Receiver<()>>> = const { RefCell::new(None) };
    static STORYBOARD_SENDERS: RefCell<Vec<Sender<StoryboardEvent>>> = const { RefCell::new(Vec::new()) };
}

struct PosterHooks {
    positions: Vec<PathBuf>,
}

impl PosterHooks {
    fn new() -> Self {
        clear_storyboard_cache();
        FRAME_GATE.with_borrow_mut(|slot| *slot = None);
        STORYBOARD_SENDERS.with_borrow_mut(Vec::clear);
        START_DECODER.set(None);
        START_STORYBOARD.set(None);
        Self {
            positions: Vec::new(),
        }
    }

    fn track_position(&mut self, path: PathBuf) {
        self.positions.push(path);
    }
}

impl Drop for PosterHooks {
    fn drop(&mut self) {
        START_DECODER.set(None);
        START_STORYBOARD.set(None);
        FRAME_GATE.with_borrow_mut(|slot| *slot = None);
        STORYBOARD_SENDERS.with_borrow_mut(Vec::clear);
        clear_storyboard_cache();
        for path in &self.positions {
            forget_position(path);
        }
    }
}

fn gated_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    let release = FRAME_GATE
        .with_borrow_mut(Option::take)
        .expect("frame release channel installed");
    fixtures::gated_stream(
        Header {
            width: 64,
            height: 36,
            audio: false,
            duration_us: 10_000_000,
            start_tick,
            raw_video: false,
        },
        release,
    )
}

fn gated_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    let release = FRAME_GATE
        .with_borrow_mut(Option::take)
        .expect("frame release channel installed");
    fixtures::gated_stream(
        Header {
            width: 0,
            height: 0,
            audio: true,
            duration_us: 10_000_000,
            start_tick,
            raw_video: false,
        },
        release,
    )
}

fn fast_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 64,
        height: 36,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn mock_storyboard(_: SandboxedMedia, _: u32) -> Option<MockStoryboard> {
    let (sender, receiver) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    STORYBOARD_SENDERS.with_borrow_mut(|senders| senders.push(sender));
    Some(MockStoryboard::new(receiver, cancelled))
}

fn arm_frame_gate() -> Sender<()> {
    let (tx, rx) = mpsc::channel();
    FRAME_GATE.with_borrow_mut(|slot| *slot = Some(rx));
    tx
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

fn media_state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn wait_media(host: &mut Offscreen, done: impl Fn(&MediaState) -> bool, what: &str) {
    let ok = host.run_until(PATIENCE, |host| media_state(host).is_some_and(&done));
    assert!(
        ok,
        "media player: {what}; state={:?}",
        media_state(host).map(|s| (
            s.clip().kind,
            s.has_frame(),
            s.stand_in_shown(),
            s.poster().map(rune::Pixels::size),
            s.aspect(),
            s.error().map(|e| e.detail.clone()),
        ))
    );
}

fn has_key(host: &mut Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn wait_cached_thumbnail(host: &mut Offscreen, name: &str) -> rune::Pixels {
    let ready = host.run_until(PATIENCE, |host| {
        let Some(entry) = (0..)
            .map_while(|at| host.app().browser.entry_at(0, at))
            .find(|entry| entry.display_name == name)
        else {
            return false;
        };
        thumbnails::cached(host.app(), &entry).is_some()
    });
    let entry = (0..)
        .map_while(|at| host.app().browser.entry_at(0, at))
        .find(|entry| entry.display_name == name)
        .expect("listed entry");
    let (key, _) = thumbnails::classify(&entry);
    assert!(
        ready,
        "cached browser thumbnail for {name}; enabled={} key={key:?} state={:?} stats={:?} pool={:?}",
        shell::thumbnails(host.app()).enabled(),
        key.map(|k| shell::thumbnails(host.app()).state(k)),
        shell::thumbnails(host.app()).stats(),
        thumbnails::pool_counts(),
    );
    thumbnails::cached(host.app(), &entry)
        .expect("cached browser thumbnail")
        .0
}

fn set_reduce_motion(host: &mut Offscreen, reduce: bool) {
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| settings.reduce_motion = reduce);
    });
    while host.turn() {}
}

#[test]
fn video_shows_cached_thumbnail_as_stand_in_poster_until_first_frame_arrives() {
    hosted(
        MODULE,
        "media_poster::video_shows_cached_thumbnail_as_stand_in_poster_until_first_frame_arrives",
        |mut host| {
            let _hooks = PosterHooks::new();
            let _render_guard = thumbnails::install_test_render(|_, _| {
                Made::from(Outcome::Ready {
                    width: 16,
                    height: 9,
                    rgba: vec![77; 16 * 9 * 4],
                })
            });

            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(&mut host, &[("alpha.mp4", MP4)]);
            disable_auto_preview(&mut host);
            set_reduce_motion(&mut host, true);

            let thumb = wait_cached_thumbnail(&mut host, "alpha.mp4");

            let release = arm_frame_gate();
            START_DECODER.set(Some(gated_video));

            select(&mut host, &Location::local(folder.path().join("alpha.mp4")));
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(0, "video/mp4", sandboxed(folder.path().join("alpha.mp4")));

            wait_media(
                &mut host,
                |s| s.clip().kind == MediaKind::Video && s.poster().is_some(),
                "stand-in poster populated before frame 1",
            );
            let st = media_state(&host).expect("media viewer");
            assert!(!st.has_frame(), "first frame must still be gated");
            assert!(st.stand_in_shown(), "stand-in layer stays mounted");
            let poster = st.poster().expect("stand-in poster");
            assert_eq!(poster.signature(), thumb.signature());
            assert_eq!(poster.size(), (16, 9));
            assert_eq!(st.aspect(), Some(16.0 / 9.0));
            assert!(
                has_key(&mut host, &format!("{MEDIA_KEY}-stand-in")),
                "stand-in element is rendered while waiting for frame 1"
            );

            // Release the first decoded video frame; reduced motion retires the stand-in immediately.
            release.send(()).expect("release frame 1");
            wait_media(
                &mut host,
                |s| s.has_frame() && !s.stand_in_shown(),
                "first decoded frame replaces stand-in poster",
            );
            let st = media_state(&host).expect("media viewer");
            assert!(
                st.poster().is_none(),
                "poster is cleared once the real frame replaces the stand-in"
            );
            assert!(
                !has_key(&mut host, &format!("{MEDIA_KEY}-stand-in")),
                "stand-in element unmounts once frame 1 replaces it"
            );
        },
    );
}

#[test]
fn resumed_video_prefers_nearest_cached_storyboard_cell_over_thumbnail() {
    hosted(
        MODULE,
        "media_poster::resumed_video_prefers_nearest_cached_storyboard_cell_over_thumbnail",
        |mut host| {
            let mut hooks = PosterHooks::new();
            let _render_guard = thumbnails::install_test_render(|_, _| {
                Made::from(Outcome::Ready {
                    width: 16,
                    height: 9,
                    rgba: vec![77; 16 * 9 * 4],
                })
            });

            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(&mut host, &[("alpha.mp4", MP4), ("other.mp4", MP4)]);
            disable_auto_preview(&mut host);
            set_reduce_motion(&mut host, true);

            let alpha_path = folder.path().join("alpha.mp4");
            hooks.track_position(alpha_path.clone());
            let thumb = wait_cached_thumbnail(&mut host, "alpha.mp4");

            // First visit decodes frame 1 and caches a storyboard with distinct cells 0 and 6.
            START_DECODER.set(Some(fast_video));
            START_STORYBOARD.set(Some(mock_storyboard));

            select(&mut host, &Location::local(&alpha_path));
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(0, "video/mp4", sandboxed(alpha_path.clone()));
            wait_media(&mut host, MediaState::has_frame, "first visit frame 1");

            let started = host.run_until(PATIENCE, |_| {
                STORYBOARD_SENDERS.with_borrow(|senders| !senders.is_empty())
            });
            assert!(started, "storyboard loader started");
            let sender = STORYBOARD_SENDERS.with_borrow_mut(|senders| senders.remove(0));
            let sheet = preview_storyboard::Sheet {
                width: 128,
                height: 72,
                count: 8,
                duration_us: 10_000_000,
            };
            let cell_bytes = sheet.cell_bytes();
            sender
                .send(StoryboardEvent::Sheet(sheet))
                .expect("send sheet");
            sender
                .send(StoryboardEvent::Cell {
                    index: 0,
                    pixels: vec![11; cell_bytes],
                })
                .expect("send cell 0");
            sender
                .send(StoryboardEvent::Cell {
                    index: 6,
                    pixels: vec![222; cell_bytes],
                })
                .expect("send cell 6");
            sender
                .send(StoryboardEvent::Finished)
                .expect("finish storyboard");
            wait_media(
                &mut host,
                |s| s.storyboard().is_some_and(|b| b.loaded() == 2),
                "storyboard cached with two cells",
            );
            let expected_cell = media_state(&host)
                .and_then(MediaState::storyboard)
                .and_then(|board| board.nearest(Duration::from_micros(7_500_000)))
                .map(|(index, pixels)| (index, pixels.signature()))
                .expect("nearest cell for 7.5s");
            assert_eq!(expected_cell.0, 6);

            // Close preview, save a mid-way resume position, and reopen with frame 1 gated.
            space(&mut host);
            remember_position(alpha_path.clone(), 7_500_000);
            let _release_resumed = arm_frame_gate();
            START_DECODER.set(Some(gated_video));

            space(&mut host);
            provider.wait_for(&mut host, 1);
            provider.answer_as(1, "video/mp4", sandboxed(alpha_path.clone()));

            wait_media(
                &mut host,
                |s| s.clip().kind == MediaKind::Video && s.poster().is_some(),
                "resumed video populates nearest storyboard cell as stand-in poster",
            );
            let st = media_state(&host).expect("media viewer");
            assert!(!st.has_frame());
            let poster = st.poster().expect("storyboard poster");
            assert_eq!(
                poster.signature(),
                expected_cell.1,
                "resumed video uses the nearest storyboard cell rather than the opening thumbnail"
            );
            assert_ne!(poster.signature(), thumb.signature());
            assert_eq!(poster.size(), (128, 72));
            assert_eq!(poster.to_rgba().expect("cell rgba").2[0], 222);

            // Reopening at position 0 (within the first second) uses the browser thumbnail instead.
            space(&mut host);
            remember_position(alpha_path.clone(), 0);
            let _release_from_start = arm_frame_gate();

            space(&mut host);
            provider.wait_for(&mut host, 2);
            provider.answer_as(2, "video/mp4", sandboxed(alpha_path));

            wait_media(
                &mut host,
                |s| s.clip().kind == MediaKind::Video && s.poster().is_some(),
                "reopening at start falls back to cached browser thumbnail",
            );
            let st = media_state(&host).expect("media viewer");
            assert_eq!(
                st.poster().map(rune::Pixels::signature),
                Some(thumb.signature()),
                "video left within its first second uses the browser thumbnail, not a storyboard cell"
            );
        },
    );
}

#[test]
fn audio_and_animation_previews_never_set_video_poster() {
    hosted(
        MODULE,
        "media_poster::audio_and_animation_previews_never_set_video_poster",
        |mut host| {
            let _hooks = PosterHooks::new();
            let _render_guard = thumbnails::install_test_render(|_, _| {
                Made::from(Outcome::Ready {
                    width: 16,
                    height: 16,
                    rgba: vec![120; 16 * 16 * 4],
                })
            });

            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(&mut host, &[("song.mp3", MP3), ("anim.gif", GIF)]);
            disable_auto_preview(&mut host);

            // Ensure the GIF actually has a cached browser thumbnail before opening it.
            let _gif_thumb = wait_cached_thumbnail(&mut host, "anim.gif");

            // Audio preview must never set a video poster.
            let _release_audio = arm_frame_gate();
            START_DECODER.set(Some(gated_audio));
            select(&mut host, &Location::local(folder.path().join("song.mp3")));
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(0, "audio/mpeg", sandboxed(folder.path().join("song.mp3")));

            wait_media(
                &mut host,
                |s| s.clip().kind == MediaKind::Audio,
                "audio player opened",
            );
            assert!(
                media_state(&host).and_then(MediaState::poster).is_none(),
                "audio previews must not set a video poster"
            );

            // Animated GIF preview must never set a video poster even with a cached thumbnail.
            space(&mut host);
            let _release_gif = arm_frame_gate();
            START_DECODER.set(Some(gated_video));
            select(&mut host, &Location::local(folder.path().join("anim.gif")));
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 1);
            provider.answer_as(1, "image/gif", sandboxed(folder.path().join("anim.gif")));

            wait_media(
                &mut host,
                |s| s.clip().kind == MediaKind::Animation,
                "animation player opened",
            );
            assert!(
                media_state(&host).and_then(MediaState::poster).is_none(),
                "animation previews must not set a video poster"
            );
        },
    );
}

#[test]
fn video_poster_is_absent_on_pre_stream_failure_and_cleared_on_decode_error() {
    hosted(
        MODULE,
        "media_poster::video_poster_is_absent_on_pre_stream_failure_and_cleared_on_decode_error",
        |mut host| {
            let _hooks = PosterHooks::new();
            let _render_guard = thumbnails::install_test_render(|_, _| {
                Made::from(Outcome::Ready {
                    width: 16,
                    height: 9,
                    rgba: vec![88; 16 * 9 * 4],
                })
            });

            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(&mut host, &[("broken.mp4", MP4)]);
            disable_auto_preview(&mut host);
            let _thumb = wait_cached_thumbnail(&mut host, "broken.mp4");

            // Pre-stream failure (`PreviewContent::Media` -> `media::failed`) never sets a poster.
            select(
                &mut host,
                &Location::local(folder.path().join("broken.mp4")),
            );
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(0, "video/mp4", PreviewContent::Media);

            wait_media(
                &mut host,
                |s| s.clip().kind == MediaKind::Video && s.error().is_some(),
                "pre-stream video failure",
            );
            assert!(
                media_state(&host).and_then(MediaState::poster).is_none(),
                "pre-stream failure must not set a poster"
            );

            // Mid-start decoder failure clears the poster that was shown before the error landed.
            space(&mut host);
            START_DECODER.set(Some(|_, _| fixtures::failing_stream()));
            space(&mut host);
            provider.wait_for(&mut host, 1);
            provider.answer_as(1, "video/mp4", sandboxed(folder.path().join("broken.mp4")));

            wait_media(
                &mut host,
                |s| s.clip().kind == MediaKind::Video && s.error().is_some(),
                "decoder failure clears stand-in poster",
            );
            assert!(
                media_state(&host).and_then(MediaState::poster).is_none(),
                "decoder failure must clear the stand-in poster"
            );
        },
    );
}
