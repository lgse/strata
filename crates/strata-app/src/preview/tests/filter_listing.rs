// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, Mods, Tx};
use strata_components::{
    media_player::{MediaKind, MediaState},
    viewers::{layout::Position, model::ModelState, route::RouteState},
};
use strata_core::model::{Location, MetadataValue};
use strata_fs::services::{
    MediaPreviewSize, MetadataUpdate, ModelEncoding, ModelMesh, ModelView as Camera,
    PreviewContent, SandboxedMedia,
    route_preview::{RoutePreview, RouteSample},
};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend,
        media::{Session, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, focused_key, press,
    provider::{Recorded, install, listed_with, png},
    select, space, switch_view, tree_has_name,
};
use crate::{
    App, filter,
    host::offscreen::Offscreen,
    preview::media::{MEDIA_KEY, START_DECODER},
    shell,
    test_support::{PATIENCE, hosted},
};

const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";
const MP3: &str = "ID3\u{3}\0\0\0\0\0\0";
const STL: &str = "solid sample\nendsolid\n";
const GPX: &str = "<gpx/>";

fn ten_second_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn ten_second_audio(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 10_000_000,
        start_tick,
        raw_video: false,
    })
}

fn sandboxed(path: PathBuf, audio_only: bool) -> PreviewContent {
    PreviewContent::SandboxedMedia {
        media: SandboxedMedia {
            path,
            size: MediaPreviewSize::new(320, 180),
            backend: MediaPreviewBackend::Software,
            input_owner: None,
            audio_only,
        },
    }
}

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
    let sample = |x: f32, distance_m: f64, elevation_y: f32| RouteSample {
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
            samples: vec![sample(10.0, 0.0, 5.0), sample(70.0, 600.0, 2.0)],
        },
    }
}

fn media_state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn model_state(host: &Offscreen) -> Option<&ModelState> {
    match &host.app().preview.viewer {
        Viewer::Model(model) => Some(&model.state),
        _ => None,
    }
}

fn route_state(host: &Offscreen) -> Option<&RouteState> {
    match &host.app().preview.viewer {
        Viewer::Route(route) => Some(&route.state),
        _ => None,
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn step_mods() -> Mods {
    Mods {
        ctrl: true,
        alt: true,
        shift: true,
        ..Mods::default()
    }
}

fn step_next(host: &mut Offscreen) {
    press(host, Key::Text(">".to_owned()), step_mods());
}

fn step_previous(host: &mut Offscreen) {
    press(host, Key::Text("<".to_owned()), step_mods());
}

fn open_filter(host: &mut Offscreen, query: &str, expected_hits: usize) {
    focus_view(host);
    press(host, Key::Text("f".to_owned()), ctrl());
    for ch in query.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
    wait_for_hits(host, expected_hits);
}

fn wait_for_hits(host: &mut Offscreen, expected_hits: usize) {
    let ready = host.run_until(PATIENCE, |host| {
        filter::targets::displayed_at(host.app(), 0)
            .is_some_and(|entries| entries.len() == expected_hits)
    });
    assert!(
        ready,
        "expected {expected_hits} filter hits, got {:?}",
        filter::targets::displayed_at(host.app(), 0).map(|entries| entries
            .into_iter()
            .map(|e| e.display_name)
            .collect::<Vec<_>>())
    );
    while host.turn() {}
}

fn dismiss_filter(host: &mut Offscreen) {
    focus_view(host);
    press(host, Key::Escape, Mods::default());
    let closed = host.run_until(PATIENCE, |host| !filter::is_open(host.app()));
    assert!(closed, "filter should close on Escape");
    while host.turn() {}
}

fn wait_media(host: &mut Offscreen, done: impl Fn(&MediaState) -> bool, what: &str) {
    let shown = host.run_until(PATIENCE, |host| media_state(host).is_some_and(&done));
    assert!(
        shown,
        "media player: {what}; state={:?}",
        media_state(host).map(|s| (
            s.clip().name.clone(),
            s.clip().kind,
            s.clip().position,
            s.clip().has_previous,
            s.clip().has_next,
        ))
    );
    while host.turn() {}
}

fn answer_media(
    host: &mut Offscreen,
    provider: &Recorded,
    index: usize,
    expected_name: &str,
    content_type: &str,
    audio_only: bool,
) {
    provider.wait_for(host, index);
    let entry = provider.request(index).entry;
    assert_eq!(entry.display_name, expected_name);
    let path = entry
        .location
        .native_path()
        .map(Path::to_path_buf)
        .expect("local media path");
    provider.answer_as(index, content_type, sandboxed(path, audio_only));
}

fn probed(host: &mut Offscreen, names: &'static [&'static str]) {
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        let listed: Vec<_> = (0..).map_while(|at| app.browser.entry_at(0, at)).collect();
        for (position, entry) in listed.into_iter().enumerate() {
            if names.contains(&entry.display_name.as_str()) {
                let update = MetadataUpdate {
                    location: entry.location,
                    size: MetadataValue::Unknown,
                    modified_unix_seconds: MetadataValue::Unknown,
                    created_unix_seconds: MetadataValue::Unknown,
                    mode: MetadataValue::Unknown,
                    image_dimensions: MetadataValue::Known((16, 16)),
                    child_count: MetadataValue::Unknown,
                    duration_seconds: MetadataValue::Known(10),
                    listable: MetadataValue::Unknown,
                };
                app.browser.apply_thumbnail_metadata(0, position, update);
            }
        }
    });
    while host.turn() {}
}

fn disable_thumbnails_and_auto_preview(host: &mut Offscreen) {
    disable_auto_preview(host);
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| settings.show_thumbnails = false);
        let _ = app.window.thumbnails_mut().set_enabled(false);
    });
    while host.turn() {}
}

fn assert_filtered_video_stepping_in(mode: &'static str, name: &str) {
    hosted(MODULE, name, |mut host| {
        START_DECODER.set(Some(ten_second_video));
        let provider = Recorded::default();
        install(&mut host, &provider);
        disable_thumbnails_and_auto_preview(&mut host);
        let folder = listed_with(
            &mut host,
            &[
                ("alpha_1.mp4", MP4),
                ("alpha_2.mp4", MP4),
                ("beta_1.mp4", MP4),
            ],
        );
        probed(&mut host, &["alpha_1.mp4", "alpha_2.mp4", "beta_1.mp4"]);
        switch_view(&mut host, mode);

        let alpha_1 = Location::local(folder.path().join("alpha_1.mp4"));
        select(&mut host, &alpha_1);
        open_filter(&mut host, "alpha", 2);

        select(&mut host, &alpha_1);
        focus_view(&mut host);
        space(&mut host);
        answer_media(&mut host, &provider, 0, "alpha_1.mp4", "video/mp4", false);

        let first_in_results = Position {
            index: 1,
            count: 2,
            results: true,
        };
        wait_media(
            &mut host,
            |s| {
                s.clip().position == Some(first_in_results)
                    && !s.clip().has_previous
                    && s.clip().has_next
            },
            "1 of 2 in results",
        );
        assert!(
            tree_has_name(&host.tree(), "1 of 2 in results"),
            "{mode}: eyebrow must say '1 of 2 in results'"
        );
        assert!(
            !tree_has_name(&host.tree(), "1 of 3 in folder"),
            "{mode}: eyebrow must not report unfiltered folder count"
        );

        // In Columns, focusing preview controls (e.g. clicking Next video) must keep the active filter open.
        if mode == "columns" {
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus(format!("{MEDIA_KEY}-frame"), true);
            });
            while host.turn() {}
            assert!(
                focused_key(&mut host).is_some_and(|key| key.starts_with(MEDIA_KEY)),
                "media player takes focus"
            );
            assert!(
                filter::is_open(host.app()),
                "focusing preview controls must not close the active Columns filter"
            );
        }

        // Next video steps to alpha_2.mp4 within filtered results.
        step_next(&mut host);
        answer_media(&mut host, &provider, 1, "alpha_2.mp4", "video/mp4", false);
        let second_in_results = Position {
            index: 2,
            count: 2,
            results: true,
        };
        wait_media(
            &mut host,
            |s| {
                s.clip().position == Some(second_in_results)
                    && s.clip().has_previous
                    && !s.clip().has_next
            },
            "2 of 2 in results",
        );
        assert!(tree_has_name(&host.tree(), "2 of 2 in results"));
        assert_eq!(
            filter::targets::cursor_at(host.app(), 0)
                .map(|entry| entry.display_name)
                .as_deref(),
            Some("alpha_2.mp4"),
            "{mode}: filter selection/cursor must advance to alpha_2.mp4"
        );

        // Stepping past the last filtered match must NOT jump to beta_1.mp4.
        step_next(&mut host);
        host.wait(std::time::Duration::from_millis(120));
        assert_eq!(
            provider.count(),
            2,
            "{mode}: stepping past last filtered match must not load beta_1.mp4"
        );
        assert_eq!(
            media_state(&host).map(|s| s.clip().name.as_str()),
            Some("alpha_2.mp4")
        );

        // Previous video steps back to alpha_1.mp4 within filtered results.
        step_previous(&mut host);
        answer_media(&mut host, &provider, 2, "alpha_1.mp4", "video/mp4", false);
        wait_media(
            &mut host,
            |s| {
                s.clip().position == Some(first_in_results)
                    && !s.clip().has_previous
                    && s.clip().has_next
            },
            "back to 1 of 2 in results",
        );

        // Dismissing the filter restores the full folder count and stepping into beta_1.mp4.
        dismiss_filter(&mut host);
        let first_in_folder = Position {
            index: 1,
            count: 3,
            results: false,
        };
        wait_media(
            &mut host,
            |s| {
                s.clip().position == Some(first_in_folder)
                    && !s.clip().has_previous
                    && s.clip().has_next
            },
            "1 of 3 in folder after clearing filter",
        );
        assert!(tree_has_name(&host.tree(), "1 of 3 in folder"));

        step_next(&mut host);
        answer_media(&mut host, &provider, 3, "alpha_2.mp4", "video/mp4", false);
        let second_in_folder = Position {
            index: 2,
            count: 3,
            results: false,
        };
        wait_media(
            &mut host,
            |s| s.clip().position == Some(second_in_folder) && s.clip().has_next,
            "2 of 3 in folder",
        );
        step_next(&mut host);
        answer_media(&mut host, &provider, 4, "beta_1.mp4", "video/mp4", false);
        let third_in_folder = Position {
            index: 3,
            count: 3,
            results: false,
        };
        wait_media(
            &mut host,
            |s| s.clip().position == Some(third_in_folder) && !s.clip().has_next,
            "3 of 3 in folder",
        );
        assert!(tree_has_name(&host.tree(), "3 of 3 in folder"));
    });
}

#[test]
fn filtered_video_eyebrow_and_stepping_honor_results_in_columns() {
    assert_filtered_video_stepping_in(
        "columns",
        "filter_listing::filtered_video_eyebrow_and_stepping_honor_results_in_columns",
    );
}

#[test]
fn filtered_video_eyebrow_and_stepping_honor_results_in_list() {
    assert_filtered_video_stepping_in(
        "list",
        "filter_listing::filtered_video_eyebrow_and_stepping_honor_results_in_list",
    );
}

#[test]
fn filtered_video_eyebrow_and_stepping_honor_results_in_icons() {
    assert_filtered_video_stepping_in(
        "icons",
        "filter_listing::filtered_video_eyebrow_and_stepping_honor_results_in_icons",
    );
}

#[test]
fn filtered_audio_eyebrow_and_stepping_include_subfolder_hits_and_bound_at_end() {
    hosted(
        MODULE,
        "filter_listing::filtered_audio_eyebrow_and_stepping_include_subfolder_hits_and_bound_at_end",
        |mut host| {
            START_DECODER.set(Some(ten_second_audio));
            let provider = Recorded::default();
            install(&mut host, &provider);
            disable_thumbnails_and_auto_preview(&mut host);
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("alpha_1.mp3"), MP3).expect("write alpha_1.mp3");
            std::fs::write(folder.path().join("beta_1.mp3"), MP3).expect("write beta_1.mp3");
            std::fs::create_dir_all(folder.path().join("sub")).expect("create sub");
            std::fs::write(folder.path().join("sub/alpha_2.mp3"), MP3)
                .expect("write sub/alpha_2.mp3");
            host.app().open(Location::local(folder.path()));
            assert!(
                host.run_until(PATIENCE, |host| {
                    host.app().browser().column_entry_counts(0).is_some()
                }),
                "listing loaded"
            );
            while host.turn() {}
            probed(&mut host, &["alpha_1.mp3", "beta_1.mp3"]);
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| settings.filter_include_subfolders = true);
            });
            while host.turn() {}

            open_filter(&mut host, "alpha", 2);
            let hits = filter::targets::displayed_at(host.app(), 0).expect("audio hits");
            let first = hits[0].location.clone();
            let first_name = hits[0].display_name.clone();
            let second_name = hits[1].display_name.clone();
            assert!(
                hits.iter().any(|entry| entry.display_name == "alpha_1.mp3")
                    && hits.iter().any(|entry| entry.display_name == "alpha_2.mp3"),
                "expected both root and subfolder alpha mp3 hits, got {:?}",
                hits.iter().map(|e| &e.display_name).collect::<Vec<_>>()
            );

            select(&mut host, &first);
            focus_view(&mut host);
            space(&mut host);
            answer_media(&mut host, &provider, 0, &first_name, "audio/mpeg", true);

            let pos_1 = Position {
                index: 1,
                count: 2,
                results: true,
            };
            wait_media(
                &mut host,
                |s| {
                    s.clip().kind == MediaKind::Audio
                        && s.clip().position == Some(pos_1)
                        && !s.clip().has_previous
                        && s.clip().has_next
                },
                "1 of 2 audio results",
            );
            assert!(tree_has_name(&host.tree(), "1 of 2 in results"));

            step_next(&mut host);
            answer_media(&mut host, &provider, 1, &second_name, "audio/mpeg", true);
            let pos_2 = Position {
                index: 2,
                count: 2,
                results: true,
            };
            wait_media(
                &mut host,
                |s| {
                    s.clip().kind == MediaKind::Audio
                        && s.clip().position == Some(pos_2)
                        && s.clip().has_previous
                        && !s.clip().has_next
                },
                "2 of 2 audio results",
            );
            assert!(tree_has_name(&host.tree(), "2 of 2 in results"));

            step_next(&mut host);
            host.wait(std::time::Duration::from_millis(120));
            assert_eq!(
                provider.count(),
                2,
                "audio stepping must not leave filtered results for beta_1.mp3"
            );
        },
    );
}

#[test]
fn model_eyebrow_refreshes_live_as_filter_narrows_and_clears() {
    hosted(
        MODULE,
        "filter_listing::model_eyebrow_refreshes_live_as_filter_narrows_and_clears",
        |mut host| {
            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(
                &mut host,
                &[
                    ("alpha_1.stl", STL),
                    ("alpha_2.stl", STL),
                    ("beta_1.stl", STL),
                ],
            );
            disable_auto_preview(&mut host);

            let alpha_1 = Location::local(folder.path().join("alpha_1.stl"));
            select(&mut host, &alpha_1);
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer(0, model_mesh());
            assert!(host.run_until(PATIENCE, |host| {
                model_state(host).is_some_and(ModelState::has_image)
            }));
            while host.turn() {}

            let folder_pos = Position {
                index: 1,
                count: 3,
                results: false,
            };
            assert_eq!(
                model_state(&host).and_then(|s| s.file().position),
                Some(folder_pos)
            );
            assert!(tree_has_name(&host.tree(), "1 of 3 in folder"));

            // Narrow with Ctrl+F -> "alpha": eyebrow refreshes live to "1 of 2 in results".
            open_filter(&mut host, "alpha", 2);
            let two_results = Position {
                index: 1,
                count: 2,
                results: true,
            };
            assert_eq!(
                model_state(&host).and_then(|s| s.file().position),
                Some(two_results)
            );
            assert!(tree_has_name(&host.tree(), "1 of 2 in results"));

            // Narrow further to "alpha_1": eyebrow refreshes live to "1 of 1 in results".
            for ch in "_1".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            wait_for_hits(&mut host, 1);
            let one_result = Position {
                index: 1,
                count: 1,
                results: true,
            };
            assert_eq!(
                model_state(&host).and_then(|s| s.file().position),
                Some(one_result)
            );
            assert!(tree_has_name(&host.tree(), "1 of 1 in results"));

            // Clear the filter: eyebrow returns to "1 of 3 in folder".
            dismiss_filter(&mut host);
            assert_eq!(
                model_state(&host).and_then(|s| s.file().position),
                Some(folder_pos)
            );
            assert!(tree_has_name(&host.tree(), "1 of 3 in folder"));
        },
    );
}

#[test]
fn route_eyebrow_shows_in_results_and_returns_to_folder_on_clear() {
    hosted(
        MODULE,
        "filter_listing::route_eyebrow_shows_in_results_and_returns_to_folder_on_clear",
        |mut host| {
            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(
                &mut host,
                &[
                    ("alpha_1.gpx", GPX),
                    ("alpha_2.gpx", GPX),
                    ("beta_1.gpx", GPX),
                ],
            );
            disable_auto_preview(&mut host);

            let alpha_1 = Location::local(folder.path().join("alpha_1.gpx"));
            select(&mut host, &alpha_1);
            open_filter(&mut host, "alpha", 2);

            select(&mut host, &alpha_1);
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer(0, route_preview());
            assert!(host.run_until(PATIENCE, |host| route_state(host).is_some()));
            while host.turn() {}

            let in_results = Position {
                index: 1,
                count: 2,
                results: true,
            };
            assert_eq!(
                route_state(&host).and_then(|s| s.data().position),
                Some(in_results)
            );
            assert!(tree_has_name(&host.tree(), "1 of 2 in results"));

            dismiss_filter(&mut host);
            let in_folder = Position {
                index: 1,
                count: 3,
                results: false,
            };
            assert_eq!(
                route_state(&host).and_then(|s| s.data().position),
                Some(in_folder)
            );
            assert!(tree_has_name(&host.tree(), "1 of 3 in folder"));
        },
    );
}

#[test]
fn leaving_preview_focus_closes_columns_filter_on_the_same_turn() {
    hosted(
        MODULE,
        "filter_listing::leaving_preview_focus_closes_columns_filter_on_the_same_turn",
        |mut host| {
            START_DECODER.set(Some(ten_second_video));
            let provider = Recorded::default();
            install(&mut host, &provider);
            disable_thumbnails_and_auto_preview(&mut host);
            let folder = listed_with(
                &mut host,
                &[
                    ("alpha_1.mp4", MP4),
                    ("alpha_2.mp4", MP4),
                    ("beta_1.mp4", MP4),
                ],
            );
            probed(&mut host, &["alpha_1.mp4", "alpha_2.mp4", "beta_1.mp4"]);

            let alpha_1 = Location::local(folder.path().join("alpha_1.mp4"));
            select(&mut host, &alpha_1);
            open_filter(&mut host, "alpha", 2);

            select(&mut host, &alpha_1);
            focus_view(&mut host);
            space(&mut host);
            answer_media(&mut host, &provider, 0, "alpha_1.mp4", "video/mp4", false);

            let first_in_results = Position {
                index: 1,
                count: 2,
                results: true,
            };
            wait_media(
                &mut host,
                |s| s.clip().position == Some(first_in_results),
                "1 of 2 in results",
            );

            // Moving focus into the preview keeps the Columns filter open and sets cached owns_focus.
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus(format!("{MEDIA_KEY}-frame"), true);
            });
            while host.turn() {}
            assert!(crate::preview::owns_focus(host.app()));
            assert!(filter::is_open(host.app()));

            // Leaving the preview to the sidebar must close the Columns filter on the first
            // poll after focus moves, even though Filter::poll runs before Preview::poll
            // updates cached owns_focus. (Frame 1 applies tx.focus; Frame 2 runs Filter::poll.)
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus("sidebar-place-home", true);
            });
            host.runtime().frame(0.0);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("sidebar-place-home"),
                "focus moved to the sidebar"
            );
            host.runtime().frame(0.0);
            assert!(
                !filter::is_open(host.app()),
                "moving focus out of preview must close the Columns filter on the first poll"
            );

            while host.turn() {}
            let first_in_folder = Position {
                index: 1,
                count: 3,
                results: false,
            };
            wait_media(
                &mut host,
                |s| s.clip().position == Some(first_in_folder),
                "1 of 3 in folder after filter blurs closed",
            );
            assert!(tree_has_name(&host.tree(), "1 of 3 in folder"));
        },
    );
}
