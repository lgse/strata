// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::accesskit::{Role, Toggled};
use rune::{Chord, ChordKey, Key, KeyEvent, KeyPlatform, Mods};

use super::audio::layout::{ART_MIN, plan};
use super::audio::spectrum::bar_count;
use super::badges::{BadgeKind, VideoDetails, badges};
use super::time::{
    clock, decode_request, hand_off_at, last_frame, needs_restart, snapped_volume, stem,
    track_caption,
};
use super::*;
use crate::viewers::layout::Position;

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}
fn key(k: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key: k, mods }
}
fn text(t: &str, shift: bool) -> KeyEvent {
    key(
        Key::Text(t.into()),
        Mods {
            shift,
            ..Mods::default()
        },
    )
}

const CTRL_ALT: Mods = Mods {
    shift: false,
    cmd: true,
    alt: true,
    ctrl: true,
    logo: false,
};

#[test]
fn time_volume_decode_handoff_keys_badges_and_audio_helpers() {
    assert_eq!(clock(secs(65)), "1:05");
    assert_eq!(clock(secs(3725)), "1:02:05");
    assert_eq!(clock(Duration::from_millis(999)), "0:00");
    assert_eq!(
        last_frame(secs(200)),
        Duration::from_micros(5999 * 1_000_000 / 30)
    );
    assert_eq!(
        (
            snapped_volume(-0.2),
            snapped_volume(0.64),
            snapped_volume(1.3)
        ),
        (0.0, 0.6, 1.0)
    );
    assert_eq!(decode_request([400.0, 225.0], 2.0), [800, 450]);
    assert_eq!(decode_request([900.0, 600.0], 2.0), [1280, 1200]);
    assert_eq!(decode_request([4.0, 4.0], 1.0), [16, 16]);

    let dec = [640, 360];
    assert!(
        !needs_restart(dec, dec, [680, 382])
            && needs_restart(dec, dec, [700, 394])
            && !needs_restart(dec, [1280, 720], [1400, 788])
            && !needs_restart([0, 0], [0, 0], [1280, 720])
    );
    let d = Some(secs(100));
    assert_eq!(hand_off_at(secs(50), d), Some(secs(50)));
    assert_eq!(
        (
            hand_off_at(secs(1), d),
            hand_off_at(Duration::from_millis(99_500), d)
        ),
        (None, None)
    );
    assert_eq!(hand_off_at(secs(50), None), Some(secs(50)));

    let pos = Some(Position {
        index: 3,
        count: 12,
        results: false,
    });
    let def = Labels::default();
    assert_eq!(
        track_caption(Some(3), Some(12), pos, &def).as_deref(),
        Some("Track 3 of 12")
    );
    assert_eq!(
        track_caption(None, Some(9), pos, &def).as_deref(),
        Some("3 of 12 in folder")
    );
    assert_eq!(
        (stem("01 Low Tide.flac"), stem(".hidden")),
        ("01 Low Tide", ".hidden")
    );

    // Key maps: focused, window, Caps Lock guard, tenxer, custom bind/unbind, labels.
    let k = MediaKeys::default_map();
    let foc = |m: &MediaKeys, e: &KeyEvent| m.command_on(KeyScope::Focused, e, KeyPlatform::Linux);
    let win = |m: &MediaKeys, e: &KeyEvent| m.command_on(KeyScope::Window, e, KeyPlatform::Linux);
    let (none, shift, shift_ca) = (
        Mods::default(),
        Mods {
            shift: true,
            ..Mods::default()
        },
        Mods {
            shift: true,
            ..CTRL_ALT
        },
    );
    for (e, want) in [
        (
            key(Key::Left, none),
            MediaCommand::Seek(Seek::Back(secs(5))),
        ),
        (
            key(Key::Right, shift),
            MediaCommand::Seek(Seek::Forward(secs(30))),
        ),
        (
            key(Key::PageUp, none),
            MediaCommand::Seek(Seek::Forward(secs(30))),
        ),
        (text("0", false), MediaCommand::Seek(Seek::Start)),
        (text("G", true), MediaCommand::Seek(Seek::End)),
        (text("+", true), MediaCommand::VolumeUp),
        (text("-", false), MediaCommand::VolumeDown),
        (text(" ", false), MediaCommand::PlayPause),
        (key(Key::Enter, none), MediaCommand::HandOff),
    ] {
        assert_eq!(foc(&k, &e), Some(want));
    }
    assert_eq!(
        (
            foc(&k, &text("G", false)),
            foc(&k, &text("m", false)),
            win(&k, &key(Key::Home, CTRL_ALT))
        ),
        (None, None, None)
    );
    for (e, want) in [
        (
            key(Key::Text(" ".into()), CTRL_ALT),
            MediaCommand::PlayPause,
        ),
        (key(Key::Text("m".into()), CTRL_ALT), MediaCommand::Mute),
        (key(Key::Text(">".into()), shift_ca), MediaCommand::Next),
    ] {
        assert_eq!(win(&k, &e), Some(want));
    }
    let tx = MediaKeys::tenxer();
    assert_eq!(
        (foc(&tx, &text("m", false)), win(&tx, &text(">", true))),
        (Some(MediaCommand::Mute), Some(MediaCommand::Next))
    );
    let mut custom = MediaKeys::default_map();
    custom.bind(
        KeyScope::Focused,
        Chord::new(ChordKey::Function(9)),
        MediaCommand::Seek(Seek::End),
    );
    custom.unbind_chord(KeyScope::Focused, Chord::new(ChordKey::Char('+')));
    assert_eq!(
        (
            foc(&custom, &key(Key::Function(9), none)),
            foc(&custom, &text("+", false))
        ),
        (Some(MediaCommand::Seek(Seek::End)), None)
    );
    assert_eq!(
        k.label(KeyScope::Window, MediaCommand::PlayPause)
            .as_deref(),
        Some("Ctrl+Alt+Space")
    );

    // Badges (default & localized), storyboard nearest, waveform levels, spectrum count, audio layout.
    let vd = VideoDetails {
        dimensions: Some((1080, 1920)),
        color_transfer: Some("arib-std-b67".into()),
        pixel_format: Some("yuv420p12le".into()),
        frame_rate: Some(59.94),
        video_codec: Some("mpeg2video".into()),
        audio_codec: Some("pcm_s16le".into()),
        channels: Some(6),
        channel_layout: Some("5.1(side)".into()),
        subtitle_tracks: 1,
        sidecar_captions: 0,
    };
    let words: Vec<_> = badges(&vd, &def).into_iter().map(|b| b.label).collect();
    assert_eq!(
        words,
        [
            "1080p", "HLG", "12-bit", "60 fps", "MPEG-2", "PCM 5.1", "CC"
        ]
    );
    let fr = Labels {
        fps: "{rate} i/s".into(),
        stereo: "Stéréo".into(),
        captions_many: "ST ×{count}".into(),
        ..def
    };
    let b_fr = badges(
        &VideoDetails {
            frame_rate: Some(25.0),
            audio_codec: Some("aac".into()),
            channels: Some(2),
            subtitle_tracks: 2,
            ..Default::default()
        },
        &fr,
    );
    assert_eq!(b_fr[1].kind, BadgeKind::Audio);
    assert_eq!(
        b_fr.into_iter().map(|b| b.label).collect::<Vec<_>>(),
        ["25 i/s", "AAC Stéréo", "ST ×2"]
    );

    let sheet = Sheet {
        cell: [128, 72],
        count: 10,
        duration: secs(100),
    };
    assert_eq!((sheet.cell_at(secs(55)), sheet.cell_at(secs(500))), (5, 9));
    let mut sb = Storyboard::new(sheet);
    assert!(
        sb.set_cell(3, rune::Pixels::new())
            && sb.set_cell(7, rune::Pixels::new())
            && !sb.set_cell(7, rune::Pixels::new())
    );
    assert_eq!(
        (
            sb.nearest(secs(55)).map(|(i, _)| i),
            sb.nearest(secs(65)).map(|(i, _)| i)
        ),
        (Some(3), Some(7))
    );

    let mut lv = Levels::default();
    lv.set(8, 0, &[0.5; 8]);
    assert!(lv.moving() && lv.step(1.0 / 60.0, true));
    let mut inst = Levels::default();
    inst.set(4, 0, &[0.1, 0.4, 0.2, 0.0]);
    inst.step(0.0, false);
    assert!(!inst.moving() && inst.bars(2) == [1.0, 0.5]);
    assert_eq!(
        (
            bar_count(10.0, 5.0, 2.0),
            bar_count(348.0, 5.0, 2.0),
            bar_count(2000.0, 5.0, 2.0)
        ),
        (12, 50, 96)
    );

    assert!(plan(400.0, 700.0, 200.0, 16.0, false).spectrum.is_some());
    assert!(plan(400.0, 360.0, 200.0, 16.0, false).spectrum.is_none());
    assert!(
        plan(300.0, 200.0 + ART_MIN, 200.0, 16.0, false)
            .art
            .is_none()
    );
    assert!(plan(100.0, 600.0, 200.0, 16.0, false).art.is_none());
}

fn sync(st: &mut MediaState, c: &FakeClock) {
    let mut rt = rune::Runtime::new(
        (),
        |_: &(), _| rune::el(),
        (10.0, 10.0),
        rune::Env::new(false, 1.0),
    );
    rt.update(|_, tx| {
        st.tick(c, 0.0, tx);
    });
}

fn playing(kind: MediaKind) -> (MediaState, FakeClock) {
    let mut st = MediaState::new(Clip {
        kind,
        name: "clip.mp4".into(),
        has_next: true,
        ..Clip::default()
    });
    st.set_volume(0.3, false);
    let mut c = FakeClock::new(Some(secs(100)));
    c.set_position(secs(40));
    c.play_now();
    sync(&mut st, &c);
    (st, c)
}

#[test]
fn fake_clock_media_commands_and_peeking_vinyl() {
    let mut c = FakeClock::new(Some(secs(10))).latency(0.0, 0.2);
    c.advance(1.0);
    c.apply(&MediaIntent::Play);
    c.advance(3.0);
    assert_eq!(c.position(), secs(2));
    c.apply(&MediaIntent::Seek(secs(8)));
    assert_eq!(
        (c.state(), c.position(), c.next_due()),
        (PlaybackState::Seeking, secs(8), Some(3.2))
    );
    c.advance(3.2);
    assert_eq!(c.state(), PlaybackState::Playing);
    c.advance(6.0);
    assert_eq!((c.state(), c.position()), (PlaybackState::Ended, secs(10)));
    c.apply(&MediaIntent::Play);
    assert_eq!(c.position(), Duration::ZERO);

    let (mut st, _) = playing(MediaKind::Audio);
    for _ in 0..3 {
        st.command(MediaCommand::VolumeDown);
    }
    assert!(st.muted() && (st.volume() - 0.1).abs() < 1e-6);
    st.command(MediaCommand::VolumeUp);
    assert!(!st.muted() && (st.volume() - 0.1).abs() < 1e-6);
    st.drain_intents();
    assert!(!st.command(MediaCommand::HandOff));
    st.command(MediaCommand::Previous);
    st.command(MediaCommand::Next);
    assert_eq!(st.drain_intents(), [MediaIntent::Step(1)]);

    let (mut v, _) = playing(MediaKind::Video);
    assert!(v.command(MediaCommand::HandOff));
    assert_eq!(
        v.drain_intents(),
        [
            MediaIntent::Pause,
            MediaIntent::HandOff { at: Some(secs(40)) }
        ]
    );
    v.command(MediaCommand::Seek(Seek::Back(secs(60))));
    v.command(MediaCommand::Seek(Seek::End));
    assert_eq!(
        v.drain_intents(),
        [
            MediaIntent::Seek(Duration::ZERO),
            MediaIntent::Seek(last_frame(secs(100)))
        ]
    );
    v.set_error(Some(MediaError {
        title: "No".into(),
        detail: "No.".into(),
    }));
    v.toggle();
    assert!(v.drain_intents().is_empty());

    let mut empty = MediaState::default();
    assert!(!empty.drag_at(Some(10.0), false) && empty.drain_intents().is_empty());
    let (mut p, _) = playing(MediaKind::Plain);
    assert!(p.wheel(40.0, false) && p.drain_intents() == [MediaIntent::Seek(secs(45))]);
    assert!(!p.wheel(0.1, true) && p.wheel(-40.0, true));
    assert!(
        matches!(p.drain_intents()[..], [MediaIntent::Seek(t)] if (t.as_secs_f64() - 40.0125).abs() < 1e-3)
    );

    // Peeking vinyl slides out on play, tucks faster on pause, snaps with reduced motion.
    use super::audio::{DISC_SLID_OUT, DISC_TUCKED};
    let mut disc = MediaState::new(Clip {
        kind: MediaKind::Audio,
        name: "t.mp3".into(),
        ..Clip::default()
    });
    disc.set_art(Some(Art {
        id: 42,
        pixels: rune::Pixels::new(),
        size: [200, 200],
    }));
    let mut clk = FakeClock::new(Some(secs(120)));
    let mut rt = rune::Runtime::new(
        (),
        |_: &(), _| rune::el(),
        (10.0, 10.0),
        rune::Env::new(false, 1.0),
    );
    let mut t = 0.0;
    let mut step = |st: &mut MediaState, clk: &FakeClock| {
        t += 1.0 / 60.0;
        rt.update(|_, tx| {
            st.tick(clk, t, tx);
        });
    };
    step(&mut disc, &clk);
    assert!((disc.disc_offset() - DISC_TUCKED).abs() < 1e-6);
    clk.play_now();
    step(&mut disc, &clk);
    let out1 = disc.disc_offset();
    assert!(out1 > DISC_TUCKED && out1 < DISC_SLID_OUT);
    for _ in 0..90 {
        step(&mut disc, &clk);
    }
    assert!((disc.disc_offset() - DISC_SLID_OUT).abs() < 1e-6);
    clk.apply(&MediaIntent::Pause);
    step(&mut disc, &clk);
    assert!((DISC_SLID_OUT - disc.disc_offset()) > (out1 - DISC_TUCKED));
    for _ in 0..60 {
        step(&mut disc, &clk);
    }
    assert!((disc.disc_offset() - DISC_TUCKED).abs() < 1e-6);
    disc.motion.set(false);
    clk.play_now();
    step(&mut disc, &clk);
    assert_eq!(disc.disc_offset(), DISC_SLID_OUT);
}

mod host {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use rune::{Cx, DragItem, El, Env, Runtime, Tx};
    use strata_kit::look::Look;

    use super::super::*;
    use crate::contract::{
        Dnd, DragSource, EntryId,
        dnd::{DragPayload, ElementKey},
    };

    pub(super) const DT: f64 = 1.0 / 60.0;
    type DragLog = Rc<RefCell<Vec<(String, Vec<String>)>>>;

    pub(super) struct Host {
        pub(super) media: MediaState,
        pub(super) clock: FakeClock,
        pub(super) look: Look,
        pub(super) drag_uri: Option<String>,
        pub(super) started_drags: DragLog,
        pub(super) handed_off: Vec<Option<Duration>>,
        pub(super) decode_sizes: Vec<[u32; 2]>,
    }

    fn view(h: &Host, cx: &mut Cx<Host>) -> El {
        let mut p = MediaPlayer::new(
            &h.media,
            |h: &mut Host| &mut h.media,
            |h: &mut Host| &mut h.media.viewport,
        );
        if h.drag_uri.is_some() {
            let log = Rc::clone(&h.started_drags);
            let dnd = Dnd::custom_keyed(
                |el, _, _| el,
                move |el: El, key: &ElementKey, source: DragSource<Host>| {
                    let log = Rc::clone(&log);
                    let k = key.key().to_owned();
                    el.key(key.key()).drag_out(move |h: &Host| {
                        let pl = source.payload(h)?;
                        log.borrow_mut().push((k.clone(), pl.uris.clone()));
                        Some(DragItem::new().text(pl.uris.join("\n")))
                    })
                },
            );
            let src = DragSource::new(|h: &Host| {
                Some(DragPayload::new(
                    vec![EntryId::new(1)],
                    vec![h.drag_uri.clone()?],
                ))
            });
            p = p.drag_source(dnd, src);
        }
        p.build(&h.look, cx)
    }

    fn poll(h: &mut Host, t: f64, tx: &mut Tx) -> bool {
        h.clock.advance(t);
        let changed = h.media.tick(&h.clock, t, tx);
        for i in h.media.drain_intents() {
            match i {
                MediaIntent::HandOff { at } => h.handed_off.push(at),
                MediaIntent::DecodeSize(sz) => h.decode_sizes.push(sz),
                _ => {}
            }
            h.clock.apply(&i);
        }
        changed
    }

    pub(super) fn mount() -> Runtime<Host> {
        let mut media = MediaState::new(Clip {
            kind: MediaKind::Plain,
            name: "waves.gif".into(),
            ..Clip::default()
        });
        media.set_volume(0.6, false);
        let mut clock = FakeClock::new(Some(Duration::from_secs(100)));
        clock.set_position(Duration::from_secs(40));
        let mut rt = Runtime::new(
            Host {
                media,
                clock,
                look: Look::fallback(false),
                drag_uri: None,
                started_drags: Rc::new(RefCell::new(Vec::new())),
                handed_off: Vec::new(),
                decode_sizes: Vec::new(),
            },
            view,
            (640.0, 480.0),
            Env::new(false, 1.0),
        );
        rt.set_system_reduced_motion(false);
        rt.poll = Some(poll);
        frames(&mut rt, 10);
        rt
    }

    pub(super) fn set_clip(rt: &mut Runtime<Host>, kind: MediaKind, name: &str) {
        rt.state.media.set_clip(Clip {
            kind,
            name: name.into(),
            ..Clip::default()
        });
        rt.invalidate();
    }

    pub(super) fn frames(rt: &mut Runtime<Host>, n: usize) {
        for _ in 0..n {
            rt.frame(DT);
        }
    }

    pub(super) fn drag_across(rt: &mut Runtime<Host>, from: (f32, f32), by: (f32, f32)) {
        rt.pointer_move(from.0, from.1);
        rt.pointer_down(from.0, from.1);
        rt.frame(DT);
        for i in 1..=5 {
            let t = i as f32 / 5.0;
            rt.pointer_move(from.0 + by.0 * t, from.1 + by.1 * t);
            rt.frame(DT);
        }
        rt.pointer_up(from.0 + by.0, from.1 + by.1);
        frames(rt, 6);
    }

    pub(super) fn click_at(rt: &mut Runtime<Host>, at: (f32, f32)) {
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.frame(DT);
        rt.pointer_up(at.0, at.1);
        frames(rt, 6);
    }

    pub(super) fn rect(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect
    }

    pub(super) fn has_key(rt: &Runtime<Host>, key: &str) -> bool {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    }

    pub(super) fn test_art(id: u64, rgba: [u8; 4]) -> Art {
        let pixels = rune::Pixels::new();
        pixels.set(8, 8, rgba.repeat(64));
        Art {
            id,
            pixels,
            size: [8, 8],
        }
    }
    pub(super) fn redraw(rt: &mut Runtime<Host>) {
        rt.invalidate();
        rt.frame(DT);
    }
    pub(super) fn set_art(rt: &mut Runtime<Host>, id: Option<u64>) {
        rt.state
            .media
            .set_art(id.map(|i| test_art(i, [40, 120, 200, 255])));
        rt.frame(DT);
    }
}

#[test]
fn timeline_seek_volume_cancel_ambient_glow_and_fit_cap() {
    use crate::viewers::{layout::MAX_UPSCALE, viewport::Mode};

    let mut rt = host::mount();
    let vol_val = rt
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("media-volume"))
        .and_then(|(_, n)| n.numeric_value());
    assert_eq!(vol_val, Some(0.6));

    host::frames(&mut rt, 25);
    assert_eq!(rt.wake_deadline(), None);
    let r = host::rect(&rt, "media-timeline");
    let (x, y) = (r[0] + r[2] * 0.75, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(host::DT);
    rt.pointer_up(x, y);
    rt.frame(host::DT);
    assert!(rt.wake_deadline().is_some());
    for _ in 0..5 {
        assert!(rt.state.media.position() >= secs(74));
        rt.frame(host::DT);
    }
    assert_eq!(rt.state.clock.position(), secs(75));

    // Focus loss cancels volume drag and restores original volume.
    let vr = host::rect(&rt, "media-volume");
    let vy = vr[1] + vr[3] / 2.0;
    rt.pointer_move(vr[0] + vr[2] * 0.5, vy);
    rt.pointer_down(vr[0] + vr[2] * 0.5, vy);
    rt.frame(host::DT);
    for i in 1..=5 {
        rt.pointer_move(vr[0] + vr[2] * (0.5 - 0.08 * i as f32), vy);
        rt.frame(host::DT);
    }
    assert!(rt.state.media.volume() < 0.2);
    rt.window_focus(false);
    host::frames(&mut rt, 2);
    assert!(!rt.state.media.muted() && (rt.state.media.volume() - 0.6).abs() < 1e-6);

    // Ambient glow lights for video, hides from a11y / glow-off / reduced-motion / error / non-video.
    host::set_clip(&mut rt, MediaKind::Video, "clip.mp4");
    rt.frame(host::DT);
    assert!(!host::has_key(&rt, "media-ambient"));
    let red = [220u8, 40, 20, 255].repeat(16 * 16);
    assert!(rt.state.media.feed_ambient(&red, [16, 16], 1.0));
    rt.state.media.set_frame(Some([16, 16]));
    host::frames(&mut rt, 20);
    assert!(
        rt.state.media.ambient().is_lit()
            && host::has_key(&rt, "media-ambient")
            && rt.wake_deadline().is_none()
    );
    assert!(
        rt.accessibility_tree()
            .nodes
            .iter()
            .all(|(_, n)| n.author_id() != Some("media-ambient"))
    );

    rt.state.look.glow.on = false;
    rt.invalidate();
    rt.frame(host::DT);
    assert!(!host::has_key(&rt, "media-ambient"));
    rt.state.look.glow.on = true;
    rt.state.look.animations = false;
    rt.invalidate();
    rt.frame(host::DT);
    assert!(!host::has_key(&rt, "media-ambient"));
    rt.state.look.animations = true;
    rt.invalidate();
    rt.frame(host::DT);
    assert!(host::has_key(&rt, "media-ambient"));
    rt.state.media.set_error(Some(MediaError {
        title: "E".into(),
        detail: "E".into(),
    }));
    rt.invalidate();
    rt.frame(host::DT);
    assert!(!rt.state.media.ambient().is_lit() && !host::has_key(&rt, "media-ambient"));
    host::set_clip(&mut rt, MediaKind::Audio, "a.mp3");
    assert!(!rt.state.media.feed_ambient(&red, [16, 16], 2.0));

    // FitMax(2x) cap on small frames, scale-down on oversized frames, and decode restart on pane widen.
    rt.set_viewport((1000.0, 1000.0), 1.0);
    host::set_clip(&mut rt, MediaKind::Video, "tiny.mp4");
    rt.state.media.set_frame(Some([200, 200]));
    host::frames(&mut rt, 2);
    assert_eq!(rt.state.media.viewport.mode(), Mode::FitMax(MAX_UPSCALE));
    assert!((rt.state.media.viewport.level().unwrap() - MAX_UPSCALE).abs() < 1e-4);
    assert!((host::rect(&rt, "media-frame")[2] - 400.0).abs() < 0.5);
    rt.state.media.set_frame(Some([2000, 2000]));
    rt.invalidate();
    host::frames(&mut rt, 2);
    assert!(rt.state.media.viewport.level().unwrap() < 1.0);

    rt.set_viewport((360.0, 600.0), 1.0);
    host::set_clip(&mut rt, MediaKind::Video, "hd.mp4");
    host::frames(&mut rt, 2);
    let init_dec = rt.state.media.decode_size().unwrap();
    rt.state.media.set_frame(Some(init_dec));
    rt.invalidate();
    rt.frame(host::DT);
    rt.state.decode_sizes.clear();
    rt.set_viewport((1000.0, 1000.0), 1.0);
    host::frames(&mut rt, 4);
    assert!(rt.state.decode_sizes.len() == 1 && rt.state.decode_sizes[0][0] > init_dec[0] * 2);
}

#[test]
fn chapters_promote_to_video_drag_source_and_toggle_a11y() {
    let mut rt = host::mount();
    rt.state.drag_uri = Some("file:///tmp/clip.mp4".into());
    host::set_clip(&mut rt, MediaKind::Video, "clip.mp4");
    rt.state.media.set_frame(Some([640, 360]));
    host::frames(&mut rt, 10);

    // Chapters require >=2 entries; hover bubble shows active chapter title; clip change clears.
    assert!(!host::has_key(&rt, "media-chapters"));
    rt.state.media.set_chapters(vec![
        Chapter {
            start: secs(75),
            title: "Finale".into(),
        },
        Chapter {
            start: Duration::ZERO,
            title: "Opening".into(),
        },
        Chapter {
            start: secs(30),
            title: String::new(),
        },
    ]);
    rt.frame(host::DT);
    assert!(host::has_key(&rt, "media-chapters"));
    let tl = host::rect(&rt, "media-timeline");
    let bubble = |rt: &rune::Runtime<host::Host>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("media-bubble-time"))
            .and_then(|e| e.text)
    };
    for (frac, want) in [
        (0.10, "0:10 · Opening"),
        (0.50, "0:50"),
        (0.80, "1:20 · Finale"),
    ] {
        rt.pointer_move(tl[0] + tl[2] * frac, tl[1] + tl[3] / 2.0);
        rt.frame(host::DT);
        assert_eq!(bubble(&rt).as_deref(), Some(want));
    }

    // Drag-out on media-frame, single-click play toggle, Enter hand-off, isolated slider drags.
    let f = host::rect(&rt, "media-frame");
    let center = (f[0] + f[2] / 2.0, f[1] + f[3] / 2.0);
    host::drag_across(&mut rt, center, (40.0, 0.0));
    assert_eq!(
        *rt.state.started_drags.borrow(),
        [("media-frame".into(), vec!["file:///tmp/clip.mp4".into()])]
    );
    assert!(!rt.state.media.playing());
    host::click_at(&mut rt, center);
    assert!(rt.state.media.playing());
    rt.key(key(Key::Enter, Mods::default()));
    host::frames(&mut rt, 6);
    assert!(!rt.state.media.playing() && rt.state.handed_off.len() == 1);
    host::drag_across(
        &mut rt,
        (tl[0] + tl[2] * 0.2, tl[1] + tl[3] / 2.0),
        (tl[2] * 0.5, 0.0),
    );
    assert!(rt.state.clock.position() >= secs(65) && rt.state.started_drags.borrow().len() == 1);

    // Promote audio -> video clears tags/art/chapters, swaps view, requests storyboard; audio art never drags out.
    let mut rt = host::mount();
    rt.state.drag_uri = Some("file:///tmp/theora.ogg".into());
    host::set_clip(&mut rt, MediaKind::Audio, "theora.ogg");
    rt.state.media.set_tags(AudioTags {
        title: Some("Track".into()),
        ..AudioTags::default()
    });
    rt.state
        .media
        .set_art(Some(host::test_art(7, [120, 120, 120, 255])));
    host::frames(&mut rt, 20);
    let art = host::rect(&rt, "media-art-7");
    host::drag_across(
        &mut rt,
        (art[0] + art[2] / 2.0, art[1] + art[3] / 2.0),
        (40.0, 0.0),
    );
    assert!(rt.state.started_drags.borrow().is_empty());
    rt.state.clock.play_now();
    host::frames(&mut rt, 2);

    rt.state.media.promote_to_video();
    assert!(
        rt.state.media.clip().kind == MediaKind::Video
            && rt.state.media.art().is_none()
            && rt.state.media.playing()
    );
    host::frames(&mut rt, 20);
    assert!(
        host::has_key(&rt, "media-frame")
            && !host::has_key(&rt, "media-art-7")
            && !host::has_key(&rt, "media-spectrum")
    );
    let (mut p, clk) = playing(MediaKind::Audio);
    p.promote_to_video();
    p.drain_intents();
    p.set_frame(Some([64, 48]));
    sync(&mut p, &clk);
    assert!(p.drain_intents().contains(&MediaIntent::StoryboardWanted));

    // Play & mute toggle a11y + keyless tooltip omission.
    let a11y = |rt: &rune::Runtime<host::Host>, k: &str| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some(k))
            .map(|(_, n)| n)
            .unwrap()
    };
    for (kind, has_mute) in [(MediaKind::Video, true), (MediaKind::Animation, false)] {
        let mut rt = host::mount();
        host::set_clip(&mut rt, kind, "sample");
        rt.frame(host::DT);
        rt.settle_all();
        let play = a11y(&rt, "media-play");
        assert_eq!(
            (play.role(), play.toggled()),
            (Role::Button, Some(Toggled::False))
        );
        assert!(play.description().is_some() && play.label() != play.description());
        rt.state.media.toggle();
        rt.state.clock.play_now();
        rt.frame(host::DT);
        assert_eq!(a11y(&rt, "media-play").toggled(), Some(Toggled::True));
        if has_mute {
            assert_eq!(a11y(&rt, "media-mute").toggled(), Some(Toggled::False));
            rt.state.media.toggle_mute();
            rt.frame(host::DT);
            assert_eq!(a11y(&rt, "media-mute").toggled(), Some(Toggled::True));
        }
    }
    let mut rt = host::mount();
    host::set_clip(&mut rt, MediaKind::Video, "clip.mp4");
    rt.state.media.set_keys(MediaKeys::new());
    let mut keyless = Labels::default();
    keyless.play_tooltip = keyless.play.clone();
    keyless.mute_tooltip = keyless.mute.clone();
    rt.state.media.set_labels(keyless);
    rt.frame(host::DT);
    assert_eq!(
        (
            a11y(&rt, "media-play").description(),
            a11y(&rt, "media-mute").description()
        ),
        (None, None)
    );
}

#[test]
fn stand_in_poster_and_album_art_crossfade_lifecycle() {
    let mut rt = host::mount();
    rt.state.look.animations = true;
    let poster = rune::Pixels::new();
    poster.set(32, 18, vec![90; 32 * 18 * 4]);
    rt.state
        .media
        .set_poster(Some(poster.clone()), Some(32.0 / 18.0));
    host::redraw(&mut rt);
    assert!(rt.state.media.stand_in_shown() && host::has_key(&rt, "media-stand-in"));
    rt.state.media.set_frame(Some([64, 36]));
    rt.frame(host::DT);
    assert!(rt.state.media.stand_in_shown());
    host::frames(&mut rt, 15);
    assert!(
        !rt.state.media.stand_in_shown()
            && rt.state.media.poster().is_none()
            && !host::has_key(&rt, "media-stand-in")
    );

    rt.state.look.animations = false;
    host::set_clip(&mut rt, MediaKind::Video, "reduced.mp4");
    rt.state.media.set_poster(Some(poster), Some(32.0 / 18.0));
    rt.frame(host::DT);
    rt.state.media.set_frame(Some([64, 36]));
    rt.frame(host::DT);
    assert!(!rt.state.media.stand_in_shown() && rt.state.media.poster().is_none());

    // Album art crossfade: identical skip, fade progress/cleanup, reduced motion & system reduced motion, mid-fade interrupt, placeholder dissolve.
    rt.state.look.animations = true;
    host::set_clip(&mut rt, MediaKind::Audio, "track1.mp3");
    rt.state
        .media
        .seed_art(Some(host::test_art(10, [200, 40, 40, 255])));
    host::frames(&mut rt, 4);
    assert!(!rt.state.media.art_fading() && host::has_key(&rt, "media-art-incoming-10"));
    host::set_art(&mut rt, Some(10));
    assert!(!rt.state.media.art_fading());

    host::set_art(&mut rt, Some(20));
    assert!(
        rt.state.media.art_fading()
            && host::has_key(&rt, "media-art-outgoing-10")
            && host::has_key(&rt, "media-art-incoming-20")
    );
    assert_eq!(
        (
            rt.state.media.live.art_in.get(),
            rt.state.media.live.art_out.get()
        ),
        (0.0, 1.0)
    );
    host::frames(&mut rt, 7);
    let mid = rt.state.media.live.art_in.get();
    assert!(mid > 0.35 && mid < 0.65);
    host::frames(
        &mut rt,
        ((audio::FADE_SECONDS / host::DT).ceil() as usize) + 2,
    );
    assert!(
        !rt.state.media.art_fading()
            && rt.wake_deadline().is_none()
            && !host::has_key(&rt, "media-art-outgoing-10")
    );

    host::set_art(&mut rt, Some(30));
    rt.state.look.animations = false;
    rt.invalidate();
    host::frames(&mut rt, 2);
    assert!(!rt.state.media.art_fading() && rt.wake_deadline().is_none());

    rt.state.look.animations = true;
    rt.set_system_reduced_motion(true);
    host::redraw(&mut rt);
    host::set_art(&mut rt, Some(40));
    assert!(!rt.state.media.art_fading() && host::has_key(&rt, "media-art-incoming-40"));

    rt.set_system_reduced_motion(false);
    host::redraw(&mut rt);
    host::set_art(&mut rt, Some(2));
    host::frames(&mut rt, 4);
    host::set_art(&mut rt, Some(3));
    assert_eq!(rt.state.media.outgoing_art().map(|a| a.id), Some(2));
    host::frames(&mut rt, 20);
    assert!(!rt.state.media.art_fading() && rt.state.media.art().map(|a| a.id) == Some(3));

    host::set_art(&mut rt, None);
    assert!(
        rt.state.media.art_fading()
            && host::has_key(&rt, "media-record")
            && host::has_key(&rt, "media-art-outgoing-3")
    );
    host::frames(&mut rt, 20);
    assert!(!rt.state.media.art_fading() && host::has_key(&rt, "media-record"));

    host::set_art(&mut rt, Some(5));
    host::set_clip(&mut rt, MediaKind::Video, "clip.mp4");
    assert!(!rt.state.media.art_fading() && rt.state.media.art().is_none());
}
