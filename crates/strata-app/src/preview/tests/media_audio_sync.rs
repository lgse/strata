// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::Key;
use strata_components::media_player::MediaState;
use strata_fs::services::SandboxedMedia;
use strata_preview::sandbox::media::Session;

use super::{media_audio_levels as audio_levels, media_state as state, *};
use crate::{
    host::offscreen::Offscreen,
    preview::{self, media::START_DECODER},
    shell,
    startup::{self, UiThread},
    test_support::in_own_process,
};

fn is_easing(h: &Offscreen) -> bool {
    matches!(&h.app().preview.viewer, Viewer::Media(m) if m.is_easing_in())
}
fn long_va(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(16, 16, true, 15_000_000, t)
}
fn video_audio(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(16, 16, true, 1_500_000, t)
}
fn audio_clip(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(0, 0, true, 1_500_000, t)
}
fn wait_audio(h: &mut Offscreen) {
    wait_until(h, |h| {
        state(h).is_some_and(|s| s.duration() == Some(Duration::from_millis(1_500)))
            && audio_levels(h).is_some()
    });
}
fn a11y_val<'a>(n: &'a serde_json::Value, name: &str) -> Option<&'a str> {
    if n["name"].as_str() == Some(name) {
        return n["value"].as_str();
    }
    n["children"]
        .as_array()?
        .iter()
        .find_map(|c| a11y_val(c, name))
}
fn assert_audio(h: &Offscreen, vol: f32, muted: bool) {
    let (m, (sv, sm)) = (state(h).unwrap(), audio_levels(h).unwrap());
    assert!(
        (m.volume() - vol).abs() < 1e-4
            && m.muted() == muted
            && (sv - vol).abs() < 1e-4
            && sm == muted
    );
}
fn commits(h: &mut Offscreen) -> u64 {
    let mut n = 0;
    h.runtime()
        .update(|a, _| n = shell::saved(a).commit_count());
    n
}
fn assert_no_writeback(origin: &mut Offscreen, exp: u64) {
    assert_eq!(commits(origin), exp);
    origin
        .runtime()
        .update(|a, tx| assert!(!shell::follow_another_window(a, tx)));
}

#[test]
fn sibling_window_audio_sync_live_mid_open_parked_and_ease_in() {
    in_own_process(
        &format!(
            "{MODULE}::media_audio_sync::sibling_window_audio_sync_live_mid_open_parked_and_ease_in"
        ),
        &[],
        || {
            START_DECODER.set(Some(video_audio));
            let ui = UiThread::claim().unwrap();
            let mut w1 = Offscreen::new(ui, startup::load_settings());
            let mut w2 = Offscreen::new(ui, shell::share_settings(w1.app()));

            // 1. Bidirectional live volume/mute sync without writeback.
            let (_p1, _f1) = open_media(&mut w1, &[("alpha.mp4", MP4)], "alpha.mp4", "video/mp4");
            wait_audio(&mut w1);
            let (_p2, _f2) = open_media(&mut w2, &[("beta.mp4", MP4)], "beta.mp4", "video/mp4");
            wait_audio(&mut w2);
            assert_audio(&w1, 1.0, false);
            assert_audio(&w2, 1.0, false);
            assert_eq!(a11y_val(&w2.tree(), "Volume"), Some("100%"));

            let c0 = commits(&mut w1);
            press(&mut w1, Key::Down, CTRL_ALT);
            press(&mut w1, Key::Down, CTRL_ALT);
            while w2.turn() {}
            assert_audio(&w2, 0.8, false);
            assert_eq!(a11y_val(&w2.tree(), "Volume"), Some("80%"));
            assert_no_writeback(&mut w1, c0 + 2);
            w2.runtime()
                .update(|a, tx| assert!(!preview::sync_preferences(a, tx)));

            press(&mut w1, Key::Text("m".into()), CTRL_ALT);
            while w2.turn() {}
            assert_audio(&w2, 0.8, true);
            assert_eq!(a11y_val(&w2.tree(), "Volume"), Some("0%"));
            press(&mut w1, Key::Text("m".into()), CTRL_ALT);
            while w2.turn() {}
            assert_audio(&w2, 0.8, false);

            press(&mut w2, Key::Down, CTRL_ALT);
            while w1.turn() {}
            assert_audio(&w1, 0.7, false);
            assert_no_writeback(&mut w2, c0 + 5);

            // 2. Mid-open viewer & parked tab inherit sibling audio edits.
            esc(&mut w2);
            START_DECODER.set(Some(audio_clip));
            let (p2, f2) = open_media(
                &mut w2,
                &[("follow.wav", MP4)],
                "follow.wav",
                "audio/vnd.wave",
            );
            w2.step_virtual(0.0);
            while state(&w2).is_none() && w2.turn_virtual_zero() {}
            assert!(state(&w2).is_some(), "window 2 constructs MediaViewer");
            assert!(audio_levels(&w2).is_none());

            let c1 = commits(&mut w1);
            press(&mut w1, Key::Down, CTRL_ALT);
            press(&mut w1, Key::Text("m".into()), CTRL_ALT);
            wait_audio(&mut w2);
            assert_audio(&w2, 0.6, true);
            assert_no_writeback(&mut w1, c1 + 2);

            let tab0 = shell::tabs::shown_tab(w2.app());
            w2.runtime().update(|a, tx| {
                let _ = shell::tabs::open(a, None, 1, tx);
            });
            while w2.turn() {}
            let c2 = commits(&mut w1);
            press(&mut w1, Key::Text("m".into()), CTRL_ALT);
            press(&mut w1, Key::Up, CTRL_ALT);
            press(&mut w1, Key::Up, CTRL_ALT);
            while w2.turn() {}
            w2.runtime()
                .update(|a, tx| assert!(shell::tabs::show(a, tab0, tx)));
            while w2.turn() {}
            p2.wait_for(&mut w2, 1);
            p2.answer_as(
                1,
                "audio/vnd.wave",
                sandboxed(f2.path().join("follow.wav"), false),
            );
            wait_audio(&mut w2);
            assert_audio(&w2, 0.8, false);
            assert_no_writeback(&mut w1, c2 + 3);

            // 3. Cross-window volume edit cancels autoplay ease-in; unrelated pref preserves it.
            esc(&mut w2);
            START_DECODER.set(Some(long_va));
            set_prefs(&mut w1, |p| {
                p.preview_autoplay = true;
                p.preview_volume = 0.8;
                p.preview_muted = false;
            });
            while w2.turn() {}
            let (_p3, _f3) = open_media(&mut w2, &[("long.mp4", MP4)], "long.mp4", "video/mp4");
            assert!(
                w2.run_until(PATIENCE, |h| {
                    state(h).is_some_and(MediaState::playing) && audio_levels(h).is_some()
                }),
                "window 2 autoplays long video"
            );
            assert!(is_easing(&w2) && audio_levels(&w2).unwrap().0 < 0.2);

            set_prefs(&mut w1, |p| p.preview_text_wrap = !p.preview_text_wrap);
            w2.step_virtual(0.05);
            assert!(is_easing(&w2));

            let c3 = commits(&mut w1);
            press(&mut w1, Key::Down, CTRL_ALT);
            w2.turn();
            assert!(!is_easing(&w2));
            assert_audio(&w2, 0.7, false);
            assert_no_writeback(&mut w1, c3 + 1);
        },
    );
}
