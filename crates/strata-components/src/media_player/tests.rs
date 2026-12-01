// SPDX-License-Identifier: MIT

use std::time::Duration;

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

fn focused(keys: &MediaKeys, e: &KeyEvent) -> Option<MediaCommand> {
    keys.command_on(KeyScope::Focused, e, KeyPlatform::Linux)
}

fn window(keys: &MediaKeys, e: &KeyEvent) -> Option<MediaCommand> {
    keys.command_on(KeyScope::Window, e, KeyPlatform::Linux)
}

const CTRL_ALT: Mods = Mods {
    shift: false,
    cmd: true,
    alt: true,
    ctrl: true,
    logo: false,
};

// Strata's arithmetic.

#[test]
fn the_clock_reads_minutes_then_hours() {
    assert_eq!(clock(secs(65)), "1:05");
    assert_eq!(clock(secs(3725)), "1:02:05");
    assert_eq!(clock(Duration::from_millis(999)), "0:00");
}

#[test]
fn seeks_stop_on_the_last_tick_before_the_end() {
    // 200 s at 30 ticks a second: tick 5999, so 199.9667 s.
    let last = last_frame(secs(200));
    assert!(last < secs(200) && secs(200) - last <= Duration::from_micros(33_334));
    assert_eq!(last, Duration::from_micros(5999 * 1_000_000 / 30));
}

#[test]
fn stepped_volumes_land_on_the_grid_so_repeated_steps_reach_zero() {
    let mut v = 0.05_f32;
    for _ in 0..3 {
        v = snapped_volume(v - 0.1);
    }
    assert_eq!(v, 0.0);
    assert_eq!(snapped_volume(0.64), 0.6);
    assert_eq!(snapped_volume(1.3), 1.0);
}

// video.rs and playback.rs: the decode size.

#[test]
fn the_decode_size_is_the_frame_times_the_scale_within_16_and_1280() {
    assert_eq!(decode_request([400.0, 225.0], 2.0), [800, 450]);
    assert_eq!(decode_request([900.0, 600.0], 2.0), [1280, 1200]);
    assert_eq!(decode_request([4.0, 4.0], 1.0), [16, 16]);
}

#[test]
fn decoding_restarts_only_on_growth_of_eight_percent_and_never_on_a_shrink() {
    let decoded = [640, 360];
    assert!(
        !needs_restart(decoded, decoded, [680, 382]),
        "6 % is too little"
    );
    assert!(needs_restart(decoded, decoded, [700, 394]), "9 % restarts");
    assert!(
        !needs_restart(decoded, decoded, [320, 180]),
        "a shrink never restarts"
    );
    assert!(!needs_restart(decoded, [1280, 720], [1280, 720]));
    assert!(!needs_restart(decoded, [1280, 720], [1400, 788]));
    assert!(!needs_restart([0, 0], [0, 0], [1280, 720]));
}

#[test]
fn hand_off_keeps_the_position_only_away_from_either_end() {
    let d = Some(secs(100));
    assert_eq!(hand_off_at(secs(50), d), Some(secs(50)));
    assert_eq!(hand_off_at(Duration::from_millis(500), d), None);
    assert_eq!(hand_off_at(Duration::from_millis(99_500), d), None);
    assert_eq!(hand_off_at(secs(1), d), None, "1 s itself is the margin");
    assert_eq!(hand_off_at(secs(50), None), Some(secs(50)));
}

#[test]
fn captions_prefer_the_tagged_track_then_the_listing() {
    let p = Some(Position {
        index: 3,
        count: 12,
        results: false,
    });
    assert_eq!(
        track_caption(Some(3), Some(12), p, &Labels::default()).as_deref(),
        Some("Track 3 of 12")
    );
    assert_eq!(
        track_caption(Some(3), None, p, &Labels::default()).as_deref(),
        Some("Track 3")
    );
    assert_eq!(
        track_caption(None, Some(9), p, &Labels::default()).as_deref(),
        Some("3 of 12 in folder")
    );
    assert_eq!(track_caption(None, None, None, &Labels::default()), None);
    assert_eq!(stem("01 Low Tide.flac"), "01 Low Tide");
    assert_eq!(stem(".hidden"), ".hidden");
}

// The key map.

#[test]
fn the_default_timeline_keys_are_stratas() {
    let k = MediaKeys::default_map();
    let none = Mods::default();
    let shift = Mods {
        shift: true,
        ..none
    };
    let five = secs(5);
    let thirty = secs(30);
    let cases = [
        (key(Key::Left, none), MediaCommand::Seek(Seek::Back(five))),
        (
            key(Key::Right, none),
            MediaCommand::Seek(Seek::Forward(five)),
        ),
        (
            key(Key::Left, shift),
            MediaCommand::Seek(Seek::Back(thirty)),
        ),
        (
            key(Key::Right, shift),
            MediaCommand::Seek(Seek::Forward(thirty)),
        ),
        (
            key(Key::PageDown, none),
            MediaCommand::Seek(Seek::Back(thirty)),
        ),
        (
            key(Key::PageUp, none),
            MediaCommand::Seek(Seek::Forward(thirty)),
        ),
        (key(Key::Home, none), MediaCommand::Seek(Seek::Start)),
        (text("0", false), MediaCommand::Seek(Seek::Start)),
        // US Shift+0 types ")"; AZERTY types 0 with Shift.
        (text(")", true), MediaCommand::Seek(Seek::Start)),
        (text("0", true), MediaCommand::Seek(Seek::Start)),
        (key(Key::End, none), MediaCommand::Seek(Seek::End)),
        (text("G", true), MediaCommand::Seek(Seek::End)),
        (text("+", true), MediaCommand::VolumeUp),
        (text("+", false), MediaCommand::VolumeUp),
        (text("=", false), MediaCommand::VolumeUp),
        (text("-", false), MediaCommand::VolumeDown),
        (text(" ", false), MediaCommand::PlayPause),
        (key(Key::Up, none), MediaCommand::VolumeUp),
        (key(Key::Down, none), MediaCommand::VolumeDown),
        (key(Key::Enter, none), MediaCommand::HandOff),
    ];
    for (e, want) in cases {
        assert_eq!(focused(&k, &e), Some(want), "{e:?}");
    }
}

#[test]
fn caps_lock_g_without_shift_does_not_seek() {
    // Caps Lock: plain g types "G" with no Shift held.
    let k = MediaKeys::default_map();
    assert_eq!(focused(&k, &text("G", false)), None);
    assert_eq!(focused(&k, &text("g", false)), None);
}

#[test]
fn paging_jump_and_volume_keys_have_no_ctrl_alt_form() {
    let k = MediaKeys::default_map();
    for name in [Key::PageUp, Key::PageDown, Key::Home, Key::End] {
        let e = key(name.clone(), CTRL_ALT);
        assert_eq!(focused(&k, &e), None, "{name:?}");
        assert_eq!(window(&k, &e), None, "{name:?}");
    }
    for t in ["+", "-", "0"] {
        assert_eq!(window(&k, &key(Key::Text(t.into()), CTRL_ALT)), None, "{t}");
    }
}

#[test]
fn the_window_keys_are_ctrl_alt() {
    let k = MediaKeys::default_map();
    let shift_ca = Mods {
        shift: true,
        ..CTRL_ALT
    };
    let cases = [
        (
            key(Key::Text(" ".into()), CTRL_ALT),
            MediaCommand::PlayPause,
        ),
        (
            key(Key::Left, CTRL_ALT),
            MediaCommand::Seek(Seek::Back(secs(5))),
        ),
        (
            key(Key::Right, CTRL_ALT),
            MediaCommand::Seek(Seek::Forward(secs(5))),
        ),
        (key(Key::Up, CTRL_ALT), MediaCommand::VolumeUp),
        (key(Key::Down, CTRL_ALT), MediaCommand::VolumeDown),
        (key(Key::Text("m".into()), CTRL_ALT), MediaCommand::Mute),
        (key(Key::Text("<".into()), shift_ca), MediaCommand::Previous),
        (key(Key::Text(">".into()), shift_ca), MediaCommand::Next),
    ];
    for (e, want) in cases {
        assert_eq!(window(&k, &e), Some(want), "{e:?}");
    }
    assert_eq!(window(&k, &text(">", true)), None, "plain > is 10xer's");
    assert_eq!(focused(&k, &text("m", false)), None, "plain m is 10xer's");
}

#[test]
fn tenxer_adds_plain_mute_and_steps() {
    let k = MediaKeys::tenxer();
    assert_eq!(focused(&k, &text("m", false)), Some(MediaCommand::Mute));
    assert_eq!(focused(&k, &text("<", true)), Some(MediaCommand::Previous));
    assert_eq!(focused(&k, &text(">", true)), Some(MediaCommand::Next));
    assert_eq!(window(&k, &text(">", true)), Some(MediaCommand::Next));
    assert_eq!(
        window(&k, &key(Key::Text(" ".into()), CTRL_ALT)),
        Some(MediaCommand::PlayPause)
    );
}

#[test]
fn an_added_key_seeks_to_the_end_and_removing_plus_leaves_equals() {
    let mut k = MediaKeys::default_map();
    k.bind(
        KeyScope::Focused,
        Chord::new(ChordKey::Function(9)),
        MediaCommand::Seek(Seek::End),
    );
    k.unbind_chord(KeyScope::Focused, Chord::new(ChordKey::Char('+')));
    let none = Mods::default();
    assert_eq!(
        focused(&k, &key(Key::Function(9), none)),
        Some(MediaCommand::Seek(Seek::End))
    );
    assert_eq!(
        focused(&k, &text("G", true)),
        Some(MediaCommand::Seek(Seek::End))
    );
    assert_eq!(focused(&k, &text("=", false)), Some(MediaCommand::VolumeUp));
    assert_eq!(focused(&k, &text("+", false)), None);
}

#[test]
fn tooltips_name_the_first_window_chord() {
    let k = MediaKeys::default_map();
    assert_eq!(
        k.label(KeyScope::Window, MediaCommand::PlayPause)
            .as_deref(),
        Some("Ctrl+Alt+Space")
    );
    assert_eq!(
        k.label(KeyScope::Window, MediaCommand::Mute).as_deref(),
        Some("Ctrl+Alt+M")
    );
    assert_eq!(
        k.label(KeyScope::Window, MediaCommand::Next).as_deref(),
        Some("Ctrl+Alt+>")
    );
}

// Badges.

#[test]
fn badges_follow_stratas_rules() {
    let d = VideoDetails {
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
    let labels: Vec<String> = badges(&d, &Labels::default())
        .into_iter()
        .map(|b| b.label)
        .collect();
    assert_eq!(
        labels,
        [
            "1080p", "HLG", "12-bit", "60 fps", "MPEG-2", "PCM 5.1", "CC"
        ]
    );
    let more = VideoDetails {
        dimensions: Some((7680, 4320)),
        channels: Some(3),
        subtitle_tracks: 2,
        sidecar_captions: 1,
        ..VideoDetails::default()
    };
    let b = badges(&more, &Labels::default());
    assert_eq!(b[0].label, "8K");
    assert_eq!(b[1].kind, BadgeKind::Audio);
    assert_eq!(b[1].label, "3 ch");
    assert_eq!(b[2].label, "CC ×3");
    assert!(badges(&VideoDetails::default(), &Labels::default()).is_empty());
}

// Storyboard.

#[test]
fn the_nearest_loaded_cell_stands_in_earlier_first() {
    let sheet = Sheet {
        cell: [128, 72],
        count: 10,
        duration: secs(100),
    };
    assert_eq!(sheet.cell_at(secs(0)), 0);
    assert_eq!(sheet.cell_at(secs(55)), 5);
    assert_eq!(sheet.cell_at(secs(500)), 9);
    assert_eq!(sheet.cell_time(0), secs(5));
    let mut b = Storyboard::new(sheet);
    assert!(b.nearest(secs(55)).is_none());
    assert!(b.set_cell(3, rune::Pixels::new()));
    assert!(b.set_cell(7, rune::Pixels::new()));
    assert!(!b.set_cell(7, rune::Pixels::new()), "a cell lands once");
    assert!(!b.set_cell(10, rune::Pixels::new()));
    assert_eq!(
        b.nearest(secs(55)).map(|(i, _)| i),
        Some(3),
        "a tie goes earlier"
    );
    assert_eq!(b.nearest(secs(65)).map(|(i, _)| i), Some(7));
    assert_eq!(b.loaded(), 2);
}

// The waveform and the spectrum.

#[test]
fn levels_grow_in_and_land_at_once_with_motion_off() {
    let mut l = Levels::default();
    l.set(8, 0, &[0.5; 8]);
    assert!(l.moving());
    assert!(l.step(1.0 / 60.0, true));
    let first = l.bars(8)[0];
    assert!(first > 0.0 && first < 1.0, "{first}");
    let mut steps = 1;
    while l.moving() {
        l.step(1.0 / 60.0, true);
        steps += 1;
    }
    assert!(
        (30..90).contains(&steps),
        "settles in about a second: {steps} frames"
    );
    let mut instant = Levels::default();
    instant.set(8, 0, &[0.5; 8]);
    instant.step(1.0 / 60.0, false);
    assert!(!instant.moving());
}

#[test]
fn each_bar_takes_the_loudest_of_its_buckets() {
    let mut l = Levels::default();
    l.set(4, 0, &[0.1, 0.4, 0.2, 0.0]);
    l.step(0.0, false);
    assert_eq!(l.bars(2), vec![1.0, 0.5]);
    assert_eq!(l.bars(4)[3], 0.0);
}

#[test]
fn the_spectrum_holds_12_to_96_bars() {
    assert_eq!(bar_count(10.0, 5.0, 2.0), 12);
    assert_eq!(bar_count(348.0, 5.0, 2.0), 50);
    assert_eq!(bar_count(2000.0, 5.0, 2.0), 96);
}

// The audio layout.

#[test]
fn a_short_stacked_pane_drops_the_spectrum_then_the_art() {
    let (fixed, gap) = (200.0, 16.0);
    let tall = plan(400.0, 700.0, fixed, gap, false);
    assert!(tall.art.is_some() && tall.spectrum.is_some());
    let short = plan(400.0, 360.0, fixed, gap, false);
    assert!(short.art.is_some() && short.spectrum.is_none(), "{short:?}");
    let tiny = plan(300.0, 200.0 + ART_MIN, fixed, gap, false);
    assert!(tiny.art.is_none() && tiny.spectrum.is_none(), "{tiny:?}");
}

// The fake clock.

#[test]
fn the_fake_clock_plays_seeks_and_ends() {
    let mut c = FakeClock::new(Some(secs(10))).latency(0.0, 0.2);
    c.advance(1.0);
    c.apply(&MediaIntent::Play);
    c.advance(3.0);
    assert_eq!(c.position(), secs(2));
    c.apply(&MediaIntent::Seek(secs(8)));
    assert_eq!(c.state(), PlaybackState::Seeking);
    assert_eq!(c.position(), secs(8), "a seek reports its target");
    assert_eq!(c.next_due(), Some(3.2));
    c.advance(3.2);
    assert_eq!(c.state(), PlaybackState::Playing, "and resumes");
    c.advance(6.0);
    assert_eq!(c.state(), PlaybackState::Ended);
    assert_eq!(c.position(), secs(10));
    c.apply(&MediaIntent::Play);
    assert_eq!(c.position(), Duration::ZERO, "play at the end starts over");
    let mut unknown = FakeClock::new(None);
    unknown.apply(&MediaIntent::Seek(secs(3)));
    assert_eq!(unknown.position(), Duration::ZERO, "no duration, no seek");
}

// The state's commands.

fn playing(kind: MediaKind) -> (MediaState, FakeClock) {
    let mut st = MediaState::new(Clip {
        kind,
        name: "clip.mp4".into(),
        position: None,
        has_previous: false,
        has_next: true,
    });
    st.set_volume(0.3, false);
    let mut c = FakeClock::new(Some(secs(100)));
    c.set_position(secs(40));
    c.play_now();
    sync(&mut st, &c);
    (st, c)
}

/// Reads the clock as a tick would, without a `Tx`.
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

#[test]
fn volume_keys_step_the_grid_and_mute_at_zero_and_unmute_upward() {
    let (mut st, _) = playing(MediaKind::Audio);
    for _ in 0..3 {
        st.command(MediaCommand::VolumeDown);
    }
    assert!(st.muted());
    assert!(
        (st.volume() - 0.1).abs() < 1e-6,
        "keeps the volume to restore"
    );
    st.command(MediaCommand::VolumeUp);
    assert!(!st.muted());
    assert!((st.volume() - 0.1).abs() < 1e-6);
    let intents = st.drain_intents();
    assert_eq!(intents.len(), 4);
    assert!(
        matches!(intents[2], MediaIntent::SetVolume { muted: true, volume } if (volume - 0.1).abs() < 1e-6)
    );
    st.set_volume(0.7, true);
    st.command(MediaCommand::VolumeUp);
    assert!(
        (st.volume() - 0.1).abs() < 1e-6,
        "a muted volume steps from 0"
    );
}

#[test]
fn seeks_clamp_to_the_start_and_the_last_frame() {
    let (mut st, _) = playing(MediaKind::Video);
    st.command(MediaCommand::Seek(Seek::Back(secs(60))));
    st.command(MediaCommand::Seek(Seek::Forward(secs(600))));
    st.command(MediaCommand::Seek(Seek::End));
    assert_eq!(
        st.drain_intents(),
        vec![
            MediaIntent::Seek(Duration::ZERO),
            MediaIntent::Seek(last_frame(secs(100))),
            MediaIntent::Seek(last_frame(secs(100))),
        ]
    );
}

#[test]
fn a_clip_without_a_duration_takes_no_seek_nor_drag() {
    let mut st = MediaState::default();
    st.command(MediaCommand::Seek(Seek::Forward(secs(5))));
    assert!(!st.drag_at(Some(10.0), false));
    assert!(st.drain_intents().is_empty());
}

#[test]
fn hand_off_pauses_a_playing_video_then_asks_for_the_player() {
    let (mut st, _) = playing(MediaKind::Video);
    assert!(st.command(MediaCommand::HandOff));
    assert_eq!(
        st.drain_intents(),
        vec![
            MediaIntent::Pause,
            MediaIntent::HandOff { at: Some(secs(40)) }
        ]
    );
    let (mut audio, _) = playing(MediaKind::Audio);
    assert!(
        !audio.command(MediaCommand::HandOff),
        "Return goes on over audio"
    );
    assert!(audio.drain_intents().is_empty());
}

#[test]
fn steps_follow_the_listings_previous_and_next() {
    let (mut st, _) = playing(MediaKind::Audio);
    st.command(MediaCommand::Previous);
    st.command(MediaCommand::Next);
    assert_eq!(st.drain_intents(), vec![MediaIntent::Step(1)]);
}

#[test]
fn the_wheel_seeks_a_step_a_notch_and_ignores_jumps_under_a_tick() {
    let (mut st, _) = playing(MediaKind::Plain);
    assert!(st.wheel(40.0, false));
    assert_eq!(st.drain_intents(), vec![MediaIntent::Seek(secs(45))]);
    assert!(!st.wheel(0.1, true), "0.0125 s is under a tick");
    assert!(st.drain_intents().is_empty());
    // The small move carries over into the next: a step back less the 0.0025 kept.
    assert!(st.wheel(-40.0, true));
    match st.drain_intents()[..] {
        [MediaIntent::Seek(t)] => {
            assert!((t.as_secs_f64() - 40.0125).abs() < 1e-3, "{t:?}")
        }
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn an_error_turns_play_off() {
    let (mut st, _) = playing(MediaKind::Video);
    st.set_error(Some(MediaError {
        title: "No".into(),
        detail: "No.".into(),
    }));
    st.toggle();
    assert!(st.drain_intents().is_empty());
}

// A host with no `on_intent`, polling in the documented order: advance, tick, drain.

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
        let mut player = MediaPlayer::new(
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
                    let key_name = key.key().to_owned();
                    el.key(key.key()).drag_out(move |h: &Host| {
                        let payload = source.payload(h)?;
                        log.borrow_mut()
                            .push((key_name.clone(), payload.uris.clone()));
                        Some(DragItem::new().text(payload.uris.join("\n")))
                    })
                },
            );
            let source = DragSource::new(|h: &Host| {
                let uri = h.drag_uri.clone()?;
                Some(DragPayload::new(vec![EntryId::new(1)], vec![uri]))
            });
            player = player.drag_source(dnd, source);
        }
        player.build(&h.look, cx)
    }

    fn poll(h: &mut Host, t: f64, tx: &mut Tx) -> bool {
        h.clock.advance(t);
        let changed = h.media.tick(&h.clock, t, tx);
        for i in h.media.drain_intents() {
            match i {
                MediaIntent::HandOff { at } => h.handed_off.push(at),
                MediaIntent::DecodeSize(size) => h.decode_sizes.push(size),
                _ => {}
            }
            h.clock.apply(&i);
        }
        changed
    }

    pub(super) const DT: f64 = 1.0 / 60.0;

    /// A paused 100 s plain clip at 40 s, laid out.
    pub(super) fn mount() -> Runtime<Host> {
        let mut media = MediaState::new(Clip {
            kind: MediaKind::Plain,
            name: "waves.gif".into(),
            position: None,
            has_previous: false,
            has_next: false,
        });
        media.set_volume(0.6, false);
        let mut clock = FakeClock::new(Some(Duration::from_secs(100)));
        clock.set_position(Duration::from_secs(40));
        let host = Host {
            media,
            clock,
            look: Look::fallback(false),
            drag_uri: None,
            started_drags: Rc::new(RefCell::new(Vec::new())),
            handed_off: Vec::new(),
            decode_sizes: Vec::new(),
        };
        let mut rt = Runtime::new(host, view, (640.0, 480.0), Env::new(false, 1.0));
        rt.set_system_reduced_motion(false);
        rt.poll = Some(poll);
        for _ in 0..10 {
            rt.frame(DT);
        }
        rt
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
        for _ in 0..6 {
            rt.frame(DT);
        }
    }

    pub(super) fn click_at(rt: &mut Runtime<Host>, at: (f32, f32)) {
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.frame(DT);
        rt.pointer_up(at.0, at.1);
        for _ in 0..6 {
            rt.frame(DT);
        }
    }

    pub(super) fn rect(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect
    }
}

#[test]
fn a_seek_never_shows_the_old_position_while_the_host_drains_after_the_tick() {
    let mut rt = host::mount();
    let r = host::rect(&rt, "media-timeline");
    let (x, y) = (r[0] + r[2] * 0.75, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(host::DT);
    rt.pointer_up(x, y);
    for frame in 0..6 {
        rt.frame(host::DT);
        let p = rt.state.media.position();
        assert!(p >= secs(74), "frame {frame} after the click shows {p:?}");
    }
    assert_eq!(rt.state.clock.position(), secs(75));
}

#[test]
fn a_timeline_click_without_a_callback_asks_for_a_wake() {
    let mut rt = host::mount();
    for _ in 0..30 {
        rt.frame(host::DT);
    }
    assert_eq!(rt.wake_deadline(), None, "at rest");
    let r = host::rect(&rt, "media-timeline");
    let (x, y) = (r[0] + r[2] * 0.25, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(host::DT);
    rt.pointer_up(x, y);
    rt.frame(host::DT);
    assert!(
        rt.wake_deadline().is_some(),
        "the release asks for the poll"
    );
}

#[test]
fn the_volume_range_value_is_a_clean_decimal() {
    let rt = host::mount();
    let tree = rt.accessibility_tree();
    let value = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("media-volume"))
        .and_then(|(_, n)| n.numeric_value());
    assert_eq!(value, Some(0.6));
}

/// Review 1, nit: a cancelled volume drag puts the volume back.
#[test]
fn a_cancelled_volume_drag_restores_the_volume() {
    let mut rt = host::mount();
    let r = host::rect(&rt, "media-volume");
    let y = r[1] + r[3] / 2.0;
    rt.pointer_move(r[0] + r[2] * 0.5, y);
    rt.pointer_down(r[0] + r[2] * 0.5, y);
    rt.frame(host::DT);
    for i in 1..=5 {
        rt.pointer_move(r[0] + r[2] * (0.5 - 0.08 * i as f32), y);
        rt.frame(host::DT);
    }
    assert!(rt.state.media.volume() < 0.2, "{}", rt.state.media.volume());
    rt.window_focus(false);
    rt.frame(host::DT);
    rt.frame(host::DT);
    assert!(!rt.state.media.muted());
    assert!(
        (rt.state.media.volume() - 0.6).abs() < 1e-6,
        "{}",
        rt.state.media.volume()
    );
}

#[test]
fn badge_and_caption_words_come_from_the_labels() {
    let fr = Labels {
        fps: "{rate} i/s".into(),
        mono: "Mono FR".into(),
        stereo: "Stéréo".into(),
        channels: "{channels} canaux".into(),
        captions: "ST".into(),
        captions_many: "ST ×{count}".into(),
        track_of: "Piste {track} / {total}".into(),
        track: "Piste {track}".into(),
        ..Labels::default()
    };
    let d = VideoDetails {
        frame_rate: Some(25.0),
        audio_codec: Some("aac".into()),
        channels: Some(2),
        subtitle_tracks: 2,
        ..VideoDetails::default()
    };
    let words: Vec<String> = badges(&d, &fr).into_iter().map(|b| b.label).collect();
    assert_eq!(words, ["25 i/s", "AAC Stéréo", "ST ×2"]);
    let one = VideoDetails {
        channels: Some(3),
        subtitle_tracks: 1,
        ..VideoDetails::default()
    };
    let words: Vec<String> = badges(&one, &fr).into_iter().map(|b| b.label).collect();
    assert_eq!(words, ["3 canaux", "ST"]);
    assert_eq!(
        track_caption(Some(3), Some(12), None, &fr).as_deref(),
        Some("Piste 3 / 12")
    );
    assert_eq!(
        track_caption(Some(3), None, None, &fr).as_deref(),
        Some("Piste 3")
    );
}

#[test]
fn peeking_vinyl_slides_out_while_playing_tucks_when_paused_and_snaps_without_motion() {
    use super::audio::{DISC_SLID_OUT, DISC_TUCKED};

    let mut st = MediaState::new(Clip {
        kind: MediaKind::Audio,
        name: "track.mp3".into(),
        ..Clip::default()
    });
    st.set_art(Some(Art {
        id: 42,
        pixels: rune::Pixels::new(),
        size: [200, 200],
    }));
    let mut clock = FakeClock::new(Some(secs(120)));
    let mut rt = rune::Runtime::new(
        (),
        |_: &(), _| rune::el(),
        (10.0, 10.0),
        rune::Env::new(false, 1.0),
    );
    let mut t = 0.0;
    let mut step = |st: &mut MediaState, clock: &FakeClock, dt: f64| {
        t += dt;
        rt.update(|_, tx| {
            st.tick(clock, t, tx);
        });
    };

    // Paused with album art starts tucked.
    step(&mut st, &clock, 1.0 / 60.0);
    assert!((st.disc_offset() - DISC_TUCKED).abs() < 1e-6);

    // Playing slides smoothly toward DISC_SLID_OUT and settles there.
    clock.play_now();
    step(&mut st, &clock, 1.0 / 60.0);
    let after_one = st.disc_offset();
    assert!(
        after_one > DISC_TUCKED && after_one < DISC_SLID_OUT,
        "after one frame: {after_one}"
    );
    for _ in 0..90 {
        step(&mut st, &clock, 1.0 / 60.0);
    }
    assert!(
        (st.disc_offset() - DISC_SLID_OUT).abs() < 1e-6,
        "settled slid out: {}",
        st.disc_offset()
    );

    // Pausing tucks back faster toward DISC_TUCKED and settles there.
    clock.apply(&MediaIntent::Pause);
    step(&mut st, &clock, 1.0 / 60.0);
    let tuck_one = st.disc_offset();
    assert!(
        tuck_one < DISC_SLID_OUT && tuck_one > DISC_TUCKED,
        "tucking after one frame: {tuck_one}"
    );
    assert!(
        (DISC_SLID_OUT - tuck_one) > (after_one - DISC_TUCKED),
        "tucking is faster than sliding out"
    );
    for _ in 0..60 {
        step(&mut st, &clock, 1.0 / 60.0);
    }
    assert!(
        (st.disc_offset() - DISC_TUCKED).abs() < 1e-6,
        "settled tucked: {}",
        st.disc_offset()
    );

    // Reduced motion snaps immediately on play and pause.
    st.motion.set(false);
    clock.play_now();
    step(&mut st, &clock, 1.0 / 60.0);
    assert_eq!(st.disc_offset(), DISC_SLID_OUT);
    clock.apply(&MediaIntent::Pause);
    step(&mut st, &clock, 1.0 / 60.0);
    assert_eq!(st.disc_offset(), DISC_TUCKED);
}

#[test]
fn narrow_audio_pane_drops_art_without_panicking() {
    let narrow = plan(100.0, 600.0, 200.0, 16.0, false);
    assert!(narrow.art.is_none());
    assert!(narrow.spectrum.is_some());
}

#[test]
fn video_ambient_glow_lights_on_frames_respects_switches_and_clears_on_reset() {
    let mut rt = host::mount();
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "clip.mp4".into(),
        ..Clip::default()
    });
    rt.invalidate();
    rt.frame(host::DT);
    assert!(!rt.state.media.ambient().is_lit());
    assert!(!rt.state.media.ambient_shown());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("media-ambient")),
        "unlit before first video frame"
    );

    let red_frame: Vec<u8> = [220u8, 40, 20, 255].repeat(16 * 16);
    assert!(rt.state.media.feed_ambient(&red_frame, [16, 16], 1.0));
    rt.state.media.set_frame(Some([16, 16]));
    for _ in 0..20 {
        rt.frame(host::DT);
    }
    assert!(rt.state.media.ambient().is_lit());
    assert!(rt.state.media.ambient_shown());
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("media-ambient")),
        "ambient element mounts behind video frame once lit"
    );
    assert!(
        !rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.author_id() == Some("media-ambient")),
        "ambient element is hidden from accessibility"
    );
    assert_eq!(
        rt.wake_deadline(),
        None,
        "paused video stops waking once stand-in fade settles"
    );

    // Turning off element glow or animations hides the ambient element immediately.
    rt.state.look.glow.on = false;
    rt.invalidate();
    rt.frame(host::DT);
    assert!(!rt.state.media.ambient_shown());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("media-ambient")),
        "element glow off hides the ambient halo"
    );

    rt.state.look.glow.on = true;
    rt.state.look.animations = false;
    rt.invalidate();
    rt.frame(host::DT);
    assert!(!rt.state.media.ambient_shown());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("media-ambient")),
        "reduced motion hides the ambient halo"
    );

    rt.state.look.animations = true;
    rt.invalidate();
    rt.frame(host::DT);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("media-ambient")),
        "re-enabling motion restores the halo for the paused frame"
    );

    // An error clears the ambient glow.
    rt.state.media.set_error(Some(MediaError {
        title: "Err".into(),
        detail: "Broken".into(),
    }));
    rt.invalidate();
    rt.frame(host::DT);
    assert!(!rt.state.media.ambient().is_lit());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("media-ambient"))
    );

    // Audio, Plain, and Animation clips never light the video ambient glow.
    for kind in [MediaKind::Audio, MediaKind::Plain, MediaKind::Animation] {
        rt.state.media.set_clip(Clip {
            kind,
            name: "other".into(),
            ..Clip::default()
        });
        assert!(!rt.state.media.feed_ambient(&red_frame, [16, 16], 2.0));
        rt.state.media.set_frame(Some([16, 16]));
        rt.invalidate();
        rt.frame(host::DT);
        assert!(
            !rt.state.media.ambient().is_lit(),
            "{kind:?} must not light ambient glow"
        );
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("media-ambient")),
            "{kind:?} must not mount ambient halo"
        );
    }
}

#[test]
fn animation_and_video_clips_cap_fit_at_2x_and_scale_down_when_oversized() {
    use crate::viewers::{layout::MAX_UPSCALE, viewport::Mode};

    let expected = Mode::FitMax(MAX_UPSCALE);
    for (kind, name) in [
        (MediaKind::Animation, "sticker.gif"),
        (MediaKind::Video, "clip.mp4"),
        (MediaKind::Plain, "anim.webp"),
    ] {
        let state = MediaState::new(Clip {
            kind,
            name: name.into(),
            ..Clip::default()
        });
        assert_eq!(state.viewport.default_mode(), expected, "{kind:?}");
        assert_eq!(state.viewport.mode(), expected, "{kind:?}");
    }

    let mut rt = host::mount();
    rt.set_viewport((1000.0, 1000.0), 1.0);
    rt.frame(host::DT);

    for (kind, name) in [
        (MediaKind::Animation, "sticker.gif"),
        (MediaKind::Plain, "anim.webp"),
        (MediaKind::Video, "clip.mp4"),
    ] {
        // Small 200x200 media inside a 1000x1000 viewport caps at 2x (400x400), including its frame container.
        rt.state.media.set_clip(Clip {
            kind,
            name: name.into(),
            ..Clip::default()
        });
        rt.state.media.set_frame(Some([200, 200]));
        rt.invalidate();
        rt.frame(host::DT);
        rt.frame(host::DT);
        assert_eq!(rt.state.media.viewport.default_mode(), expected, "{name}");
        assert_eq!(rt.state.media.viewport.mode(), expected, "{name}");
        let small_level = rt
            .state
            .media
            .viewport
            .level()
            .expect("laid-out small media level");
        let small_drawn = rt
            .state
            .media
            .viewport
            .drawn()
            .expect("laid-out small media drawn size");
        let frame_rect = host::rect(&rt, "media-frame");
        assert!(
            (small_level - MAX_UPSCALE).abs() < 1e-4,
            "{name}: small 200x200 clip caps at 2x, got {small_level}"
        );
        assert!(
            (small_drawn[0] - 400.0).abs() < 0.1 && (small_drawn[1] - 400.0).abs() < 0.1,
            "{name}: small 200x200 clip draws at 400x400, got {small_drawn:?}"
        );
        assert!(
            (frame_rect[2] - 400.0).abs() < 0.5 && (frame_rect[3] - 400.0).abs() < 0.5,
            "{name}: media-frame caps at 400x400 to hug video, got {frame_rect:?}"
        );

        // Oversized 2000x2000 media scales down below 100% to fit the viewport.
        rt.state.media.set_frame(Some([2000, 2000]));
        rt.invalidate();
        rt.frame(host::DT);
        rt.frame(host::DT);
        let large_level = rt
            .state
            .media
            .viewport
            .level()
            .expect("oversized media level");
        let large_drawn = rt
            .state
            .media
            .viewport
            .drawn()
            .expect("oversized media drawn size");
        let frame = rt.state.media.viewport.frame().expect("frame size");
        assert!(
            large_level < 1.0,
            "{name}: oversized 2000x2000 clip scales down below 100%, got {large_level}"
        );
        assert!(
            large_drawn[0] <= frame[0] + 0.1 && large_drawn[1] <= frame[1] + 0.1,
            "{name}: oversized clip fits viewport {frame:?}, got {large_drawn:?}"
        );
    }

    // Lit ambient glow hugs the capped 400x400 video frame instead of the uncapped pane.
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "tiny.mp4".into(),
        ..Clip::default()
    });
    let lit_frame: Vec<u8> = [220u8, 60, 30, 255].repeat(16 * 16);
    assert!(rt.state.media.feed_ambient(&lit_frame, [16, 16], 1.0));
    rt.state.media.set_frame(Some([200, 200]));
    rt.invalidate();
    for _ in 0..15 {
        rt.frame(host::DT);
    }
    let frame_rect = host::rect(&rt, "media-frame");
    let ambient_rect = host::rect(&rt, "media-ambient");
    let expected_ambient = 400.0 + 2.0 * super::ambient::OUTSET;
    assert!(
        (frame_rect[2] - 400.0).abs() < 0.5 && (frame_rect[3] - 400.0).abs() < 0.5,
        "small video frame caps at 400x400, got {frame_rect:?}"
    );
    assert!(
        (ambient_rect[2] - expected_ambient).abs() < 0.5
            && (ambient_rect[3] - expected_ambient).abs() < 0.5,
        "ambient glow hugs capped 400x400 video ({expected_ambient}x{expected_ambient}), got {ambient_rect:?}"
    );

    // Widening a narrow pane on a downscaled HD video still requests the full uncapped decode slot.
    rt.set_viewport((360.0, 600.0), 1.0);
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "hd.mp4".into(),
        ..Clip::default()
    });
    rt.invalidate();
    rt.frame(host::DT);
    rt.frame(host::DT);
    let initial_decode = rt
        .state
        .media
        .decode_size()
        .expect("initial narrow decode size");
    rt.state.media.set_frame(Some(initial_decode));
    rt.invalidate();
    rt.frame(host::DT);
    rt.state.decode_sizes.clear();

    // Widen past 2x the narrow decoded width: frame caps at 2x temporarily while check_decode asks for full slot.
    rt.set_viewport((1000.0, 1000.0), 1.0);
    for _ in 0..4 {
        rt.frame(host::DT);
    }
    let capped_frame = host::rect(&rt, "media-frame");
    assert!(
        (capped_frame[2] - initial_decode[0] as f32 * MAX_UPSCALE).abs() < 1.0,
        "stale frame stays capped at 2x ({}) while restart decodes, got {capped_frame:?}",
        initial_decode[0] as f32 * MAX_UPSCALE
    );
    let requested = *rt
        .state
        .decode_sizes
        .last()
        .expect("widening triggers a DecodeSize restart");
    assert_eq!(
        rt.state.decode_sizes.len(),
        1,
        "widening emits a single DecodeSize restart: {:?}",
        rt.state.decode_sizes
    );
    assert!(
        requested[0] > initial_decode[0] * 2,
        "decode request {requested:?} must reach the full uncapped slot (> 2x {initial_decode:?})"
    );

    // Once the restarted frame arrives at the full slot size, media-frame expands to fill it.
    rt.state.media.set_frame(Some(requested));
    rt.invalidate();
    rt.frame(host::DT);
    rt.frame(host::DT);
    let expanded_frame = host::rect(&rt, "media-frame");
    assert!(
        (expanded_frame[2] - requested[0] as f32).abs() < 1.5,
        "expanded media-frame matches restarted decode width {}, got {expanded_frame:?}",
        requested[0]
    );

    // Promoting an audio clip with video switches its viewport to FitMax(2.0).
    let mut audio = MediaState::new(Clip {
        kind: MediaKind::Audio,
        name: "container.webm".into(),
        ..Clip::default()
    });
    audio.promote_to_video();
    assert_eq!(audio.viewport.default_mode(), expected);
    assert_eq!(audio.viewport.mode(), expected);
}

#[test]
fn video_chapters_sort_mount_ticks_after_zero_and_omit_empty_bubble_titles() {
    let mut rt = host::mount();
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "clip.mp4".into(),
        ..Clip::default()
    });
    rt.state.media.set_frame(Some([640, 360]));
    rt.invalidate();
    for _ in 0..10 {
        rt.frame(host::DT);
    }
    let has_ticks = |rt: &rune::Runtime<host::Host>| {
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("media-chapters"))
    };
    let bubble_text = |rt: &rune::Runtime<host::Host>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("media-bubble-time"))
            .and_then(|e| e.text)
    };

    assert!(!has_ticks(&rt), "no chapter ticks before chapters arrive");

    // A chapter at 0s titles the start segment without drawing a tick at the left edge.
    rt.state.media.set_chapters(vec![Chapter {
        start: Duration::ZERO,
        title: "Opening".into(),
    }]);
    rt.frame(host::DT);
    assert!(
        !has_ticks(&rt),
        "a chapter starting at zero draws no timeline tick"
    );

    // Out-of-order chapters with an untitled middle segment sort and mount ticks.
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
    assert!(
        rt.state.media.stale(),
        "set_chapters marks state stale for rebuild"
    );
    rt.frame(host::DT);
    assert!(has_ticks(&rt), "chapters after 0s mount timeline ticks");

    let timeline = host::rect(&rt, "media-timeline");
    let y = timeline[1] + timeline[3] / 2.0;

    // Hover in Opening (10s).
    rt.pointer_move(timeline[0] + timeline[2] * 0.10, y);
    rt.frame(host::DT);
    assert_eq!(bubble_text(&rt).as_deref(), Some("0:10 · Opening"));

    // Hover in the untitled middle chapter (50s): plain timestamp, no trailing separator.
    rt.pointer_move(timeline[0] + timeline[2] * 0.50, y);
    rt.frame(host::DT);
    assert_eq!(bubble_text(&rt).as_deref(), Some("0:50"));

    // Hover in Finale (80s).
    rt.pointer_move(timeline[0] + timeline[2] * 0.80, y);
    rt.frame(host::DT);
    assert_eq!(bubble_text(&rt).as_deref(), Some("1:20 · Finale"));

    // Switching clips clears chapters and removes the ticks element.
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "next.mp4".into(),
        ..Clip::default()
    });
    assert!(
        rt.state.media.stale(),
        "set_clip marks state stale when clearing chapters"
    );
    rt.invalidate();
    rt.frame(host::DT);
    assert!(rt.state.media.chapters().is_empty());
    assert!(!has_ticks(&rt));
}

#[test]
fn promote_to_video_switches_audio_view_clears_audio_state_and_requests_storyboard() {
    let mut rt = host::mount();
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Audio,
        name: "theora.ogg".into(),
        ..Clip::default()
    });
    rt.state.media.set_tags(AudioTags {
        title: Some("Track".into()),
        artist: Some("Artist".into()),
        ..AudioTags::default()
    });
    rt.state.media.set_art(Some(Art {
        id: 7,
        pixels: rune::Pixels::new(),
        size: [64, 64],
    }));
    rt.state.media.set_details(Details::Failed);
    rt.state.clock.play_now();
    rt.invalidate();
    for _ in 0..20 {
        rt.frame(host::DT);
    }

    let has_key = |rt: &rune::Runtime<host::Host>, key: &str| {
        rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
    };
    assert!(has_key(&rt, "media-art-7"), "audio artwork mounts first");
    assert!(!has_key(&rt, "media-frame"), "video frame not mounted yet");

    rt.state.media.promote_to_video();
    assert_eq!(rt.state.media.clip().kind, MediaKind::Video);
    assert!(rt.state.media.art().is_none());
    assert_eq!(rt.state.media.tags(), &AudioTags::default());
    assert_eq!(rt.state.media.disc_offset(), audio::DISC_TUCKED);
    assert!(matches!(rt.state.media.details(), Details::Loading));
    assert!(
        rt.state.media.stale(),
        "promotion marks the view stale so the player rebuilds into the video layout"
    );
    assert!(
        rt.state.media.playing(),
        "promotion preserves live playback state"
    );

    // Do not call `rt.invalidate()`: `tick()` must detect `stale()` from the kind change.
    for _ in 0..20 {
        rt.frame(host::DT);
    }
    assert!(
        has_key(&rt, "media-frame"),
        "promoted player mounts video frame"
    );
    assert!(!has_key(&rt, "media-art-7"));
    assert!(!has_key(&rt, "media-spectrum"));

    // First video frame after promotion requests a storyboard.
    let (mut promoted, clock) = playing(MediaKind::Audio);
    promoted.promote_to_video();
    promoted.drain_intents();
    promoted.set_frame(Some([64, 48]));
    sync(&mut promoted, &clock);
    assert!(
        promoted
            .drain_intents()
            .contains(&MediaIntent::StoryboardWanted),
        "first video frame after promotion requests storyboard"
    );

    // Non-audio kinds ignore promote_to_video.
    let mut anim = MediaState::new(Clip {
        kind: MediaKind::Animation,
        name: "loop.gif".into(),
        ..Clip::default()
    });
    anim.promote_to_video();
    assert_eq!(anim.clip().kind, MediaKind::Animation);
}

#[test]
fn video_frame_drag_source_starts_drag_while_preserving_clicks_handoff_and_controls() {
    let mut rt = host::mount();
    rt.state.drag_uri = Some("file:///tmp/clip.mp4".into());
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "clip.mp4".into(),
        ..Clip::default()
    });
    rt.state.media.set_frame(Some([640, 360]));
    rt.invalidate();
    for _ in 0..10 {
        rt.frame(host::DT);
    }

    let frame = host::rect(&rt, "media-frame");
    let center = (frame[0] + frame[2] / 2.0, frame[1] + frame[3] / 2.0);

    // Dragging past threshold initiates a file drag from `media-frame` without toggling playback.
    assert!(!rt.state.media.playing());
    host::drag_across(&mut rt, center, (40.0, 0.0));
    assert_eq!(
        *rt.state.started_drags.borrow(),
        vec![("media-frame".into(), vec!["file:///tmp/clip.mp4".into()])],
        "dragging past threshold starts file drag on video frame"
    );
    assert!(
        !rt.state.media.playing(),
        "dragging video frame must not toggle playback"
    );

    // Single click toggles play/pause without starting a drag; Enter on the focused frame hands off.
    host::click_at(&mut rt, center);
    assert!(rt.state.media.playing(), "single click starts playback");
    assert_eq!(rt.state.started_drags.borrow().len(), 1);
    rt.key(key(Key::Enter, Mods::default()));
    for _ in 0..6 {
        rt.frame(host::DT);
    }
    assert!(!rt.state.media.playing(), "Enter handoff pauses playback");
    assert_eq!(rt.state.handed_off.len(), 1, "Enter triggers HandOff");

    // Double-click within slop toggles twice without falsely starting a drag.
    host::click_at(&mut rt, center);
    host::click_at(&mut rt, center);
    assert!(!rt.state.media.playing());
    assert_eq!(rt.state.started_drags.borrow().len(), 1);

    // Timeline scrubbing and volume dragging remain unaffected and never start a file drag.
    let timeline = host::rect(&rt, "media-timeline");
    let tl_start = (
        timeline[0] + timeline[2] * 0.2,
        timeline[1] + timeline[3] / 2.0,
    );
    host::drag_across(&mut rt, tl_start, (timeline[2] * 0.5, 0.0));
    assert!(
        rt.state.clock.position() >= secs(65),
        "timeline drag seeks cleanly: {:?}",
        rt.state.clock.position()
    );
    let volume = host::rect(&rt, "media-volume");
    let vol_start = (volume[0] + volume[2] * 0.6, volume[1] + volume[3] / 2.0);
    host::drag_across(&mut rt, vol_start, (-volume[2] * 0.4, 0.0));
    assert!(
        rt.state.media.volume() < 0.4,
        "volume drag adjusts volume cleanly: {}",
        rt.state.media.volume()
    );
    assert_eq!(
        rt.state.started_drags.borrow().len(),
        1,
        "timeline and volume controls must never start file drags"
    );
}

#[test]
fn animation_frame_drags_out_and_audio_surface_does_not() {
    let mut rt = host::mount();
    rt.state.drag_uri = Some("file:///tmp/anim.gif".into());
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Animation,
        name: "anim.gif".into(),
        ..Clip::default()
    });
    rt.state.media.set_frame(Some([200, 150]));
    rt.invalidate();
    for _ in 0..10 {
        rt.frame(host::DT);
    }

    let frame = host::rect(&rt, "media-frame");
    let center = (frame[0] + frame[2] / 2.0, frame[1] + frame[3] / 2.0);
    host::drag_across(&mut rt, center, (40.0, 0.0));
    assert_eq!(
        *rt.state.started_drags.borrow(),
        vec![("media-frame".into(), vec!["file:///tmp/anim.gif".into()])],
        "dragging animation frame initiates file drag"
    );
    assert!(
        !rt.state.media.playing(),
        "dragging animation frame must not toggle playback"
    );

    host::click_at(&mut rt, center);
    assert!(
        rt.state.media.playing(),
        "clicking animation frame toggles playback"
    );
    assert_eq!(rt.state.started_drags.borrow().len(), 1);

    // Audio view does not attach the media frame drag source.
    rt.state.drag_uri = Some("file:///tmp/song.mp3".into());
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Audio,
        name: "song.mp3".into(),
        ..Clip::default()
    });
    rt.state.media.set_art(Some(Art {
        id: 1,
        pixels: rune::Pixels::new(),
        size: [128, 128],
    }));
    rt.invalidate();
    for _ in 0..10 {
        rt.frame(host::DT);
    }
    let art = host::rect(&rt, "media-art-1");
    host::drag_across(
        &mut rt,
        (art[0] + art[2] / 2.0, art[1] + art[3] / 2.0),
        (40.0, 0.0),
    );
    assert_eq!(
        rt.state.started_drags.borrow().len(),
        1,
        "dragging audio view must not initiate a file drag"
    );
}

#[test]
fn stand_in_poster_clears_when_first_frame_settles_or_decode_fails() {
    let mut rt = host::mount();
    rt.state.look.animations = true;
    let poster = rune::Pixels::new();
    poster.set(32, 18, vec![90; 32 * 18 * 4]);
    rt.state
        .media
        .set_poster(Some(poster.clone()), Some(32.0 / 18.0));
    rt.invalidate();
    rt.frame(host::DT);

    assert!(rt.state.media.stand_in_shown());
    assert_eq!(
        rt.state.media.poster().map(rune::Pixels::signature),
        Some(poster.signature())
    );
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.key.as_deref() == Some("media-stand-in")),
        "stand-in element is mounted before first frame"
    );

    // First decoded frame begins the 150 ms fade; poster stays intact during the fade.
    rt.state.media.set_frame(Some([64, 36]));
    rt.frame(host::DT);
    assert!(
        rt.state.media.stand_in_shown(),
        "motion keeps stand-in mounted while fading"
    );
    assert!(
        rt.state.media.poster().is_some(),
        "poster remains mounted during fade-out"
    );

    // Advancing past STAND_IN_FADE retires the stand-in and clears the poster.
    for _ in 0..15 {
        rt.frame(host::DT);
    }
    assert!(!rt.state.media.stand_in_shown());
    assert!(
        rt.state.media.poster().is_none(),
        "poster is cleared once stand-in finishes fading"
    );
    assert!(
        !rt.elements()
            .iter()
            .any(|el| el.key.as_deref() == Some("media-stand-in")),
        "stand-in unmounts once fade settles"
    );

    // Under reduced motion, first frame clears the poster immediately without fading.
    rt.state.look.animations = false;
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "reduced.mp4".into(),
        ..Clip::default()
    });
    rt.state
        .media
        .set_poster(Some(poster.clone()), Some(32.0 / 18.0));
    rt.invalidate();
    rt.frame(host::DT);
    assert!(rt.state.media.poster().is_some());

    rt.state.media.set_frame(Some([64, 36]));
    rt.frame(host::DT);
    assert!(
        !rt.state.media.stand_in_shown(),
        "reduced motion retires stand-in on the first frame"
    );
    assert!(
        rt.state.media.poster().is_none(),
        "reduced motion clears poster immediately"
    );

    // Setting an error before frame 1 arrives clears any stand-in poster.
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "broken.mp4".into(),
        ..Clip::default()
    });
    rt.state.media.set_poster(Some(poster), Some(32.0 / 18.0));
    rt.invalidate();
    rt.frame(host::DT);
    assert!(rt.state.media.poster().is_some());

    rt.state.media.set_error(Some(MediaError {
        title: "Preview unavailable".into(),
        detail: "Decode failed".into(),
    }));
    rt.frame(host::DT);
    assert!(
        rt.state.media.poster().is_none(),
        "error clears stand-in poster so broken videos do not hold a stale thumbnail"
    );
}

fn test_art(id: u64, rgba: [u8; 4]) -> Art {
    let pixels = rune::Pixels::new();
    pixels.set(8, 8, rgba.repeat(8 * 8));
    Art {
        id,
        pixels,
        size: [8, 8],
    }
}

fn has_key(rt: &rune::Runtime<host::Host>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

#[test]
fn album_art_crossfade_advances_across_virtual_time_and_drops_outgoing_on_completion() {
    let mut rt = host::mount();
    rt.state.look.animations = true;
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Audio,
        name: "track1.mp3".into(),
        ..Clip::default()
    });
    rt.state
        .media
        .seed_art(Some(test_art(10, [200, 40, 40, 255])));
    rt.invalidate();
    for _ in 0..4 {
        rt.frame(host::DT);
    }
    assert!(!rt.state.media.art_fading());
    assert!(rt.state.media.outgoing_art().is_none());
    assert_eq!(rt.wake_deadline(), None, "settled audio player is idle");
    assert!(has_key(&rt, "media-art-10"));
    assert!(has_key(&rt, "media-art-incoming-10"));
    assert!(!has_key(&rt, "media-art-outgoing-10"));

    // Distinct artwork switch starts a crossfade retaining the outgoing cover beneath incoming.
    rt.state
        .media
        .set_art(Some(test_art(20, [40, 80, 220, 255])));
    rt.frame(host::DT);
    assert!(rt.state.media.art_fading());
    assert_eq!(
        rt.state.media.outgoing_art().map(|a| a.id),
        Some(10),
        "outgoing artwork handle is retained while fading"
    );
    assert!(has_key(&rt, "media-art-20"));
    assert!(has_key(&rt, "media-art-outgoing-10"));
    assert!(has_key(&rt, "media-art-incoming-20"));
    assert_eq!(rt.state.media.live.art_in.get(), 0.0);
    assert_eq!(
        rt.state.media.live.art_out.get(),
        1.0,
        "outgoing cover stays opaque underneath incoming cover to avoid a brightness dip"
    );
    assert!(
        rt.wake_deadline().is_some(),
        "active crossfade schedules animation frames"
    );

    // Mid-crossfade (~0.12 s into 0.24 s) advances incoming opacity smoothly.
    for _ in 0..7 {
        rt.frame(host::DT);
    }
    let mid = rt.state.media.live.art_in.get();
    assert!(
        mid > 0.35 && mid < 0.65,
        "mid-crossfade incoming opacity should be roughly halfway: {mid}"
    );
    assert!((rt.state.media.art_fade_progress() - mid).abs() < 1e-6);
    assert_eq!(rt.state.media.live.art_out.get(), 1.0);
    assert!(has_key(&rt, "media-art-outgoing-10"));

    // Completing FADE_SECONDS drops the outgoing handle, unmounts its layer, and stops waking.
    let remaining_frames = ((audio::FADE_SECONDS / host::DT).ceil() as usize) + 2;
    for _ in 0..remaining_frames {
        rt.frame(host::DT);
    }
    assert!(!rt.state.media.art_fading());
    assert!(
        rt.state.media.outgoing_art().is_none(),
        "outgoing Art handle is dropped once fade completes"
    );
    assert_eq!(rt.state.media.art_fade_progress(), 1.0);
    assert_eq!(rt.state.media.live.art_in.get(), 1.0);
    assert_eq!(rt.state.media.live.art_out.get(), 0.0);
    assert!(!has_key(&rt, "media-art-outgoing-10"));
    assert!(has_key(&rt, "media-art-incoming-20"));
    assert_eq!(
        rt.wake_deadline(),
        None,
        "paused audio stops scheduling 60 Hz wakeups once crossfade completes"
    );
}

#[test]
fn album_art_crossfade_skips_identical_art_and_reduced_motion() {
    let mut rt = host::mount();
    rt.state.look.animations = true;
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Audio,
        name: "track1.mp3".into(),
        ..Clip::default()
    });
    rt.state
        .media
        .seed_art(Some(test_art(10, [200, 40, 40, 255])));
    rt.invalidate();
    for _ in 0..4 {
        rt.frame(host::DT);
    }

    // Identical artwork identity skips crossfade with no outgoing layer or wakeups.
    rt.state
        .media
        .set_art(Some(test_art(10, [200, 40, 40, 255])));
    rt.frame(host::DT);
    assert!(!rt.state.media.art_fading());
    assert!(rt.state.media.outgoing_art().is_none());
    assert!(!has_key(&rt, "media-art-outgoing-10"));
    assert_eq!(rt.wake_deadline(), None);

    // Reduced motion switches immediately with no outgoing layer.
    rt.state.look.animations = false;
    rt.invalidate();
    rt.frame(host::DT);
    rt.state
        .media
        .set_art(Some(test_art(20, [40, 200, 80, 255])));
    rt.frame(host::DT);
    assert!(!rt.state.media.art_fading());
    assert!(rt.state.media.outgoing_art().is_none());
    assert!(!has_key(&rt, "media-art-outgoing-10"));
    assert!(has_key(&rt, "media-art-incoming-20"));
    assert_eq!(rt.state.media.live.art_in.get(), 1.0);
    assert_eq!(rt.wake_deadline(), None);

    // Disabling animations mid-crossfade immediately settles and drops the outgoing handle.
    rt.state.look.animations = true;
    rt.invalidate();
    rt.frame(host::DT);
    rt.state
        .media
        .set_art(Some(test_art(30, [40, 80, 220, 255])));
    rt.frame(host::DT);
    assert!(rt.state.media.art_fading());
    assert!(has_key(&rt, "media-art-outgoing-20"));

    rt.state.look.animations = false;
    rt.invalidate();
    rt.frame(host::DT);
    rt.frame(host::DT);
    assert!(!rt.state.media.art_fading());
    assert!(rt.state.media.outgoing_art().is_none());
    assert!(!has_key(&rt, "media-art-outgoing-20"));
    assert!(has_key(&rt, "media-art-incoming-30"));
    assert_eq!(rt.wake_deadline(), None);

    // OS/context reduced motion skips crossfading even when look.animations is true.
    rt.state.look.animations = true;
    rt.set_system_reduced_motion(true);
    rt.invalidate();
    rt.frame(host::DT);
    rt.state
        .media
        .set_art(Some(test_art(40, [220, 180, 40, 255])));
    rt.frame(host::DT);
    assert!(
        !rt.state.media.art_fading(),
        "system reduced motion must skip album-art crossfade even when look.animations is true"
    );
    assert!(rt.state.media.outgoing_art().is_none());
    assert!(!has_key(&rt, "media-art-outgoing-30"));
    assert!(has_key(&rt, "media-art-incoming-40"));
    assert_eq!(rt.state.media.live.art_in.get(), 1.0);
    assert_eq!(rt.wake_deadline(), None);
}

#[test]
fn album_art_crossfade_handles_rapid_mid_fade_switches_placeholders_and_kind_reset() {
    let mut rt = host::mount();
    rt.state.look.animations = true;
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Audio,
        name: "track1.mp3".into(),
        ..Clip::default()
    });
    rt.state
        .media
        .seed_art(Some(test_art(1, [200, 40, 40, 255])));
    rt.invalidate();
    for _ in 0..4 {
        rt.frame(host::DT);
    }

    // Start 1 -> 2, then interrupt mid-fade with 3, then interrupt mid-fade back to 1.
    rt.state
        .media
        .set_art(Some(test_art(2, [40, 200, 40, 255])));
    for _ in 0..6 {
        rt.frame(host::DT);
    }
    assert!(rt.state.media.art_fading());
    assert_eq!(rt.state.media.outgoing_art().map(|a| a.id), Some(1));

    rt.state
        .media
        .set_art(Some(test_art(3, [40, 40, 200, 255])));
    rt.frame(host::DT);
    assert!(rt.state.media.art_fading());
    assert_eq!(rt.state.media.outgoing_art().map(|a| a.id), Some(2));
    assert!(!has_key(&rt, "media-art-outgoing-1"));
    assert!(has_key(&rt, "media-art-outgoing-2"));
    assert!(has_key(&rt, "media-art-incoming-3"));
    assert_eq!(rt.state.media.live.art_in.get(), 0.0);

    for _ in 0..5 {
        rt.frame(host::DT);
    }
    rt.state
        .media
        .set_art(Some(test_art(1, [200, 40, 40, 255])));
    rt.frame(host::DT);
    assert_eq!(rt.state.media.outgoing_art().map(|a| a.id), Some(3));

    for _ in 0..20 {
        rt.frame(host::DT);
    }
    assert!(!rt.state.media.art_fading());
    assert!(rt.state.media.outgoing_art().is_none());
    assert_eq!(rt.state.media.art().map(|a| a.id), Some(1));
    assert_eq!(rt.wake_deadline(), None);

    // Art -> no-artwork placeholder dissolves outgoing sleeve over the vinyl record.
    rt.state.media.set_art(None);
    rt.frame(host::DT);
    assert!(rt.state.media.art_fading());
    assert_eq!(rt.state.media.outgoing_art().map(|a| a.id), Some(1));
    assert!(has_key(&rt, "media-record"));
    assert!(has_key(&rt, "media-art-outgoing-1"));
    assert_eq!(rt.state.media.live.art_out.get(), 1.0);
    for _ in 0..7 {
        rt.frame(host::DT);
    }
    let out_mid = rt.state.media.live.art_out.get();
    assert!(
        out_mid > 0.35 && out_mid < 0.65,
        "outgoing sleeve dissolves halfway: {out_mid}"
    );
    for _ in 0..20 {
        rt.frame(host::DT);
    }
    assert!(!rt.state.media.art_fading());
    assert!(rt.state.media.outgoing_art().is_none());
    assert!(!has_key(&rt, "media-art-outgoing-1"));
    assert!(has_key(&rt, "media-record"));
    assert_eq!(rt.wake_deadline(), None);

    // No-artwork placeholder -> Art fades incoming sleeve over the vinyl record, then unmounts it.
    rt.state
        .media
        .set_art(Some(test_art(2, [40, 200, 40, 255])));
    rt.frame(host::DT);
    assert!(rt.state.media.art_fading());
    assert!(rt.state.media.outgoing_art().is_none());
    assert!(has_key(&rt, "media-record"));
    assert!(has_key(&rt, "media-art-2"));
    assert_eq!(rt.state.media.live.art_in.get(), 0.0);
    for _ in 0..20 {
        rt.frame(host::DT);
    }
    assert!(!rt.state.media.art_fading());
    assert!(!has_key(&rt, "media-record"));
    assert!(has_key(&rt, "media-art-2"));
    assert_eq!(rt.wake_deadline(), None);

    // Switching clip away from Audio mid-crossfade clears both current and outgoing artwork.
    rt.state
        .media
        .set_art(Some(test_art(3, [40, 40, 200, 255])));
    rt.frame(host::DT);
    assert!(rt.state.media.art_fading());
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "clip.mp4".into(),
        ..Clip::default()
    });
    assert!(!rt.state.media.art_fading());
    assert!(rt.state.media.art().is_none());
    assert!(rt.state.media.outgoing_art().is_none());
    assert_eq!(rt.state.media.live.art_in.get(), 1.0);
    assert_eq!(rt.state.media.live.art_out.get(), 0.0);
}

#[test]
fn mute_and_play_buttons_expose_toggle_state_and_distinct_descriptions() {
    use rune::accesskit::{Role, Toggled};

    let a11y_node = |rt: &rune::Runtime<host::Host>, key: &str| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, node)| node.author_id() == Some(key))
            .map(|(_, node)| node)
            .unwrap_or_else(|| panic!("missing a11y node {key}"))
    };

    for (kind, has_mute) in [
        (MediaKind::Video, true),
        (MediaKind::Audio, true),
        (MediaKind::Plain, true),
        (MediaKind::Animation, false),
    ] {
        let mut rt = host::mount();
        rt.state.media.set_clip(Clip {
            kind,
            name: "sample".into(),
            position: None,
            has_previous: false,
            has_next: false,
        });
        rt.state.media.set_volume(0.6, false);
        rt.frame(host::DT);
        rt.settle_all();

        let play_paused = a11y_node(&rt, "media-play");
        assert_eq!(play_paused.role(), Role::Button, "{kind:?}: play role");
        assert_eq!(
            play_paused.toggled(),
            Some(Toggled::False),
            "{kind:?}: paused play button exposes toggled=false"
        );
        assert_eq!(play_paused.label(), Some("Play or pause"), "{kind:?}");
        assert_ne!(
            play_paused.label(),
            play_paused.description(),
            "{kind:?}: play button must not duplicate label as description"
        );
        assert!(
            play_paused.description().is_some(),
            "{kind:?}: play button exposes shortcut tooltip as description"
        );

        rt.state.media.toggle();
        rt.state.clock.play_now();
        rt.frame(host::DT);
        let play_playing = a11y_node(&rt, "media-play");
        assert_eq!(
            play_playing.toggled(),
            Some(Toggled::True),
            "{kind:?}: playing play button exposes toggled=true"
        );

        if has_mute {
            let mute_off = a11y_node(&rt, "media-mute");
            assert_eq!(mute_off.role(), Role::Button, "{kind:?}: mute role");
            assert_eq!(
                mute_off.toggled(),
                Some(Toggled::False),
                "{kind:?}: unmuted mute button exposes toggled=false"
            );
            assert_eq!(mute_off.label(), Some("Mute / unmute"), "{kind:?}");
            assert_ne!(
                mute_off.label(),
                mute_off.description(),
                "{kind:?}: mute button must not duplicate label as description"
            );
            assert!(
                mute_off.description().is_some(),
                "{kind:?}: mute button exposes shortcut tooltip as description"
            );

            rt.state.media.toggle_mute();
            rt.frame(host::DT);
            let mute_on = a11y_node(&rt, "media-mute");
            assert_eq!(
                mute_on.toggled(),
                Some(Toggled::True),
                "{kind:?}: muted mute button exposes toggled=true"
            );
        }
    }

    // When shortcuts are unbound and the tooltip falls back to the plain button label,
    // description is omitted so `name` and `description` are never duplicated.
    let mut rt = host::mount();
    rt.state.media.set_clip(Clip {
        kind: MediaKind::Video,
        name: "clip.mp4".into(),
        position: None,
        has_previous: false,
        has_next: false,
    });
    rt.state.media.set_keys(MediaKeys::new());
    let mut keyless = Labels::default();
    keyless.play_tooltip = keyless.play.clone();
    keyless.mute_tooltip = keyless.mute.clone();
    rt.state.media.set_labels(keyless);
    rt.frame(host::DT);

    let play = a11y_node(&rt, "media-play");
    assert_eq!(play.label(), Some("Play or pause"));
    assert_eq!(play.description(), None);
    let mute = a11y_node(&rt, "media-mute");
    assert_eq!(mute.label(), Some("Mute / unmute"));
    assert_eq!(mute.description(), None);
}
