// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_components::{
    contract::dnd::DropActions,
    media_player::{MediaKind, MediaState},
};
use strata_core::model::Location;

use super::{media_state as state, wait_media as shows, *};
use crate::{dnd, host::offscreen::Offscreen, preview::media::START_DECODER};

/// Never plays out during the test, however slow the machine.
const LONG: Duration = Duration::from_secs(600);

fn long_video(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(16, 16, false, LONG.as_micros() as u64, t)
}
fn flush(h: &mut Offscreen) {
    for _ in 0..4 {
        h.turn();
    }
}
fn drag_steps(h: &mut Offscreen, from: (f32, f32), to: (f32, f32)) {
    h.runtime().pointer_move(from.0, from.1);
    h.turn();
    h.runtime().pointer_down(from.0, from.1);
    h.turn();
    for s in 1..=6 {
        let t = s as f32 / 6.0;
        h.runtime()
            .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        h.turn();
    }
    flush(h);
}
fn assert_frame_click_and_drag(h: &mut Offscreen, suffix: &str, check_actions: bool) {
    // Until a restarted decoder shows a frame the player reads as paused, so a click would play.
    assert!(h.run_until(PATIENCE, |h| {
        matches!(&h.app().preview.viewer, Viewer::Media(media) if !media.is_restarting())
    }));
    let c = element_center(h, "preview-media-frame");
    let was = state(h).is_some_and(MediaState::playing);
    click_while_playing(h, c.0, c.1);
    shows(h, |s| s.playing() != was, "toggle 1");
    assert!(focused_key(h).as_deref() == Some("preview-media-frame") && !dnd::is_dragging(h.app()));
    click_while_playing(h, c.0, c.1);
    shows(h, |s| s.playing() == was, "toggle 2");

    let to = (c.0 - 120.0, c.1);
    drag_steps(h, c, to);
    let run = dnd::adapter::running().unwrap();
    assert!(
        dnd::is_dragging(h.app())
            && state(h).is_some_and(|s| s.playing() == was)
            && run.uris.iter().any(|u| u.ends_with(suffix))
            && (!check_actions || run.actions.contains(DropActions::COPY | DropActions::MOVE))
    );

    esc(h);
    let after = (to.0 - 40.0, to.1);
    h.runtime().pointer_move(after.0, after.1);
    flush(h);
    assert!(!dnd::is_dragging(h.app()) && dnd::adapter::running().is_none());
    h.runtime().pointer_up(after.0, after.1);
    flush(h);
    assert_eq!(state(h).is_some_and(MediaState::playing), was);
}

hosted_test!(
    media_frame_drags_out_for_video_and_animation_while_controls_and_audio_do_not,
    |h| {
        START_DECODER.set(Some(long_video));
        let (p, dir) = open_media(
            &mut h,
            &[("clip.mp4", MP4), ("anim.gif", GIF), ("song.mp3", MP3)],
            "clip.mp4",
            "video/mp4",
        );
        shows(
            &mut h,
            |s| s.has_frame() && s.duration() == Some(LONG),
            "video",
        );
        flush(&mut h);

        let tl = el_rect(&mut h, "preview-media-timeline");
        let y = tl[1] + tl[3] / 2.0;
        drag_steps(&mut h, (tl[0] + tl[2] * 0.2, y), (tl[0] + tl[2] * 0.7, y));
        assert!(!dnd::is_dragging(h.app()));
        h.runtime().pointer_up(tl[0] + tl[2] * 0.7, y);
        flush(&mut h);
        shows(&mut h, |s| s.position() >= LONG / 2, "sought");

        let vol = el_rect(&mut h, "preview-media-volume");
        let vy = vol[1] + vol[3] / 2.0;
        let v0 = state(&h).unwrap().volume();
        drag_steps(
            &mut h,
            (vol[0] + vol[2] * 0.8, vy),
            (vol[0] + vol[2] * 0.2, vy),
        );
        assert!(!dnd::is_dragging(h.app()));
        h.runtime().pointer_up(vol[0] + vol[2] * 0.2, vy);
        flush(&mut h);
        assert!(state(&h).is_some_and(|s| (s.volume() - v0).abs() > 0.05));

        assert_frame_click_and_drag(&mut h, "/clip.mp4", true);

        select(&mut h, &Location::local(dir.path().join("anim.gif")));
        answer_media(&mut h, &p, 1, "anim.gif", "image/gif", false);
        shows(
            &mut h,
            |s| s.clip().kind == MediaKind::Animation && s.has_frame(),
            "gif",
        );
        flush(&mut h);
        assert_frame_click_and_drag(&mut h, "/anim.gif", false);

        START_DECODER.set(Some(audio_10s));
        select(&mut h, &Location::local(dir.path().join("song.mp3")));
        answer_media(&mut h, &p, 2, "song.mp3", "audio/mpeg", false);
        shows(
            &mut h,
            |s| s.clip().kind == MediaKind::Audio && s.duration() == Some(Duration::from_secs(10)),
            "audio",
        );
        flush(&mut h);
        let sp = element_center(&mut h, "preview-media-spectrum");
        drag_steps(&mut h, sp, (sp.0 - 120.0, sp.1));
        assert!(!dnd::is_dragging(h.app()));
        h.runtime().pointer_up(sp.0 - 120.0, sp.1);
        flush(&mut h);
        START_DECODER.set(None);
    }
);
