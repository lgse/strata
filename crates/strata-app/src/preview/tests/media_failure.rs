// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::Key;
use strata_components::{
    media_player::{Details, MediaKind, MediaState},
    viewers::layout::Position,
};
use strata_core::model::Location;
use strata_fs::services::SandboxedMedia;
use strata_preview::sandbox::media::Session;

use super::*;
use crate::{filter, host::offscreen::Offscreen, preview::media::START_DECODER};

thread_local! { static DECODER_STARTS: Cell<usize> = const { Cell::new(0) }; }
fn counting_video(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    DECODER_STARTS.with(|c| c.set(c.get() + 1));
    make_stream(16, 16, false, 10_000_000, t)
}
fn counting_audio(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    DECODER_STARTS.with(|c| c.set(c.get() + 1));
    make_stream(0, 0, true, 10_000_000, t)
}
fn has_stream(h: &Offscreen) -> bool {
    matches!(&h.app().preview.viewer, Viewer::Media(m) if m.has_stream())
}

hosted_test!(
    pre_stream_video_and_audio_failures_keep_navigation_and_filter_sync,
    |h| {
        let p = Recorded::default();
        install(&mut h, &p);
        let dir = listed_with(
            &mut h,
            &[
                ("01_ok.mp4", MP4),
                ("02_unreadable.mp4", MP4),
                ("03_ok.mp4", MP4),
                ("01_track.mp3", MP3),
                ("02_broken.mp3", MP3),
                ("03_track.mp3", MP3),
                ("notes.txt", "hello"),
                ("anim.gif", "GIF89a"),
            ],
        );
        disable_thumbnails_and_auto_preview(&mut h);
        set_probed(
            &mut h,
            &["01_ok.mp4", "03_ok.mp4", "01_track.mp3", "03_track.mp3"],
            &["02_unreadable.mp4", "02_broken.mp3"],
        );
        let mid = Position {
            index: 2,
            count: 3,
            results: false,
        };
        let loc = |n: &str| Location::local(dir.path().join(n));

        // 1. Pre-stream video failure stays in MediaPlayer, skips decoder, Next button steps out.
        DECODER_STARTS.set(0);
        START_DECODER.set(Some(counting_video));
        select(&mut h, &loc("02_unreadable.mp4"));
        focus_view(&mut h);
        space(&mut h);
        let vmsg = "Copy this media format locally before previewing it";
        p.wait_for(&mut h, 0);
        p.fail(0, vmsg);
        wait_media(
            &mut h,
            |s| {
                s.clip().kind == MediaKind::Video
                    && s.clip().position == Some(mid)
                    && s.clip().has_previous
                    && s.clip().has_next
                    && s.error().is_some_and(|e| e.detail == vmsg)
            },
            "vfail",
        );
        while h.turn() {}
        let t = h.tree();
        assert!(
            !has_stream(&h)
                && DECODER_STARTS.get() == 0
                && media_state(&h).map(MediaState::details) == Some(&Details::Failed)
                && tree_has_name(&t, "Preview unavailable")
                && tree_has_name(&t, vmsg)
                && tree_has_name(&t, "2 of 3 in folder")
                && has_element_key(&h, "preview-media-previous")
                && has_element_key(&h, "preview-media-next")
        );

        click_key(&mut h, "preview-media-next");
        answer_media(&mut h, &p, 1, "03_ok.mp4", "video/mp4", false);
        wait_media(
            &mut h,
            |s| s.clip().name == "03_ok.mp4" && s.has_frame(),
            "03",
        );
        assert_eq!(DECODER_STARTS.get(), 1);

        // 2. Pre-stream audio failure: no decoder, filter updates live, Ctrl+Alt+< steps out.
        DECODER_STARTS.set(0);
        START_DECODER.set(Some(counting_audio));
        select(&mut h, &loc("02_broken.mp3"));
        p.wait_for(&mut h, 2);
        p.fail(2, "Permission denied");
        wait_media(
            &mut h,
            |s| {
                s.clip().kind == MediaKind::Audio
                    && s.clip().position == Some(mid)
                    && s.error().is_some_and(|e| e.detail == "Permission denied")
            },
            "afail",
        );
        assert!(!has_stream(&h) && DECODER_STARTS.get() == 0);

        focus_view(&mut h);
        press(&mut h, Key::Text("f".into()), CTRL);
        type_text(&mut h, "broken");
        wait_until(&mut h, |h| {
            filter::targets::displayed_at(h.app(), 0).is_some_and(|e| e.len() == 1)
        });
        let alone = Position {
            index: 1,
            count: 1,
            results: true,
        };
        wait_media(
            &mut h,
            |s| s.clip().position == Some(alone) && !s.clip().has_previous && !s.clip().has_next,
            "1/1",
        );
        focus_view(&mut h);
        esc(&mut h);
        wait_until(&mut h, |h| !filter::is_open(h.app()));
        wait_media(
            &mut h,
            |s| s.clip().position == Some(mid) && s.clip().has_previous,
            "2/3",
        );

        press(&mut h, Key::Text("<".into()), STEP_MODS);
        answer_media(&mut h, &p, 3, "01_track.mp3", "audio/mpeg", true);
        wait_media(
            &mut h,
            |s| s.clip().name == "01_track.mp3" && s.error().is_none(),
            "01_track",
        );

        // 3. Non-media & animated image failures stay Viewer::Message without Prev/Next.
        for (i, name) in [(4, "notes.txt"), (5, "anim.gif")] {
            select(&mut h, &loc(name));
            p.wait_for(&mut h, i);
            p.fail(i, "Permission denied");
            wait_until(
                &mut h,
                |h| matches!(&h.app().preview.viewer, Viewer::Message { detail: Some(d), .. } if d == "Permission denied"),
            );
            assert!(
                !has_element_key(&h, "preview-media-previous")
                    && !has_element_key(&h, "preview-media-next")
            );
        }
    }
);
