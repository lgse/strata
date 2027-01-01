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
    media_player::{Details, MediaKind, MediaState},
    preview_drawer::PreviewTarget,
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
    preview::media::{
        MEDIA_KEY, MockPeaks, MockStoryboard, PARSE_AUDIO_DETAILS, PARSE_VIDEO_DETAILS,
        START_DECODER, START_PEAKS, START_STORYBOARD, clear_audio_details_cache, clear_peaks_cache,
        clear_storyboard_cache, clear_video_details_cache, deliver_peaks,
    },
    slots::Part,
    test_support::{PATIENCE, send_key},
};

fn decode_with(s: fn(SandboxedMedia, u32) -> Result<Session, String>) {
    START_DECODER.set(Some(s));
}
fn ms(h: &Offscreen) -> &MediaState {
    media_state(h).unwrap()
}
fn wm(h: &mut Offscreen, f: impl Fn(&MediaState) -> bool) {
    wait_media(h, f, "");
}
fn select_answer(h: &mut Offscreen, p: &Recorded, dir: &Path, i: usize, name: &str, ct: &str) {
    select(h, &Location::local(dir.join(name)));
    answer_media(h, p, i, name, ct, false);
}

type PeaksProbe = (mpsc::Sender<PeaksEvent>, Arc<AtomicBool>);
type SbProbe = (mpsc::Sender<StoryboardEvent>, Arc<AtomicBool>);

thread_local! {
    static PEAKS_PROBES: RefCell<Vec<PeaksProbe>> = const { RefCell::new(Vec::new()) };
    static SB_PROBES: RefCell<Vec<SbProbe>> = const { RefCell::new(Vec::new()) };
    static SEEK_SPAWNS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static START_MODE: AtomicU8 = const { AtomicU8::new(0) };
}

struct BgHooks;
impl BgHooks {
    fn reset() {
        START_PEAKS.set(None);
        START_STORYBOARD.set(None);
        PEAKS_PROBES.with_borrow_mut(Vec::clear);
        SB_PROBES.with_borrow_mut(Vec::clear);
        clear_peaks_cache();
        clear_storyboard_cache();
    }
    fn install() -> Self {
        Self::reset();
        START_PEAKS.set(Some(|_| {
            let ((tx, rx), c) = (mpsc::channel(), Arc::new(AtomicBool::new(false)));
            PEAKS_PROBES.with_borrow_mut(|p| p.push((tx, c.clone())));
            Some(MockPeaks::new(rx, c))
        }));
        START_STORYBOARD.set(Some(|_, _| {
            let ((tx, rx), c) = (mpsc::channel(), Arc::new(AtomicBool::new(false)));
            SB_PROBES.with_borrow_mut(|p| p.push((tx, c.clone())));
            Some(MockStoryboard::new(rx, c))
        }));
        Self
    }
}
impl Drop for BgHooks {
    fn drop(&mut self) {
        Self::reset();
    }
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

hosted_test!(
    video_gif_and_audio_playback_probes_and_cancel,
    run_video_gif_audio
);
fn run_video_gif_audio(mut h: Offscreen) {
    let _bg = BgHooks::install();
    decode_with(|_, t| make_stream(16, 16, true, 10_000_000, t));
    let (p, dir) = open_media(
        &mut h,
        &[
            ("alpha.mp4", MP4),
            ("bait.mp4", "no\n"),
            ("beta.mp4", MP4),
            ("spin.gif", MP4),
            ("tone.wav", MP4),
        ],
        "alpha.mp4",
        "video/mp4",
    );
    let first = Position {
        index: 1,
        count: 2,
        results: false,
    };
    wm(&mut h, |s| {
        s.has_frame()
            && s.duration() == Some(Duration::from_secs(10))
            && s.clip().position == Some(first)
    });
    assert!(ms(&h).clip().kind == MediaKind::Video && !ms(&h).playing());

    assert!(h.run_until(PATIENCE, |_| {
        SB_PROBES.with_borrow(Vec::len) == 1 && PEAKS_PROBES.with_borrow(Vec::len) == 1
    }));
    let (sb_tx, sb_done) = SB_PROBES.with_borrow(|v| v[0].clone());
    let pk_tx = PEAKS_PROBES.with_borrow(|v| v[0].0.clone());
    pk_tx
        .send(PeaksEvent::Levels {
            start: 0,
            levels: vec![255; 256],
        })
        .unwrap();
    wm(&mut h, |s| s.levels().bars(4)[0] > 0.9);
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
    wm(&mut h, |s| s.storyboard().is_some_and(|b| b.loaded() == 1));
    sb_tx.send(StoryboardEvent::Finished).unwrap();
    assert!(h.run_until(PATIENCE, |_| sb_done.load(Ordering::Acquire)));
    assert_eq!(PEAKS_PROBES.with_borrow(Vec::len), 1);

    let old_cancel = PEAKS_PROBES.with_borrow(|v| v[0].1.clone());
    let Viewer::Media(ref m) = h.app().preview.viewer else {
        panic!("media")
    };
    let old_id = m.viewer_id();

    play_pause(&mut h);
    wm(&mut h, |s| {
        s.playing() && s.position() >= Duration::from_millis(150)
    });
    decode_with(video_10s);
    press(&mut h, Key::Text(">".into()), STEP_MODS);
    answer_media(&mut h, &p, 1, "beta.mp4", "video/mp4", false);
    wm(&mut h, |s| {
        s.clip().position == Some(Position { index: 2, ..first }) && s.playing()
    });
    assert!(old_cancel.load(Ordering::Acquire));
    let mut accepted = true;
    h.runtime()
        .update(|a, tx| accepted = deliver_peaks(a, old_id, vec![(0, vec![255; 256])], tx));
    dwell(&mut h, Duration::from_millis(80));
    assert!(!accepted && ms(&h).levels().is_empty());

    let (pk0, sb0) = (
        PEAKS_PROBES.with_borrow(Vec::len),
        SB_PROBES.with_borrow(Vec::len),
    );
    decode_with(|_, t| make_stream(16, 16, false, 500_000, t));
    set_prefs(&mut h, |p| p.preview_video_start = 50);
    select_answer(&mut h, &p, dir.path(), 2, "spin.gif", "image/gif");
    wm(&mut h, |s| {
        s.has_frame() && s.clip().kind == MediaKind::Animation
    });
    assert!(
        has_element_key(&h, &format!("{MEDIA_KEY}-play"))
            && !has_element_key(&h, &format!("{MEDIA_KEY}-timeline"))
    );
    if !ms(&h).playing() {
        play_pause(&mut h);
    }
    wm(&mut h, |s| s.position() >= Duration::from_millis(300));
    wm(&mut h, |s| {
        s.playing() && s.position() < Duration::from_millis(200)
    });
    dwell(&mut h, Duration::from_millis(80));
    assert_eq!(
        (
            PEAKS_PROBES.with_borrow(Vec::len),
            SB_PROBES.with_borrow(Vec::len)
        ),
        (pk0, sb0)
    );

    decode_with(|_, start_tick| {
        let hdr = Header {
            width: 0,
            height: 0,
            audio: true,
            duration_us: 10_000_000,
            start_tick,
            raw_video: false,
        };
        fixtures::stream_tone(hdr, 1_000.0)
    });
    select_answer(&mut h, &p, dir.path(), 3, "tone.wav", "audio/vnd.wave");
    wm(&mut h, |s| {
        s.clip().name == "tone.wav" && s.duration() == Some(Duration::from_secs(10))
    });
    assert!(ms(&h).spectrum().ballistics().is_settled());

    assert!(h.run_until(PATIENCE, |_| PEAKS_PROBES.with_borrow(Vec::len) == pk0 + 1));
    let tx = PEAKS_PROBES.with_borrow(|v| v[pk0].0.clone());
    tx.send(PeaksEvent::Levels {
        start: 0,
        levels: vec![128; 512],
    })
    .unwrap();
    wm(&mut h, |s| {
        s.levels().bars(4)[0] > 0.9 && s.levels().bars(4)[2] == 0.0
    });
    tx.send(PeaksEvent::Levels {
        start: 512,
        levels: vec![255; 512],
    })
    .unwrap();
    tx.send(PeaksEvent::Finished).unwrap();
    let ratio = preview_peaks::rms(128) / preview_peaks::rms(255);
    wm(&mut h, |s| {
        (s.levels().bars(4)[0] - ratio).abs() < 0.02 && (s.levels().bars(4)[3] - 1.0).abs() < 0.02
    });

    play_pause(&mut h);
    wm(&mut h, |s| {
        s.playing() && s.spectrum().ballistics().bars().iter().any(|&l| l > 0.5)
    });
    play_pause(&mut h);
    wm(&mut h, |s| {
        !s.playing() && s.spectrum().ballistics().is_settled()
    });
    focus_view(&mut h);
    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
}

hosted_test!(
    audio_tags_cover_cache_and_video_glow_chapters,
    run_details_and_glow
);
fn run_details_and_glow(mut h: Offscreen) {
    decode_with(audio_10s);
    let (red, blue) = (
        png_rgba(4, 4, [210, 40, 40, 255]),
        png_rgba(4, 4, [40, 90, 220, 255]),
    );
    let (probes, gamma_cancel) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (pc, gc) = (probes.clone(), gamma_cancel.clone());
    let _ahook = DetailsHook::install(false, move |path, op, cancel| {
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
        pc.fetch_add(1, Ordering::AcqRel);
        match op {
            ParseOperation::AudioTags => Some(
                format!(r#"{{"format":{{"tags":{{"title":"{name}","artist":"wmfeht"}}}}}}"#)
                    .into_bytes(),
            ),
            ParseOperation::AudioCover => Some(if name == "alpha.mp3" {
                red.clone()
            } else {
                blue.clone()
            }),
            _ => None,
        }
    });
    let _vhook = DetailsHook::install(true, |path, op, _| {
        (op == ParseOperation::MediaMetadata).then(|| {
            let ch = if path.file_name().and_then(|n| n.to_str()) == Some("alpha.mp4") {
                r#"[{"start_time":"0","end_time":"4","tags":{"title":"Intro"}},{"start_time":"4","end_time":"10"}]"#
            } else { "[]" };
            format!(r#"{{"streams":[{{"codec_type":"video","codec_name":"h264","width":1280,"height":720}}],"chapters":{ch},"format":{{"duration":"10"}}}}"#).into_bytes()
        })
    });

    let (p, dir) = open_media(
        &mut h,
        &[
            ("alpha.mp3", MP4),
            ("delta.mp3", MP4),
            ("gamma.mp3", MP4),
            ("notes.txt", "plain"),
            ("alpha.mp4", MP4),
            ("beta.mp4", MP4),
        ],
        "alpha.mp3",
        "audio/mpeg",
    );
    wm(&mut h, |s| {
        s.tags().title.as_deref() == Some("alpha.mp3") && s.art().is_some() && !s.art_fading()
    });
    let red_id = ms(&h).art().unwrap().id;
    assert_eq!(
        (
            ms(&h).tags().artist.as_deref(),
            probes.load(Ordering::Acquire)
        ),
        (Some("wmfeht"), 2)
    );

    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
    space(&mut h);
    answer_media(&mut h, &p, 1, "alpha.mp3", "audio/mpeg", false);
    wm(&mut h, |s| {
        s.tags().title.as_deref() == Some("alpha.mp3") && s.art().is_some()
    });
    dwell(&mut h, Duration::from_millis(60));
    assert_eq!(probes.load(Ordering::Acquire), 2);

    select_answer(&mut h, &p, dir.path(), 2, "delta.mp3", "audio/mpeg");
    wm(&mut h, |s| {
        s.clip().name == "delta.mp3" && s.art().is_some_and(|a| a.id != red_id)
    });
    let blue_id = ms(&h).art().unwrap().id;
    assert!(ms(&h).art_fading() && ms(&h).outgoing_art().map(|a| a.id) == Some(red_id));
    wm(&mut h, |s| !s.art_fading() && s.outgoing_art().is_none());

    h.runtime().update(|a, _| a.look.animations = false);
    select_answer(&mut h, &p, dir.path(), 3, "alpha.mp3", "audio/mpeg");
    wm(&mut h, |s| {
        s.clip().name == "alpha.mp3" && s.art().map(|a| a.id) == Some(red_id)
    });
    assert!(!ms(&h).art_fading() && ms(&h).outgoing_art().is_none());
    h.runtime().update(|a, _| a.look.animations = true);

    select(&mut h, &Location::local(dir.path().join("notes.txt")));
    p.wait_for(&mut h, 4);
    p.answer_as(
        4,
        "text/plain",
        PreviewContent::Text {
            content: "plain".into(),
            truncated: false,
        },
    );
    wait_for_code_preview(&mut h);
    assert!(h.app().preview.outgoing_audio_art.is_none());

    select_answer(&mut h, &p, dir.path(), 5, "delta.mp3", "audio/mpeg");
    wm(&mut h, |s| {
        s.clip().name == "delta.mp3" && s.art().is_some() && !s.art_fading()
    });
    for (rw, ra, name, carried, exp_id, tab) in [
        (6, 7, "alpha.mp3", blue_id, red_id, false),
        (8, 9, "delta.mp3", red_id, blue_id, true),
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
        wm(&mut h, |s| {
            s.clip().name == name && s.art().map(|a| a.id) == Some(exp_id) && !s.art_fading()
        });
        assert!(ms(&h).outgoing_art().is_none());
    }

    select_answer(&mut h, &p, dir.path(), 10, "gamma.mp3", "audio/mpeg");
    wm(&mut h, |s| s.clip().name == "gamma.mp3");
    dwell(&mut h, Duration::from_millis(60));
    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
    assert!(h.run_until(PATIENCE, |_| gamma_cancel.load(Ordering::Acquire)));

    decode_with(video_10s);
    select(&mut h, &Location::local(dir.path().join("alpha.mp4")));
    space(&mut h);
    answer_media(&mut h, &p, 11, "alpha.mp4", "video/mp4", false);
    wm(&mut h, |s| {
        s.has_frame() && s.ambient().is_lit() && matches!(s.details(), Details::Ready(_))
    });
    while h.turn() {}
    assert!(ms(&h).ambient_shown() && has_element_key(&h, "preview-media-chapters"));
    let tl = el_rect(&mut h, "preview-media-timeline");
    h.runtime()
        .pointer_move(tl[0] + tl[2] * 0.25, tl[1] + tl[3] / 2.0);
    while h.turn() {}
    assert_eq!(
        find_el(&mut h, "preview-media-bubble-time").text.as_deref(),
        Some("0:02 · Intro")
    );

    for (glow, reduce, shown) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        upd(&mut h, move |a, tx| {
            crate::shell::saved(a).change(|p| {
                p.element_glow = glow;
                p.reduce_motion = reduce;
            });
            crate::shell::follow_look_tx(a, tx);
        });
        assert_eq!(ms(&h).ambient_shown(), shown);
    }

    press(&mut h, Key::Text(">".into()), STEP_MODS);
    answer_media(&mut h, &p, 12, "beta.mp4", "video/mp4", false);
    wm(&mut h, |s| {
        s.clip().name == "beta.mp4" && matches!(s.details(), Details::Ready(_))
    });
    while h.turn() {}
    assert!(ms(&h).chapters().is_empty() && !has_element_key(&h, "preview-media-chapters"));
}

hosted_test!(
    drawer_suspend_seek_coalescing_and_busy_retry,
    run_suspend_seek_retry
);
fn run_suspend_seek_retry(mut h: Offscreen) {
    decode_with(|_, t| make_stream(16, 16, true, 10_000_000, t));
    let (p, dir) = open_media(
        &mut h,
        &[("alpha.mp4", MP4), ("long.mp4", MP4), ("clip.mp4", MP4)],
        "alpha.mp4",
        "video/mp4",
    );
    wm(&mut h, MediaState::has_frame);

    play_pause(&mut h);
    wm(&mut h, |s| {
        s.playing() && s.position() >= Duration::from_millis(150)
    });
    set_drawer_suspended(&mut h, true);
    wm(&mut h, |s| !s.playing());
    let frozen = ms(&h).position();
    dwell(&mut h, Duration::from_millis(120));
    assert!(!ms(&h).playing() && ms(&h).position() == frozen);
    // Resize to resume once, without draining the playing decoder to idle.
    h.step_virtual(3.0);
    set_drawer_suspended(&mut h, false);
    wm(&mut h, |s| {
        s.playing() && s.position() > frozen + Duration::from_millis(100)
    });
    assert!(ms(&h).position() < frozen + Duration::from_secs(1));

    set_drawer_suspended(&mut h, true);
    decode_with(video_10s);
    let alpha = dir.path().join("alpha.mp4");
    upd(&mut h, move |a, tx| {
        crate::shell::saved(a).change(|p| p.preview_autoplay = true);
        let entry = a.preview.current.clone().unwrap();
        a.preview.viewer.stop();
        let arr = super::super::media::Arrived {
            entry,
            content_type: "video/mp4".into(),
            media: sandboxed_media(alpha, false),
        };
        a.preview.viewer = super::super::media::ready(a, arr, tx);
    });
    wm(&mut h, |s| s.has_frame() && !s.playing());
    set_drawer_suspended(&mut h, false);
    wm(&mut h, MediaState::playing);

    h.runtime()
        .update(|a, tx| tx.focus(shell::view_focus(a).unwrap().to_owned(), true));
    space(&mut h);
    wait_until(&mut h, |h| media_state(h).is_none());
    set_prefs(&mut h, |p| p.preview_autoplay = false);
    SEEK_SPAWNS.with_borrow_mut(Vec::clear);
    decode_with(|_, t| {
        SEEK_SPAWNS.with_borrow_mut(|v| v.push(t));
        make_stream(16, 16, false, 60_000_000, t)
    });
    select(&mut h, &Location::local(dir.path().join("long.mp4")));
    space(&mut h);
    answer_media(&mut h, &p, 1, "long.mp4", "video/mp4", false);
    wm(&mut h, |s| {
        s.has_frame() && s.duration() == Some(Duration::from_secs(60))
    });
    focus_view(&mut h);
    key(&mut h, Key::Right);
    // Entering the preview can restart a dormant decoder at tick zero.
    SEEK_SPAWNS.with_borrow_mut(Vec::clear);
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
    let first = strata_preview::media::seek_tick(5_000_000, 60_000_000);
    assert_eq!(SEEK_SPAWNS.with_borrow(Clone::clone), [first, target]);

    let set_mode = |v| START_MODE.with(|m| m.store(v, Ordering::Release));
    let wait_err = |h: &mut Offscreen, sub: &'static str| {
        wm(h, |s| s.error().is_some_and(|e| e.detail.contains(sub)))
    };
    set_mode(0);
    decode_with(
        |_, t| match START_MODE.with(|m| m.load(Ordering::Acquire)) {
            1 => Err(strata_preview::sandbox::media::BUSY_ERROR.to_owned()),
            2 => Err("Unsupported video codec".to_owned()),
            _ => make_stream(16, 16, false, 10_000_000, t),
        },
    );
    select_answer(&mut h, &p, dir.path(), 2, "clip.mp4", "video/mp4");
    wm(&mut h, |s| {
        s.has_frame() && s.duration() == Some(Duration::from_secs(10))
    });

    set_mode(1);
    focus_view(&mut h);
    key(&mut h, Key::Right);
    key(&mut h, Key::Right);
    wait_err(&mut h, "Media previews are busy");
    set_mode(0);
    wm(&mut h, |s| {
        s.error().is_none() && s.position() >= Duration::from_secs(5)
    });

    set_mode(2);
    key(&mut h, Key::Left);
    wait_err(&mut h, "Unsupported video codec");
}

hosted_test!(media_target_seek_waits_until_player_is_ready, |h| {
    START_DECODER.set(Some(video_10s as fn(_, _) -> Result<Session, String>));
    let dir = listed(&mut h);
    disable_auto_preview(&mut h);
    let path = dir.path().join("clip.mp4");
    std::fs::write(&path, MP4).unwrap();
    let media_path = path.clone();
    h.runtime().update(move |app, tx| {
        let entry = file_entry(media_path.clone());
        app.preview.current = Some(entry.clone());
        app.preview.enabled = true;
        app.preview.drawer.open(&app.look, tx);
        let arrived = super::super::media::Arrived {
            entry,
            content_type: "video/mp4".into(),
            media: sandboxed_media(media_path, false),
        };
        let mut viewer = super::super::media::ready(app, arrived, tx);
        if let Viewer::Media(media) = &viewer {
            assert!(!media.state.seekable());
            assert_eq!(media.state.position(), Duration::ZERO);
        }
        assert!(strata_components::preview_drawer::HostedPreview::jump_to(
            &mut viewer,
            PreviewTarget::Time(Duration::from_secs(4)),
            tx,
        ));
        app.preview.viewer = viewer;
    });
    wm(&mut h, |s| {
        s.has_frame()
            && s.duration() == Some(Duration::from_secs(10))
            && s.position() == Duration::from_secs(4)
    });
    START_DECODER.set(None);
});
