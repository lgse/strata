// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::{Path, PathBuf},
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

const MODULE: &str = "preview::media::stream::tests";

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
    /// The known audio-only duration each `vid10`/`aud10` decoder start was given.
    static KNOWN: RefCell<Vec<Option<u64>>> = const { RefCell::new(Vec::new()) };
}

struct DecGuard;
impl DecGuard {
    fn set(start: Start) -> Self {
        SPAWNS.set(0);
        TICKS.with_borrow_mut(Vec::clear);
        KNOWN.with_borrow_mut(Vec::clear);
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

fn spawn(w: u32, h: u32, audio: bool, dur: u64, tick: u32, raw: bool) -> Result<Session, String> {
    SPAWNS.set(SPAWNS.get() + 1);
    TICKS.with_borrow_mut(|t| t.push(tick));
    fixtures::stream(Header {
        width: w,
        height: h,
        audio,
        duration_us: dur,
        start_tick: tick,
        raw_video: raw,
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
fn vid10(s: SandboxedMedia, t: u32) -> Result<Session, String> {
    KNOWN.with_borrow_mut(|k| k.push(s.known_audio_duration_us));
    spawn(16, 16, false, 10_000_000, t, false)
}
fn aud10(s: SandboxedMedia, t: u32) -> Result<Session, String> {
    KNOWN.with_borrow_mut(|k| k.push(s.known_audio_duration_us));
    spawn(0, 0, true, 10_000_000, t, false)
}
fn known() -> Vec<Option<u64>> {
    KNOWN.with_borrow(Clone::clone)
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
        known_audio_duration_us: None,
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
fn open_prefs(h: &mut Offscreen, name: &str, vol: f64, muted: bool) -> tempfile::TempDir {
    h.runtime().update(move |a, _| {
        crate::shell::saved(a).change(|p| (p.preview_volume, p.preview_muted) = (vol, muted))
    });
    open(h, name, "video/mp4", true)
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
fn ls(h: &Offscreen) -> &Stream {
    live(h).unwrap().s
}
fn wait(h: &mut Offscreen, pred: impl Fn(&Live<'_>) -> bool) {
    assert!(h.run_until(PATIENCE, |h| live(h).is_some_and(|m| pred(&m))));
}
fn wait_audio(h: &mut Offscreen) {
    wait(h, |m| m.s.first_frame && m.s.audio.is_some());
}
fn wait_playing(h: &mut Offscreen) {
    wait(h, |m| m.s.first_frame && m.s.decoded_frames > 1);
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
fn run_close(h: &mut Offscreen, dec: Start, p: &Path, auto: bool, f: impl FnOnce(&mut Offscreen)) {
    let _d = DecGuard::set(dec);
    open_at(h, p.to_path_buf(), "video/mp4", auto);
    f(h);
    close(h);
}

#[test]
fn paused_dormant_ended_and_stall_recovery_lifecycle() {
    crate::test_support::hosted(
        MODULE,
        "paused_dormant_ended_and_stall_recovery_lifecycle",
        run_paused_and_stall,
    );
}
fn run_paused_and_stall(mut h: Offscreen) {
    {
        let _d = DecGuard::set(vid10);
        let _dir = open(&mut h, "clip.mp4", "video/mp4", false);
        wait(&mut h, |m| m.s.first_frame && m.st.has_frame());
        settle_idle(&mut h);
        let due = ls(&h).paused_at.unwrap() + PAUSED_IDLE;
        let sched = h.runtime_ref().wake_deadline().unwrap();
        assert!((sched - due).abs() < 1e-3 && SPAWNS.get() == 1);
        step_to(&mut h, due - 1.0);
        assert!(!ls(&h).dormant && ls(&h).pump.is_some());
        step_to(&mut h, sched + 1e-6);
        let m = live(&h).unwrap();
        assert!(
            m.s.dormant
                && m.s.pump.is_none()
                && m.st.has_frame()
                && m.s.state() == PlaybackState::Paused
                && h.runtime_ref().wake_deadline().is_none()
        );
        cmd(&mut h, MediaCommand::PlayPause);
        wait(&mut h, |m| m.s.first_frame && m.st.playing());
        assert!(SPAWNS.get() == 2 && !ls(&h).dormant);
    }
    {
        let _d = DecGuard::set(brief);
        let _dir = open(&mut h, "b.mp4", "video/mp4", true);
        wait(&mut h, |m| m.s.ended);
        settle_idle(&mut h);
        assert!(ls(&h).pump.is_none() && !ls(&h).dormant && ls(&h).idle_wake_at.is_none());
        h.step_virtual(PAUSED_IDLE + 5.0);
        assert!(!ls(&h).dormant);
        cmd(&mut h, MediaCommand::PlayPause);
        wait(&mut h, |m| m.st.playing() && !m.s.ended);
    }
    {
        let _d = DecGuard::scripted([Outcome::FailNow]);
        let _dir = open(&mut h, "bad.mp4", "video/mp4", true);
        wait(&mut h, |m| m.st.error().is_some());
        assert!(SPAWNS.get() == 1 && ticks() == [0] && ls(&h).has_fatal_error());
    }
    {
        let _d = DecGuard::scripted([
            Outcome::Ok,
            Outcome::FailAfter1,
            Outcome::FailAfter1,
            Outcome::FailAfter1,
        ]);
        let _dir = open(&mut h, "c.mp4", "video/mp4", true);
        wait_playing(&mut h);
        h.step_virtual(1.05);
        let want = media::seek_tick(ls(&h).position_us, 10_000_000);
        fail_now(&mut h, "died");
        assert!(live(&h).is_some_and(|m| m.st.error().is_none()));
        wait(&mut h, |m| m.st.error().is_some());
        assert!(
            SPAWNS.get() == usize::from(MAX_STALL_RECOVERIES) + 1
                && ticks()[1] >= want
                && ls(&h).has_fatal_error()
        );
    }
    {
        let _d = DecGuard::scripted([Outcome::Ok, Outcome::FailAfter1, Outcome::Ok]);
        let _dir = open(&mut h, "c.mp4", "video/mp4", true);
        wait_playing(&mut h);
        h.step_virtual(1.0);
        fail_now(&mut h, "hiccup");
        wait(&mut h, |m| SPAWNS.get() == 3 && m.s.decoded_frames > 1);
        h.step_virtual(0.2);
        assert_eq!(ls(&h).stall_recoveries, 0);
    }
    {
        let _d = DecGuard::set(vid10);
        let _dir = open(&mut h, "c.mp4", "video/mp4", true);
        wait_playing(&mut h);
        h.step_virtual(1.0);
        fail_now(&mut h, "transient");
        assert_eq!(ls(&h).stall_recoveries, 1);
        cmd(&mut h, MediaCommand::PlayPause);
        assert!(!ls(&h).playing && ls(&h).stall_recoveries == 0 && ls(&h).last_progress.is_none());
        let before = SPAWNS.get();
        h.step_virtual(PROGRESS_TIMEOUT + 1.0);
        assert!(SPAWNS.get() <= before + 1 && live(&h).unwrap().st.error().is_none());
        cmd(&mut h, MediaCommand::PlayPause);
        wait(&mut h, |m| m.s.first_frame && m.s.playing);
        fail_now(&mut h, "before seek");
        cmd(
            &mut h,
            MediaCommand::Seek(Seek::Forward(Duration::from_secs(4))),
        );
        assert_eq!(ls(&h).stall_recoveries, 0);
        wait(&mut h, |m| m.s.first_frame && m.s.position_us >= 4_000_000);
    }
    let _d = DecGuard::set(aud10);
    let clk = ClockGuard::set(0);
    let _dir = open(&mut h, "t.flac", "audio/flac", true);
    wait_audio(&mut h);
    h.step_virtual(AUDIO_STUCK_TIMEOUT + 0.5);
    assert_eq!((SPAWNS.get(), ls(&h).audio_stuck_since), (1, None));
    clk.at(400_000);
    h.step_virtual(0.016);
    h.step_virtual(0.016);
    h.step_virtual(AUDIO_STUCK_TIMEOUT + 0.1);
    clk.at(0);
    wait(&mut h, |m| SPAWNS.get() == 2 && m.s.first_frame);
    assert_eq!(ticks()[1], media::seek_tick(400_000, 10_000_000));
    clk.at(100_000);
    h.step_virtual(0.016);
    assert_eq!(
        (
            ls(&h).stall_recoveries,
            ls(&h).position_us,
            ls(&h).audio_stuck_since
        ),
        (0, 500_000, None)
    );
}

#[test]
fn autoplay_ease_in_and_resume_position_persistence() {
    crate::test_support::hosted(
        MODULE,
        "autoplay_ease_in_and_resume_position_persistence",
        run_ease_in_and_resume,
    );
}
fn run_ease_in_and_resume(mut h: Offscreen) {
    let target = 0.8_f32;
    {
        let clk = ClockGuard::set(0);
        {
            let _d = DecGuard::set(av15);
            let _dir = open_prefs(&mut h, "c.mp4", f64::from(target), false);
            wait_audio(&mut h);
            let t0 = ls(&h).ease_in.started_at().unwrap();
            assert!(
                ls(&h).is_easing_in()
                    && (live(&h).unwrap().st.volume() - target).abs() < 1e-4
                    && ls(&h).audio_levels().unwrap().0 < 0.02
            );
            step_to(&mut h, t0 + 0.5);
            assert!(
                (ls(&h).audio_levels().unwrap().0 - target * ease_in::gain(0.5) as f32).abs()
                    < 1e-3
            );
            step_to(&mut h, t0 + 1.0);
            assert!(
                !ls(&h).is_easing_in() && (ls(&h).audio_levels().unwrap().0 - target).abs() < 1e-4
            );
        }
        for (name, dec, muted) in [
            (
                "s.mp4",
                (|_, t| spawn(16, 16, true, 5_000_000, t, false)) as Start,
                false,
            ),
            ("m.mp4", av15, true),
        ] {
            let _d = DecGuard::set(dec);
            let _dir = open_prefs(&mut h, name, f64::from(target), muted);
            wait_audio(&mut h);
            assert!(!ls(&h).is_easing_in() && ls(&h).audio_levels() == Some((target, muted)));
        }
        let _d = DecGuard::set(av15);
        for (c, em) in [
            (
                MediaCommand::Seek(Seek::Forward(Duration::from_secs(3))),
                false,
            ),
            (MediaCommand::Mute, true),
        ] {
            let _dir = open_prefs(&mut h, "x.mp4", f64::from(target), false);
            wait_audio(&mut h);
            let t0 = ls(&h).ease_in.started_at().unwrap();
            step_to(&mut h, t0 + 0.25);
            cmd(&mut h, c);
            let (v, m) = ls(&h).audio_levels().unwrap();
            assert!(!ls(&h).is_easing_in() && (v - target).abs() < 1e-4 && m == em);
        }
        let _dir = open_prefs(&mut h, "rec.mp4", f64::from(target), false);
        wait_audio(&mut h);
        let t0 = ls(&h).ease_in.started_at().unwrap();
        step_to(&mut h, t0 + 0.25);
        clk.at(250_000);
        h.step_virtual(0.016);
        let n = SPAWNS.get();
        fail_now(&mut h, "crash");
        wait(&mut h, |m| {
            SPAWNS.get() == n + 1 && m.s.first_frame && m.s.audio.is_some()
        });
        assert!(!ls(&h).is_easing_in() && (ls(&h).audio_levels().unwrap().0 - target).abs() < 1e-4);
        close(&mut h);
    }

    let dir = tempfile::tempdir().unwrap();
    let (clip, _g1) = fixture(&dir, "clip.mp4");
    let (bf, _g2) = fixture(&dir, "brief.mp4");
    let (raw, _g3) = fixture(&dir, "disguised.mp4");
    let (cont, _g4) = fixture(&dir, "cont.mp4");
    let set_pct = |h: &mut Offscreen, p: u32| {
        h.runtime()
            .update(move |a, _| crate::shell::saved(a).change(|s| s.preview_video_start = p))
    };

    let saved = 4_500_000;
    positions::remember(clip.clone(), saved);
    run_close(&mut h, vid10, &clip, false, |h| {
        assert!(ls(h).header.is_none())
    });
    assert_eq!(
        (positions::recall(&clip), positions::resume(&clip)),
        (Some(saved), Some(saved))
    );
    run_close(&mut h, vid10, &clip, false, |h| {
        wait(h, |m| m.s.first_frame && m.s.position_us >= 4_400_000);
        assert!(ticks().contains(&media::seek_tick(saved, 10_000_000)));
    });
    for (pct, exp) in [(0, None), (25, Some(0))] {
        positions::remember(clip.clone(), saved);
        set_pct(&mut h, pct);
        run_close(&mut h, vid10, &clip, false, |h| {
            wait(h, |m| m.s.first_frame && m.s.position_us >= 4_400_000);
            cmd(h, MediaCommand::Seek(Seek::Start));
            wait(h, |m| {
                m.s.first_frame && m.s.position_us <= positions::RESTORE_MIN_US
            });
        });
        assert_eq!(
            (positions::recall(&clip), positions::resume(&clip)),
            (exp, None)
        );
    }
    set_pct(&mut h, 0);
    positions::remember(bf.clone(), 5_000_000);
    run_close(&mut h, brief, &bf, true, |h| wait(h, |m| m.s.ended));
    assert_eq!(positions::recall(&bf), None);

    set_pct(&mut h, 25);
    run_close(
        &mut h,
        |_, t| spawn(16, 16, false, 10_000_000, t, true),
        &raw,
        false,
        |h| {
            wait(h, |m| m.s.first_frame);
            assert!(ticks() == [0] && ls(h).position_us == 0);
        },
    );
    assert_eq!(positions::recall(&raw), None);
    run_close(&mut h, vid10, &cont, false, |h| {
        wait(h, |m| m.s.first_frame && m.s.position_us >= 2_400_000);
        assert!(ticks().contains(&media::seek_tick(2_500_000, 10_000_000)));
    });
}

#[test]
fn seeks_reuse_an_audio_only_duration_until_a_decode_fails() {
    crate::test_support::hosted(
        MODULE,
        "seeks_reuse_an_audio_only_duration_until_a_decode_fails",
        run_known_audio,
    );
}
fn run_known_audio(mut h: Offscreen) {
    let _clk = ClockGuard::set(0);
    for (dec, name, mime, seek) in [
        (aud10 as Start, "a.flac", "audio/flac", Some(10_000_000)),
        (vid10, "v.mp4", "video/mp4", None),
    ] {
        let _d = DecGuard::set(dec);
        let _dir = open(&mut h, name, mime, true);
        wait(&mut h, |m| m.s.first_frame && m.s.playing);
        cmd(
            &mut h,
            MediaCommand::Seek(Seek::Forward(Duration::from_secs(3))),
        );
        wait(&mut h, |m| SPAWNS.get() == 2 && m.s.first_frame);
        fail_now(&mut h, "died");
        wait(&mut h, |m| SPAWNS.get() == 3 && m.s.first_frame);
        assert_eq!(known(), [None, seek, None], "{name}");
        close(&mut h);
    }
}

#[test]
fn lone_seek_starts_at_once_and_bursts_batch() {
    crate::test_support::hosted(
        MODULE,
        "lone_seek_starts_at_once_and_bursts_batch",
        run_lone_seek,
    );
}
/// Seeks and lets the stream act on it at the same instant.
fn seek_now(h: &mut Offscreen, to: Duration) {
    h.runtime().update(move |a, tx| {
        if let Viewer::Media(m) = &mut a.preview.viewer
            && let Some(s) = &mut m.stream
        {
            let now = tx.clock();
            s.seek(to, now);
            let _ = s.advance(now, tx);
        }
    });
}
fn run_lone_seek(mut h: Offscreen) {
    let _d = DecGuard::set(brief);
    let _dir = open(&mut h, "b.mp4", "video/mp4", true);
    wait(&mut h, |m| m.s.ended);
    let before = SPAWNS.get();
    seek_now(&mut h, Duration::from_millis(100));
    assert_eq!(
        SPAWNS.get(),
        before + 1,
        "a lone seek starts its decoder at once"
    );
    let start = h.runtime_ref().clock;
    step_to(&mut h, start + 0.10);
    seek_now(&mut h, Duration::from_millis(50));
    seek_now(&mut h, Duration::ZERO);
    assert_eq!(
        SPAWNS.get(),
        before + 1,
        "seeks right after a start wait to batch"
    );
    assert!(
        ls(&h)
            .restart
            .is_some_and(|(_, after)| after <= start + 0.21),
        "a burst must not reset the entire cooldown"
    );
    wait(&mut h, |_| SPAWNS.get() == before + 2);
    settle_idle(&mut h);
    assert_eq!(SPAWNS.get(), before + 2, "the burst starts one decoder");
    assert_eq!(ticks().last(), Some(&media::seek_tick(0, 200_000)));
}
