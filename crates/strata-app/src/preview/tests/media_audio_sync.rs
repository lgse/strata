// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};

use rune::{Key, Mods, Tx};
use strata_components::media_player::MediaState;
use strata_core::model::{Location, MetadataValue};
use strata_fs::services::{MediaPreviewSize, MetadataUpdate, PreviewContent, SandboxedMedia};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend,
        media::{Session, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, press,
    provider::{Recorded, install, listed_with},
    select, space,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::{self, media::START_DECODER},
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
};

const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";

fn state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn audio_levels(host: &Offscreen) -> Option<(f32, bool)> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => media.audio_levels(),
        _ => None,
    }
}

fn is_easing_in(host: &Offscreen) -> bool {
    match &host.app().preview.viewer {
        Viewer::Media(media) => media.is_easing_in(),
        _ => false,
    }
}

fn long_video_with_sound(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: true,
        duration_us: 15_000_000,
        start_tick,
        raw_video: false,
    })
}

fn video_with_sound(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: true,
        duration_us: 1_500_000,
        start_tick,
        raw_video: false,
    })
}

fn audio_clip(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 1_500_000,
        start_tick,
        raw_video: false,
    })
}

fn sandboxed(path: PathBuf) -> PreviewContent {
    PreviewContent::SandboxedMedia {
        media: SandboxedMedia {
            path,
            size: MediaPreviewSize::new(320, 180),
            backend: MediaPreviewBackend::Software,
            input_owner: None,
            audio_only: false,
        },
    }
}

fn probed(host: &mut Offscreen, name: &'static str) {
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        let listed: Vec<_> = (0..).map_while(|at| app.browser.entry_at(0, at)).collect();
        for (position, entry) in listed.into_iter().enumerate() {
            if entry.display_name == name {
                let update = MetadataUpdate {
                    location: entry.location,
                    size: MetadataValue::Unknown,
                    modified_unix_seconds: MetadataValue::Unknown,
                    created_unix_seconds: MetadataValue::Unknown,
                    mode: MetadataValue::Unknown,
                    image_dimensions: MetadataValue::Known((16, 16)),
                    child_count: MetadataValue::Unknown,
                    duration_seconds: MetadataValue::Known(2),
                    listable: MetadataValue::Unknown,
                };
                app.browser.apply_thumbnail_metadata(0, position, update);
            }
        }
    });
    while host.turn() {}
}

fn ctrl_alt() -> Mods {
    Mods {
        ctrl: true,
        alt: true,
        ..Mods::default()
    }
}

fn open_media(
    host: &mut Offscreen,
    name: &'static str,
    content_type: &str,
) -> (Recorded, tempfile::TempDir) {
    let provider = Recorded::default();
    install(host, &provider);
    let folder = listed_with(host, &[(name, MP4)]);
    probed(host, name);
    disable_auto_preview(host);
    select(host, &Location::local(folder.path().join(name)));
    focus_view(host);
    space(host);
    provider.wait_for(host, 0);
    provider.answer_as(0, content_type, sandboxed(folder.path().join(name)));
    (provider, folder)
}

fn wait_for_audio(host: &mut Offscreen, what: &str) {
    let ready = host.run_until(PATIENCE, |host| {
        state(host).is_some_and(|s| s.duration() == Some(Duration::from_millis(1_500)))
            && audio_levels(host).is_some()
    });
    assert!(
        ready,
        "media preview ready with AudioOutput ({what}): state={:?}, audio={:?}",
        state(host).map(|s| (s.duration(), s.volume(), s.muted())),
        audio_levels(host),
    );
    while host.turn() {}
}

fn find_a11y_value<'a>(node: &'a serde_json::Value, name: &str) -> Option<&'a str> {
    if node["name"].as_str() == Some(name) {
        return node["value"].as_str();
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| find_a11y_value(child, name))
}

fn assert_audio_state(host: &Offscreen, expected_volume: f32, expected_muted: bool, label: &str) {
    let media = state(host).expect("open media state");
    assert!(
        (media.volume() - expected_volume).abs() < 1e-4,
        "{label}: MediaState volume {} != {expected_volume}",
        media.volume()
    );
    assert_eq!(media.muted(), expected_muted, "{label}: MediaState muted");

    let (stream_volume, stream_muted) = audio_levels(host).expect("live AudioOutput");
    assert!(
        (stream_volume - expected_volume).abs() < 1e-4,
        "{label}: AudioOutput volume {stream_volume} != {expected_volume}"
    );
    assert_eq!(stream_muted, expected_muted, "{label}: AudioOutput muted");
}

fn commit_count(host: &mut Offscreen) -> u64 {
    let mut count = 0;
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        count = shell::saved(app).commit_count();
    });
    count
}

fn assert_no_writeback(origin: &mut Offscreen, expected_commits: u64, label: &str) {
    assert_eq!(
        commit_count(origin),
        expected_commits,
        "{label}: syncing sibling must not commit a preference write-back"
    );
    origin.runtime().update(|app: &mut App, tx: &mut Tx| {
        assert!(
            !shell::follow_another_window(app, tx),
            "{label}: syncing sibling must not bump shared preference version"
        );
    });
}

#[test]
fn sibling_window_volume_and_mute_sync_live_without_writeback() {
    in_own_process(
        &format!(
            "{MODULE}::media_audio_sync::sibling_window_volume_and_mute_sync_live_without_writeback"
        ),
        &[],
        || {
            START_DECODER.set(Some(video_with_sound));
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            let (_p1, _f1) = open_media(&mut first, "alpha.mp4", "video/mp4");
            wait_for_audio(&mut first, "window 1");
            let (_p2, _f2) = open_media(&mut second, "beta.mp4", "video/mp4");
            wait_for_audio(&mut second, "window 2");

            assert_audio_state(&first, 1.0, false, "initial window 1");
            assert_audio_state(&second, 1.0, false, "initial window 2");
            assert_eq!(find_a11y_value(&second.tree(), "Volume"), Some("100%"));

            // Window 1 steps volume down twice (1.0 -> 0.8); Window 2 follows live.
            let commits_before = commit_count(&mut first);
            press(&mut first, Key::Down, ctrl_alt());
            press(&mut first, Key::Down, ctrl_alt());
            assert_audio_state(&first, 0.8, false, "window 1 after volume down");
            let expected_commits = commits_before + 2;
            assert_eq!(commit_count(&mut first), expected_commits);

            while second.turn() {}
            assert_audio_state(&second, 0.8, false, "window 2 synced volume");
            assert_eq!(find_a11y_value(&second.tree(), "Volume"), Some("80%"));
            assert_no_writeback(&mut first, expected_commits, "after volume down sync");

            // Redundant sync with unchanged preferences reports no change.
            second.runtime().update(|app: &mut App, _: &mut Tx| {
                assert!(
                    !preview::sync_preferences(app),
                    "unchanged audio/theme preferences report no preview change"
                );
            });

            // Window 1 mutes; Window 2 immediately mutes its state, AudioOutput, and slider UI.
            press(&mut first, Key::Text("m".to_owned()), ctrl_alt());
            assert_audio_state(&first, 0.8, true, "window 1 after mute");
            let expected_commits = expected_commits + 1;

            while second.turn() {}
            assert_audio_state(&second, 0.8, true, "window 2 synced mute");
            assert_eq!(find_a11y_value(&second.tree(), "Volume"), Some("0%"));
            assert_no_writeback(&mut first, expected_commits, "after mute sync");

            // Window 1 unmutes; Window 2 restores volume on its state, AudioOutput, and slider UI.
            press(&mut first, Key::Text("m".to_owned()), ctrl_alt());
            assert_audio_state(&first, 0.8, false, "window 1 after unmute");
            let expected_commits = expected_commits + 1;

            while second.turn() {}
            assert_audio_state(&second, 0.8, false, "window 2 synced unmute");
            assert_eq!(find_a11y_value(&second.tree(), "Volume"), Some("80%"));
            assert_no_writeback(&mut first, expected_commits, "after unmute sync");

            // Reverse direction: Window 2 steps volume down (0.8 -> 0.7) and Window 1 follows.
            press(&mut second, Key::Down, ctrl_alt());
            assert_audio_state(&second, 0.7, false, "window 2 after volume down");
            let expected_commits = expected_commits + 1;

            while first.turn() {}
            assert_audio_state(&first, 0.7, false, "window 1 synced volume");
            assert_eq!(find_a11y_value(&first.tree(), "Volume"), Some("70%"));
            assert_no_writeback(&mut second, expected_commits, "after reverse volume sync");
        },
    );
}

#[test]
fn opening_media_viewer_and_parked_tab_inherit_sibling_audio_changes() {
    in_own_process(
        &format!(
            "{MODULE}::media_audio_sync::opening_media_viewer_and_parked_tab_inherit_sibling_audio_changes"
        ),
        &[],
        || {
            START_DECODER.set(Some(audio_clip));
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            let (_p1, _f1) = open_media(&mut first, "lead.wav", "audio/vnd.wave");
            wait_for_audio(&mut first, "window 1");

            // Window 2 constructs its MediaViewer, still inside START_DWELL before AudioOutput opens.
            let (p2, f2) = open_media(&mut second, "follow.wav", "audio/vnd.wave");
            assert!(
                second.run_until(PATIENCE, |host| state(host).is_some()),
                "window 2 constructs MediaViewer"
            );
            assert!(
                audio_levels(&second).is_none(),
                "window 2 AudioOutput is not open yet while mid-open"
            );

            // Window 1 changes volume and mutes while Window 2's stream is still opening.
            let commits_before = commit_count(&mut first);
            press(&mut first, Key::Down, ctrl_alt());
            press(&mut first, Key::Text("m".to_owned()), ctrl_alt());
            assert_audio_state(&first, 0.9, true, "window 1 after mute");
            let expected_commits = commits_before + 2;

            // Window 2's opening stream picks up the synced levels when AudioOutput opens.
            wait_for_audio(&mut second, "window 2 after mid-open sync");
            assert_audio_state(&second, 0.9, true, "window 2 mid-open inherited audio");
            assert_no_writeback(&mut first, expected_commits, "after mid-open sync");

            // Park Window 2's media tab by opening a second tab, then change audio in Window 1.
            let first_tab = shell::tabs::shown_tab(second.app());
            second.runtime().update(|app: &mut App, tx: &mut Tx| {
                let _ = shell::tabs::open(app, None, 1, tx);
            });
            while second.turn() {}

            let commits_before = commit_count(&mut first);
            press(&mut first, Key::Text("m".to_owned()), ctrl_alt());
            press(&mut first, Key::Down, ctrl_alt());
            press(&mut first, Key::Down, ctrl_alt());
            assert_audio_state(&first, 0.7, false, "window 1 while sibling tab is parked");
            let expected_commits = commits_before + 3;
            while second.turn() {}

            // Switching back to the parked tab reloads the media preview with the latest audio prefs.
            second.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert!(shell::tabs::show(app, first_tab, tx));
            });
            while second.turn() {}
            p2.wait_for(&mut second, 1);
            p2.answer_as(1, "audio/vnd.wave", sandboxed(f2.path().join("follow.wav")));
            wait_for_audio(&mut second, "window 2 parked tab reloaded");
            assert_audio_state(&second, 0.7, false, "window 2 parked tab synced audio");
            assert_eq!(find_a11y_value(&second.tree(), "Volume"), Some("70%"));
            assert_no_writeback(&mut first, expected_commits, "after parked tab reload");
        },
    );
}

#[test]
fn sibling_window_audio_sync_cancels_active_autoplay_ease_in() {
    in_own_process(
        &format!(
            "{MODULE}::media_audio_sync::sibling_window_audio_sync_cancels_active_autoplay_ease_in"
        ),
        &[],
        || {
            START_DECODER.set(Some(long_video_with_sound));
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            first.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|prefs| {
                    prefs.preview_autoplay = true;
                    prefs.preview_volume = 0.8;
                    prefs.preview_muted = false;
                });
            });
            while second.turn() {}

            let (_p1, _f1) = open_media(&mut first, "lead.mp4", "video/mp4");
            let (_p2, _f2) = open_media(&mut second, "follow.mp4", "video/mp4");
            assert!(
                second.run_until(PATIENCE, |host| {
                    state(host).is_some_and(|s| s.playing()) && audio_levels(host).is_some()
                }),
                "window 2 autoplays long video"
            );
            assert!(is_easing_in(&second), "window 2 starts easing in");
            assert!(
                audio_levels(&second).expect("window 2 audio").0 < 0.2,
                "window 2 output gain starts below target"
            );
            assert!(
                (state(&second).expect("window 2 state").volume() - 0.8).abs() < 1e-4,
                "window 2 slider stays at target volume"
            );

            // An unrelated preference change from Window 1 preserves Window 2's active ramp.
            first.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app)
                    .change(|prefs| prefs.preview_text_wrap = !prefs.preview_text_wrap);
            });
            second.step_virtual(0.05);
            assert!(
                is_easing_in(&second),
                "non-audio preference sync must not cancel active ease-in"
            );

            // A cross-window volume edit from Window 1 cancels Window 2's ramp and snaps immediately.
            let commits_before = commit_count(&mut first);
            press(&mut first, Key::Down, ctrl_alt());
            let expected_commits = commits_before + 1;
            second.turn();
            assert!(
                !is_easing_in(&second),
                "cross-window volume edit cancels ease-in"
            );
            assert_audio_state(&second, 0.7, false, "window 2 snapped to synced volume");
            assert_no_writeback(
                &mut first,
                expected_commits,
                "after cross-window ease-in cancel",
            );
        },
    );
}
