// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{self, Sender},
    },
    time::Duration,
};

use strata_components::{
    media_player::{MediaKind, MediaState},
    thumbnails::Outcome,
};
use strata_core::model::Location;
use strata_fs::services::{PreviewContent, SandboxedMedia};
use strata_preview::{
    media::{Header, storyboard as preview_storyboard},
    sandbox::media::{Session, StoryboardEvent, fixtures},
};

use super::*;
use crate::{
    host::offscreen::Offscreen,
    preview::media::{
        MEDIA_KEY, MockStoryboard, START_DECODER, START_STORYBOARD, clear_storyboard_cache,
        forget_position, remember_position,
    },
    test_support::PATIENCE,
    thumbnails::{self, Made},
};

#[derive(Default)]
struct FrameGate {
    open: bool,
    held: Vec<Sender<()>>,
}

thread_local! {
    // A resize restarts the decoder, so one gate has to hold every start of a clip.
    static FRAME_GATE: RefCell<FrameGate> = RefCell::default();
    static SB_SENDERS: RefCell<Vec<Sender<StoryboardEvent>>> = const { RefCell::new(Vec::new()) };
}

struct PosterHooks(Vec<PathBuf>);
impl PosterHooks {
    fn new() -> Self {
        clear_storyboard_cache();
        FRAME_GATE.take();
        SB_SENDERS.with_borrow_mut(Vec::clear);
        START_DECODER.set(None);
        START_STORYBOARD.set(None);
        Self(Vec::new())
    }
}
impl Drop for PosterHooks {
    fn drop(&mut self) {
        START_DECODER.set(None);
        START_STORYBOARD.set(None);
        FRAME_GATE.take();
        SB_SENDERS.with_borrow_mut(Vec::clear);
        clear_storyboard_cache();
        for p in &self.0 {
            forget_position(p);
        }
    }
}

fn gated(w: u32, h: u32, audio: bool, t: u32) -> Result<Session, String> {
    let (release, held) = mpsc::channel();
    FRAME_GATE.with_borrow_mut(|gate| {
        if gate.open {
            release.send(()).unwrap();
        }
        gate.held.push(release);
    });
    fixtures::gated_stream(
        Header {
            width: w,
            height: h,
            audio,
            duration_us: 10_000_000,
            start_tick: t,
            raw_video: false,
        },
        held,
    )
}
fn gated_video(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    gated(64, 36, false, t)
}
fn gated_audio(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    gated(0, 0, true, t)
}
fn fast_video(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(64, 36, false, 10_000_000, t)
}
fn mock_sb(_: SandboxedMedia, _: u32) -> Option<MockStoryboard> {
    let (tx, rx) = mpsc::channel();
    SB_SENDERS.with_borrow_mut(|s| s.push(tx));
    Some(MockStoryboard::new(rx, Arc::new(AtomicBool::new(false))))
}
fn arm_gate() {
    FRAME_GATE.take();
}
fn open_gate() {
    FRAME_GATE.with_borrow_mut(|gate| {
        gate.open = true;
        for release in &gate.held {
            // A decoder that was restarted no longer listens.
            let _ = release.send(());
        }
    });
}
fn wait_thumb(h: &mut Offscreen, name: &str) -> rune::Pixels {
    let find = |h: &Offscreen| {
        (0..)
            .map_while(|i| h.app().browser.entry_at(0, i))
            .find(|e| e.display_name == name)
    };
    assert!(h.run_until(PATIENCE, |h| {
        find(h).is_some_and(|e| thumbnails::cached(h.app(), &e).is_some())
    }));
    thumbnails::cached(h.app(), &find(h).unwrap()).unwrap().0
}

hosted_test!(
    video_poster_stand_in_storyboard_resume_exclusions_and_failure_clear,
    |h| {
        let mut hooks = PosterHooks::new();
        let _rg = thumbnails::install_test_render(|_, _| {
            Made::from(Outcome::Ready {
                width: 16,
                height: 9,
                rgba: vec![77; 16 * 9 * 4],
            })
        });

        let p = Recorded::default();
        install(&mut h, &p);
        let dir = listed_with(
            &mut h,
            &[
                ("alpha.mp4", MP4),
                ("song.mp3", MP3),
                ("anim.gif", GIF),
                ("broken.mp4", MP4),
            ],
        );
        disable_auto_preview(&mut h);
        set_prefs(&mut h, |s| s.reduce_motion = true);

        let alpha = dir.path().join("alpha.mp4");
        hooks.0.push(alpha.clone());
        let thumb = wait_thumb(&mut h, "alpha.mp4");
        let _ = (
            wait_thumb(&mut h, "anim.gif"),
            wait_thumb(&mut h, "broken.mp4"),
        );

        // 1. Gated video shows cached browser thumbnail as stand-in; frame 1 replaces it.
        arm_gate();
        START_DECODER.set(Some(gated_video));
        START_STORYBOARD.set(Some(mock_sb));
        select(&mut h, &Location::local(&alpha));
        focus_view(&mut h);
        space(&mut h);
        answer_media(&mut h, &p, 0, "alpha.mp4", "video/mp4", false);

        wait_media(
            &mut h,
            |s| s.clip().kind == MediaKind::Video && s.poster().is_some(),
            "stand-in",
        );
        let st = media_state(&h).unwrap();
        let sk = format!("{MEDIA_KEY}-stand-in");
        assert!(
            !st.has_frame()
                && st.stand_in_shown()
                && st.aspect() == Some(16.0 / 9.0)
                && has_element_key(&h, &sk)
        );
        assert_eq!(
            (
                st.poster().unwrap().signature(),
                st.poster().unwrap().size()
            ),
            (thumb.signature(), (16, 9))
        );

        open_gate();
        wait_media(&mut h, |s| s.has_frame() && !s.stand_in_shown(), "frame 1");
        assert!(media_state(&h).unwrap().poster().is_none() && !has_element_key(&h, &sk));

        // 2. Storyboard cell 6 preferred on 7.5s resume; 0s falls back to browser thumbnail.
        assert!(h.run_until(PATIENCE, |_| SB_SENDERS.with_borrow(|s| !s.is_empty())));
        let tx = SB_SENDERS.with_borrow_mut(|s| s.remove(0));
        let sheet = preview_storyboard::Sheet {
            width: 128,
            height: 72,
            count: 8,
            duration_us: 10_000_000,
        };
        tx.send(StoryboardEvent::Sheet(sheet)).unwrap();
        tx.send(StoryboardEvent::Cell {
            index: 0,
            pixels: vec![11; sheet.cell_bytes()],
        })
        .unwrap();
        tx.send(StoryboardEvent::Cell {
            index: 6,
            pixels: vec![222; sheet.cell_bytes()],
        })
        .unwrap();
        tx.send(StoryboardEvent::Finished).unwrap();
        wait_media(
            &mut h,
            |s| s.storyboard().is_some_and(|b| b.loaded() == 2),
            "sb",
        );
        let (ci, csig) = media_state(&h)
            .and_then(MediaState::storyboard)
            .and_then(|b| b.nearest(Duration::from_micros(7_500_000)))
            .map(|(i, px)| (i, px.signature()))
            .unwrap();
        assert_eq!(ci, 6);

        for (req, pos_us, exp_sig, exp_px) in [
            (1, 7_500_000, csig, Some(222u8)),
            (2, 0, thumb.signature(), None),
        ] {
            space(&mut h);
            remember_position(alpha.clone(), pos_us);
            arm_gate();
            START_DECODER.set(Some(gated_video));
            space(&mut h);
            answer_media(&mut h, &p, req, "alpha.mp4", "video/mp4", false);
            wait_media(
                &mut h,
                |s| s.clip().kind == MediaKind::Video && s.poster().is_some(),
                "poster",
            );
            let poster = media_state(&h).unwrap().poster().unwrap();
            assert!(!media_state(&h).unwrap().has_frame() && poster.signature() == exp_sig);
            if let Some(b) = exp_px {
                assert_eq!(poster.to_rgba().unwrap().2[0], b);
            }
        }

        // 3. Audio, GIF, pre-stream failure & decode failure omit/clear video poster.
        for (i, name, ct, kind, dec) in [
            (
                3,
                "song.mp3",
                "audio/mpeg",
                MediaKind::Audio,
                gated_audio as fn(_, _) -> _,
            ),
            (
                4,
                "anim.gif",
                "image/gif",
                MediaKind::Animation,
                gated_video as fn(_, _) -> _,
            ),
        ] {
            space(&mut h);
            arm_gate();
            START_DECODER.set(Some(dec));
            select(&mut h, &Location::local(dir.path().join(name)));
            focus_view(&mut h);
            space(&mut h);
            answer_media(&mut h, &p, i, name, ct, false);
            wait_media(&mut h, |s| s.clip().kind == kind, name);
            assert!(media_state(&h).and_then(MediaState::poster).is_none());
        }

        for (i, dec, content) in [
            (5, fast_video as fn(_, _) -> _, PreviewContent::Media),
            (
                6,
                (|_, _| fixtures::failing_stream()) as fn(_, _) -> _,
                sandboxed(dir.path().join("broken.mp4"), false),
            ),
        ] {
            START_DECODER.set(Some(dec));
            if i == 5 {
                select(&mut h, &Location::local(dir.path().join("broken.mp4")));
            } else {
                space(&mut h);
                space(&mut h);
            }
            p.wait_for(&mut h, i);
            p.answer_as(i, "video/mp4", content);
            wait_media(
                &mut h,
                |s| s.clip().kind == MediaKind::Video && s.error().is_some(),
                "fail",
            );
            assert!(media_state(&h).and_then(MediaState::poster).is_none());
        }
    }
);
