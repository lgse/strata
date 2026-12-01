// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::media_player::{MediaKeys, MediaState};
use strata_core::model::{Location, MetadataValue};
use strata_desktop::{
    keys::{Binding, Key as DesktopKey, Map, Modifiers, bindings},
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
    select, space, switch_view,
};
use crate::{
    App,
    commands::{On, run},
    host::offscreen::Offscreen,
    preview::{
        media::{MEDIA_KEY, START_DECODER},
        session,
    },
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, hosted, in_own_process, send_key},
};

const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";

fn state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn shows(host: &mut Offscreen, done: impl Fn(&MediaState) -> bool, what: &str) {
    let shown = host.run_until(PATIENCE, |host| state(host).is_some_and(&done));
    let entries: Vec<_> = (0..)
        .map_while(|at| host.app().browser().entry_at(0, at))
        .map(|e| (e.display_name, e.duration_seconds, e.image_dimensions))
        .collect();
    assert!(
        shown,
        "media player: {what}: open={}, suspended={}, depth={:?}, entries={entries:?}, state={:?}",
        host.app().preview.drawer.is_open(),
        host.app().preview.drawer.is_suspended(),
        host.app().preview.current_depth,
        state(host).map(|s| (
            s.has_frame(),
            s.clip().name.clone(),
            s.clip().position,
            s.clip().has_previous,
            s.clip().has_next,
        ))
    );
}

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

fn open_pair(
    host: &mut Offscreen,
    mode: &'static str,
    tenxer: bool,
) -> (Recorded, tempfile::TempDir) {
    START_DECODER.set(Some(ten_second_video));
    host.runtime().update(move |app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = tenxer;
            settings.single_click_previews = false;
            settings.show_thumbnails = false;
        });
        let _ = app.window.thumbnails_mut().set_enabled(false);
        shell::live_keys(app).follow(shell::preferences(app));
    });
    while host.turn() {}

    let provider = Recorded::default();
    install(host, &provider);
    let files = [
        ("alpha.mp4", MP4),
        ("beta.mp4", MP4),
        ("notes.txt", "plain text\n"),
    ];
    let folder = listed_with(host, &files);
    probed(host, &["alpha.mp4", "beta.mp4"]);
    switch_view(host, mode);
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
    shows(
        host,
        |s| s.has_frame() && s.clip().name == "alpha.mp4" && s.clip().has_next,
        "alpha ready with sibling beta",
    );
    (provider, folder)
}

fn answer_step(host: &mut Offscreen, provider: &Recorded, index: usize, expected: &str) {
    provider.wait_for(host, index);
    assert_eq!(provider.request(index).entry.display_name, expected);
    let path = provider
        .request(index)
        .entry
        .location
        .native_path()
        .map(Path::to_path_buf)
        .expect("local media path");
    provider.answer_as(index, "video/mp4", sandboxed(path));
    shows(
        host,
        |s| s.has_frame() && s.clip().name == expected,
        expected,
    );
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn ctrl_shift() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Mods::default()
    }
}

fn selected_name(host: &Offscreen) -> Option<String> {
    session::selected_entry(host.app())
        .1
        .map(|entry| entry.display_name)
}

fn focus_media_frame(host: &mut Offscreen) {
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        tx.focus(format!("{MEDIA_KEY}-frame"), true);
    });
    while host.turn() {}
    assert!(
        focused_key(host).is_some_and(|key| key.starts_with(MEDIA_KEY)),
        "media player takes focus"
    );
}

fn toggle_settings_tenxer_switch(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        run(app, "settings", On::Focus, tx);
    });
    while host.turn() {}
    assert!(
        host.run_until(PATIENCE, |h| {
            h.elements()
                .iter()
                .any(|el| el.key.as_deref() == Some("settings-switch-tenxer"))
        }),
        "10xer switch mounted in Settings"
    );
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        tx.focus("settings-switch-tenxer", true);
    });
    while host.turn() {}
    press(host, Key::Text(" ".to_owned()), Mods::default());
    press(host, Key::Escape, Mods::default());
}

fn assert_listing_media_step_keys(mode: &'static str, view_key: &'static str, name: &'static str) {
    hosted(MODULE, name, |mut host| {
        let (provider, _folder) = open_pair(&mut host, mode, true);
        assert_eq!(focused_key(&mut host).as_deref(), Some(view_key));

        // `>` from the listing steps to beta.mp4 without stealing focus.
        press(&mut host, Key::Text(">".to_owned()), shift());
        answer_step(&mut host, &provider, 1, "beta.mp4");
        assert_eq!(selected_name(&host).as_deref(), Some("beta.mp4"));
        assert_eq!(focused_key(&mut host).as_deref(), Some(view_key));

        // `<` from the listing steps back to alpha.mp4 without stealing focus.
        press(&mut host, Key::Text("<".to_owned()), shift());
        answer_step(&mut host, &provider, 2, "alpha.mp4");
        assert_eq!(selected_name(&host).as_deref(), Some("alpha.mp4"));
        assert_eq!(focused_key(&mut host).as_deref(), Some(view_key));

        // `<` at the first file is a safe no-op and keeps focus in the listing.
        press(&mut host, Key::Text("<".to_owned()), shift());
        assert_eq!(provider.count(), 3);
        assert_eq!(selected_name(&host).as_deref(), Some("alpha.mp4"));
        assert_eq!(focused_key(&mut host).as_deref(), Some(view_key));
    });
}

#[test]
fn listing_media_step_keys_work_in_columns() {
    assert_listing_media_step_keys(
        "columns",
        crate::columns::VIEW,
        "media_tenxer::listing_media_step_keys_work_in_columns",
    );
}

#[test]
fn listing_media_step_keys_work_in_list() {
    assert_listing_media_step_keys(
        "list",
        crate::list::VIEW,
        "media_tenxer::listing_media_step_keys_work_in_list",
    );
}

#[test]
fn listing_media_step_keys_work_in_icons() {
    assert_listing_media_step_keys(
        "icons",
        crate::icons::VIEW,
        "media_tenxer::listing_media_step_keys_work_in_icons",
    );
}

#[test]
fn listing_media_step_keys_respect_custom_keymap() {
    hosted(
        MODULE,
        "media_tenxer::listing_media_step_keys_respect_custom_keymap",
        |mut host| {
            let (provider, _folder) = open_pair(&mut host, "columns", true);

            // Rebind TENXER_MEDIA_PREVIOUS / TENXER_MEDIA_NEXT to `[` / `]`.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| {
                    let mut overrides = KeymapOverrides::default();
                    overrides.set_bindings(
                        Map::Tenxer,
                        bindings::TENXER_MEDIA_PREVIOUS,
                        vec![Binding::new(DesktopKey::bracketleft, Modifiers::empty())],
                    );
                    overrides.set_bindings(
                        Map::Tenxer,
                        bindings::TENXER_MEDIA_NEXT,
                        vec![Binding::new(DesktopKey::bracketright, Modifiers::empty())],
                    );
                    settings.keymap = overrides;
                });
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}

            // Default `>` no longer steps once rebound; `]` steps from the listing.
            press(&mut host, Key::Text(">".to_owned()), shift());
            assert_eq!(provider.count(), 1);
            press(&mut host, Key::Text("]".to_owned()), Mods::default());
            answer_step(&mut host, &provider, 1, "beta.mp4");

            // Custom `[` also steps when focus is inside the media preview body.
            focus_media_frame(&mut host);
            press(&mut host, Key::Text("[".to_owned()), Mods::default());
            answer_step(&mut host, &provider, 2, "alpha.mp4");
        },
    );
}

#[test]
fn listing_media_step_keys_respect_text_chord_and_non_media_guards() {
    hosted(
        MODULE,
        "media_tenxer::listing_media_step_keys_respect_text_chord_and_non_media_guards",
        |mut host| {
            let (provider, folder) = open_pair(&mut host, "columns", true);

            // Armed chord (`g`) consumes `>` without stepping media.
            press(&mut host, Key::Text("g".to_owned()), Mods::default());
            assert!(host.app().tenxer.armed.is_some());
            press(&mut host, Key::Text(">".to_owned()), shift());
            assert!(host.app().tenxer.armed.is_none());
            assert_eq!(provider.count(), 1);

            // Text input (filter prompt `/`) keeps `>` as text and does not step media.
            press(&mut host, Key::Text("/".to_owned()), Mods::default());
            assert!(host.app().tenxer.prompt.focused());
            press(&mut host, Key::Text(">".to_owned()), shift());
            assert_eq!(provider.count(), 1);
            assert_eq!(selected_name(&host).as_deref(), Some("alpha.mp4"));
            press(&mut host, Key::Escape, Mods::default());

            // Switching to a non-media file makes `<` / `>` a safe no-op.
            select(&mut host, &Location::local(folder.path().join("notes.txt")));
            provider.wait_for(&mut host, 1);
            provider.answer_as(
                1,
                "text/plain",
                PreviewContent::Text {
                    content: "plain text\n".to_owned(),
                    truncated: false,
                },
            );
            assert!(host.run_until(PATIENCE, |h| {
                matches!(h.app().preview.viewer, Viewer::Code(_))
            }));
            focus_view(&mut host);
            press(&mut host, Key::Text(">".to_owned()), shift());
            press(&mut host, Key::Text("<".to_owned()), shift());
            assert_eq!(selected_name(&host).as_deref(), Some("notes.txt"));

            // Closing the preview keeps `<` / `>` inert.
            press(&mut host, Key::Text("i".to_owned()), Mods::default());
            assert!(!crate::preview::is_open(host.app()));
            press(&mut host, Key::Text(">".to_owned()), shift());
            assert_eq!(selected_name(&host).as_deref(), Some("notes.txt"));
        },
    );
}

#[test]
fn listing_media_step_keys_do_not_fire_when_tenxer_mode_is_off() {
    hosted(
        MODULE,
        "media_tenxer::listing_media_step_keys_do_not_fire_when_tenxer_mode_is_off",
        |mut host| {
            let (provider, _folder) = open_pair(&mut host, "columns", false);
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(crate::columns::VIEW)
            );

            press(&mut host, Key::Text(">".to_owned()), shift());
            press(&mut host, Key::Text("<".to_owned()), shift());
            assert_eq!(provider.count(), 1);
            assert_eq!(selected_name(&host).as_deref(), Some("alpha.mp4"));
        },
    );
}

#[test]
fn live_tenxer_toggle_via_shortcut_and_settings_syncs_open_media_player_keys() {
    hosted(
        MODULE,
        "media_tenxer::live_tenxer_toggle_via_shortcut_and_settings_syncs_open_media_player_keys",
        |mut host| {
            let (provider, _folder) = open_pair(&mut host, "columns", false);
            assert_eq!(
                state(&host).map(MediaState::keys),
                Some(&MediaKeys::default_map())
            );

            // In default mode, plain `m` and `>` inside the focused player do nothing.
            focus_media_frame(&mut host);
            let muted_before = state(&host).expect("media").muted();
            press(&mut host, Key::Text("m".to_owned()), Mods::default());
            assert_eq!(state(&host).expect("media").muted(), muted_before);
            press(&mut host, Key::Text(">".to_owned()), shift());
            assert_eq!(provider.count(), 1);

            // Ctrl+Shift+M enables 10xer live and immediately switches the open player to MediaKeys::tenxer().
            press(&mut host, Key::Command('m'), ctrl_shift());
            assert!(shell::preferences(host.app()).tenxer_mode);
            assert_eq!(
                state(&host).map(MediaState::keys),
                Some(&MediaKeys::tenxer())
            );
            press(&mut host, Key::Text("m".to_owned()), Mods::default());
            assert_ne!(state(&host).expect("media").muted(), muted_before);
            press(&mut host, Key::Text(">".to_owned()), shift());
            answer_step(&mut host, &provider, 1, "beta.mp4");

            // Ctrl+Shift+M disables 10xer live and immediately switches the open player back to default_map().
            press(&mut host, Key::Command('m'), ctrl_shift());
            assert!(!shell::preferences(host.app()).tenxer_mode);
            assert_eq!(
                state(&host).map(MediaState::keys),
                Some(&MediaKeys::default_map())
            );
            focus_media_frame(&mut host);
            let muted_after = state(&host).expect("media").muted();
            press(&mut host, Key::Text("m".to_owned()), Mods::default());
            assert_eq!(state(&host).expect("media").muted(), muted_after);
            press(&mut host, Key::Text("<".to_owned()), shift());
            assert_eq!(provider.count(), 2);

            // Settings switch toggles 10xer ON and OFF live while the media preview stays open.
            toggle_settings_tenxer_switch(&mut host);
            assert!(shell::preferences(host.app()).tenxer_mode);
            assert_eq!(
                state(&host).map(MediaState::keys),
                Some(&MediaKeys::tenxer())
            );
            focus_media_frame(&mut host);
            press(&mut host, Key::Text("m".to_owned()), Mods::default());
            assert_ne!(state(&host).expect("media").muted(), muted_after);

            toggle_settings_tenxer_switch(&mut host);
            assert!(!shell::preferences(host.app()).tenxer_mode);
            assert_eq!(
                state(&host).map(MediaState::keys),
                Some(&MediaKeys::default_map())
            );
            focus_media_frame(&mut host);
            let muted_final = state(&host).expect("media").muted();
            press(&mut host, Key::Text("m".to_owned()), Mods::default());
            assert_eq!(state(&host).expect("media").muted(), muted_final);
        },
    );
}

#[test]
fn sibling_window_tenxer_toggle_syncs_open_media_player_keys() {
    in_own_process(
        &format!(
            "{MODULE}::media_tenxer::sibling_window_tenxer_toggle_syncs_open_media_player_keys"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            let (_provider, _folder) = open_pair(&mut second, "columns", false);
            assert_eq!(
                state(&second).map(MediaState::keys),
                Some(&MediaKeys::default_map())
            );

            // Toggle 10xer ON in Window A; Window B's open media player immediately updates on follow.
            press(&mut first, Key::Command('m'), ctrl_shift());
            assert!(shell::preferences(first.app()).tenxer_mode);
            second.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert!(shell::follow_another_window(app, tx));
            });
            while second.turn() {}
            assert_eq!(
                state(&second).map(MediaState::keys),
                Some(&MediaKeys::tenxer())
            );

            focus_media_frame(&mut second);
            let muted_before = state(&second).expect("media").muted();
            send_key(
                &mut second,
                KeyEvent {
                    key: Key::Text("m".to_owned()),
                    mods: Mods::default(),
                },
            );
            while second.turn() {}
            assert_ne!(state(&second).expect("media").muted(), muted_before);

            // Toggle 10xer OFF in Window A; Window B's open media player reverts to default_map().
            press(&mut first, Key::Command('m'), ctrl_shift());
            assert!(!shell::preferences(first.app()).tenxer_mode);
            second.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert!(shell::follow_another_window(app, tx));
            });
            while second.turn() {}
            assert_eq!(
                state(&second).map(MediaState::keys),
                Some(&MediaKeys::default_map())
            );

            focus_media_frame(&mut second);
            let muted_after = state(&second).expect("media").muted();
            send_key(
                &mut second,
                KeyEvent {
                    key: Key::Text("m".to_owned()),
                    mods: Mods::default(),
                },
            );
            while second.turn() {}
            assert_eq!(state(&second).expect("media").muted(), muted_after);
        },
    );
}
