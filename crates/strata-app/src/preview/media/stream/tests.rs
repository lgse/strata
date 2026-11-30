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
    START, Start,
};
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

fn inject_failed_event(host: &mut Offscreen, message: &str) {
    let message = message.to_owned();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        if let Viewer::Media(media) = &mut app.preview.viewer {
            let session = media.stream.session;
            let now = tx.clock();
            let _ = media
                .stream
                .receive(session, vec![Event::Failed(message)], now);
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
