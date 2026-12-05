// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::Key;
use strata_components::media_player::time as media_time;
use strata_desktop::{
    keys::{Binding, Key as Dk, Map, bindings},
    settings::KeymapOverrides,
};
use strata_fs::services::SandboxedMedia;
use strata_preview::sandbox::media::Session;

use super::{media_state as state, *};
use crate::{preview::media::START_DECODER, shell};

const DUR_SECS: u64 = 60;
const TL_KEY: &str = "preview-media-timeline";

fn video_60s(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(16, 16, false, DUR_SECS * 1_000_000, t)
}
fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.001
}

hosted_test!(
    media_timeline_honors_startup_live_and_isolated_listing_keymap_overrides,
    |h| {
        START_DECODER.set(Some(video_60s));
        let mut o = KeymapOverrides::default();
        o.set_bindings(
            Map::Default,
            bindings::MEDIA_SEEK_END,
            vec![Binding::shift(Dk::g), Binding::plain(Dk::F9)],
        );
        o.set_bindings(
            Map::Default,
            bindings::MEDIA_VOLUME_STEP_UP,
            vec![Binding::plain(Dk::equal)],
        );
        for (act, dk) in [
            (bindings::FIRST_ITEM, Dk::F10),
            (bindings::LAST_ITEM, Dk::F11),
            (bindings::PAGE_UP, Dk::F12),
            (bindings::PAGE_DOWN, Dk::F8),
        ] {
            o.set_bindings(Map::Default, act, vec![Binding::plain(dk)]);
        }
        h.runtime().update(move |a, _| {
            shell::saved(a).change(|s| {
                s.tenxer_mode = false;
                s.preview_autoplay = false;
                s.preview_video_start = 0;
                s.preview_volume = 0.5;
                s.preview_muted = false;
                s.show_thumbnails = false;
                s.keymap = o;
            });
            let _ = a.window.thumbnails_mut().set_enabled(false);
            shell::live_keys(a);
        });
        while h.turn() {}

        let (_p, _dir) = open_media(&mut h, &[("alpha.mp4", MP4)], "alpha.mp4", "video/mp4");
        wait_media(
            &mut h,
            |s| s.has_frame() && s.duration() == Some(Duration::from_secs(DUR_SECS)),
            "60s",
        );

        focus_key(&mut h, TL_KEY);
        assert_eq!(focused_key(&h).as_deref(), Some(TL_KEY));
        let end = media_time::last_frame(Duration::from_secs(DUR_SECS));
        let pos = |h: &Offscreen| state(h).unwrap().position();

        // Startup overrides, isolated listing keys, and fallback Home/End/PgUp/PgDn.
        key(&mut h, Key::Function(9));
        assert_eq!(pos(&h), end);
        key(&mut h, Key::Home);
        assert_eq!(pos(&h), Duration::ZERO);
        press(&mut h, Key::Text("G".into()), SHIFT);
        assert_eq!(pos(&h), end);

        ch(&mut h, "+");
        assert!(approx(state(&h).unwrap().volume(), 0.5));
        ch(&mut h, "=");
        assert!(approx(state(&h).unwrap().volume(), 0.6));

        key(&mut h, Key::Home);
        key(&mut h, Key::Function(11));
        key(&mut h, Key::Function(12));
        assert_eq!(
            (focused_key(&h).as_deref(), pos(&h)),
            (Some(TL_KEY), Duration::ZERO)
        );
        key(&mut h, Key::End);
        assert_eq!(pos(&h), end);
        key(&mut h, Key::Home);
        key(&mut h, Key::PageUp);
        assert_eq!(pos(&h), Duration::from_secs(30));
        key(&mut h, Key::PageDown);
        assert_eq!(pos(&h), Duration::ZERO);

        // Live default & 10xer keymap overrides apply without reopening.
        set_prefs(&mut h, |s| {
            s.keymap.set_bindings(
                Map::Default,
                bindings::MEDIA_SEEK_END,
                vec![Binding::plain(Dk::F9)],
            );
            s.keymap.set_bindings(
                Map::Default,
                bindings::MEDIA_SEEK_START,
                vec![Binding::ctrl(Dk::b)],
            );
            s.keymap.set_bindings(
                Map::Default,
                bindings::MEDIA_VOLUME_STEP_DOWN,
                vec![Binding::alt(Dk::d)],
            );
        });
        press(&mut h, Key::Text("G".into()), SHIFT);
        assert_eq!(pos(&h), Duration::ZERO);
        key(&mut h, Key::Function(9));
        assert_eq!(pos(&h), end);
        press(&mut h, Key::Command('b'), CTRL);
        assert_eq!(pos(&h), Duration::ZERO);
        press(&mut h, Key::Text("d".into()), ALT);
        assert!(approx(state(&h).unwrap().volume(), 0.5));

        set_prefs(&mut h, |s| {
            s.tenxer_mode = true;
            s.keymap.set_bindings(
                Map::Tenxer,
                bindings::TENXER_MEDIA_MUTE,
                vec![Binding::plain(Dk::x)],
            );
        });
        ch(&mut h, "m");
        assert!(!state(&h).unwrap().muted());
        ch(&mut h, "x");
        assert!(state(&h).unwrap().muted());
    }
);
