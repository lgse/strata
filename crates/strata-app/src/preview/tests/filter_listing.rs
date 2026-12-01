// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::Key;
use strata_components::{
    media_player::MediaKind,
    viewers::{layout::Position, model::ModelState, route::RouteState},
};
use strata_core::model::Location;
use strata_fs::services::{
    ModelEncoding, ModelMesh, ModelView as Camera, PreviewContent,
    route_preview::{RoutePreview, RouteSample},
};

use super::*;
use crate::{
    filter,
    host::offscreen::Offscreen,
    preview::media::{MEDIA_KEY, START_DECODER},
};

const STL: &str = "solid sample\nendsolid\n";
const GPX: &str = "<gpx/>";

fn model_mesh() -> PreviewContent {
    PreviewContent::Model {
        png: png(64, 64),
        mesh: Some(ModelMesh {
            view: Camera::FrontLeft,
            encoding: ModelEncoding::AsciiStl,
            triangles: 1,
        }),
    }
}
fn route_preview() -> PreviewContent {
    let s = |x, distance_m, elevation_y| RouteSample {
        position: [x, 30.0],
        distance_m,
        elevation_y: Some(elevation_y),
        starts_segment: distance_m == 0.0,
    };
    PreviewContent::Route {
        preview: RoutePreview {
            png: png(80, 60),
            profile: Some(png(80, 7)),
            distance_m: 600.0,
            duration_seconds: Some(300),
            elevation: Some([10.0, 30.0]),
            points: 2,
            samples: vec![s(10.0, 0.0, 5.0), s(70.0, 600.0, 2.0)],
        },
    }
}
fn model_state(h: &Offscreen) -> Option<&ModelState> {
    match &h.app().preview.viewer {
        Viewer::Model(m) => Some(&m.state),
        _ => None,
    }
}
fn route_state(h: &Offscreen) -> Option<&RouteState> {
    match &h.app().preview.viewer {
        Viewer::Route(r) => Some(&r.state),
        _ => None,
    }
}
fn step_next(h: &mut Offscreen) {
    press(h, Key::Text(">".into()), STEP_MODS);
}
fn step_prev(h: &mut Offscreen) {
    press(h, Key::Text("<".into()), STEP_MODS);
}
fn wait_hits(h: &mut Offscreen, n: usize) {
    wait_until(h, |h| {
        filter::targets::displayed_at(h.app(), 0).is_some_and(|e| e.len() == n)
    });
}
fn open_filter(h: &mut Offscreen, q: &str, n: usize) {
    focus_view(h);
    press(h, Key::Text("f".into()), CTRL);
    type_text(h, q);
    wait_hits(h, n);
}
fn dismiss_filter(h: &mut Offscreen) {
    focus_view(h);
    esc(h);
    wait_until(h, |h| !filter::is_open(h.app()));
}
fn pos(index: usize, count: usize, results: bool) -> Option<Position> {
    Some(Position {
        index,
        count,
        results,
    })
}

hosted_test!(
    filtered_video_eyebrow_stepping_and_blur_close_honor_results_across_views,
    |h| {
        START_DECODER.set(Some(video_10s));
        let p = Recorded::default();
        install(&mut h, &p);
        disable_thumbnails_and_auto_preview(&mut h);
        let dir = listed_with(
            &mut h,
            &[
                ("alpha_1.mp4", MP4),
                ("alpha_2.mp4", MP4),
                ("beta_1.mp4", MP4),
            ],
        );
        set_probed(&mut h, &["alpha_1.mp4", "alpha_2.mp4", "beta_1.mp4"], &[]);
        let alpha_1 = Location::local(dir.path().join("alpha_1.mp4"));
        let req = std::cell::Cell::new(0usize);
        let step_vid = |h: &mut Offscreen, prev: bool, name: &str, idx, count, res, next| {
            if prev {
                step_prev(h);
            } else {
                step_next(h);
            }
            let r = req.get();
            answer_media(h, &p, r, name, "video/mp4", false);
            req.set(r + 1);
            wait_media(
                h,
                |s| s.clip().position == pos(idx, count, res) && s.clip().has_next == next,
                name,
            );
        };

        for mode in ["columns", "list", "icons"] {
            switch_view(&mut h, mode);
            select(&mut h, &alpha_1);
            open_filter(&mut h, "alpha", 2);
            select(&mut h, &alpha_1);
            focus_view(&mut h);
            if !h.app().preview.enabled {
                space(&mut h);
            }
            let r = req.get();
            answer_media(&mut h, &p, r, "alpha_1.mp4", "video/mp4", false);
            req.set(r + 1);

            wait_media(
                &mut h,
                |s| {
                    s.clip().position == pos(1, 2, true)
                        && !s.clip().has_previous
                        && s.clip().has_next
                },
                "1/2",
            );
            while h.turn() {}
            assert!(
                tree_has_name(&h.tree(), "1 of 2 in results")
                    && !tree_has_name(&h.tree(), "1 of 3 in folder")
            );

            if mode == "columns" {
                focus_key(&mut h, &format!("{MEDIA_KEY}-frame"));
                assert!(crate::preview::owns_focus(h.app()) && filter::is_open(h.app()));
            }

            step_vid(&mut h, false, "alpha_2.mp4", 2, 2, true, false);
            assert_eq!(
                filter::targets::cursor_at(h.app(), 0)
                    .map(|e| e.display_name)
                    .as_deref(),
                Some("alpha_2.mp4")
            );

            step_next(&mut h);
            h.wait(Duration::from_millis(120));
            assert_eq!(
                (p.count(), media_state(&h).map(|s| s.clip().name.as_str())),
                (req.get(), Some("alpha_2.mp4"))
            );

            step_vid(&mut h, true, "alpha_1.mp4", 1, 2, true, true);

            if mode == "columns" {
                focus_key(&mut h, &format!("{MEDIA_KEY}-frame"));
                h.runtime()
                    .update(|_, tx| tx.focus("sidebar-place-home", true));
                h.runtime().frame(0.0);
                assert_eq!(focused_key(&h).as_deref(), Some("sidebar-place-home"));
                h.runtime().frame(0.0);
                assert!(!filter::is_open(h.app()));
                while h.turn() {}
            } else {
                dismiss_filter(&mut h);
            }

            wait_media(
                &mut h,
                |s| s.clip().position == pos(1, 3, false) && s.clip().has_next,
                "1/3",
            );
            focus_view(&mut h);
            step_vid(&mut h, false, "alpha_2.mp4", 2, 3, false, true);
            step_vid(&mut h, false, "beta_1.mp4", 3, 3, false, false);
            while h.turn() {}
            assert!(tree_has_name(&h.tree(), "3 of 3 in folder"));
            esc(&mut h);
        }
    }
);

hosted_test!(
    filtered_audio_subfolders_and_model_route_eyebrows_follow_filter_live,
    |h| {
        START_DECODER.set(Some(audio_10s));
        let p = Recorded::default();
        install(&mut h, &p);
        disable_thumbnails_and_auto_preview(&mut h);
        let dir = tempfile::tempdir().unwrap();
        for (n, b) in [
            ("alpha_1.mp3", MP3),
            ("beta_1.mp3", MP3),
            ("alpha_1.stl", STL),
            ("alpha_2.stl", STL),
            ("beta_1.stl", STL),
            ("alpha_1.gpx", GPX),
            ("alpha_2.gpx", GPX),
            ("beta_1.gpx", GPX),
        ] {
            std::fs::write(dir.path().join(n), b).unwrap();
        }
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/alpha_2.mp3"), MP3).unwrap();
        h.app().open(Location::local(dir.path()));
        wait_until(&mut h, |h| {
            h.app().browser().column_entry_counts(0).is_some()
        });
        set_probed(&mut h, &["alpha_1.mp3", "beta_1.mp3"], &[]);
        set_prefs(&mut h, |s| s.filter_include_subfolders = true);

        // 1. Filtered audio includes subfolder hit & bounds at end.
        open_filter(&mut h, ".mp3", 3);
        dismiss_filter(&mut h);
        open_filter(&mut h, "alpha", 6);
        let hits: Vec<_> = filter::targets::displayed_at(h.app(), 0)
            .unwrap()
            .into_iter()
            .filter(|e| e.display_name.ends_with(".mp3"))
            .collect();
        assert_eq!(hits.len(), 2);
        select(&mut h, &hits[0].location);
        focus_view(&mut h);
        space(&mut h);
        answer_media(&mut h, &p, 0, &hits[0].display_name, "audio/mpeg", true);
        wait_media(
            &mut h,
            |s| s.clip().kind == MediaKind::Audio && s.clip().position == pos(1, 2, true),
            "1/2 audio",
        );
        step_next(&mut h);
        answer_media(&mut h, &p, 1, &hits[1].display_name, "audio/mpeg", true);
        wait_media(
            &mut h,
            |s| s.clip().position == pos(2, 2, true) && !s.clip().has_next,
            "2/2 audio",
        );
        step_next(&mut h);
        h.wait(Duration::from_millis(120));
        assert_eq!(p.count(), 2);
        esc(&mut h);
        dismiss_filter(&mut h);

        // 2. Model eyebrow refreshes live as filter narrows & clears; Route eyebrow tracks results -> folder.
        select(&mut h, &Location::local(dir.path().join("alpha_1.stl")));
        focus_view(&mut h);
        space(&mut h);
        p.wait_for(&mut h, 2);
        p.answer(2, model_mesh());
        wait_until(&mut h, |h| {
            model_state(h).is_some_and(ModelState::has_image)
        });
        assert_eq!(
            model_state(&h).and_then(|s| s.file().position),
            pos(1, 3, false)
        );
        assert!(tree_has_name(&h.tree(), "1 of 3 in folder"));

        open_filter(&mut h, "alpha", 6);
        assert!(
            model_state(&h).and_then(|s| s.file().position) == pos(1, 2, true)
                && tree_has_name(&h.tree(), "1 of 2 in results")
        );
        type_text(&mut h, "_1");
        wait_hits(&mut h, 3);
        assert!(
            model_state(&h).and_then(|s| s.file().position) == pos(1, 1, true)
                && tree_has_name(&h.tree(), "1 of 1 in results")
        );
        dismiss_filter(&mut h);
        assert_eq!(
            model_state(&h).and_then(|s| s.file().position),
            pos(1, 3, false)
        );

        select(&mut h, &Location::local(dir.path().join("alpha_1.gpx")));
        p.wait_for(&mut h, 3);
        p.answer(3, route_preview());
        wait_until(&mut h, |h| route_state(h).is_some());
        open_filter(&mut h, "alpha", 6);
        assert!(
            route_state(&h).and_then(|s| s.data().position) == pos(1, 2, true)
                && tree_has_name(&h.tree(), "1 of 2 in results")
        );
        dismiss_filter(&mut h);
        assert!(
            route_state(&h).and_then(|s| s.data().position) == pos(1, 3, false)
                && tree_has_name(&h.tree(), "1 of 3 in folder")
        );
    }
);
