// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use rune::rune_a11y::{Role, Toggled};
use rune::{Cx, DragItem, El, Env, Key, KeyEvent, KeyPlatform, Mods, Runtime, Tx};
use strata_kit::look::Look;

use super::audio::{DISC_SLID_OUT, DISC_TUCKED};
use super::time::last_frame;
use super::*;
use crate::contract::{
    Dnd, DragSource, EntryId,
    dnd::{DragPayload, ElementKey},
};
use crate::viewers::{layout::MAX_UPSCALE, viewport::Mode};

const DT: f64 = 1.0 / 60.0;

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}
fn kev(key: Key, mods: Mods) -> KeyEvent {
    KeyEvent { key, mods }
}
fn txt(t: &str, shift: bool) -> KeyEvent {
    kev(
        Key::Text(t.into()),
        Mods {
            shift,
            ..Mods::default()
        },
    )
}

#[test]
fn keys_clock_commands_and_peeking_vinyl() {
    let k = MediaKeys::default_map();
    let foc = |m: &MediaKeys, e: &KeyEvent| m.command_on(KeyScope::Focused, e, KeyPlatform::Linux);
    let win = |m: &MediaKeys, e: &KeyEvent| m.command_on(KeyScope::Window, e, KeyPlatform::Linux);
    let ca = Mods {
        cmd: true,
        alt: true,
        ctrl: true,
        ..Mods::default()
    };
    assert_eq!(
        (
            foc(&k, &kev(Key::Left, Mods::default())),
            foc(&k, &txt("G", true)),
            foc(&k, &txt("G", false)),
            win(&k, &kev(Key::Text("m".into()), ca)),
            foc(&MediaKeys::tenxer(), &txt("m", false)),
            win(&MediaKeys::tenxer(), &txt(">", true)),
        ),
        (
            Some(MediaCommand::Seek(Seek::Back(secs(5)))),
            Some(MediaCommand::Seek(Seek::End)),
            None,
            Some(MediaCommand::Mute),
            Some(MediaCommand::Mute),
            Some(MediaCommand::Next),
        )
    );

    let mut rt = Runtime::new(
        (),
        |_: &(), _| rune::el(),
        (10.0, 10.0),
        Env::new(false, 1.0),
    );
    let mut v = MediaState::new(Clip {
        kind: MediaKind::Video,
        name: "c.mp4".into(),
        has_next: true,
        ..Clip::default()
    });
    v.set_volume(0.3, false);
    let mut clk = FakeClock::new(Some(secs(100)));
    clk.set_position(secs(40));
    clk.play_now();
    rt.update(|_, tx| {
        v.tick(&clk, 0.0, tx);
    });
    for _ in 0..3 {
        v.command(MediaCommand::VolumeDown);
    }
    assert!(v.muted() && v.command(MediaCommand::VolumeUp) && !v.muted());
    v.drain_intents();
    assert!(
        v.command(MediaCommand::HandOff)
            && v.drain_intents()
                == [
                    MediaIntent::Pause,
                    MediaIntent::HandOff { at: Some(secs(40)) }
                ]
            && v.wheel(40.0, false)
            && v.drain_intents() == [MediaIntent::Seek(secs(45))]
    );
    v.command(MediaCommand::Seek(Seek::End));
    assert_eq!(
        v.drain_intents(),
        [MediaIntent::Seek(last_frame(secs(100)))]
    );
    v.set_error(Some(MediaError {
        title: "E".into(),
        detail: "E".into(),
    }));
    v.toggle();
    assert!(v.drain_intents().is_empty());

    // Peeking vinyl: play slides out, pause tucks faster, reduced motion snaps.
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
    let (mut clk, mut t) = (FakeClock::new(Some(secs(120))), 0.0);
    let mut step = |st: &mut MediaState, clk: &FakeClock, n: usize| {
        for _ in 0..n {
            t += DT;
            rt.update(|_, tx| {
                st.tick(clk, t, tx);
            });
        }
    };
    step(&mut disc, &clk, 1);
    assert!((disc.disc_offset() - DISC_TUCKED).abs() < 1e-6);
    clk.play_now();
    step(&mut disc, &clk, 1);
    let out1 = disc.disc_offset();
    assert!(out1 > DISC_TUCKED && out1 < DISC_SLID_OUT);
    step(&mut disc, &clk, 90);
    assert!((disc.disc_offset() - DISC_SLID_OUT).abs() < 1e-6);
    clk.apply(&MediaIntent::Pause);
    step(&mut disc, &clk, 1);
    assert!((DISC_SLID_OUT - disc.disc_offset()) > (out1 - DISC_TUCKED));
    step(&mut disc, &clk, 60);
    assert!((disc.disc_offset() - DISC_TUCKED).abs() < 1e-6);
    disc.motion.set(false);
    clk.play_now();
    step(&mut disc, &clk, 1);
    assert_eq!(disc.disc_offset(), DISC_SLID_OUT);
}

type DragLog = Rc<RefCell<Vec<(String, Vec<String>)>>>;

struct Host {
    media: MediaState,
    clock: FakeClock,
    look: Look,
    drag_uri: Option<String>,
    drags: DragLog,
    handed_off: Vec<Option<Duration>>,
    decode_sizes: Vec<[u32; 2]>,
}

struct Rig(Runtime<Host>);

impl Rig {
    fn new() -> Self {
        let mut media = MediaState::new(Clip {
            kind: MediaKind::Plain,
            name: "waves.gif".into(),
            ..Clip::default()
        });
        media.set_volume(0.6, false);
        let mut clock = FakeClock::new(Some(secs(100)));
        clock.set_position(secs(40));
        let h = Host {
            media,
            clock,
            look: Look::fallback(false),
            drag_uri: None,
            drags: Rc::default(),
            handed_off: Vec::new(),
            decode_sizes: Vec::new(),
        };
        let mut rt = Runtime::new(
            h,
            |h: &Host, cx: &mut Cx<Host>| {
                let mut p = MediaPlayer::new(
                    &h.media,
                    |h: &mut Host| &mut h.media,
                    |h: &mut Host| &mut h.media.viewport,
                );
                if h.drag_uri.is_some() {
                    let log = Rc::clone(&h.drags);
                    let dnd = Dnd::custom_keyed(
                        |el, _, _| el,
                        move |el: El, key: &ElementKey, src: DragSource<Host>| {
                            let (log, k) = (Rc::clone(&log), key.key().to_owned());
                            el.key(key.key()).drag_out(move |h: &Host| {
                                let pl = src.payload(h)?;
                                log.borrow_mut().push((k.clone(), pl.uris.clone()));
                                Some(DragItem::new().text(pl.uris.join("\n")))
                            })
                        },
                    );
                    p = p.drag_source(
                        dnd,
                        DragSource::new(|h: &Host| {
                            Some(DragPayload::new(
                                vec![EntryId::new(1)],
                                vec![h.drag_uri.clone()?],
                            ))
                        }),
                    );
                }
                p.build(&h.look, cx)
            },
            (640.0, 480.0),
            Env::new(false, 1.0),
        );
        rt.set_system_reduced_motion(false);
        rt.poll = Some(|h: &mut Host, t: f64, tx: &mut Tx| {
            h.clock.advance(t);
            let ch = h.media.tick(&h.clock, t, tx);
            for i in h.media.drain_intents() {
                match i {
                    MediaIntent::HandOff { at } => h.handed_off.push(at),
                    MediaIntent::DecodeSize(sz) => h.decode_sizes.push(sz),
                    _ => {}
                }
                h.clock.apply(&i);
            }
            ch
        });
        let mut r = Self(rt);
        r.f(10);
        r
    }
    fn m(&mut self) -> &mut MediaState {
        &mut self.0.state.media
    }
    fn f(&mut self, n: usize) {
        for _ in 0..n {
            self.0.frame(DT);
        }
    }
    fn redraw(&mut self) {
        self.0.invalidate();
        self.0.frame(DT);
    }
    /// A new state under the same key, as the host builds for each previewed file.
    fn replace(&mut self, kind: MediaKind, name: &str) {
        *self.m() = MediaState::new(Clip {
            kind,
            name: name.into(),
            ..Clip::default()
        });
        self.redraw();
        self.f(10);
    }
    fn clip(&mut self, kind: MediaKind, name: &str) {
        self.m().set_clip(Clip {
            kind,
            name: name.into(),
            ..Clip::default()
        });
        self.0.invalidate();
    }
    fn art(&mut self, id: Option<u64>) {
        self.m()
            .set_art(id.map(|i| test_art(i, [40, 120, 200, 255])));
        self.0.frame(DT);
    }
    fn has(&self, k: &str) -> bool {
        self.0
            .elements()
            .iter()
            .any(|e| e.key.as_deref() == Some(k))
    }
    fn rect(&self, k: &str) -> [f32; 4] {
        self.0
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(k))
            .unwrap_or_else(|| panic!("no {k}"))
            .rect
    }
    fn pt(&self, k: &str, fx: f32, fy: f32) -> (f32, f32) {
        let r = self.rect(k);
        (r[0] + r[2] * fx, r[1] + r[3] * fy)
    }
    fn a11y(&self, k: &str) -> Option<rune::rune_a11y::Node> {
        self.0
            .accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some(k))
            .map(|(_, n)| n)
    }
    fn drag(&mut self, from: (f32, f32), by: (f32, f32)) {
        self.0.pointer_move(from.0, from.1);
        self.0.pointer_down(from.0, from.1);
        self.0.frame(DT);
        for i in 1..=5 {
            let t = i as f32 / 5.0;
            self.0.pointer_move(from.0 + by.0 * t, from.1 + by.1 * t);
            self.0.frame(DT);
        }
        self.0.pointer_up(from.0 + by.0, from.1 + by.1);
        self.f(6);
    }
}

fn test_art(id: u64, rgba: [u8; 4]) -> Art {
    let pixels = rune::Pixels::new();
    pixels.set(8, 8, rgba.repeat(64));
    Art {
        id,
        pixels,
        size: [8, 8],
    }
}

#[test]
fn seek_volume_cancel_ambient_fit_chapters_drag_promote_and_toggle_a11y() {
    let mut p = Rig::new();
    assert_eq!(
        p.a11y("media-volume").and_then(|n| n.numeric_value()),
        Some(0.6)
    );
    p.f(25);
    assert_eq!(p.0.wake_deadline(), None);

    let (x, y) = p.pt("media-timeline", 0.75, 0.5);
    p.0.pointer_move(x, y);
    p.0.pointer_down(x, y);
    p.f(1);
    p.0.pointer_up(x, y);
    p.f(5);
    assert_eq!(p.0.state.clock.position(), secs(75));

    // Focus loss cancels volume drag and restores 0.6.
    let ((vx, vy), vw) = (p.pt("media-volume", 0.5, 0.5), p.rect("media-volume")[2]);
    p.0.pointer_move(vx, vy);
    p.0.pointer_down(vx, vy);
    p.f(1);
    p.0.pointer_move(vx - vw * 0.4, vy);
    p.f(1);
    assert!(p.m().volume() < 0.2);
    p.0.window_focus(false);
    p.f(2);
    assert!(!p.m().muted() && (p.m().volume() - 0.6).abs() < 1e-6);

    // Ambient glow lights for video, hides from a11y / glow-off / animations-off / error.
    p.clip(MediaKind::Video, "clip.mp4");
    p.f(1);
    let red = [220u8, 40, 20, 255].repeat(256);
    assert!(!p.has("media-ambient") && p.m().feed_ambient(&red, [16, 16], 1.0));
    p.m().set_frame(Some([16, 16]));
    p.f(20);
    assert!(
        p.m().ambient().is_lit() && p.has("media-ambient") && p.a11y("media-ambient").is_none()
    );
    for (glow, anim, shown) in [
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        (p.0.state.look.glow.on, p.0.state.look.animations) = (glow, anim);
        p.redraw();
        assert_eq!(p.has("media-ambient"), shown);
    }
    p.m().set_error(Some(MediaError {
        title: "E".into(),
        detail: "E".into(),
    }));
    p.redraw();
    assert!(!p.m().ambient().is_lit() && !p.has("media-ambient"));

    // Chapters hover, drag-out, click play, Enter hand-off, audio->video promote.
    p.0.set_viewport((640.0, 480.0), 1.0);
    p.0.state.drag_uri = Some("file:///tmp/clip.mp4".into());
    p.clip(MediaKind::Video, "clip.mp4");
    p.m().set_frame(Some([640, 360]));
    p.f(10);
    p.m().set_chapters(vec![Chapter {
        start: Duration::ZERO,
        title: "Opening".into(),
    }]);
    p.f(1);
    let (x, y) = p.pt("media-timeline", 0.10, 0.5);
    p.0.pointer_move(x, y);
    p.f(1);
    assert_eq!(
        p.0.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("media-bubble-time"))
            .and_then(|e| e.text)
            .as_deref(),
        Some("0:10 · Opening")
    );
    let c = p.pt("media-frame", 0.5, 0.5);
    p.drag(c, (40.0, 0.0));
    assert_eq!(
        *p.0.state.drags.borrow(),
        [("media-frame".into(), vec!["file:///tmp/clip.mp4".into()])]
    );
    p.0.pointer_move(c.0, c.1);
    p.0.pointer_down(c.0, c.1);
    p.f(1);
    p.0.pointer_up(c.0, c.1);
    p.f(6);
    assert!(p.m().playing());
    p.0.key(kev(Key::Enter, Mods::default()));
    p.f(6);
    assert!(!p.m().playing() && p.0.state.handed_off.len() == 1);

    p.0.state.drags.borrow_mut().clear();
    p.clip(MediaKind::Audio, "theora.ogg");
    p.art(Some(7));
    p.f(20);
    let ap = p.pt("media-art-7", 0.5, 0.5);
    p.drag(ap, (40.0, 0.0));
    p.m().promote_to_video();
    p.f(20);
    assert!(
        p.0.state.drags.borrow().is_empty()
            && p.m().clip().kind == MediaKind::Video
            && p.m().art().is_none()
            && p.has("media-frame")
    );

    // Play & mute toggle a11y + keyless tooltip omission.
    let mut r = Rig::new();
    r.clip(MediaKind::Video, "sample");
    r.f(1);
    r.0.settle_all();
    let play = r.a11y("media-play").unwrap();
    assert!(
        play.role() == Role::Button
            && play.toggled() == Some(Toggled::False)
            && play.description().is_some()
            && play.label() != play.description()
    );
    r.m().toggle();
    r.0.state.clock.play_now();
    r.m().toggle_mute();
    r.f(1);
    assert!(
        r.a11y("media-play").unwrap().toggled() == Some(Toggled::True)
            && r.a11y("media-mute").unwrap().toggled() == Some(Toggled::True)
    );
    r.m().set_keys(MediaKeys::new());
    let mut kl = Labels::default();
    (kl.play_tooltip, kl.mute_tooltip) = (kl.play.clone(), kl.mute.clone());
    r.m().set_labels(kl);
    r.redraw();
    assert!(
        r.a11y("media-play").unwrap().description().is_none()
            && r.a11y("media-mute").unwrap().description().is_none()
    );

    // FitMax(2x) cap on small frames, scale-down on oversized frames, and decode restart on pane widen.
    r.0.set_viewport((1000.0, 1000.0), 1.0);
    r.clip(MediaKind::Video, "tiny.mp4");
    r.m().set_frame(Some([200, 200]));
    r.f(2);
    assert!(
        r.m().viewport.mode() == Mode::FitMax(MAX_UPSCALE)
            && (r.m().viewport.level().unwrap() - MAX_UPSCALE).abs() < 1e-4
            && (r.rect("media-frame")[2] - 400.0).abs() < 0.5
    );
    r.m().set_frame(Some([2000, 2000]));
    r.redraw();
    r.f(1);
    assert!(r.m().viewport.level().unwrap() < 1.0);
    r.0.set_viewport((360.0, 600.0), 1.0);
    r.clip(MediaKind::Video, "hd.mp4");
    r.f(2);
    let init_dec = r.m().decode_size().unwrap();
    r.m().set_frame(Some(init_dec));
    r.redraw();
    r.0.state.decode_sizes.clear();
    r.0.set_viewport((1000.0, 1000.0), 1.0);
    r.f(4);
    assert!(r.0.state.decode_sizes.len() == 1 && r.0.state.decode_sizes[0][0] > init_dec[0] * 2);
}

#[test]
fn stand_in_poster_and_album_art_crossfade_lifecycle() {
    let mut p = Rig::new();
    p.0.state.look.animations = true;
    let poster = rune::Pixels::new();
    poster.set(32, 18, vec![90; 32 * 18 * 4]);
    p.m().set_poster(Some(poster.clone()), Some(32.0 / 18.0));
    p.redraw();
    assert!(p.m().stand_in_shown() && p.has("media-stand-in"));
    p.m().set_frame(Some([64, 36]));
    p.f(1);
    assert!(p.m().stand_in_shown());
    p.f(15);
    assert!(!p.m().stand_in_shown() && p.m().poster().is_none() && !p.has("media-stand-in"));

    p.0.state.look.animations = false;
    p.clip(MediaKind::Video, "reduced.mp4");
    p.m().set_poster(Some(poster), Some(32.0 / 18.0));
    p.f(1);
    p.m().set_frame(Some([64, 36]));
    p.f(1);
    assert!(!p.m().stand_in_shown() && p.m().poster().is_none());

    // Album art crossfade: identical skip, fade progress/cleanup, reduced & system reduced motion, mid-fade interrupt, placeholder dissolve.
    p.0.state.look.animations = true;
    p.clip(MediaKind::Audio, "track1.mp3");
    p.m().seed_art(Some(test_art(10, [200, 40, 40, 255])));
    p.f(4);
    p.art(Some(10));
    assert!(!p.m().art_fading() && p.has("media-art-incoming-10"));

    p.art(Some(20));
    assert!(
        p.m().art_fading()
            && p.has("media-art-outgoing-10")
            && p.has("media-art-incoming-20")
            && (p.m().live.art_in.get(), p.m().live.art_out.get()) == (0.0, 1.0)
    );
    p.f(7);
    assert!((0.35..0.65).contains(&p.m().live.art_in.get()));
    p.f(((audio::FADE_SECONDS / DT).ceil() as usize) + 2);
    assert!(
        !p.m().art_fading() && p.0.wake_deadline().is_none() && !p.has("media-art-outgoing-10")
    );

    p.art(Some(30));
    p.0.state.look.animations = false;
    p.redraw();
    p.f(1);
    assert!(!p.m().art_fading() && p.0.wake_deadline().is_none());
    p.0.state.look.animations = true;
    p.0.set_system_reduced_motion(true);
    p.redraw();
    p.art(Some(40));
    assert!(!p.m().art_fading() && p.has("media-art-incoming-40"));

    p.0.set_system_reduced_motion(false);
    p.redraw();
    p.art(Some(2));
    p.f(4);
    p.art(Some(3));
    assert_eq!(p.m().outgoing_art().map(|a| a.id), Some(2));
    p.f(20);
    assert!(!p.m().art_fading() && p.m().art().map(|a| a.id) == Some(3));

    p.art(None);
    assert!(p.m().art_fading() && p.has("media-record") && p.has("media-art-outgoing-3"));
    p.f(20);
    assert!(!p.m().art_fading() && p.has("media-record"));

    p.art(Some(5));
    p.clip(MediaKind::Video, "clip.mp4");
    assert!(!p.m().art_fading() && p.m().art().is_none());
}

#[test]
fn waveform_rises_promptly_and_clears_without_motion() {
    let mut levels = super::timeline::levels::Levels::default();
    levels.set(2, 0, &[1.0, 0.5]);
    for _ in 0..10 {
        levels.step(1.0 / 60.0, true);
    }
    assert!(levels.bars(2)[0] > 0.95);
    assert!(levels.moving());
    levels.clear();
    levels.step(0.0, false);
    assert!(!levels.moving());
    assert!(levels.bars(2).iter().all(|&b| b == 0.0));
}

#[test]
fn spectrum_reveals_a_quieter_beat_after_a_loud_one() {
    for fps in [60, 120] {
        let mut levels = super::audio::spectrum::Ballistics::default();
        levels.resize(1);
        let dt = 1.0 / fps as f32;
        levels.update(Some(&[1.0]), dt);
        // Sixteenth notes at 100 BPM are 150 ms apart.
        for _ in 0..fps * 3 / 20 {
            levels.update(None, dt);
        }
        assert!(levels.bars()[0] < 0.25);
        levels.update(Some(&[0.25]), dt);
        assert_eq!(levels.bars(), &[0.25]);
        assert!(levels.peaks().next().unwrap() > 0.25);
        for _ in 0..fps * 3 / 5 {
            levels.update(None, dt);
        }
        assert!(levels.is_settled());
    }
}

#[test]
fn a_replaced_audio_state_lays_out_at_the_size_its_elements_kept() {
    // Controls only, then room for the record and spectrum. With controls only nothing
    // moves when the state is replaced, so only the build can size the timeline.
    for (viewport, roomy) in [((240.0, 220.0), false), ((480.0, 640.0), true)] {
        let mut p = Rig::new();
        p.0.set_viewport(viewport, 1.0);
        p.clip(MediaKind::Audio, "a.wav");
        p.f(10);
        let shown = |p: &Rig| {
            (
                p.has("media-record"),
                p.has("media-spectrum"),
                p.has("media-played"),
            )
        };
        assert_eq!(shown(&p), (roomy, roomy, true), "{viewport:?}");

        p.replace(MediaKind::Audio, "b.wav");
        assert_eq!(shown(&p), (roomy, roomy, true), "{viewport:?} replaced");
        if roomy {
            for _ in 0..12 {
                p.m().feed_bands(&[1.0; 32]);
                p.f(1);
            }
            assert!(
                p.rect("media-bar-0")[3] > 10.0,
                "bars did not react to the feed"
            );
        }

        let (x, y) = p.pt("media-timeline", 0.75, 0.5);
        p.0.pointer_move(x, y);
        p.0.pointer_down(x, y);
        p.f(1);
        p.0.pointer_up(x, y);
        p.f(5);
        assert_eq!(p.0.state.clock.position(), secs(75), "{viewport:?}");
    }
}

#[test]
fn a_replaced_video_state_still_places_its_hover_bubble() {
    let mut p = Rig::new();
    p.clip(MediaKind::Video, "a.mp4");
    p.m().set_frame(Some([640, 360]));
    p.f(10);

    p.replace(MediaKind::Video, "b.mp4");
    p.m().set_frame(Some([640, 360]));
    p.f(10);

    let (x, y) = p.pt("media-timeline", 0.75, 0.5);
    p.0.pointer_move(x, y);
    p.f(2);
    assert!(p.has("media-bubble"), "no hover bubble");
    let frame = p.rect("media-frame");
    let bubble_x = p.rect("media-bubble")[0] - frame[0];
    assert!(
        bubble_x > frame[2] * 0.25,
        "bubble did not follow the pointer: x {bubble_x} in frame width {}",
        frame[2]
    );
}

#[test]
fn the_hover_bubble_stays_over_the_pointer_at_any_pane_width() {
    // Narrow, the pane's width limits the picture; wide, its height does.
    for (viewport, picture) in [
        ((480.0, 700.0), [640, 360]),
        ((1000.0, 480.0), [640, 360]),
        ((1000.0, 700.0), [360, 640]),
    ] {
        let mut p = Rig::new();
        p.0.set_viewport((480.0, 700.0), 1.0);
        p.clip(MediaKind::Video, "a.mp4");
        p.m().set_frame(Some(picture));
        p.f(10);
        p.0.set_viewport(viewport, 1.0);
        p.f(10);
        for at in [0.3, 0.5, 0.75] {
            let (x, y) = p.pt("media-timeline", at, 0.5);
            p.0.pointer_move(x, y);
            p.f(2);
            let [left, _, width, _] = p.rect("media-bubble");
            let center = left + width / 2.0;
            assert!(
                (center - x).abs() < 2.0,
                "{viewport:?} {picture:?} at {at}: bubble at {center}, pointer at {x}"
            );
        }
    }
}
