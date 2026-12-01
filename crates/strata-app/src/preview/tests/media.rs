// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use rune::{Key, KeyEvent, Mods};
use strata_components::{
    media_player::{Details, MediaCommand, MediaKind, MediaState},
    preview_drawer::DrawerIntent,
    viewers::layout::Position,
};
use strata_core::model::Location;
use strata_fs::services::{PreviewContent, SandboxedMedia};
use strata_preview::{
    media::{Header, peaks as preview_peaks, storyboard as preview_storyboard},
    sandbox::{
        ParseOperation,
        media::{PeaksEvent, Session, StoryboardEvent, fixtures},
    },
};

use super::*;
use crate::{
    host::offscreen::Offscreen,
    preview::{
        media::{
            MEDIA_KEY, MockPeaks, MockStoryboard, PARSE_AUDIO_DETAILS, PARSE_VIDEO_DETAILS,
            START_DECODER, START_PEAKS, START_STORYBOARD, clear_audio_details_cache,
            clear_peaks_cache, clear_storyboard_cache, clear_video_details_cache, deliver_peaks,
        },
        session,
    },
    slots::Part,
    test_support::{PATIENCE, send_key},
};

fn decode_with(s: fn(SandboxedMedia, u32) -> Result<Session, String>) {
    START_DECODER.set(Some(s));
}
fn in_player(h: &Offscreen) -> bool {
    focused_key(h).is_some_and(|k| k.starts_with(MEDIA_KEY))
}
fn viewer_id(h: &Offscreen) -> Option<u64> {
    match &h.app().preview.viewer {
        Viewer::Media(m) => Some(m.viewer_id()),
        _ => None,
    }
}

type PeaksProbe = (mpsc::Sender<PeaksEvent>, Arc<AtomicBool>);
type SbProbe = (mpsc::Sender<StoryboardEvent>, Arc<AtomicBool>);

thread_local! {
    static PEAKS_PROBES: RefCell<Vec<PeaksProbe>> = const { RefCell::new(Vec::new()) };
    static SB_PROBES: RefCell<Vec<SbProbe>> = const { RefCell::new(Vec::new()) };
    static SEEK_SPAWNS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static START_MODE: AtomicU8 = const { AtomicU8::new(0) };
    static START_ATTEMPTS: AtomicUsize = const { AtomicUsize::new(0) };
}

struct BgHooks;
impl BgHooks {
    fn install(peaks: bool, sb: bool) -> Self {
        clear_peaks_cache();
        clear_storyboard_cache();
        PEAKS_PROBES.with_borrow_mut(Vec::clear);
        SB_PROBES.with_borrow_mut(Vec::clear);
        START_PEAKS.set(peaks.then_some(|_| {
            let (tx, rx) = mpsc::channel();
            let c = Arc::new(AtomicBool::new(false));
            PEAKS_PROBES.with_borrow_mut(|p| p.push((tx, c.clone())));
            Some(MockPeaks::new(rx, c))
        }));
        START_STORYBOARD.set(sb.then_some(|_, _| {
            let (tx, rx) = mpsc::channel();
            let c = Arc::new(AtomicBool::new(false));
            SB_PROBES.with_borrow_mut(|p| p.push((tx, c.clone())));
            Some(MockStoryboard::new(rx, c))
        }));
        Self
    }
}
impl Drop for BgHooks {
    fn drop(&mut self) {
        START_PEAKS.set(None);
        START_STORYBOARD.set(None);
        PEAKS_PROBES.with_borrow_mut(Vec::clear);
        SB_PROBES.with_borrow_mut(Vec::clear);
        clear_peaks_cache();
        clear_storyboard_cache();
    }
}
fn peaks_n() -> usize {
    PEAKS_PROBES.with_borrow(Vec::len)
}
fn sb_n() -> usize {
    SB_PROBES.with_borrow(Vec::len)
}
fn wait_probe(h: &mut Offscreen, ready: impl Fn() -> bool) {
    assert!(h.run_until(PATIENCE, |_| ready()));
}

struct DetailsHook(bool);
impl DetailsHook {
    fn install(
        video: bool,
        hook: impl Fn(&Path, ParseOperation, &strata_preview::sandbox::Cancellation) -> Option<Vec<u8>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        if video {
            clear_video_details_cache();
            PARSE_VIDEO_DETAILS.replace(Some(Arc::new(hook)));
        } else {
            clear_audio_details_cache();
            PARSE_AUDIO_DETAILS.replace(Some(Arc::new(hook)));
        }
        Self(video)
    }
}
impl Drop for DetailsHook {
    fn drop(&mut self) {
        if self.0 {
            PARSE_VIDEO_DETAILS.replace(None);
            clear_video_details_cache();
        } else {
            PARSE_AUDIO_DETAILS.replace(None);
            clear_audio_details_cache();
        }
    }
}

fn select_answer(h: &mut Offscreen, p: &Recorded, dir: &Path, i: usize, name: &str, ct: &str) {
    select(h, &Location::local(dir.join(name)));
    answer_media(h, p, i, name, ct, false);
}

hosted_test!(
    video_playback_stepping_silent_peaks_and_decode_failure,
    |h| {
        let _bg = BgHooks::install(true, false);
        decode_with(video_10s);
        let files = [
            ("alpha.mp4", MP4),
            ("bait.mp4", "not a video\n"),
            ("beta.mp4", MP4),
            ("broken.mp4", MP4),
        ];
        let (p, dir) = open_media(&mut h, &files, "alpha.mp4", "video/mp4");
        let first = Position {
            index: 1,
            count: 3,
            results: false,
        };
        wait_media(
            &mut h,
            |s| {
                s.has_frame()
                    && s.duration() == Some(Duration::from_secs(10))
                    && s.clip().position == Some(first)
                    && s.clip().has_next
            },
            "alpha",
        );
        assert!(
            media_state(&h).is_some_and(|s| s.clip().kind == MediaKind::Video
                && !s.playing()
                && !s.clip().has_previous)
        );

        dwell(&mut h, Duration::from_millis(160));
        assert!(peaks_n() == 0 && media_state(&h).is_some_and(|s| s.levels().is_empty()));
        play_pause(&mut h);
        wait_media(
            &mut h,
            |s| s.playing() && s.position() >= Duration::from_secs(1),
            "playing",
        );

        key(&mut h, Key::Right);
        assert!(in_player(&h));
        press(&mut h, Key::Text(">".into()), STEP_MODS);
        answer_media(&mut h, &p, 1, "beta.mp4", "video/mp4", false);
        assert_eq!(
            session::selected_entry(h.app())
                .1
                .map(|e| e.display_name)
                .as_deref(),
            Some("beta.mp4")
        );
        wait_media(
            &mut h,
            |s| s.clip().position == Some(Position { index: 2, ..first }) && s.playing(),
            "2/3",
        );
        assert!((0..600).any(|_| in_player(&h) || {
            h.turn();
            false
        }));
        play_pause(&mut h);
        wait_media(&mut h, |s| !s.playing(), "paused");

        decode_with(|_, _| fixtures::failing_stream());
        select_answer(&mut h, &p, dir.path(), 2, "broken.mp4", "video/mp4");
        wait_media(
            &mut h,
            |s| {
                s.error()
                    .is_some_and(|e| e.detail.starts_with("Unable to play this media preview"))
            },
            "error",
        );
        play_pause(&mut h);
        assert!(media_state(&h).is_some_and(|s| !s.playing()));
    }
);

hosted_test!(animated_gif_and_webp_play_loop_focus_and_skip_probes, |h| {
    let _bg = BgHooks::install(true, false);
    decode_with(|_, t| make_stream(16, 16, false, 500_000, t));
    set_prefs(&mut h, |p| p.preview_video_start = 50);
    let (p, dir) = open_media(
        &mut h,
        &[("spin.gif", MP4), ("spin.webp", MP4), ("alias.png", MP4)],
        "spin.gif",
        "image/gif",
    );

    wait_media(&mut h, MediaState::has_frame, "gif");
    let keys: Vec<_> = h
        .runtime()
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .filter(|k| k.starts_with(MEDIA_KEY))
        .collect();
    assert!(
        media_state(&h).map(|s| s.clip().kind) == Some(MediaKind::Animation)
            && keys.iter().any(|k| k.ends_with("-play"))
    );
    assert!(
        ["-time", "-timeline", "-mute", "-volume", "-title"]
            .iter()
            .all(|s| !keys.iter().any(|k| k.ends_with(s)))
    );

    key(&mut h, Key::Right);
    assert!(in_player(&h));
    key(&mut h, Key::Left);
    assert_eq!(
        focused_key(&h).as_deref(),
        Some(format!("{MEDIA_KEY}-play").as_str())
    );
    key(&mut h, Key::Left);
    assert!(!in_player(&h));

    play_pause(&mut h);
    wait_media(
        &mut h,
        |s| s.position() >= Duration::from_millis(300),
        "mid",
    );
    wait_media(
        &mut h,
        |s| s.playing() && s.position() < Duration::from_millis(200),
        "looped",
    );

    for (i, name, ct) in [
        (1, "spin.webp", "image/webp"),
        (2, "alias.png", "image/png"),
    ] {
        select_answer(&mut h, &p, dir.path(), i, name, ct);
        wait_media(&mut h, |s| s.clip().name == name && s.has_frame(), name);
        assert_eq!(
            media_state(&h).map(|s| (s.clip().kind, s.position())),
            Some((MediaKind::Animation, Duration::ZERO))
        );
    }
    dwell(&mut h, Duration::from_millis(120));
    assert_eq!((peaks_n(), sb_n()), (0, 0));
});

hosted_test!(audio_playback_keys_pcm_clock_mute_spectrum_and_peaks, |h| {
    let _bg = BgHooks::install(true, false);
    decode_with(|_, start_tick| {
        fixtures::stream_tone(
            Header {
                width: 0,
                height: 0,
                audio: true,
                duration_us: 10_000_000,
                start_tick,
                raw_video: false,
            },
            1_000.0,
        )
    });
    let (p, dir) = open_media(
        &mut h,
        &[("tone.wav", MP4), ("short.wav", MP4)],
        "tone.wav",
        "audio/vnd.wave",
    );
    wait_media(
        &mut h,
        |s| s.duration() == Some(Duration::from_secs(10)),
        "audio",
    );
    assert!(media_state(&h).is_some_and(|s| s.spectrum().ballistics().is_settled()));

    key(&mut h, Key::Right);
    key(&mut h, Key::Left);
    assert!(in_player(&h));
    key(&mut h, Key::Right);
    wait_media(&mut h, |s| s.position() >= Duration::from_secs(5), "+5s");
    key(&mut h, Key::Left);
    wait_media(&mut h, |s| s.position() < Duration::from_secs(5), "-5s");
    assert!(in_player(&h));

    wait_probe(&mut h, || peaks_n() == 1);
    let tx = PEAKS_PROBES.with_borrow(|v| v[0].0.clone());
    tx.send(PeaksEvent::Levels {
        start: 0,
        levels: vec![128; 512],
    })
    .unwrap();
    wait_media(
        &mut h,
        |s| {
            let b = s.levels().bars(4);
            b[0] > 0.9 && b[1] > 0.9 && b[2] == 0.0 && b[3] == 0.0
        },
        "half",
    );
    tx.send(PeaksEvent::Levels {
        start: 512,
        levels: vec![255; 512],
    })
    .unwrap();
    tx.send(PeaksEvent::Finished).unwrap();
    let ratio = preview_peaks::rms(128) / preview_peaks::rms(255);
    wait_media(
        &mut h,
        |s| {
            let b = s.levels().bars(4);
            (b[0] - ratio).abs() < 0.02 && (b[3] - 1.0).abs() < 0.02
        },
        "rescaled",
    );

    send_key(&mut h, text_key(" ", CTRL_ALT));
    wait_media(
        &mut h,
        |s| s.playing() && s.spectrum().ballistics().bars().iter().any(|&l| l > 0.5),
        "lit",
    );
    send_key(&mut h, text_key(" ", CTRL_ALT));
    wait_media(
        &mut h,
        |s| !s.playing() && s.spectrum().ballistics().is_settled(),
        "settled",
    );

    decode_with(|_, t| make_stream(0, 0, true, 500_000, t));
    select_answer(&mut h, &p, dir.path(), 1, "short.wav", "audio/vnd.wave");
    wait_media(
        &mut h,
        |s| s.duration() == Some(Duration::from_millis(500)),
        "short",
    );
    wait_probe(&mut h, || peaks_n() == 2);
    let cancelled = PEAKS_PROBES.with_borrow(|v| v[1].1.clone());
    assert!(!cancelled.load(Ordering::Acquire));

    press(&mut h, Key::Text("m".into()), CTRL_ALT);
    wait_until(&mut h, |h| media_audio_levels(h).is_some_and(|(_, m)| m));

    play_pause(&mut h);
    wait_media(
        &mut h,
        |s| s.position() >= Duration::from_millis(120),
        "moves",
    );
    play_pause(&mut h);
    wait_media(&mut h, |s| !s.playing(), "paused");
    play_pause(&mut h);
    wait_media(
        &mut h,
        |s| !s.playing() && s.position() >= Duration::from_millis(450),
        "eof",
    );

    focus_view(&mut h);
    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
    assert!(cancelled.load(Ordering::Acquire));
});

hosted_test!(
    video_with_audio_eof_storyboard_peaks_and_cancel_on_switch,
    |h| {
        let _bg = BgHooks::install(true, true);
        decode_with(|_, t| make_stream(16, 16, true, 10_000_000, t));
        let (p, dir) = open_media(
            &mut h,
            &[("alpha.mp4", MP4), ("beta.mp4", MP4), ("short.mp4", MP4)],
            "alpha.mp4",
            "video/mp4",
        );
        wait_media(&mut h, MediaState::has_frame, "video");
        wait_probe(&mut h, || sb_n() == 1);
        assert_eq!(peaks_n(), 0);

        let sb_tx = SB_PROBES.with_borrow(|v| v[0].0.clone());
        let sheet = preview_storyboard::Sheet {
            width: 4,
            height: 4,
            count: 8,
            duration_us: 10_000_000,
        };
        sb_tx.send(StoryboardEvent::Sheet(sheet)).unwrap();
        sb_tx
            .send(StoryboardEvent::Cell {
                index: 4,
                pixels: vec![0x80; sheet.cell_bytes()],
            })
            .unwrap();
        wait_media(
            &mut h,
            |s| s.storyboard().is_some_and(|b| b.loaded() == 1),
            "cell",
        );
        sb_tx.send(StoryboardEvent::Finished).unwrap();

        wait_probe(&mut h, || peaks_n() == 1);
        let (old_tx, old_cancel) = PEAKS_PROBES.with_borrow(|v| v[0].clone());
        let old_id = viewer_id(&h).unwrap();
        old_tx
            .send(PeaksEvent::Levels {
                start: 0,
                levels: vec![200; preview_peaks::BUCKETS as usize],
            })
            .unwrap();
        wait_media(
            &mut h,
            |s| s.levels().bars(4).iter().all(|&l| l > 0.9),
            "peaks",
        );

        decode_with(|s, t| {
            make_stream(
                16,
                16,
                s.path.file_name().is_some_and(|n| n == "alpha.mp4"),
                1_500_000,
                t,
            )
        });
        press(&mut h, Key::Text(">".into()), STEP_MODS);
        answer_media(&mut h, &p, 1, "beta.mp4", "video/mp4", false);
        wait_media(
            &mut h,
            |s| s.clip().name == "beta.mp4" && s.has_frame(),
            "beta",
        );
        assert!(old_cancel.load(Ordering::Acquire));
        let _ = old_tx.send(PeaksEvent::Levels {
            start: 0,
            levels: vec![255; 256],
        });
        let mut accepted = true;
        h.runtime()
            .update(|a, tx| accepted = deliver_peaks(a, old_id, vec![(0, vec![255; 256])], tx));
        dwell(&mut h, Duration::from_millis(120));
        assert!(!accepted && media_state(&h).is_some_and(|s| s.levels().is_empty()));

        decode_with(|_, t| make_stream(16, 16, true, 1_500_000, t));
        select_answer(&mut h, &p, dir.path(), 2, "short.mp4", "video/mp4");
        wait_media(
            &mut h,
            |s| s.has_frame() && s.duration() == Some(Duration::from_millis(1_500)),
            "1.5s",
        );
        assert!(media_audio_levels(&h).is_some());
        play_pause(&mut h);
        wait_media(
            &mut h,
            |s| !s.playing() && s.position() >= Duration::from_millis(1_450),
            "eof",
        );
    }
);

hosted_test!(audio_tags_cover_cache_crossfade_and_carry_clear, |h| {
    decode_with(audio_10s);
    let (red, blue) = (
        png_rgba(4, 4, [210, 40, 40, 255]),
        png_rgba(4, 4, [40, 90, 220, 255]),
    );
    let (probes, gamma_cancel) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (pc, gc, hr, hb) = (
        probes.clone(),
        gamma_cancel.clone(),
        red.clone(),
        blue.clone(),
    );
    let _hook = DetailsHook::install(false, move |path, op, cancel| {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == "gamma.mp3" {
            let end = Instant::now() + Duration::from_secs(5);
            while !cancel.is_cancelled() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(2));
            }
            if cancel.is_cancelled() {
                gc.store(true, Ordering::Release);
            }
            return None;
        }
        match op {
            ParseOperation::AudioTags => {
                pc.fetch_add(1, Ordering::AcqRel);
                Some(format!(r#"{{"format":{{"tags":{{"title":"{name}","artist":"wmfeht","album":"Night","track":"1/2"}}}}}}"#).into_bytes())
            }
            ParseOperation::AudioCover => {
                pc.fetch_add(1, Ordering::AcqRel);
                Some(match name {
                    "alpha.mp3" => hr.clone(),
                    "beta.mp3" => b"null".to_vec(),
                    _ => hb.clone(),
                })
            }
            ParseOperation::PreviewImage => std::fs::read(path).ok(),
            _ => None,
        }
    });

    let (p, dir) = open_media(
        &mut h,
        &[
            ("alpha.mp3", MP4),
            ("beta.mp3", MP4),
            ("delta.mp3", MP4),
            ("gamma.mp3", MP4),
            ("notes.txt", "plain"),
        ],
        "alpha.mp3",
        "audio/mpeg",
    );
    std::fs::write(dir.path().join("cover.png"), &red).unwrap();

    // 1. Tags & cover cached on reopen; folder cover keeps Art.id; distinct crossfades; reduced motion skips fade.
    wait_media(
        &mut h,
        |s| s.tags().title.as_deref() == Some("alpha.mp3") && s.art().is_some() && !s.art_fading(),
        "alpha",
    );
    let st = media_state(&h).unwrap();
    let red_id = st.art().unwrap().id;
    assert_eq!(
        (
            st.tags().artist.as_deref(),
            st.tags().album.as_deref(),
            st.tags().track,
            st.tags().track_total,
            probes.load(Ordering::Acquire)
        ),
        (Some("wmfeht"), Some("Night"), Some(1), Some(2), 2)
    );

    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
    space(&mut h);
    answer_media(&mut h, &p, 1, "alpha.mp3", "audio/mpeg", false);
    wait_media(
        &mut h,
        |s| s.tags().title.as_deref() == Some("alpha.mp3") && s.art().is_some(),
        "cached",
    );
    dwell(&mut h, Duration::from_millis(80));
    assert_eq!(probes.load(Ordering::Acquire), 2);

    select_answer(&mut h, &p, dir.path(), 2, "beta.mp3", "audio/mpeg");
    wait_media(
        &mut h,
        |s| s.tags().title.as_deref() == Some("beta.mp3") && s.art().is_some(),
        "beta",
    );
    assert!(
        media_state(&h).unwrap().art().unwrap().id == red_id
            && !media_state(&h).unwrap().art_fading()
    );

    select_answer(&mut h, &p, dir.path(), 3, "delta.mp3", "audio/mpeg");
    wait_media(
        &mut h,
        |s| s.clip().name == "delta.mp3" && s.art().is_some_and(|a| a.id != red_id),
        "delta",
    );
    let blue_id = media_state(&h).unwrap().art().unwrap().id;
    assert!(
        media_state(&h)
            .is_some_and(|s| s.art_fading() && s.outgoing_art().map(|a| a.id) == Some(red_id))
    );
    wait_until(&mut h, |h| {
        media_state(h).is_some_and(|s| !s.art_fading() && s.outgoing_art().is_none())
    });

    h.runtime().update(|a, _| a.look.animations = false);
    select_answer(&mut h, &p, dir.path(), 4, "alpha.mp3", "audio/mpeg");
    wait_media(
        &mut h,
        |s| s.clip().name == "alpha.mp3" && s.art().map(|a| a.id) == Some(red_id),
        "reduced",
    );
    assert!(media_state(&h).is_some_and(|s| !s.art_fading() && s.outgoing_art().is_none()));
    h.runtime().update(|a, _| a.look.animations = true);

    // 2. Carried art clears across non-audio file, drawer suspend, and tab hide; close cancels probe.
    select(&mut h, &Location::local(dir.path().join("notes.txt")));
    p.wait_for(&mut h, 5);
    assert_eq!(
        h.app().preview.outgoing_audio_art.as_ref().map(|a| a.id),
        Some(red_id)
    );
    p.answer_as(
        5,
        "text/plain",
        PreviewContent::Text {
            content: "plain".into(),
            truncated: false,
        },
    );
    wait_until(&mut h, |h| {
        matches!(h.app().preview.viewer, Viewer::Code(_))
    });
    assert!(h.app().preview.outgoing_audio_art.is_none());

    select_answer(&mut h, &p, dir.path(), 6, "delta.mp3", "audio/mpeg");
    wait_media(
        &mut h,
        |s| s.clip().name == "delta.mp3" && s.art().is_some() && !s.art_fading(),
        "delta2",
    );
    assert!(media_state(&h).unwrap().outgoing_art().is_none());

    for (rw, ra, name, carried, exp_id, tab) in [
        (7, 8, "alpha.mp3", blue_id, red_id, false),
        (9, 10, "delta.mp3", red_id, blue_id, true),
    ] {
        select(&mut h, &Location::local(dir.path().join(name)));
        p.wait_for(&mut h, rw);
        assert_eq!(
            h.app().preview.outgoing_audio_art.as_ref().map(|a| a.id),
            Some(carried)
        );
        if tab {
            h.runtime().update(crate::preview::Preview::tab_hidden);
            assert!(h.app().preview.outgoing_audio_art.is_none());
            h.runtime().update(crate::preview::Preview::tab_shown);
        } else {
            set_drawer_suspended(&mut h, true);
            assert!(h.app().preview.outgoing_audio_art.is_none());
            set_drawer_suspended(&mut h, false);
        }
        answer_media(&mut h, &p, ra, name, "audio/mpeg", false);
        wait_media(
            &mut h,
            |s| s.clip().name == name && s.art().map(|a| a.id) == Some(exp_id) && !s.art_fading(),
            name,
        );
        assert!(media_state(&h).unwrap().outgoing_art().is_none());
    }

    select_answer(&mut h, &p, dir.path(), 11, "gamma.mp3", "audio/mpeg");
    wait_media(&mut h, |s| s.clip().name == "gamma.mp3", "gamma");
    dwell(&mut h, Duration::from_millis(80));
    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
    assert!(h.run_until(PATIENCE, |_| gamma_cancel.load(Ordering::Acquire)));
});

hosted_test!(video_ambient_glow_and_chapters_lifecycle, |h| {
    decode_with(video_10s);
    let _hook = DetailsHook::install(true, |path, op, _| {
        if op != ParseOperation::MediaMetadata {
            return None;
        }
        let ch = if path.file_name().and_then(|n| n.to_str()) == Some("alpha.mp4") {
            r#"[{"start_time":"7","end_time":"10","tags":{"title":"Finale"}},{"start_time":"0","end_time":"4","tags":{"title":"Intro"}},{"start_time":"4","end_time":"7"}]"#
        } else {
            "[]"
        };
        Some(format!(r#"{{"streams":[{{"codec_type":"video","codec_name":"h264","width":1280,"height":720}}],"chapters":{ch},"format":{{"duration":"10"}}}}"#).into_bytes())
    });

    let (p, dir) = open_media(
        &mut h,
        &[
            ("alpha.mp4", MP4),
            ("beta.mp4", MP4),
            ("anim.gif", MP4),
            ("track.mp3", MP4),
        ],
        "alpha.mp4",
        "video/mp4",
    );
    wait_media(
        &mut h,
        |s| s.has_frame() && s.ambient().is_lit() && matches!(s.details(), Details::Ready(_)),
        "alpha",
    );
    while h.turn() {}
    assert!(
        media_state(&h).is_some_and(MediaState::ambient_shown)
            && has_element_key(&h, "preview-media-chapters")
    );
    let tl = el_rect(&mut h, "preview-media-timeline");
    for (frac, exp) in [(0.2, "0:02 · Intro"), (0.5, "0:05")] {
        h.runtime()
            .pointer_move(tl[0] + tl[2] * frac, tl[1] + tl[3] / 2.0);
        while h.turn() {}
        let b = h
            .runtime()
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("preview-media-bubble-time"))
            .and_then(|e| e.text);
        assert_eq!(b.as_deref(), Some(exp));
    }

    for (glow, reduce, shown) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        h.runtime().update(move |a, tx| {
            crate::shell::saved(a).change(|p| {
                p.element_glow = glow;
                p.reduce_motion = reduce;
            });
            crate::shell::follow_look_tx(a, tx);
        });
        while h.turn() {}
        assert_eq!(media_state(&h).map(MediaState::ambient_shown), Some(shown));
    }

    press(&mut h, Key::Text(">".into()), STEP_MODS);
    answer_media(&mut h, &p, 1, "beta.mp4", "video/mp4", false);
    wait_media(
        &mut h,
        |s| s.clip().name == "beta.mp4" && matches!(s.details(), Details::Ready(_)),
        "beta",
    );
    while h.turn() {}
    assert!(
        media_state(&h).is_some_and(|s| s.chapters().is_empty())
            && !has_element_key(&h, "preview-media-chapters")
    );

    for (i, name, ct, kind) in [
        (2, "anim.gif", "image/gif", MediaKind::Animation),
        (3, "track.mp3", "audio/mpeg", MediaKind::Audio),
    ] {
        select_answer(&mut h, &p, dir.path(), i, name, ct);
        wait_media(&mut h, |s| s.clip().kind == kind, name);
        assert!(media_state(&h).is_some_and(|s| !s.ambient().is_lit() && !s.ambient_shown()));
    }
    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
});

hosted_test!(drawer_suspend_pauses_defers_and_preserves_clock, |h| {
    decode_with(|_, t| make_stream(16, 16, true, 10_000_000, t));
    let (p, dir) = open_media(
        &mut h,
        &[("alpha.mp4", MP4), ("beta.mp4", MP4)],
        "alpha.mp4",
        "video/mp4",
    );
    wait_media(&mut h, MediaState::has_frame, "video");

    play_pause(&mut h);
    wait_media(
        &mut h,
        |s| s.playing() && s.position() >= Duration::from_millis(150),
        "advances",
    );
    set_drawer_suspended(&mut h, true);
    wait_media(&mut h, |s| !s.playing(), "paused");
    let frozen = media_state(&h).unwrap().position();
    dwell(&mut h, Duration::from_millis(160));
    assert!(media_state(&h).is_some_and(|s| !s.playing() && s.position() == frozen));
    set_drawer_suspended(&mut h, false);
    wait_media(
        &mut h,
        |s| s.playing() && s.position() > frozen + Duration::from_millis(100),
        "resumed",
    );

    // Switch while suspended drops viewer & defers load without leaking playback; silent +3s clock does not jump.
    set_drawer_suspended(&mut h, true);
    wait_media(&mut h, |s| !s.playing(), "paused2");
    select(&mut h, &Location::local(dir.path().join("beta.mp4")));
    wait_until(&mut h, |h| media_state(h).is_none());
    decode_with(video_10s);
    set_drawer_suspended(&mut h, false);
    answer_media(&mut h, &p, 1, "beta.mp4", "video/mp4", false);
    wait_media(
        &mut h,
        |s| s.clip().name == "beta.mp4" && s.has_frame(),
        "beta",
    );
    dwell(&mut h, Duration::from_millis(100));
    assert!(media_state(&h).is_some_and(|s| !s.playing()));

    play_pause(&mut h);
    wait_media(
        &mut h,
        |s| s.playing() && s.position() >= Duration::from_millis(150),
        "silent",
    );
    set_drawer_suspended(&mut h, true);
    wait_media(&mut h, |s| !s.playing(), "silent paused");
    let sf = media_state(&h).unwrap().position();
    h.runtime().clock += 3.0;
    h.runtime()
        .update(|a, tx| super::super::on_intent(a, DrawerIntent::Suspend(false), tx));
    set_drawer_suspended(&mut h, false);
    wait_media(&mut h, MediaState::playing, "silent resumed");
    assert!(media_state(&h).unwrap().position() < sf + Duration::from_secs(1));

    // Suspended drawer defers PlayPause intent & autoplay arrival until unsuspend.
    play_pause(&mut h);
    wait_media(&mut h, |s| !s.playing(), "paused3");
    set_drawer_suspended(&mut h, true);
    h.runtime()
        .update(|a, tx| assert!(super::super::media::command(a, MediaCommand::PlayPause, tx)));
    dwell(&mut h, Duration::from_millis(120));
    assert!(media_state(&h).is_some_and(|s| !s.playing()));
    set_drawer_suspended(&mut h, false);
    wait_media(&mut h, MediaState::playing, "deferred play");

    set_drawer_suspended(&mut h, true);
    let beta = dir.path().join("beta.mp4");
    h.runtime().update(move |a, tx| {
        crate::shell::saved(a).change(|p| p.preview_autoplay = true);
        let entry = a.preview.current.clone().unwrap();
        a.preview.viewer.stop();
        a.preview.viewer = super::super::media::ready(
            a,
            super::super::media::Arrived {
                entry,
                content_type: "video/mp4".into(),
                media: sandboxed_media(beta, false),
            },
            tx,
        );
    });
    wait_media(
        &mut h,
        |s| s.has_frame() && !s.playing(),
        "autoplay deferred",
    );
    set_drawer_suspended(&mut h, false);
    wait_media(&mut h, MediaState::playing, "deferred autoplay");
});

hosted_test!(seek_coalescing_and_busy_retry_recovery, |h| {
    SEEK_SPAWNS.with_borrow_mut(Vec::clear);
    decode_with(|_, t| {
        SEEK_SPAWNS.with_borrow_mut(|v| v.push(t));
        make_stream(16, 16, false, 60_000_000, t)
    });
    let (p, dir) = open_media(
        &mut h,
        &[("long.mp4", MP4), ("clip.mp4", MP4)],
        "long.mp4",
        "video/mp4",
    );
    wait_media(
        &mut h,
        |s| s.has_frame() && s.duration() == Some(Duration::from_secs(60)),
        "60s",
    );
    dwell(&mut h, Duration::from_millis(300));
    SEEK_SPAWNS.with_borrow_mut(Vec::clear);

    key(&mut h, Key::Right);
    assert!(in_player(&h));
    for _ in 0..8 {
        send_key(
            &mut h,
            KeyEvent {
                key: Key::Right,
                mods: Mods::default(),
            },
        );
        h.runtime().frame(1.0 / 60.0);
    }
    let target = strata_preview::media::seek_tick(40_000_000, 60_000_000);
    assert!(h.run_until(PATIENCE, |_| {
        SEEK_SPAWNS.with_borrow(|t| t.last() == Some(&target))
    }));
    assert_eq!(SEEK_SPAWNS.with_borrow(Clone::clone), vec![target]);

    let set_mode = |v| START_MODE.with(|m| m.store(v, Ordering::Release));
    let wait_err = |h: &mut Offscreen, sub: &'static str| {
        wait_media(
            h,
            |s| s.error().is_some_and(|e| e.detail.contains(sub)),
            sub,
        )
    };
    set_mode(0);
    START_ATTEMPTS.with(|c| c.store(0, Ordering::Release));
    decode_with(|_, t| {
        START_ATTEMPTS.with(|c| c.fetch_add(1, Ordering::AcqRel));
        match START_MODE.with(|m| m.load(Ordering::Acquire)) {
            1 => Err(strata_preview::sandbox::media::BUSY_ERROR.to_owned()),
            2 => Err("Unsupported video codec".to_owned()),
            _ => make_stream(16, 16, false, 10_000_000, t),
        }
    });
    select_answer(&mut h, &p, dir.path(), 1, "clip.mp4", "video/mp4");
    wait_media(
        &mut h,
        |s| s.has_frame() && s.duration() == Some(Duration::from_secs(10)),
        "clip",
    );

    set_mode(1);
    focus_view(&mut h);
    key(&mut h, Key::Right);
    key(&mut h, Key::Right);
    wait_err(&mut h, "Media previews are busy");

    set_mode(0);
    wait_media(
        &mut h,
        |s| s.error().is_none() && s.position() >= Duration::from_secs(5),
        "recovered",
    );
    play_pause(&mut h);
    wait_media(&mut h, MediaState::playing, "plays");
    play_pause(&mut h);

    set_mode(1);
    key(&mut h, Key::Left);
    wait_err(&mut h, "Media previews are busy");
    set_drawer_suspended(&mut h, true);
    let attempts = START_ATTEMPTS.with(|c| c.load(Ordering::Acquire));
    dwell(&mut h, Duration::from_millis(350));
    assert_eq!(START_ATTEMPTS.with(|c| c.load(Ordering::Acquire)), attempts);

    set_mode(2);
    set_drawer_suspended(&mut h, false);
    wait_err(&mut h, "Unsupported video codec");
});
