// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::PathBuf,
    time::Duration,
};

use strata_components::media_player::{MediaCommand, PlaybackClock, PlaybackState, Seek};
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
    host::offscreen::Offscreen,
    preview::{
        media::{Arrived, command, ready},
        viewer::Viewer,
    },
    test_support::PATIENCE,
};

macro_rules! stream_test {
    ($name:ident, |$h:ident| $body:block) => {
        #[test]
        fn $name() {
            crate::test_support::hosted(
                "preview::media::stream::tests",
                stringify!($name),
                |mut $h| $body,
            );
        }
    };
}

#[derive(Clone, Copy)]
enum Outcome {
    Ok,
    FailNow,
    FailAfter1,
}

thread_local! {
    static SPAWNS: Cell<usize> = const { Cell::new(0) };
    static TICKS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static SCRIPT: RefCell<VecDeque<Outcome>> = const { RefCell::new(VecDeque::new()) };
}

struct DecGuard;
impl DecGuard {
    fn set(start: Start) -> Self {
        SPAWNS.set(0);
        TICKS.with_borrow_mut(Vec::clear);
        SCRIPT.with_borrow_mut(VecDeque::clear);
        START.set(Some(start));
        Self
    }
    fn scripted(seq: impl IntoIterator<Item = Outcome>) -> Self {
        let g = Self::set(scripted_video);
        SCRIPT.with_borrow_mut(|s| s.extend(seq));
        g
    }
}
impl Drop for DecGuard {
    fn drop(&mut self) {
        START.set(None);
        TICKS.with_borrow_mut(Vec::clear);
        SCRIPT.with_borrow_mut(VecDeque::clear);
    }
}

struct ClockGuard;
impl ClockGuard {
    fn set(us: u64) -> Self {
        AUDIO_HEARD_US.set(Some(us));
        Self
    }
    fn at(&self, us: u64) {
        AUDIO_HEARD_US.set(Some(us));
    }
}
impl Drop for ClockGuard {
    fn drop(&mut self) {
        AUDIO_HEARD_US.set(None);
    }
}

struct PosGuard(PathBuf);
impl Drop for PosGuard {
    fn drop(&mut self) {
        positions::forget(&self.0);
    }
}

fn spawn(
    width: u32,
    height: u32,
    audio: bool,
    duration_us: u64,
    start_tick: u32,
    raw_video: bool,
) -> Result<Session, String> {
    SPAWNS.set(SPAWNS.get() + 1);
    TICKS.with_borrow_mut(|t| t.push(start_tick));
    fixtures::stream(Header {
        width,
        height,
        audio,
        duration_us,
        start_tick,
        raw_video,
    })
}
fn ticks() -> Vec<u32> {
    TICKS.with_borrow(Clone::clone)
}
fn scripted_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    SPAWNS.set(SPAWNS.get() + 1);
    TICKS.with_borrow_mut(|t| t.push(start_tick));
    let hdr = Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    };
    match SCRIPT
        .with_borrow_mut(VecDeque::pop_front)
        .unwrap_or(Outcome::Ok)
    {
        Outcome::Ok => fixtures::stream(hdr),
        Outcome::FailNow => fixtures::failing_stream(),
        Outcome::FailAfter1 => fixtures::failing_after(hdr, 1, "decoder crashed"),
    }
}
fn vid10(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    spawn(16, 16, false, 10_000_000, t, false)
}
fn aud10(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    spawn(0, 0, true, 10_000_000, t, false)
}
fn brief(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    spawn(16, 16, false, 200_000, t, false)
}
fn av15(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    spawn(16, 16, true, 15_000_000, t, false)
}

fn open_at(h: &mut Offscreen, path: PathBuf, mime: &str, autoplay: bool) {
    let entry = crate::preview::tests::file_entry(path.clone());
    let media = SandboxedMedia {
        path,
        size: MediaPreviewSize::new(320, 180),
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only: mime.starts_with("audio/"),
    };
    let content_type = mime.to_owned();
    h.runtime().update(move |a, tx| {
        crate::shell::saved(a).change(|p| p.preview_autoplay = autoplay);
        a.preview.viewer.stop();
        a.preview.viewer = ready(
            a,
            Arrived {
                entry,
                content_type,
                media,
            },
            tx,
        );
        tx.wake_after(Duration::ZERO);
    });
}
fn open(h: &mut Offscreen, name: &str, mime: &str, autoplay: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join(name);
    std::fs::write(&p, b"").unwrap();
    open_at(h, p, mime, autoplay);
    dir
}
fn open_prefs(
    h: &mut Offscreen,
    name: &str,
    mime: &str,
    autoplay: bool,
    vol: f64,
    muted: bool,
) -> tempfile::TempDir {
    h.runtime().update(move |a, _| {
        crate::shell::saved(a).change(|p| {
            p.preview_volume = vol;
            p.preview_muted = muted;
        })
    });
    open(h, name, mime, autoplay)
}
fn close(h: &mut Offscreen) {
    h.runtime().update(|a, tx| {
        a.preview.viewer.stop();
        a.preview.viewer = Viewer::Empty;
        tx.wake_after(Duration::ZERO);
    });
    h.turn();
}

struct Live<'a> {
    st: &'a strata_components::media_player::MediaState,
    s: &'a Stream,
}
fn live(h: &Offscreen) -> Option<Live<'_>> {
    match &h.app().preview.viewer {
        Viewer::Media(m) => Some(Live {
            st: &m.state,
            s: m.stream.as_ref()?,
        }),
        _ => None,
    }
}
fn wait(h: &mut Offscreen, pred: impl Fn(&Live<'_>) -> bool, what: &str) {
    assert!(
        h.run_until(PATIENCE, |h| live(h).is_some_and(|m| pred(&m))),
        "{what}"
    );
}
fn wait_audio(h: &mut Offscreen, what: &str) {
    wait(h, |m| m.s.first_frame && m.s.audio.is_some(), what);
}
fn wait_playing(h: &mut Offscreen, what: &str) {
    wait(h, |m| m.s.first_frame && m.s.decoded_frames > 1, what);
}
fn settle_idle(h: &mut Offscreen) {
    for _ in 0..240 {
        while h.turn() {}
        let clk = h.runtime_ref().clock;
        let Some(next) = h.runtime_ref().wake_deadline() else {
            break;
        };
        if next - clk >= 1.0 {
            break;
        }
        h.step_virtual((next - clk).max(0.0) + 1e-6);
    }
}
fn step_to(h: &mut Offscreen, target: f64) {
    h.step_virtual((target - h.runtime_ref().clock).max(0.0));
}
fn cmd(h: &mut Offscreen, c: MediaCommand) {
    h.runtime().update(move |a, tx| assert!(command(a, c, tx)));
    h.turn();
}
fn fail_now(h: &mut Offscreen, msg: &str) {
    let msg = msg.to_owned();
    h.runtime().update(move |a, tx| {
        if let Viewer::Media(m) = &mut a.preview.viewer
            && let Some(s) = &mut m.stream
        {
            let _ = s.receive(s.session, vec![Event::Failed(msg)], tx.clock());
            tx.wake_after(Duration::ZERO);
        }
    });
    h.turn();
}
fn fixture(dir: &tempfile::TempDir, name: &str) -> (PathBuf, PosGuard) {
    let p = dir.path().join(name);
    std::fs::write(&p, b"").unwrap();
    (p.clone(), PosGuard(p))
}

stream_test!(paused_idle_wake_dormant_and_ended_lifecycle, |h| {
    // Paused video -> 30s dormant keeping frame -> Play spawns #2 -> pause re-arms; audio drops sink; ended skips dormant.
    let _d = DecGuard::set(vid10);
    let _dir = open(&mut h, "clip.mp4", "video/mp4", false);
    wait(&mut h, |m| m.s.first_frame && m.st.has_frame(), "first");
    settle_idle(&mut h);
    let due = live(&h).unwrap().s.paused_at.unwrap() + PAUSED_IDLE;
    let sched = h.runtime_ref().wake_deadline().unwrap();
    assert!((sched - due).abs() < 1e-3 && SPAWNS.get() == 1);

    step_to(&mut h, due - 1.0);
    assert!(live(&h).is_some_and(|m| !m.s.dormant && m.s.pump.is_some()));
    step_to(&mut h, sched + 1e-6);
    let m = live(&h).unwrap();
    assert!(
        m.s.dormant
            && m.s.pump.is_none()
            && m.s.stopping.is_none()
            && m.st.has_frame()
            && m.s.state() == PlaybackState::Paused
            && h.runtime_ref().wake_deadline().is_none()
    );

    cmd(&mut h, MediaCommand::PlayPause);
    wait(&mut h, |m| m.s.first_frame && m.st.playing(), "resumed");
    assert!(SPAWNS.get() == 2 && !live(&h).unwrap().s.dormant);
    drop(_d);

    let _d = DecGuard::set(aud10);
    let _dir = open(&mut h, "t.flac", "audio/flac", false);
    wait(&mut h, |m| m.s.first_frame && m.s.audio.is_some(), "audio");
    settle_idle(&mut h);
    let sched = h.runtime_ref().wake_deadline().unwrap();
    step_to(&mut h, sched + 1e-6);
    let m = live(&h).unwrap();
    assert!(
        m.s.dormant
            && m.s.pump.is_none()
            && m.s.audio.is_none()
            && h.runtime_ref().wake_deadline().is_none()
    );
    drop(_d);

    let _d = DecGuard::set(brief);
    let _dir = open(&mut h, "b.mp4", "video/mp4", true);
    wait(&mut h, |m| m.s.ended, "EOF");
    settle_idle(&mut h);
    let m = live(&h).unwrap();
    assert!(
        m.s.pump.is_none()
            && !m.s.dormant
            && m.s.idle_wake_at.is_none()
            && h.runtime_ref().wake_deadline().is_none()
    );
    h.step_virtual(PAUSED_IDLE + 5.0);
    assert!(!live(&h).unwrap().s.dormant);
    cmd(&mut h, MediaCommand::PlayPause);
    wait(&mut h, |m| m.st.playing() && !m.s.ended, "replayed");
    assert!(!live(&h).unwrap().s.dormant);
});

stream_test!(stall_recovery_budget_reset_and_cancel, |h| {
    // 1. Startup failure fails immediately; mid-play recovers 3x then fails fatally.
    {
        let _d = DecGuard::scripted([Outcome::FailNow]);
        let _dir = open(&mut h, "bad.mp4", "video/mp4", true);
        wait(&mut h, |m| m.st.error().is_some(), "startup");
        let m = live(&h).unwrap();
        assert!(
            SPAWNS.get() == 1
                && ticks() == [0]
                && m.s.stall_recoveries == 0
                && m.s.has_fatal_error()
                && !m.st.playing()
        );
    }
    {
        let _d = DecGuard::scripted([
            Outcome::Ok,
            Outcome::FailAfter1,
            Outcome::FailAfter1,
            Outcome::FailAfter1,
        ]);
        let _dir = open(&mut h, "c.mp4", "video/mp4", true);
        wait_playing(&mut h, "play");
        h.step_virtual(1.05);
        let want = media::seek_tick(live(&h).unwrap().s.position_us, 10_000_000);
        fail_now(&mut h, "died");
        assert!(live(&h).is_some_and(|m| m.st.error().is_none()));
        wait(&mut h, |m| m.st.error().is_some(), "4th fatal");
        let t = ticks();
        assert!(
            SPAWNS.get() == usize::from(MAX_STALL_RECOVERIES) + 1
                && t[0] == 0
                && t[1] >= want
                && t[2..].iter().all(|&x| x >= want.saturating_sub(1))
                && live(&h).unwrap().s.has_fatal_error()
        );
    }

    // 2. Healthy progress resets retry budget; pause & seek cancel watchdog.
    {
        let _d = DecGuard::scripted([
            Outcome::Ok,
            Outcome::FailAfter1,
            Outcome::Ok,
            Outcome::FailAfter1,
            Outcome::FailAfter1,
            Outcome::FailAfter1,
        ]);
        let _dir = open(&mut h, "c.mp4", "video/mp4", true);
        wait_playing(&mut h, "play");
        h.step_virtual(1.0);
        fail_now(&mut h, "hiccup");
        wait(&mut h, |m| SPAWNS.get() == 3 && m.s.first_frame, "spawn 3");
        assert_eq!(live(&h).unwrap().s.stall_recoveries, 2);
        wait(&mut h, |m| m.s.decoded_frames > 1, "post-first");
        h.step_virtual(0.2);
        assert_eq!(live(&h).unwrap().s.stall_recoveries, 0);
        fail_now(&mut h, "burst");
        wait(&mut h, |m| m.st.error().is_some(), "fresh budget");
        assert_eq!(SPAWNS.get(), 6);
    }

    let _d = DecGuard::set(vid10);
    let _dir = open(&mut h, "c.mp4", "video/mp4", true);
    wait_playing(&mut h, "play");
    h.step_virtual(1.0);
    fail_now(&mut h, "transient");
    assert_eq!(live(&h).unwrap().s.stall_recoveries, 1);
    cmd(&mut h, MediaCommand::PlayPause);
    let m = live(&h).unwrap();
    assert!(!m.s.playing && m.s.stall_recoveries == 0 && m.s.last_progress.is_none());
    let before = SPAWNS.get();
    h.step_virtual(PROGRESS_TIMEOUT + 1.0);
    assert!(SPAWNS.get() <= before + 1 && live(&h).unwrap().st.error().is_none());

    cmd(&mut h, MediaCommand::PlayPause);
    wait(&mut h, |m| m.s.first_frame && m.s.playing, "resumed");
    fail_now(&mut h, "before seek");
    cmd(
        &mut h,
        MediaCommand::Seek(Seek::Forward(Duration::from_secs(4))),
    );
    assert_eq!(live(&h).unwrap().s.stall_recoveries, 0);
    wait(
        &mut h,
        |m| m.s.first_frame && m.s.position_us >= 4_000_000,
        "sought",
    );
});

stream_test!(frozen_audio_clock_recovery_and_reset, |h| {
    let _d = DecGuard::set(aud10);
    let clk = ClockGuard::set(0);
    let _dir = open(&mut h, "t.flac", "audio/flac", true);
    wait_audio(&mut h, "audio");

    h.step_virtual(AUDIO_STUCK_TIMEOUT + 0.5);
    assert_eq!(
        (SPAWNS.get(), live(&h).unwrap().s.audio_stuck_since),
        (1, None)
    );
    clk.at(500_000);
    h.step_virtual(0.016);
    assert!(live(&h).unwrap().s.audio_anchored && live(&h).unwrap().s.position_us == 500_000);
    h.step_virtual(0.016);
    h.step_virtual(AUDIO_STUCK_TIMEOUT - 0.1);
    assert!(live(&h).unwrap().s.audio_stuck_since.is_some() && SPAWNS.get() == 1);

    h.step_virtual(0.2);
    clk.at(0);
    wait(&mut h, |m| SPAWNS.get() == 2 && m.s.first_frame, "rec 1");
    assert_eq!(ticks()[1], media::seek_tick(500_000, 10_000_000));
    for n in 2..=usize::from(MAX_STALL_RECOVERIES) {
        h.step_virtual(PROGRESS_TIMEOUT + 0.1);
        wait(&mut h, |m| SPAWNS.get() == n + 1 && m.s.first_frame, "rec");
        assert_eq!(live(&h).unwrap().s.stall_recoveries, n as u8);
    }
    h.step_virtual(PROGRESS_TIMEOUT + 0.1);
    wait(&mut h, |m| m.st.error().is_some(), "4th fatal");
    assert!(live(&h).unwrap().s.has_fatal_error());

    drop(_d);
    let _d = DecGuard::set(aud10);
    clk.at(0);
    let _dir = open(&mut h, "t2.flac", "audio/flac", true);
    wait(
        &mut h,
        |m| m.s.first_frame && m.s.audio.is_some(),
        "audio 2",
    );
    clk.at(400_000);
    h.step_virtual(0.016);
    h.step_virtual(0.016);
    h.step_virtual(AUDIO_STUCK_TIMEOUT + 0.1);
    clk.at(0);
    wait(&mut h, |m| SPAWNS.get() == 2 && m.s.first_frame, "rec");
    clk.at(100_000);
    h.step_virtual(0.016);
    let s = live(&h).unwrap().s;
    assert_eq!(
        (s.stall_recoveries, s.position_us, s.audio_stuck_since),
        (0, 500_000, None)
    );
});

stream_test!(autoplay_ease_in_ramp_bypasses_cancel_and_recovery, |h| {
    let target = 0.8_f32;
    let clk = ClockGuard::set(0);

    // Video (1s) & audio (0.5s) ease in while UI & pref stay at target.
    for (name, mime, dec, ramp) in [
        ("c.mp4", "video/mp4", av15 as Start, 1.0),
        ("t.flac", "audio/flac", aud10 as Start, 0.5),
    ] {
        let _d = DecGuard::set(dec);
        let _dir = open_prefs(&mut h, name, mime, true, f64::from(target), false);
        wait(&mut h, |m| m.s.first_frame && m.s.audio.is_some(), name);
        let m = live(&h).unwrap();
        let t0 = m.s.ease_in.started_at().unwrap();
        assert!(
            m.s.is_easing_in()
                && (m.st.volume() - target).abs() < 1e-4
                && m.s.audio_levels().unwrap().0 < 0.02
        );
        step_to(&mut h, t0 + ramp * 0.5);
        let (mid, _) = live(&h).unwrap().s.audio_levels().unwrap();
        assert!(
            (mid - target * ease_in::gain(0.5) as f32).abs() < 1e-3
                && (crate::shell::preferences(h.app()).preview_volume - f64::from(target)).abs()
                    < 1e-4
        );
        step_to(&mut h, t0 + ramp);
        let s = live(&h).unwrap().s;
        assert!(!s.is_easing_in() && (s.audio_levels().unwrap().0 - target).abs() < 1e-4);
    }

    // Short, muted, and manual play bypass ramp immediately.
    for (name, dec, auto, muted) in [
        (
            "s.mp4",
            (|_, t| spawn(16, 16, true, 5_000_000, t, false)) as Start,
            true,
            false,
        ),
        ("m.mp4", av15, true, true),
        ("man.mp4", av15, false, false),
    ] {
        let _d = DecGuard::set(dec);
        let _dir = open_prefs(&mut h, name, "video/mp4", auto, f64::from(target), muted);
        wait(&mut h, |m| m.s.first_frame && m.s.audio.is_some(), name);
        if !auto {
            cmd(&mut h, MediaCommand::PlayPause);
        }
        let s = live(&h).unwrap().s;
        assert!(!s.is_easing_in() && s.audio_levels() == Some((target, muted)));
        if muted {
            cmd(&mut h, MediaCommand::Mute);
            assert_eq!(live(&h).unwrap().s.audio_levels(), Some((target, false)));
        }
    }

    // User commands & stall recovery cancel ease-in immediately.
    let _d = DecGuard::set(av15);
    for (lbl, c, ev, em) in [
        (
            "seek",
            MediaCommand::Seek(Seek::Forward(Duration::from_secs(3))),
            target,
            false,
        ),
        ("pause", MediaCommand::PlayPause, target, false),
        ("vol", MediaCommand::VolumeDown, 0.7, false),
        ("mute", MediaCommand::Mute, target, true),
    ] {
        let _dir = open_prefs(&mut h, lbl, "video/mp4", true, f64::from(target), false);
        wait(&mut h, |m| m.s.first_frame && m.s.audio.is_some(), lbl);
        let t0 = live(&h).unwrap().s.ease_in.started_at().unwrap();
        step_to(&mut h, t0 + 0.25);
        cmd(&mut h, c);
        let s = live(&h).unwrap().s;
        let (v, m) = s.audio_levels().unwrap();
        assert!(
            !s.is_easing_in() && (v - ev).abs() < 1e-4 && m == em,
            "{lbl}"
        );
        if matches!(c, MediaCommand::PlayPause | MediaCommand::Mute) {
            cmd(&mut h, c);
            assert!(!live(&h).unwrap().s.is_easing_in());
        }
    }

    let _dir = open_prefs(
        &mut h,
        "rec.mp4",
        "video/mp4",
        true,
        f64::from(target),
        false,
    );
    wait(&mut h, |m| m.s.first_frame && m.s.audio.is_some(), "rec");
    let t0 = live(&h).unwrap().s.ease_in.started_at().unwrap();
    step_to(&mut h, t0 + 0.25);
    clk.at(250_000);
    h.step_virtual(0.016);
    let n = SPAWNS.get();
    fail_now(&mut h, "crash");
    wait(
        &mut h,
        |m| SPAWNS.get() == n + 1 && m.s.first_frame && m.s.audio.is_some(),
        "rec2",
    );
    let s = live(&h).unwrap().s;
    assert!(!s.is_easing_in() && (s.audio_levels().unwrap().0 - target).abs() < 1e-4);
});

stream_test!(resume_position_persistence_and_raw_video_start, |h| {
    let dir = tempfile::tempdir().unwrap();
    let (clip, _g1) = fixture(&dir, "clip.mp4");
    let (bf, _g2) = fixture(&dir, "brief.mp4");
    let (trk, _g3) = fixture(&dir, "t.flac");
    let (raw1, _g4) = fixture(&dir, "disguised.mp4");
    let (raw2, _g5) = fixture(&dir, "renamed");
    let (cont, _g6) = fixture(&dir, "cont.mp4");
    let set_pct = |h: &mut Offscreen, p: u32| {
        h.runtime()
            .update(move |a, _| crate::shell::saved(a).change(|s| s.preview_video_start = p))
    };

    // Pre-header & failing close preserve saved position; reopen resumes there; seek & close remembers; Seek::Start forgets/zeros.
    let saved = 4_500_000;
    let run_close = |h: &mut Offscreen,
                     dec: Start,
                     p: &PathBuf,
                     mime: &str,
                     auto: bool,
                     f: &dyn Fn(&mut Offscreen)| {
        let _d = DecGuard::set(dec);
        open_at(h, p.clone(), mime, auto);
        f(h);
        close(h);
    };
    positions::remember(clip.clone(), saved);
    run_close(&mut h, vid10, &clip, "video/mp4", false, &|h| {
        assert!(live(h).unwrap().s.header.is_none());
    });
    {
        let _d = DecGuard::scripted([Outcome::FailNow]);
        open_at(&mut h, clip.clone(), "video/mp4", false);
        wait(&mut h, |m| m.st.error().is_some(), "err");
        close(&mut h);
    }
    assert_eq!(
        (positions::recall(&clip), positions::resume(&clip)),
        (Some(saved), Some(saved))
    );
    run_close(&mut h, vid10, &clip, "video/mp4", false, &|h| {
        wait(
            h,
            |m| m.s.first_frame && m.s.position_us >= 4_400_000,
            "resumed",
        );
        assert!(ticks().contains(&media::seek_tick(saved, 10_000_000)));
    });

    set_pct(&mut h, 0);
    positions::forget(&clip);
    run_close(&mut h, vid10, &clip, "video/mp4", false, &|h| {
        wait(h, |m| m.s.first_frame, "ready");
        cmd(h, MediaCommand::Seek(Seek::Forward(Duration::from_secs(4))));
        wait(
            h,
            |m| m.s.first_frame && m.s.position_us >= 4_000_000,
            "sought",
        );
    });
    assert!(positions::recall(&clip).is_some_and(|us| us >= 4_000_000));

    for (pct, exp) in [(0, None), (25, Some(0))] {
        positions::remember(clip.clone(), saved);
        set_pct(&mut h, pct);
        run_close(&mut h, vid10, &clip, "video/mp4", false, &|h| {
            wait(
                h,
                |m| m.s.first_frame && m.s.position_us >= 4_400_000,
                "resumed",
            );
            cmd(h, MediaCommand::Seek(Seek::Start));
            wait(
                h,
                |m| m.s.first_frame && m.s.position_us <= positions::RESTORE_MIN_US,
                "start",
            );
        });
        assert_eq!(
            (positions::recall(&clip), positions::resume(&clip)),
            (exp, None)
        );
    }

    // EOF & audio forget; raw elementary streams start at 0 regardless of MIME; containers honor preview_video_start.
    set_pct(&mut h, 0);
    positions::remember(bf.clone(), 5_000_000);
    run_close(&mut h, brief, &bf, "video/mp4", true, &|h| {
        wait(h, |m| m.s.ended, "EOF")
    });
    positions::remember(trk.clone(), saved);
    run_close(&mut h, aud10, &trk, "audio/flac", false, &|h| {
        wait(h, |m| m.s.first_frame, "aud")
    });
    assert_eq!(
        (positions::recall(&bf), positions::recall(&trk)),
        (None, None)
    );

    set_pct(&mut h, 25);
    for (p, mime) in [(&raw1, "video/mp4"), (&raw2, "application/octet-stream")] {
        run_close(
            &mut h,
            |_, t| spawn(16, 16, false, 10_000_000, t, true),
            p,
            mime,
            false,
            &|h| {
                wait(h, |m| m.s.first_frame, "raw");
                assert!(ticks() == [0] && live(h).unwrap().s.position_us == 0);
            },
        );
        assert_eq!(positions::recall(p), None);
    }
    run_close(&mut h, vid10, &cont, "video/mp4", false, &|h| {
        wait(
            h,
            |m| m.s.first_frame && m.s.position_us >= 2_400_000,
            "25%",
        );
        assert!(ticks().contains(&media::seek_tick(2_500_000, 10_000_000)));
    });
});
