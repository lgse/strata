// SPDX-License-Identifier: MIT

use std::{cell::Cell, path::PathBuf, time::Duration};

use rune::Tx;
use strata_components::media_player::{MediaCommand, PlaybackClock, PlaybackState};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{MediaPreviewSize, SandboxedMedia};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend,
        media::{Session, fixtures},
    },
};

use super::{PAUSED_IDLE, START, Start};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::{
        media::{Arrived, MediaViewer, command, ready},
        viewer::Viewer,
    },
    test_support::{PATIENCE, hosted},
};

const MODULE: &str = "preview::media::stream::tests";

thread_local! {
    static SPAWNS: Cell<usize> = const { Cell::new(0) };
}

struct DecoderGuard;

impl DecoderGuard {
    fn install(start: Start) -> Self {
        SPAWNS.set(0);
        START.set(Some(start));
        Self
    }
}

impl Drop for DecoderGuard {
    fn drop(&mut self) {
        START.set(None);
    }
}

fn ten_second_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    SPAWNS.set(SPAWNS.get() + 1);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
    })
}

fn ten_second_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    SPAWNS.set(SPAWNS.get() + 1);
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 10_000_000,
        start_tick,
    })
}

fn brief_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    SPAWNS.set(SPAWNS.get() + 1);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 200_000,
        start_tick,
    })
}

fn media_entry(path: PathBuf, name: &str) -> FileEntry {
    FileEntry {
        location: Location::local(path),
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

fn open_media(
    host: &mut Offscreen,
    name: &str,
    content_type: &str,
    autoplay: bool,
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp dir for media fixture");
    let path = dir.path().join(name);
    std::fs::write(&path, b"").expect("placeholder media file");
    let entry = media_entry(path.clone(), name);
    let media = SandboxedMedia {
        path,
        size: MediaPreviewSize::new(320, 180),
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only: content_type.starts_with("audio/"),
    };
    let mime = content_type.to_owned();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        crate::shell::saved(app).change(|prefs| prefs.preview_autoplay = autoplay);
        app.preview.viewer.stop();
        app.preview.viewer = ready(
            app,
            Arrived {
                entry,
                content_type: mime,
                media,
            },
            tx,
        );
        tx.wake_after(Duration::ZERO);
    });
    dir
}

fn viewer(host: &Offscreen) -> Option<&MediaViewer> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(media),
        _ => None,
    }
}

fn wait_until(host: &mut Offscreen, pred: impl Fn(&MediaViewer) -> bool, what: &str) {
    let ok = host.run_until(PATIENCE, |host| viewer(host).is_some_and(&pred));
    assert!(ok, "timed out waiting for: {what}");
}

fn settle_idle(host: &mut Offscreen) {
    // Drain immediate turns and any short (< 1 s) startup/UI wakes so only
    // long-horizon timers (such as the 30 s paused-idle wake) remain.
    for _ in 0..240 {
        while host.turn() {}
        let clock = host.runtime_ref().clock;
        let Some(next) = host.runtime_ref().wake_deadline() else {
            break;
        };
        if next - clock >= 1.0 {
            break;
        }
        host.step_virtual((next - clock).max(0.0) + 1e-6);
    }
}

fn step_to(host: &mut Offscreen, target_clock: f64) {
    let dt = (target_clock - host.runtime_ref().clock).max(0.0);
    host.step_virtual(dt);
}

fn toggle_play_pause(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        assert!(command(app, MediaCommand::PlayPause, tx));
    });
    host.turn();
}

#[test]
fn paused_video_schedules_idle_wake_releases_worker_and_resumes_on_play() {
    hosted(
        MODULE,
        "paused_video_schedules_idle_wake_releases_worker_and_resumes_on_play",
        |mut host| {
            let _decoder = DecoderGuard::install(ten_second_video);
            let _dir = open_media(&mut host, "clip.mp4", "video/mp4", false);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.state.has_frame(),
                "first video frame ready while paused",
            );
            settle_idle(&mut host);

            let paused_at = viewer(&host)
                .expect("media viewer")
                .stream
                .paused_at
                .expect("paused timestamp");
            let expected_due = paused_at + PAUSED_IDLE;
            let scheduled = host
                .runtime_ref()
                .wake_deadline()
                .expect("paused player must schedule a 30 s idle wake");
            assert!(
                (scheduled - expected_due).abs() < 1e-3,
                "expected idle wake near {expected_due}, got {scheduled}"
            );
            assert_eq!(SPAWNS.get(), 1);
            assert!(
                viewer(&host).is_some_and(|m| !m.stream.dormant && m.stream.pump.is_some()),
                "worker stays live before idle deadline"
            );

            // Advancing to 1 s before the deadline with zero UI events keeps the worker alive.
            step_to(&mut host, expected_due - 1.0);
            assert!(
                viewer(&host).is_some_and(|m| !m.stream.dormant && m.stream.pump.is_some()),
                "worker must remain live before 30 s has elapsed"
            );
            let still_scheduled = host
                .runtime_ref()
                .wake_deadline()
                .expect("idle wake remains armed until deadline");
            assert!((still_scheduled - expected_due).abs() < 1e-3);

            // Reaching the scheduled wake deadline with no UI input releases the worker
            // while keeping the displayed video frame intact.
            step_to(&mut host, still_scheduled + 1e-6);
            let media = viewer(&host).expect("media viewer");
            assert!(
                media.stream.dormant,
                "paused player must enter dormant state"
            );
            assert!(
                media.stream.pump.is_none() && media.stream.stopping.is_none(),
                "FFmpeg pump must be released once dormant"
            );
            assert!(
                media.state.has_frame(),
                "last video frame must remain visible while dormant"
            );
            assert_eq!(media.stream.state(), PlaybackState::Paused);
            assert_eq!(
                host.runtime_ref().wake_deadline(),
                None,
                "dormant player must not leave a lingering wake timer"
            );

            // Pressing play wakes the dormant player with a fresh decoder session.
            toggle_play_pause(&mut host);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.state.playing(),
                "dormant player resumes playback on play",
            );
            assert_eq!(SPAWNS.get(), 2, "play from dormant spawns a new decoder");
            assert!(!viewer(&host).expect("media viewer").stream.dormant);

            // Pausing again arms a fresh 30 s wake and releases the new worker at deadline.
            toggle_play_pause(&mut host);
            wait_until(
                &mut host,
                |media| !media.state.playing() && media.stream.paused_at.is_some(),
                "player paused again",
            );
            settle_idle(&mut host);
            let paused_again = viewer(&host)
                .expect("media viewer")
                .stream
                .paused_at
                .expect("second pause timestamp");
            let second_due = host
                .runtime_ref()
                .wake_deadline()
                .expect("second pause must arm a fresh 30 s wake");
            assert!(
                (second_due - (paused_again + PAUSED_IDLE)).abs() < 1e-3,
                "expected second idle wake near {}, got {second_due}",
                paused_again + PAUSED_IDLE
            );

            step_to(&mut host, second_due + 1e-6);
            let media = viewer(&host).expect("media viewer");
            assert!(media.stream.dormant, "second idle timeout enters dormant");
            assert!(media.stream.pump.is_none());
            assert!(media.state.has_frame());
        },
    );
}

#[test]
fn paused_audio_schedules_idle_wake_and_releases_worker_and_sink() {
    hosted(
        MODULE,
        "paused_audio_schedules_idle_wake_and_releases_worker_and_sink",
        |mut host| {
            let _decoder = DecoderGuard::install(ten_second_audio);
            let _dir = open_media(&mut host, "track.flac", "audio/flac", false);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "first audio frame ready with live sink",
            );
            settle_idle(&mut host);

            let paused_at = viewer(&host)
                .expect("media viewer")
                .stream
                .paused_at
                .expect("paused timestamp");
            let scheduled = host
                .runtime_ref()
                .wake_deadline()
                .expect("paused audio player must schedule a 30 s idle wake");
            assert!((scheduled - (paused_at + PAUSED_IDLE)).abs() < 1e-3);

            step_to(&mut host, scheduled + 1e-6);
            let media = viewer(&host).expect("media viewer");
            assert!(media.stream.dormant, "paused audio must become dormant");
            assert!(media.stream.pump.is_none(), "audio decoder worker released");
            assert!(media.stream.audio.is_none(), "audio output sink released");
            assert_eq!(host.runtime_ref().wake_deadline(), None);
        },
    );
}

#[test]
fn ended_video_does_not_arm_idle_wake_or_become_dormant() {
    hosted(
        MODULE,
        "ended_video_does_not_arm_idle_wake_or_become_dormant",
        |mut host| {
            let _decoder = DecoderGuard::install(brief_video);
            let _dir = open_media(&mut host, "brief.mp4", "video/mp4", true);
            wait_until(
                &mut host,
                |media| media.stream.ended,
                "brief video autoplays to end",
            );
            settle_idle(&mut host);

            let media = viewer(&host).expect("media viewer");
            assert!(
                media.stream.pump.is_none(),
                "ended video already dropped worker"
            );
            assert!(!media.stream.dormant, "ended video is not marked dormant");
            assert_eq!(
                media.stream.idle_wake_at, None,
                "ended video must not arm an idle wake"
            );
            assert_eq!(
                host.runtime_ref().wake_deadline(),
                None,
                "ended video must not schedule a spurious 30 s idle wake"
            );

            host.step_virtual(PAUSED_IDLE + 5.0);
            assert!(
                !viewer(&host).expect("media viewer").stream.dormant,
                "advancing 35 s after EOF must not flip dormant on"
            );

            // Replaying from end starts cleanly without stale dormant state.
            toggle_play_pause(&mut host);
            wait_until(
                &mut host,
                |media| media.state.playing() && !media.stream.ended,
                "replay from end starts cleanly",
            );
            assert!(!viewer(&host).expect("media viewer").stream.dormant);
        },
    );
}
