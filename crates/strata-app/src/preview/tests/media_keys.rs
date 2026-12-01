// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};

use rune::{Key, Mods, Tx};
use strata_components::media_player::{MediaState, time as media_time};
use strata_core::model::{Location, MetadataValue};
use strata_desktop::{
    keys::{Binding, Key as DesktopKey, Map, bindings},
    settings::KeymapOverrides,
};
use strata_fs::services::{MediaPreviewSize, MetadataUpdate, PreviewContent, SandboxedMedia};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend,
        media::{Session, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, focused_key, press,
    provider::{Recorded, install, listed_with},
    select, space,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::media::{MEDIA_KEY, START_DECODER},
    shell,
    test_support::{PATIENCE, hosted},
};

const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";
const DURATION_SECS: u64 = 60;
const TIMELINE_KEY: &str = "preview-media-timeline";

fn state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn sixty_second_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: DURATION_SECS * 1_000_000,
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

fn open_paused_video(
    host: &mut Offscreen,
    tenxer: bool,
    overrides: KeymapOverrides,
) -> (Recorded, tempfile::TempDir) {
    START_DECODER.set(Some(sixty_second_video));
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = tenxer;
            settings.preview_autoplay = false;
            settings.preview_video_start = 0;
            settings.preview_volume = 0.5;
            settings.preview_muted = false;
            settings.single_click_previews = false;
            settings.show_thumbnails = false;
            settings.keymap = overrides;
        });
        let _ = app.window.thumbnails_mut().set_enabled(false);
        shell::live_keys(app);
    });
    while host.turn() {}

    let provider = Recorded::default();
    install(host, &provider);
    let folder = listed_with(host, &[("alpha.mp4", MP4)]);
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        let entry = app.browser.entry_at(0, 0).expect("alpha.mp4 listed");
        app.browser.apply_thumbnail_metadata(
            0,
            0,
            MetadataUpdate {
                location: entry.location,
                size: MetadataValue::Unknown,
                modified_unix_seconds: MetadataValue::Unknown,
                created_unix_seconds: MetadataValue::Unknown,
                mode: MetadataValue::Unknown,
                image_dimensions: MetadataValue::Known((16, 16)),
                child_count: MetadataValue::Unknown,
                duration_seconds: MetadataValue::Known(DURATION_SECS),
                listable: MetadataValue::Unknown,
            },
        );
    });
    while host.turn() {}

    disable_auto_preview(host);
    select(host, &Location::local(folder.path().join("alpha.mp4")));
    focus_view(host);
    if tenxer {
        press(host, Key::Text("i".to_owned()), Mods::default());
    } else {
        space(host);
    }
    provider.wait_for(host, 0);
    provider.answer_as(0, "video/mp4", sandboxed(folder.path().join("alpha.mp4")));
    let ready = host.run_until(PATIENCE, |h| {
        state(h).is_some_and(|s| {
            s.has_frame() && s.duration() == Some(Duration::from_secs(DURATION_SECS))
        })
    });
    assert!(ready, "video preview ready with 60 s duration");
    while host.turn() {}
    (provider, folder)
}

fn focus_timeline(host: &mut Offscreen) {
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        tx.focus(format!("{MEDIA_KEY}-timeline"), true);
    });
    while host.turn() {}
    assert_eq!(
        focused_key(host).as_deref(),
        Some(TIMELINE_KEY),
        "media timeline takes keyboard focus"
    );
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn alt() -> Mods {
    Mods {
        alt: true,
        ..Mods::default()
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.001
}

#[test]
fn custom_media_seek_end_and_volume_step_overrides_apply_on_focused_timeline() {
    hosted(
        MODULE,
        "media_keys::custom_media_seek_end_and_volume_step_overrides_apply_on_focused_timeline",
        |mut host| {
            let mut overrides = KeymapOverrides::default();
            // Add F9 alongside shipped Shift+G for media_seek_end.
            overrides.set_bindings(
                Map::Default,
                bindings::MEDIA_SEEK_END,
                vec![
                    Binding::shift(DesktopKey::g),
                    Binding::plain(DesktopKey::F9),
                ],
            );
            // Remove `+` from media_volume_step_up, keeping `=`.
            overrides.set_bindings(
                Map::Default,
                bindings::MEDIA_VOLUME_STEP_UP,
                vec![Binding::plain(DesktopKey::equal)],
            );

            let (_provider, _folder) = open_paused_video(&mut host, false, overrides);
            focus_timeline(&mut host);

            let end = media_time::last_frame(Duration::from_secs(DURATION_SECS));
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);

            // Added F9 seeks to the last frame.
            press(&mut host, Key::Function(9), Mods::default());
            assert_eq!(state(&host).expect("media").position(), end);

            // Seek back to start, then verify shipped Shift+G still seeks to the end.
            press(&mut host, Key::Home, Mods::default());
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);
            press(&mut host, Key::Text("G".to_owned()), shift());
            assert_eq!(state(&host).expect("media").position(), end);

            // `+` was removed from media_volume_step_up, so neither plain nor shifted `+` raises volume.
            assert!(approx_eq(state(&host).expect("media").volume(), 0.5));
            press(&mut host, Key::Text("+".to_owned()), Mods::default());
            press(&mut host, Key::Text("+".to_owned()), shift());
            assert!(
                approx_eq(state(&host).expect("media").volume(), 0.5),
                "unbound `+` leaves volume unchanged"
            );

            // Kept `=` still raises volume by 0.1.
            press(&mut host, Key::Text("=".to_owned()), Mods::default());
            assert!(
                approx_eq(state(&host).expect("media").volume(), 0.6),
                "kept `=` raises volume by 0.1"
            );
        },
    );
}

#[test]
fn live_keymap_updates_refresh_open_media_timeline_without_reopening() {
    hosted(
        MODULE,
        "media_keys::live_keymap_updates_refresh_open_media_timeline_without_reopening",
        |mut host| {
            let (_provider, _folder) =
                open_paused_video(&mut host, false, KeymapOverrides::default());
            focus_timeline(&mut host);
            let end = media_time::last_frame(Duration::from_secs(DURATION_SECS));

            // Before overrides: F9 does nothing, `+` raises volume from 0.5 to 0.6.
            press(&mut host, Key::Function(9), Mods::default());
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);
            press(&mut host, Key::Text("+".to_owned()), shift());
            assert!(approx_eq(state(&host).expect("media").volume(), 0.6));

            // Apply custom overrides live while the media preview stays open.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| {
                    settings.keymap.set_bindings(
                        Map::Default,
                        bindings::MEDIA_SEEK_END,
                        vec![Binding::plain(DesktopKey::F9)],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        bindings::MEDIA_SEEK_START,
                        vec![Binding::ctrl(DesktopKey::b)],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        bindings::MEDIA_VOLUME_STEP_UP,
                        vec![Binding::plain(DesktopKey::equal)],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        bindings::MEDIA_VOLUME_STEP_DOWN,
                        vec![Binding::alt(DesktopKey::d)],
                    );
                });
            });
            while host.turn() {}

            // New `media_seek_end` binding (F9) works immediately; removed Shift+G no longer seeks.
            press(&mut host, Key::Text("G".to_owned()), shift());
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);
            press(&mut host, Key::Function(9), Mods::default());
            assert_eq!(state(&host).expect("media").position(), end);

            // Modifier-bearing override (`Ctrl+B` on `media_seek_start`) seeks back to start.
            press(&mut host, Key::Command('b'), ctrl());
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);

            // Removed `+` no longer raises volume; kept `=` raises to 0.7; custom `Alt+D` lowers to 0.6.
            press(&mut host, Key::Text("+".to_owned()), shift());
            assert!(approx_eq(state(&host).expect("media").volume(), 0.6));
            press(&mut host, Key::Text("=".to_owned()), Mods::default());
            assert!(approx_eq(state(&host).expect("media").volume(), 0.7));
            press(&mut host, Key::Text("d".to_owned()), alt());
            assert!(approx_eq(state(&host).expect("media").volume(), 0.6));

            // Switching to 10xer mode applies `[keymap.tenxer]` overrides on the already-open player.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| {
                    settings.tenxer_mode = true;
                    settings.keymap.set_bindings(
                        Map::Tenxer,
                        bindings::TENXER_MEDIA_MUTE,
                        vec![Binding::plain(DesktopKey::x)],
                    );
                });
            });
            while host.turn() {}

            assert!(!state(&host).expect("media").muted());
            press(&mut host, Key::Text("m".to_owned()), Mods::default());
            assert!(
                !state(&host).expect("media").muted(),
                "rebound default `m` no longer mutes in 10xer"
            );
            press(&mut host, Key::Text("x".to_owned()), Mods::default());
            assert!(
                state(&host).expect("media").muted(),
                "custom 10xer mute key `x` mutes immediately"
            );
        },
    );
}

#[test]
fn rebinding_listing_navigation_preserves_home_end_and_page_keys_on_media_timeline() {
    hosted(
        MODULE,
        "media_keys::rebinding_listing_navigation_preserves_home_end_and_page_keys_on_media_timeline",
        |mut host| {
            let mut overrides = KeymapOverrides::default();
            overrides.set_bindings(
                Map::Default,
                bindings::FIRST_ITEM,
                vec![Binding::plain(DesktopKey::F9)],
            );
            overrides.set_bindings(
                Map::Default,
                bindings::LAST_ITEM,
                vec![Binding::plain(DesktopKey::F10)],
            );
            overrides.set_bindings(
                Map::Default,
                bindings::PAGE_UP,
                vec![Binding::plain(DesktopKey::F11)],
            );
            overrides.set_bindings(
                Map::Default,
                bindings::PAGE_DOWN,
                vec![Binding::plain(DesktopKey::F12)],
            );

            let (_provider, _folder) = open_paused_video(&mut host, false, overrides);
            focus_timeline(&mut host);

            let end = media_time::last_frame(Duration::from_secs(DURATION_SECS));

            // Rebound listing keys do not hijack timeline seeks.
            press(&mut host, Key::Function(10), Mods::default());
            press(&mut host, Key::Function(11), Mods::default());
            assert_eq!(focused_key(&mut host).as_deref(), Some(TIMELINE_KEY));
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);

            // Standard slider fallback keys still work on the focused timeline.
            press(&mut host, Key::End, Mods::default());
            assert_eq!(state(&host).expect("media").position(), end);

            press(&mut host, Key::Home, Mods::default());
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);

            press(&mut host, Key::PageUp, Mods::default());
            assert_eq!(
                state(&host).expect("media").position(),
                Duration::from_secs(30)
            );

            press(&mut host, Key::PageDown, Mods::default());
            assert_eq!(state(&host).expect("media").position(), Duration::ZERO);
        },
    );
}
