// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::PathBuf,
    time::Duration,
};

use rune::Tx;
use strata_components::media_player::{MediaCommand, PlaybackClock, PlaybackState, Seek};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{MediaPreviewSize, SandboxedMedia};
use strata_preview::{
    media::{self, Header},
    sandbox::{
        MediaPreviewBackend,
        media::{Event, Session, fixtures},
    },
};

use super::{
    AUDIO_HEARD_US, AUDIO_STUCK_TIMEOUT, MAX_STALL_RECOVERIES, PAUSED_IDLE, PROGRESS_TIMEOUT,
    START, Start, Stream, ease_in, positions,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::{
        media::{Arrived, command, ready},
        viewer::Viewer,
    },
    test_support::{PATIENCE, hosted},
};

const MODULE: &str = "preview::media::stream::tests";

#[derive(Clone, Copy)]
enum ScriptedOutcome {
    HealthyVideo,
    FailImmediately,
    FailAfterFirstFrame,
}

thread_local! {
    static SPAWNS: Cell<usize> = const { Cell::new(0) };
    static START_TICKS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static SCRIPT: RefCell<VecDeque<ScriptedOutcome>> = const { RefCell::new(VecDeque::new()) };
}

struct DecoderGuard;

impl DecoderGuard {
    fn install(start: Start) -> Self {
        SPAWNS.set(0);
        START_TICKS.with(|ticks| ticks.borrow_mut().clear());
        SCRIPT.with(|script| script.borrow_mut().clear());
        START.set(Some(start));
        Self
    }

    fn scripted(outcomes: impl IntoIterator<Item = ScriptedOutcome>) -> Self {
        let guard = Self::install(scripted_video);
        SCRIPT.with(|script| script.borrow_mut().extend(outcomes));
        guard
    }
}

impl Drop for DecoderGuard {
    fn drop(&mut self) {
        START.set(None);
        START_TICKS.with(|ticks| ticks.borrow_mut().clear());
        SCRIPT.with(|script| script.borrow_mut().clear());
    }
}

struct AudioClockGuard;

impl AudioClockGuard {
    fn set(heard_us: u64) -> Self {
        AUDIO_HEARD_US.set(Some(heard_us));
        Self
    }

    fn update(&self, heard_us: u64) {
        AUDIO_HEARD_US.set(Some(heard_us));
    }
}

impl Drop for AudioClockGuard {
    fn drop(&mut self) {
        AUDIO_HEARD_US.set(None);
    }
}

fn record_spawn(start_tick: u32) {
    SPAWNS.set(SPAWNS.get() + 1);
    START_TICKS.with(|ticks| ticks.borrow_mut().push(start_tick));
}

fn start_ticks() -> Vec<u32> {
    START_TICKS.with(|ticks| ticks.borrow().clone())
}

fn scripted_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    let outcome = SCRIPT
        .with(|script| script.borrow_mut().pop_front())
        .unwrap_or(ScriptedOutcome::HealthyVideo);
    let header = Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    };
    match outcome {
        ScriptedOutcome::HealthyVideo => fixtures::stream(header),
        ScriptedOutcome::FailImmediately => fixtures::failing_stream(),
        ScriptedOutcome::FailAfterFirstFrame => {
            fixtures::failing_after(header, 1, "decoder crashed mid-stream")
        }
    }
}

fn ten_second_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn ten_second_raw_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: true,
    })
}

fn ten_second_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn brief_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 200_000,
        start_tick,
        raw_video: false,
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

fn open_media_at(host: &mut Offscreen, path: PathBuf, content_type: &str, autoplay: bool) {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("media")
        .to_owned();
    let entry = media_entry(path.clone(), &name);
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
    open_media_at(host, path, content_type, autoplay);
    dir
}

struct LiveViewer<'a> {
    state: &'a strata_components::media_player::MediaState,
    stream: &'a Stream,
}

impl LiveViewer<'_> {
    fn audio_levels(&self) -> Option<(f32, bool)> {
        self.stream.audio_levels()
    }
}

fn viewer(host: &Offscreen) -> Option<LiveViewer<'_>> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(LiveViewer {
            state: &media.state,
            stream: media.stream.as_ref()?,
        }),
        _ => None,
    }
}

fn wait_until(host: &mut Offscreen, pred: impl Fn(&LiveViewer<'_>) -> bool, what: &str) {
    let ok = host.run_until(PATIENCE, |host| {
        viewer(host).is_some_and(|media| pred(&media))
    });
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

fn inject_failed_event(host: &mut Offscreen, message: &str) {
    let message = message.to_owned();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        if let Viewer::Media(media) = &mut app.preview.viewer
            && let Some(stream) = &mut media.stream
        {
            let session = stream.session;
            let now = tx.clock();
            let _ = stream.receive(session, vec![Event::Failed(message)], now);
            tx.wake_after(Duration::ZERO);
        }
    });
    host.turn();
}

#[test]
fn initial_decode_failure_fails_immediately_without_retrying() {
    hosted(
        MODULE,
        "initial_decode_failure_fails_immediately_without_retrying",
        |mut host| {
            let _decoder = DecoderGuard::scripted([ScriptedOutcome::FailImmediately]);
            let _dir = open_media(&mut host, "broken.mp4", "video/mp4", true);
            wait_until(
                &mut host,
                |media| media.state.error().is_some(),
                "initial startup failure surfaces error immediately",
            );

            let media = viewer(&host).expect("media viewer");
            assert_eq!(SPAWNS.get(), 1, "initial failure must not retry");
            assert_eq!(start_ticks(), vec![0]);
            assert_eq!(media.stream.stall_recoveries, 0);
            assert!(media.stream.has_fatal_error());
            assert!(!media.state.playing());
        },
    );
}

#[test]
fn mid_play_event_failed_recovers_three_times_then_fails_fatally() {
    for recovery_failure in [
        ScriptedOutcome::FailAfterFirstFrame,
        ScriptedOutcome::FailImmediately,
    ] {
        hosted(
            MODULE,
            "mid_play_event_failed_recovers_three_times_then_fails_fatally",
            |mut host| {
                let _decoder = DecoderGuard::scripted([
                    ScriptedOutcome::HealthyVideo,
                    recovery_failure,
                    recovery_failure,
                    recovery_failure,
                ]);
                let _dir = open_media(&mut host, "clip.mp4", "video/mp4", true);
                wait_until(
                    &mut host,
                    |media| media.stream.first_frame && media.stream.decoded_frames > 1,
                    "initial playback started",
                );

                // Advance playhead to >= 1.0 s before triggering a mid-play failure.
                host.step_virtual(1.05);
                let failed_at_us = viewer(&host).expect("media viewer").stream.position_us;
                assert!(
                    failed_at_us >= 1_000_000,
                    "expected playhead >= 1 s before stall, got {failed_at_us} us"
                );
                let expected_tick = media::seek_tick(failed_at_us, 10_000_000);

                // Attempt 1 recovers from the mid-play position without surfacing an error.
                inject_failed_event(&mut host, "worker died mid-stream");
                assert!(
                    viewer(&host).is_some_and(|media| media.state.error().is_none()),
                    "first mid-play failure must not flash fatal error"
                );

                // Subsequent 3 recovery spawns fail consecutively; attempt 4 becomes fatal.
                wait_until(
                    &mut host,
                    |media| media.state.error().is_some(),
                    "fourth consecutive mid-play failure surfaces fatal error",
                );

                let media = viewer(&host).expect("media viewer");
                assert_eq!(
                    SPAWNS.get(),
                    usize::from(MAX_STALL_RECOVERIES) + 1,
                    "expected 1 initial spawn plus 3 recovery restarts"
                );
                let ticks = start_ticks();
                assert_eq!(ticks[0], 0);
                assert!(
                    ticks[1] >= expected_tick,
                    "first recovery restart must resume at or after {expected_tick}, got {}",
                    ticks[1]
                );
                for &tick in &ticks[2..] {
                    assert!(
                        tick >= expected_tick.saturating_sub(1),
                        "recovery restart must stay near {expected_tick}, got {tick}"
                    );
                }
                assert!(media.stream.has_fatal_error());
                assert!(!media.state.playing());
            },
        );
    }
}

#[test]
fn mid_play_recovery_resets_counter_after_healthy_forward_progress() {
    hosted(
        MODULE,
        "mid_play_recovery_resets_counter_after_healthy_forward_progress",
        |mut host| {
            let _decoder = DecoderGuard::scripted([
                ScriptedOutcome::HealthyVideo,
                ScriptedOutcome::FailAfterFirstFrame,
                ScriptedOutcome::HealthyVideo,
                ScriptedOutcome::FailAfterFirstFrame,
                ScriptedOutcome::FailAfterFirstFrame,
                ScriptedOutcome::FailAfterFirstFrame,
            ]);
            let _dir = open_media(&mut host, "clip.mp4", "video/mp4", true);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.decoded_frames > 1,
                "initial playback started",
            );
            host.step_virtual(1.0);

            // Trigger 2 consecutive failures (initial + spawn 2), recovering on spawn 3.
            inject_failed_event(&mut host, "transient hiccup");
            wait_until(
                &mut host,
                |media| SPAWNS.get() == 3 && media.stream.first_frame,
                "third spawn delivers first frame after two recoveries",
            );
            assert_eq!(
                viewer(&host).expect("media viewer").stream.stall_recoveries,
                2,
                "restart and first frame alone must not reset stall_recoveries"
            );

            // Once healthy playback decodes further frames and advances the playhead,
            // the recovery strike counter resets to 0.
            wait_until(
                &mut host,
                |media| media.stream.decoded_frames > 1,
                "healthy recovery session decodes post-first frame",
            );
            host.step_virtual(0.2);
            let media = viewer(&host).expect("media viewer");
            assert_eq!(
                media.stream.stall_recoveries, 0,
                "healthy forward progress must reset stall_recoveries"
            );
            assert!(media.state.error().is_none());

            // A later unrelated burst of failures gets a fresh 3-retry budget (spawns 4, 5, 6)
            // before failing fatally on the 4th failure.
            inject_failed_event(&mut host, "second unrelated failure");
            wait_until(
                &mut host,
                |media| media.state.error().is_some(),
                "fresh 3-retry budget exhausted on fourth consecutive failure",
            );
            assert_eq!(
                SPAWNS.get(),
                6,
                "expected 3 initial/recovered spawns plus 3 fresh retries"
            );
        },
    );
}

#[test]
fn frozen_audio_clock_ignores_slow_start_recovers_three_times_and_fails_on_fourth() {
    hosted(
        MODULE,
        "frozen_audio_clock_ignores_slow_start_recovers_three_times_and_fails_on_fourth",
        |mut host| {
            let _decoder = DecoderGuard::install(ten_second_audio);
            let clock = AudioClockGuard::set(0);
            let _dir = open_media(&mut host, "track.flac", "audio/flac", true);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "first audio frame ready",
            );

            // A sink slower than AUDIO_STUCK_TIMEOUT to deliver its first advance is not a stall.
            host.step_virtual(AUDIO_STUCK_TIMEOUT + 0.5);
            let media = viewer(&host).expect("media viewer");
            assert_eq!(SPAWNS.get(), 1, "slow sink start must not trigger recovery");
            assert_eq!(media.stream.stall_recoveries, 0);
            assert_eq!(media.stream.audio_stuck_since, None);
            assert!(media.state.error().is_none());

            // Advance the audio clock so the sink is anchored at 0.5 s.
            clock.update(500_000);
            host.step_virtual(0.016);
            let media = viewer(&host).expect("media viewer");
            assert!(media.stream.audio_anchored);
            assert_eq!(media.stream.position_us, 500_000);
            assert_eq!(media.stream.audio_stuck_since, None);

            // Freeze the audio clock at 500_000 us: one tick arms the stuck timer,
            // staying below AUDIO_STUCK_TIMEOUT does not restart yet.
            host.step_virtual(0.016);
            assert!(
                viewer(&host)
                    .expect("media viewer")
                    .stream
                    .audio_stuck_since
                    .is_some()
            );
            host.step_virtual(AUDIO_STUCK_TIMEOUT - 0.1);
            assert_eq!(SPAWNS.get(), 1, "must wait full AUDIO_STUCK_TIMEOUT");

            // Crossing AUDIO_STUCK_TIMEOUT triggers recovery #1 from 500_000 us.
            host.step_virtual(0.2);
            clock.update(0);
            wait_until(
                &mut host,
                |media| SPAWNS.get() == 2 && media.stream.first_frame,
                "first frozen-clock recovery restarts decoder",
            );
            let media = viewer(&host).expect("media viewer");
            assert_eq!(media.stream.stall_recoveries, 1);
            assert_eq!(start_ticks()[1], media::seek_tick(500_000, 10_000_000));
            assert!(media.state.error().is_none());

            // Keeping the reopened sink stuck at 0 triggers recoveries #2 and #3 via
            // PROGRESS_TIMEOUT, and attempt #4 fails fatally.
            for expected_attempt in 2..=usize::from(MAX_STALL_RECOVERIES) {
                host.step_virtual(PROGRESS_TIMEOUT + 0.1);
                wait_until(
                    &mut host,
                    |media| SPAWNS.get() == expected_attempt + 1 && media.stream.first_frame,
                    "consecutive stalled-clock recovery spawns fresh decoder",
                );
                let media = viewer(&host).expect("media viewer");
                assert_eq!(media.stream.stall_recoveries, expected_attempt as u8);
                assert!(media.state.error().is_none());
            }

            // Attempt 4 exceeds MAX_STALL_RECOVERIES and surfaces a fatal error.
            host.step_virtual(PROGRESS_TIMEOUT + 0.1);
            wait_until(
                &mut host,
                |media| media.state.error().is_some(),
                "fourth consecutive frozen-clock stall becomes fatal",
            );
            let media = viewer(&host).expect("media viewer");
            assert_eq!(SPAWNS.get(), usize::from(MAX_STALL_RECOVERIES) + 1);
            assert!(media.stream.has_fatal_error());
            assert!(!media.state.playing());
        },
    );
}

#[test]
fn frozen_audio_clock_recovery_resets_counter_once_audio_advances() {
    hosted(
        MODULE,
        "frozen_audio_clock_recovery_resets_counter_once_audio_advances",
        |mut host| {
            let _decoder = DecoderGuard::install(ten_second_audio);
            let clock = AudioClockGuard::set(0);
            let _dir = open_media(&mut host, "track.flac", "audio/flac", true);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "first audio frame ready",
            );

            clock.update(400_000);
            host.step_virtual(0.016);
            host.step_virtual(0.016);
            host.step_virtual(AUDIO_STUCK_TIMEOUT + 0.1);
            clock.update(0);
            wait_until(
                &mut host,
                |media| SPAWNS.get() == 2 && media.stream.first_frame,
                "frozen-clock recovery #1 reaches first frame",
            );
            assert_eq!(
                viewer(&host).expect("media viewer").stream.stall_recoveries,
                1,
                "counter remains 1 until recovered audio sink advances"
            );

            // Once the reopened sink advances, position progresses and stall_recoveries resets.
            clock.update(100_000);
            host.step_virtual(0.016);
            let media = viewer(&host).expect("media viewer");
            assert_eq!(media.stream.stall_recoveries, 0);
            assert!(media.stream.audio_anchored);
            assert_eq!(media.stream.audio_stuck_since, None);
            assert_eq!(media.stream.position_us, 500_000);
            assert!(media.state.error().is_none());
        },
    );
}

#[test]
fn pause_and_seek_during_recovery_clear_watchdog_and_retry_state() {
    hosted(
        MODULE,
        "pause_and_seek_during_recovery_clear_watchdog_and_retry_state",
        |mut host| {
            let _decoder = DecoderGuard::install(ten_second_video);
            let _dir = open_media(&mut host, "clip.mp4", "video/mp4", true);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.decoded_frames > 1,
                "initial playback started",
            );
            host.step_virtual(1.0);

            // Trigger recovery #1, then immediately pause before the restart settles.
            inject_failed_event(&mut host, "transient failure");
            assert_eq!(
                viewer(&host).expect("media viewer").stream.stall_recoveries,
                1
            );
            toggle_play_pause(&mut host);
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.playing);
            assert_eq!(media.stream.stall_recoveries, 0);
            assert_eq!(media.stream.audio_stuck_since, None);
            assert_eq!(media.stream.last_progress, None);

            // Advancing past PROGRESS_TIMEOUT while paused must not trigger stall restarts.
            let spawns_when_paused = SPAWNS.get();
            host.step_virtual(PROGRESS_TIMEOUT + 1.0);
            assert!(
                SPAWNS.get() <= spawns_when_paused + 1,
                "paused stream must not keep looping stall recoveries"
            );
            assert!(viewer(&host).expect("media viewer").state.error().is_none());

            // Resume playback, trigger another recovery, then issue a user seek.
            toggle_play_pause(&mut host);
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.playing,
                "resumed playback reaches first frame",
            );
            inject_failed_event(&mut host, "transient failure before seek");
            assert_eq!(
                viewer(&host).expect("media viewer").stream.stall_recoveries,
                1
            );

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert!(command(
                    app,
                    MediaCommand::Seek(Seek::Forward(Duration::from_secs(4))),
                    tx
                ));
            });
            host.turn();
            assert_eq!(
                viewer(&host).expect("media viewer").stream.stall_recoveries,
                0,
                "user seek must clear prior stall recovery count"
            );
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.position_us >= 4_000_000,
                "seek completes cleanly after clearing recovery state",
            );
            assert!(viewer(&host).expect("media viewer").state.error().is_none());
        },
    );
}

fn fifteen_second_video_with_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: true,
        duration_us: 15_000_000,
        start_tick,
        raw_video: false,
    })
}

fn short_video_with_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: true,
        duration_us: 5_000_000,
        start_tick,
        raw_video: false,
    })
}

fn almost_ten_second_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: ease_in::MIN_DURATION_US - 1,
        start_tick,
        raw_video: false,
    })
}

fn unknown_duration_video_with_audio(
    _: SandboxedMedia,
    start_tick: u32,
) -> Result<Session, String> {
    record_spawn(start_tick);
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: true,
        duration_us: media::MAX_DURATION_US,
        start_tick,
        raw_video: false,
    })
}

fn open_media_with_audio_prefs(
    host: &mut Offscreen,
    name: &str,
    content_type: &str,
    autoplay: bool,
    volume: f64,
    muted: bool,
) -> tempfile::TempDir {
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        crate::shell::saved(app).change(|prefs| {
            prefs.preview_volume = volume;
            prefs.preview_muted = muted;
        });
    });
    open_media(host, name, content_type, autoplay)
}

fn send_media_command(host: &mut Offscreen, cmd: MediaCommand) {
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        assert!(command(app, cmd, tx));
    });
    host.turn();
}

#[test]
fn autoplay_fades_in_audio_gain_for_video_and_audio_while_keeping_ui_volume_at_target() {
    let cases: [(&str, &str, Start, f64); 2] = [
        (
            "clip.mp4",
            "video/mp4",
            fifteen_second_video_with_audio,
            1.0,
        ),
        ("track.flac", "audio/flac", ten_second_audio, 0.5),
    ];
    for (name, mime, decoder, ramp_secs) in cases {
        hosted(
            MODULE,
            "autoplay_fades_in_audio_gain_for_video_and_audio_while_keeping_ui_volume_at_target",
            |mut host| {
                let _decoder = DecoderGuard::install(decoder);
                let _clock = AudioClockGuard::set(0);
                let target = 0.8_f32;
                let _dir = open_media_with_audio_prefs(
                    &mut host,
                    name,
                    mime,
                    true,
                    f64::from(target),
                    false,
                );
                wait_until(
                    &mut host,
                    |media| media.stream.first_frame && media.stream.audio.is_some(),
                    "first frame ready with live audio output",
                );

                let media = viewer(&host).expect("media viewer");
                assert!(
                    media.stream.is_easing_in(),
                    "{name}: ease-in must be active"
                );
                let started_at = media
                    .stream
                    .ease_in
                    .started_at()
                    .expect("ramp started on first frame");
                let (initial_vol, initial_muted) = media.audio_levels().expect("live audio output");
                assert!(!initial_muted);
                assert!(
                    initial_vol < 0.02,
                    "{name}: expected near-silent start, got {initial_vol}"
                );
                assert!((media.state.volume() - target).abs() < 1e-4);

                let mut previous = initial_vol;
                for fraction in [0.25, 0.5, 0.75] {
                    step_to(&mut host, started_at + ramp_secs * fraction);
                    let media = viewer(&host).expect("media viewer");
                    let (actual, muted) = media.audio_levels().expect("live audio output");
                    let expected = target * ease_in::gain(fraction) as f32;
                    assert!(!muted);
                    assert!(
                        media.stream.is_easing_in(),
                        "{name}: ramp stays active at {fraction}"
                    );
                    assert!(
                        (actual - expected).abs() < 1e-3,
                        "{name}: at {fraction} expected {expected}, got {actual}"
                    );
                    assert!(
                        actual > previous,
                        "{name}: gain must rise monotonically ({previous} -> {actual})"
                    );
                    assert!(
                        (media.state.volume() - target).abs() < 1e-4,
                        "{name}: UI slider volume must stay at target {target}"
                    );
                    assert!(
                        (crate::shell::preferences(host.app()).preview_volume - f64::from(target))
                            .abs()
                            < 1e-4,
                        "{name}: saved volume preference must stay untouched"
                    );
                    previous = actual;
                }

                step_to(&mut host, started_at + ramp_secs);
                let media = viewer(&host).expect("media viewer");
                let (final_vol, muted) = media.audio_levels().expect("live audio output");
                assert!(!muted);
                assert!(
                    (final_vol - target).abs() < 1e-4,
                    "{name}: expected target volume {target} at end of ramp, got {final_vol}"
                );
                assert!(
                    !media.stream.is_easing_in(),
                    "{name}: ramp must complete after {ramp_secs} s"
                );
                assert!((media.state.volume() - target).abs() < 1e-4);
            },
        );
    }
}

#[test]
fn autoplay_ease_in_bypasses_short_muted_and_manual_play_but_eases_unknown_duration() {
    hosted(
        MODULE,
        "autoplay_ease_in_bypasses_short_muted_and_manual_play_but_eases_unknown_duration",
        |mut host| {
            let target = 0.8_f32;
            let _clock = AudioClockGuard::set(0);

            // Clips shorter than 10 s play at full target volume immediately.
            for (name, mime, decoder) in [
                ("short.mp4", "video/mp4", short_video_with_audio as Start),
                ("short.flac", "audio/flac", almost_ten_second_audio as Start),
            ] {
                let _decoder = DecoderGuard::install(decoder);
                let _dir = open_media_with_audio_prefs(
                    &mut host,
                    name,
                    mime,
                    true,
                    f64::from(target),
                    false,
                );
                wait_until(
                    &mut host,
                    |media| media.stream.first_frame && media.stream.audio.is_some(),
                    "short clip ready",
                );
                let media = viewer(&host).expect("media viewer");
                assert!(
                    !media.stream.is_easing_in(),
                    "{name}: short clip bypasses ramp"
                );
                let (vol, muted) = media.audio_levels().expect("live audio");
                assert!(!muted);
                assert!(
                    (vol - target).abs() < 1e-4,
                    "{name}: expected immediate full gain {target}, got {vol}"
                );
            }

            // Muted autoplay does not arm a ramp; unmuting immediately plays at full gain.
            {
                let _decoder = DecoderGuard::install(fifteen_second_video_with_audio);
                let _dir = open_media_with_audio_prefs(
                    &mut host,
                    "muted.mp4",
                    "video/mp4",
                    true,
                    f64::from(target),
                    true,
                );
                wait_until(
                    &mut host,
                    |media| media.stream.first_frame && media.stream.audio.is_some(),
                    "muted clip ready",
                );
                let media = viewer(&host).expect("media viewer");
                assert!(!media.stream.is_easing_in(), "muted autoplay skips ramp");
                let (vol, muted) = media.audio_levels().expect("live audio");
                assert!(muted);
                assert!((vol - target).abs() < 1e-4);

                send_media_command(&mut host, MediaCommand::Mute);
                let media = viewer(&host).expect("media viewer");
                let (vol, muted) = media.audio_levels().expect("live audio");
                assert!(!muted);
                assert!((vol - target).abs() < 1e-4);
                assert!(!media.stream.is_easing_in());
            }

            // Manual Play (autoplay off) starts immediately at full target gain.
            {
                let _decoder = DecoderGuard::install(fifteen_second_video_with_audio);
                let _dir = open_media_with_audio_prefs(
                    &mut host,
                    "manual.mp4",
                    "video/mp4",
                    false,
                    f64::from(target),
                    false,
                );
                wait_until(
                    &mut host,
                    |media| media.stream.first_frame && media.stream.audio.is_some(),
                    "paused manual clip ready",
                );
                toggle_play_pause(&mut host);
                let media = viewer(&host).expect("media viewer");
                assert!(media.stream.playing);
                assert!(
                    !media.stream.is_easing_in(),
                    "manual play must not arm ramp"
                );
                let (vol, muted) = media.audio_levels().expect("live audio");
                assert!(!muted);
                assert!((vol - target).abs() < 1e-4);
            }

            // Unknown duration (MAX_DURATION_US) still eases in on autoplay, matching main.
            {
                let _decoder = DecoderGuard::install(unknown_duration_video_with_audio);
                let _dir = open_media_with_audio_prefs(
                    &mut host,
                    "stream.mp4",
                    "video/mp4",
                    true,
                    f64::from(target),
                    false,
                );
                wait_until(
                    &mut host,
                    |media| media.stream.first_frame && media.stream.audio.is_some(),
                    "unknown-duration clip ready",
                );
                let started_at = viewer(&host)
                    .expect("media viewer")
                    .stream
                    .ease_in
                    .started_at()
                    .expect("unknown duration eases in");
                step_to(&mut host, started_at + 0.5);
                let (mid, _) = viewer(&host)
                    .expect("media viewer")
                    .audio_levels()
                    .expect("live audio");
                assert!((mid - target * ease_in::gain(0.5) as f32).abs() < 1e-3);
                step_to(&mut host, started_at + 1.0);
                let media = viewer(&host).expect("media viewer");
                assert!(!media.stream.is_easing_in());
                assert!((media.audio_levels().expect("live audio").0 - target).abs() < 1e-4);
            }
        },
    );
}

#[test]
fn manual_seek_pause_and_volume_or_mute_edit_immediately_cancel_ease_in() {
    hosted(
        MODULE,
        "manual_seek_pause_and_volume_or_mute_edit_immediately_cancel_ease_in",
        |mut host| {
            let _decoder = DecoderGuard::install(fifteen_second_video_with_audio);
            let _clock = AudioClockGuard::set(0);
            let target = 0.8_f32;

            // 1. Manual seek cancels ease-in and snaps output gain to target immediately.
            let _dir1 = open_media_with_audio_prefs(
                &mut host,
                "seek.mp4",
                "video/mp4",
                true,
                f64::from(target),
                false,
            );
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "seek clip ready",
            );
            let started_at = viewer(&host)
                .expect("media viewer")
                .stream
                .ease_in
                .started_at()
                .expect("ramp active before seek");
            step_to(&mut host, started_at + 0.25);
            assert!(
                viewer(&host)
                    .expect("media viewer")
                    .audio_levels()
                    .unwrap()
                    .0
                    < 0.2
            );

            send_media_command(
                &mut host,
                MediaCommand::Seek(Seek::Forward(Duration::from_secs(3))),
            );
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.is_easing_in(), "seek cancels ease-in");
            assert!(
                (media.audio_levels().expect("live audio").0 - target).abs() < 1e-4,
                "seek snaps output gain immediately to target"
            );
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.position_us >= 3_000_000,
                "post-seek playback ready",
            );
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.is_easing_in());
            assert!((media.audio_levels().expect("live audio").0 - target).abs() < 1e-4);

            // 2. Manual pause/play cancels ease-in and resumes at full target gain.
            let _dir2 = open_media_with_audio_prefs(
                &mut host,
                "pause.mp4",
                "video/mp4",
                true,
                f64::from(target),
                false,
            );
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "pause clip ready",
            );
            assert!(viewer(&host).expect("media viewer").stream.is_easing_in());
            toggle_play_pause(&mut host);
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.playing);
            assert!(!media.stream.is_easing_in(), "pause cancels ease-in");
            assert!((media.audio_levels().expect("live audio").0 - target).abs() < 1e-4);

            toggle_play_pause(&mut host);
            let media = viewer(&host).expect("media viewer");
            assert!(media.stream.playing);
            assert!(
                !media.stream.is_easing_in(),
                "resuming does not re-arm ease-in"
            );
            assert!((media.audio_levels().expect("live audio").0 - target).abs() < 1e-4);

            // 3. Explicit volume step mid-ramp cancels ease-in and snaps to new target.
            let _dir3 = open_media_with_audio_prefs(
                &mut host,
                "volume.mp4",
                "video/mp4",
                true,
                f64::from(target),
                false,
            );
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "volume clip ready",
            );
            assert!(viewer(&host).expect("media viewer").stream.is_easing_in());
            send_media_command(&mut host, MediaCommand::VolumeDown);
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.is_easing_in(), "volume edit cancels ease-in");
            assert!((media.state.volume() - 0.7).abs() < 1e-4);
            assert!((media.audio_levels().expect("live audio").0 - 0.7).abs() < 1e-4);

            // 4. Explicit mute toggle mid-ramp cancels ease-in; unmuting plays at full gain.
            let _dir4 = open_media_with_audio_prefs(
                &mut host,
                "mute-toggle.mp4",
                "video/mp4",
                true,
                f64::from(target),
                false,
            );
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "mute-toggle clip ready",
            );
            assert!(viewer(&host).expect("media viewer").stream.is_easing_in());
            send_media_command(&mut host, MediaCommand::Mute);
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.is_easing_in(), "mute toggle cancels ease-in");
            assert_eq!(media.audio_levels(), Some((target, true)));

            send_media_command(&mut host, MediaCommand::Mute);
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.is_easing_in());
            assert_eq!(media.audio_levels(), Some((target, false)));
        },
    );
}

#[test]
fn stall_recovery_does_not_rearm_or_linger_on_autoplay_ease_in() {
    hosted(
        MODULE,
        "stall_recovery_does_not_rearm_or_linger_on_autoplay_ease_in",
        |mut host| {
            let _decoder = DecoderGuard::install(fifteen_second_video_with_audio);
            let clock = AudioClockGuard::set(0);
            let target = 0.8_f32;
            let _dir = open_media_with_audio_prefs(
                &mut host,
                "recover.mp4",
                "video/mp4",
                true,
                f64::from(target),
                false,
            );
            wait_until(
                &mut host,
                |media| media.stream.first_frame && media.stream.audio.is_some(),
                "initial playback started",
            );

            // Trigger a mid-play failure while still inside the autoplay fade-in window.
            let started_at = viewer(&host)
                .expect("media viewer")
                .stream
                .ease_in
                .started_at()
                .expect("initial ease-in active");
            step_to(&mut host, started_at + 0.25);
            assert!(viewer(&host).expect("media viewer").stream.is_easing_in());
            clock.update(250_000);
            host.step_virtual(0.016);
            inject_failed_event(&mut host, "worker crashed mid-fade");

            wait_until(
                &mut host,
                |media| {
                    SPAWNS.get() == 2 && media.stream.first_frame && media.stream.audio.is_some()
                },
                "mid-fade stall recovery reaches first frame",
            );
            let media = viewer(&host).expect("media viewer");
            assert!(
                !media.stream.is_easing_in(),
                "stall recovery must cancel active fade-in and never re-arm it"
            );
            let (vol, muted) = media.audio_levels().expect("reopened audio output");
            assert!(!muted);
            assert!(
                (vol - target).abs() < 1e-4,
                "recovered audio output must open at full target volume {target}, got {vol}"
            );

            // A second recovery after normal playback also keeps full gain without re-arming.
            clock.update(1_000_000);
            host.step_virtual(0.016);
            inject_failed_event(&mut host, "second transient crash");
            wait_until(
                &mut host,
                |media| {
                    SPAWNS.get() == 3 && media.stream.first_frame && media.stream.audio.is_some()
                },
                "post-ramp stall recovery reaches first frame",
            );
            let media = viewer(&host).expect("media viewer");
            assert!(!media.stream.is_easing_in());
            assert!((media.audio_levels().expect("reopened audio output").0 - target).abs() < 1e-4);
        },
    );
}

struct PositionGuard(PathBuf);

impl Drop for PositionGuard {
    fn drop(&mut self) {
        positions::forget(&self.0);
    }
}

fn close_media(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        app.preview.viewer.stop();
        app.preview.viewer = Viewer::Empty;
        tx.wake_after(Duration::ZERO);
    });
    host.turn();
}

fn set_video_start(host: &mut Offscreen, percent: u32) {
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        crate::shell::saved(app).change(|prefs| prefs.preview_video_start = percent);
    });
}

fn media_fixture(dir: &tempfile::TempDir, name: &str) -> (PathBuf, PositionGuard) {
    let path = dir.path().join(name);
    std::fs::write(&path, b"").expect("placeholder media file");
    (path.clone(), PositionGuard(path))
}

#[test]
fn closing_video_before_header_preserves_remembered_resume_position() {
    hosted(
        MODULE,
        "closing_video_before_header_preserves_remembered_resume_position",
        |mut host| {
            let dir = tempfile::tempdir().expect("temp dir for media fixture");
            let (clip, _clip_guard) = media_fixture(&dir, "clip.mp4");
            let (fresh, _fresh_guard) = media_fixture(&dir, "fresh.mp4");
            let saved_us = 4_500_000;
            positions::remember(clip.clone(), saved_us);

            // Closing before START_DWELL / Event::Prepared leaves the saved resume position intact.
            {
                let _decoder = DecoderGuard::install(ten_second_video);
                open_media_at(&mut host, clip.clone(), "video/mp4", false);
                assert!(viewer(&host).expect("media viewer").stream.header.is_none());
                close_media(&mut host);
            }
            assert_eq!(positions::recall(&clip), Some(saved_us));
            assert_eq!(positions::resume(&clip), Some(saved_us));

            // Failing before Event::Prepared and closing also preserves the saved resume position.
            {
                let _decoder = DecoderGuard::scripted([ScriptedOutcome::FailImmediately]);
                open_media_at(&mut host, clip.clone(), "video/mp4", false);
                wait_until(&mut host, |m| m.state.error().is_some(), "pre-header error");
                assert!(viewer(&host).expect("media viewer").stream.header.is_none());
                close_media(&mut host);
            }
            assert_eq!(positions::recall(&clip), Some(saved_us));

            // Reopening after those early closes still resumes at the saved timestamp.
            {
                let _decoder = DecoderGuard::install(ten_second_video);
                open_media_at(&mut host, clip.clone(), "video/mp4", false);
                wait_until(
                    &mut host,
                    |m| m.stream.first_frame && m.stream.position_us >= 4_400_000,
                    "reopened video resumes at preserved position",
                );
                assert!(start_ticks().contains(&media::seek_tick(saved_us, 10_000_000)));
                close_media(&mut host);
            }

            // With preview_video_start > 0, closing before Event::Prepared keeps an existing 0
            // marker and does not mark a never-prepared video as already previewed.
            set_video_start(&mut host, 25);
            positions::remember(clip.clone(), 0);
            {
                let _decoder = DecoderGuard::install(ten_second_video);
                open_media_at(&mut host, clip.clone(), "video/mp4", false);
                close_media(&mut host);
                open_media_at(&mut host, fresh.clone(), "video/mp4", false);
                close_media(&mut host);
            }
            assert_eq!(positions::recall(&clip), Some(0));
            assert_eq!(positions::recall(&fresh), None);
        },
    );
}

#[test]
fn closing_prepared_media_updates_or_forgets_resume_position() {
    hosted(
        MODULE,
        "closing_prepared_media_updates_or_forgets_resume_position",
        |mut host| {
            let dir = tempfile::tempdir().expect("temp dir for media fixture");
            let (clip, _clip_guard) = media_fixture(&dir, "clip.mp4");
            let (brief, _brief_guard) = media_fixture(&dir, "brief.mp4");
            let (track, _track_guard) = media_fixture(&dir, "track.flac");

            // 1. Closing a prepared video partway through remembers its new position.
            {
                let _decoder = DecoderGuard::install(ten_second_video);
                open_media_at(&mut host, clip.clone(), "video/mp4", false);
                wait_until(&mut host, |m| m.stream.first_frame, "clip ready");
                let forward = MediaCommand::Seek(Seek::Forward(Duration::from_secs(4)));
                send_media_command(&mut host, forward);
                wait_until(
                    &mut host,
                    |m| m.stream.first_frame && m.stream.position_us >= 4_000_000,
                    "sought partway through clip",
                );
                close_media(&mut host);
            }
            assert!(positions::recall(&clip).is_some_and(|us| us >= 4_000_000));

            // 2. Seeking back to start forgets at start_percent == 0 and records 0 at > 0.
            for (start_percent, expected) in [(0, None), (25, Some(0))] {
                positions::remember(clip.clone(), 4_500_000);
                set_video_start(&mut host, start_percent);
                let _decoder = DecoderGuard::install(ten_second_video);
                open_media_at(&mut host, clip.clone(), "video/mp4", false);
                wait_until(
                    &mut host,
                    |m| m.stream.first_frame && m.stream.position_us >= 4_400_000,
                    "resumed before seeking back to start",
                );
                send_media_command(&mut host, MediaCommand::Seek(Seek::Start));
                wait_until(
                    &mut host,
                    |m| m.stream.first_frame && m.stream.position_us <= positions::RESTORE_MIN_US,
                    "sought back to start",
                );
                close_media(&mut host);
                assert_eq!(positions::recall(&clip), expected);
                assert_eq!(positions::resume(&clip), None);
            }

            // 3. Playing to end with start_percent == 0 forgets the remembered position.
            set_video_start(&mut host, 0);
            positions::remember(brief.clone(), 5_000_000);
            {
                let _decoder = DecoderGuard::install(brief_video);
                open_media_at(&mut host, brief.clone(), "video/mp4", true);
                wait_until(&mut host, |m| m.stream.ended, "brief video reached end");
                close_media(&mut host);
            }
            assert_eq!(positions::recall(&brief), None);

            // 4. Prepared audio-only media never retains a resume position.
            positions::remember(track.clone(), 4_500_000);
            {
                let _decoder = DecoderGuard::install(ten_second_audio);
                open_media_at(&mut host, track.clone(), "audio/flac", false);
                wait_until(&mut host, |m| m.stream.first_frame, "audio track prepared");
                close_media(&mut host);
            }
            assert_eq!(positions::recall(&track), None);
        },
    );
}

#[test]
fn raw_video_streams_start_at_zero_regardless_of_name_while_containers_honor_video_start() {
    hosted(
        MODULE,
        "raw_video_streams_start_at_zero_regardless_of_name_while_containers_honor_video_start",
        |mut host| {
            let dir = tempfile::tempdir().expect("temp dir for media fixture");
            let (disguised, _disguised_guard) = media_fixture(&dir, "disguised.mp4");
            let (extensionless, _extensionless_guard) = media_fixture(&dir, "renamed-stream");
            let (container, _container_guard) = media_fixture(&dir, "container.mp4");
            set_video_start(&mut host, 25);

            // A raw elementary stream arriving with a container MIME still starts at 0% once
            // Event::Prepared reports raw_video = true, even with a known finite duration.
            for (path, content_type) in [
                (&disguised, "video/mp4"),
                (&extensionless, "application/octet-stream"),
            ] {
                let _decoder = DecoderGuard::install(ten_second_raw_video);
                open_media_at(&mut host, path.clone(), content_type, false);
                wait_until(&mut host, |m| m.stream.first_frame, "raw stream ready");
                assert_eq!(start_ticks(), [0], "{path:?} must not restart at 25%");
                assert_eq!(
                    viewer(&host).expect("raw viewer").stream.position_us,
                    0,
                    "{path:?} must stay at 0:00"
                );
                close_media(&mut host);
                assert_eq!(
                    positions::recall(path),
                    None,
                    "raw stream skipping start_percent does not record a 0 marker"
                );
            }

            // A normal seekable container video honors preview_video_start = 25%.
            {
                let _decoder = DecoderGuard::install(ten_second_video);
                open_media_at(&mut host, container.clone(), "video/mp4", false);
                wait_until(
                    &mut host,
                    |m| m.stream.first_frame && m.stream.position_us >= 2_400_000,
                    "container opens at configured 25% start",
                );
                assert_eq!(
                    start_ticks(),
                    [0, media::seek_tick(2_500_000, 10_000_000)],
                    "container restarts at 25% of duration"
                );
                close_media(&mut host);
            }
        },
    );
}
