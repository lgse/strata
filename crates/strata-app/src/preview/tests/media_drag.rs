// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};

use rune::{ElementInfo, Key, KeyEvent, Mods};
use strata_components::{
    contract::dnd::DropActions,
    media_player::{MediaKind, MediaState},
};
use strata_core::model::Location;
use strata_fs::services::{MediaPreviewSize, PreviewContent, SandboxedMedia};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend,
        media::{Session, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, focused_key,
    provider::{Recorded, install, listed_with},
    select, space,
};
use crate::{
    dnd,
    host::offscreen::Offscreen,
    preview::media::START_DECODER,
    test_support::{PATIENCE, hosted, send_key},
};

const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";
const GIF: &str = "GIF89a\x01\0\x01\0\0\0\0;";
const MP3: &str = "ID3\x03\0\0\0\0\0\0";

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
        "media player: {what}: {:?}",
        state(host).map(|s| (s.clip().kind, s.has_frame(), s.playing(), s.duration()))
    );
}

fn ten_second_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn ten_second_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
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

fn visible(host: &mut Offscreen, what: &str, wanted: impl Fn(&ElementInfo) -> bool) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && wanted(el))
        .unwrap_or_else(|| panic!("missing element {what}"))
        .visible
}

fn key_centre(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = visible(host, key, |el| el.key.as_deref() == Some(key));
    (x + w / 2.0, y + h / 2.0)
}

fn flush(host: &mut Offscreen) {
    for _ in 0..4 {
        host.turn();
    }
}

fn click_point(host: &mut Offscreen, at: (f32, f32)) {
    host.runtime().pointer_move(at.0, at.1);
    host.turn();
    host.runtime().pointer_down(at.0, at.1);
    host.turn();
    host.runtime().pointer_up(at.0, at.1);
    flush(host);
}

fn drag_steps(host: &mut Offscreen, from: (f32, f32), to: (f32, f32), release: bool) {
    host.runtime().pointer_move(from.0, from.1);
    host.turn();
    host.runtime().pointer_down(from.0, from.1);
    host.turn();
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        host.runtime()
            .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        host.turn();
    }
    if release {
        host.runtime().pointer_up(to.0, to.1);
    }
    flush(host);
}

fn escape_and_release(host: &mut Offscreen, at: (f32, f32)) {
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    host.turn();
    // Moving further while the button is still held after Escape must not re-launch a drag.
    let after = (at.0 - 40.0, at.1);
    host.runtime().pointer_move(after.0, after.1);
    flush(host);
    assert!(
        !dnd::is_dragging(host.app()),
        "moving after Escape cancel must not re-launch a drag"
    );
    assert!(dnd::adapter::running().is_none());
    host.runtime().pointer_up(after.0, after.1);
    flush(host);
}

fn open_media(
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

#[test]
fn video_frame_drag_initiates_file_drag_while_clicks_and_controls_keep_working() {
    hosted(
        MODULE,
        "media_drag::video_frame_drag_initiates_file_drag_while_clicks_and_controls_keep_working",
        |mut host| {
            START_DECODER.set(Some(ten_second_video));
            let (_provider, _folder) =
                open_media(&mut host, &[("clip.mp4", MP4)], "clip.mp4", "video/mp4");
            shows(
                &mut host,
                |s| s.has_frame() && s.duration() == Some(Duration::from_secs(10)),
                "video frame ready",
            );
            flush(&mut host);

            // Single and repeated clicks toggle play/pause and focus the frame without dragging.
            let frame_center = key_centre(&mut host, "preview-media-frame");
            let was_playing = state(&host).is_some_and(MediaState::playing);
            click_point(&mut host, frame_center);
            shows(
                &mut host,
                |s| s.playing() != was_playing,
                "first click toggles playback",
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("preview-media-frame")
            );
            assert!(!dnd::is_dragging(host.app()));
            click_point(&mut host, frame_center);
            shows(
                &mut host,
                |s| s.playing() == was_playing,
                "second click toggles playback back",
            );
            assert!(!dnd::is_dragging(host.app()));

            // Scrubbing the timeline and dragging volume stay unaffected and never start a drag.
            let tl = visible(&mut host, "preview-media-timeline", |el| {
                el.key.as_deref() == Some("preview-media-timeline")
            });
            let tl_y = tl[1] + tl[3] / 2.0;
            drag_steps(
                &mut host,
                (tl[0] + tl[2] * 0.2, tl_y),
                (tl[0] + tl[2] * 0.7, tl_y),
                false,
            );
            assert!(
                !dnd::is_dragging(host.app()),
                "scrubbing timeline must not start a file drag"
            );
            host.runtime().pointer_up(tl[0] + tl[2] * 0.7, tl_y);
            host.turn();
            flush(&mut host);
            shows(
                &mut host,
                |s| s.position() >= Duration::from_secs(6),
                "timeline scrub sought forward",
            );

            let vol = visible(&mut host, "preview-media-volume", |el| {
                el.key.as_deref() == Some("preview-media-volume")
            });
            let vol_y = vol[1] + vol[3] / 2.0;
            let vol_before = state(&host).map(MediaState::volume).expect("volume");
            drag_steps(
                &mut host,
                (vol[0] + vol[2] * 0.8, vol_y),
                (vol[0] + vol[2] * 0.2, vol_y),
                false,
            );
            assert!(
                !dnd::is_dragging(host.app()),
                "dragging volume slider must not start a file drag"
            );
            host.runtime().pointer_up(vol[0] + vol[2] * 0.2, vol_y);
            host.turn();
            flush(&mut host);
            assert!(
                state(&host).is_some_and(|s| (s.volume() - vol_before).abs() > 0.05),
                "volume drag updates volume"
            );

            // Dragging past threshold from `preview-media-frame` starts an outbound file drag.
            let playing_before_drag = state(&host).is_some_and(MediaState::playing);
            let drag_to = (frame_center.0 - 120.0, frame_center.1);
            drag_steps(&mut host, frame_center, drag_to, false);
            assert!(
                dnd::is_dragging(host.app()),
                "dragging video frame starts a file drag"
            );
            let running = dnd::adapter::running().expect("active drag payload");
            assert!(
                running.uris.iter().any(|u| u.ends_with("/clip.mp4")),
                "drag payload carries clip.mp4 URI: {:?}",
                running.uris
            );
            assert!(
                running
                    .actions
                    .contains(DropActions::COPY | DropActions::MOVE),
                "local video drag offers copy and move: {:?}",
                running.actions
            );
            assert_eq!(
                state(&host).is_some_and(MediaState::playing),
                playing_before_drag,
                "dragging video frame must not toggle playback"
            );

            // Escape cancels the drag and releasing does not falsely toggle playback.
            escape_and_release(&mut host, drag_to);
            assert!(!dnd::is_dragging(host.app()));
            assert!(dnd::adapter::running().is_none());
            assert_eq!(
                state(&host).is_some_and(MediaState::playing),
                playing_before_drag,
                "releasing a cancelled video drag must not toggle playback"
            );
            START_DECODER.set(None);
        },
    );
}

#[test]
fn animated_media_frame_drags_out_while_audio_surface_does_not() {
    hosted(
        MODULE,
        "media_drag::animated_media_frame_drags_out_while_audio_surface_does_not",
        |mut host| {
            START_DECODER.set(Some(ten_second_video));
            let (provider, folder) = open_media(
                &mut host,
                &[("anim.gif", GIF), ("song.mp3", MP3)],
                "anim.gif",
                "image/gif",
            );
            shows(
                &mut host,
                |s| s.clip().kind == MediaKind::Animation && s.has_frame(),
                "animation frame ready",
            );
            flush(&mut host);

            // Clicking toggles playback on and back off cleanly without starting a drag.
            let frame_center = key_centre(&mut host, "preview-media-frame");
            let was_playing = state(&host).is_some_and(MediaState::playing);
            click_point(&mut host, frame_center);
            shows(
                &mut host,
                |s| s.playing() != was_playing,
                "first animation click toggles playback",
            );
            assert!(!dnd::is_dragging(host.app()));
            click_point(&mut host, frame_center);
            shows(
                &mut host,
                |s| s.playing() == was_playing,
                "second animation click toggles playback back",
            );
            assert!(!dnd::is_dragging(host.app()));

            // Dragging past threshold initiates a file drag carrying `anim.gif`.
            let playing_before_drag = state(&host).is_some_and(MediaState::playing);
            assert!(!playing_before_drag, "animation is paused before drag");
            let drag_to = (frame_center.0 - 120.0, frame_center.1);
            drag_steps(&mut host, frame_center, drag_to, false);
            assert!(
                dnd::is_dragging(host.app()),
                "dragging animation frame starts a file drag"
            );
            let running = dnd::adapter::running().expect("active drag payload");
            assert!(
                running.uris.iter().any(|u| u.ends_with("/anim.gif")),
                "drag payload carries anim.gif URI: {:?}",
                running.uris
            );
            assert_eq!(
                state(&host).is_some_and(MediaState::playing),
                playing_before_drag,
                "dragging animation frame must not toggle playback"
            );
            escape_and_release(&mut host, drag_to);
            assert!(!dnd::is_dragging(host.app()));
            assert!(dnd::adapter::running().is_none());
            assert_eq!(
                state(&host).is_some_and(MediaState::playing),
                playing_before_drag,
                "releasing cancelled animation drag must not toggle playback"
            );

            // Switching to an audio preview: dragging the audio surface must not start a file drag.
            START_DECODER.set(Some(ten_second_audio));
            select(&mut host, &Location::local(folder.path().join("song.mp3")));
            provider.wait_for(&mut host, 1);
            provider.answer_as(1, "audio/mpeg", sandboxed(folder.path().join("song.mp3")));
            shows(
                &mut host,
                |s| {
                    s.clip().kind == MediaKind::Audio
                        && s.duration() == Some(Duration::from_secs(10))
                },
                "audio player ready",
            );
            flush(&mut host);

            let spectrum = key_centre(&mut host, "preview-media-spectrum");
            let audio_drag_to = (spectrum.0 - 120.0, spectrum.1);
            drag_steps(&mut host, spectrum, audio_drag_to, false);
            assert!(
                !dnd::is_dragging(host.app()),
                "dragging audio surface must not start a file drag"
            );
            host.runtime().pointer_up(audio_drag_to.0, audio_drag_to.1);
            host.turn();
            flush(&mut host);
            START_DECODER.set(None);
        },
    );
}
