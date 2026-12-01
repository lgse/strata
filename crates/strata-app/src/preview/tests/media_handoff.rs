// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::media_player::{MediaCommand, MediaState, Seek};
use strata_core::model::Location;
use strata_fs::services::{MediaPreviewSize, PreviewContent, SandboxedMedia};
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
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest},
    preview::{
        media::{self, START_DECODER},
        prepare_handoff, session,
    },
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, hosted, in_own_process, send_key},
};

/// Minimal MP4 ftyp header bytes so GIO detects `video/mp4`.
const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";

/// Minimal ID3v2 header bytes so GIO detects `audio/mpeg`.
const MP3: &str = "ID3\x03\0\0\0\0\0\0";

fn state(host: &Offscreen) -> Option<&MediaState> {
    match &host.app().preview.viewer {
        Viewer::Media(media) => Some(&media.state),
        _ => None,
    }
}

fn shows(host: &mut Offscreen, done: impl Fn(&MediaState) -> bool, what: &str) {
    let shown = host.run_until(PATIENCE, |host| state(host).is_some_and(&done));
    assert!(
        shown,
        "media player: {what}: {:?}",
        state(host).map(|s| (s.playing(), s.position(), s.duration(), s.has_frame()))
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

fn open_media(
    host: &mut Offscreen,
    files: &[(&str, &str)],
    name: &str,
    content_type: &str,
) -> (Recorded, tempfile::TempDir) {
    let provider = Recorded::default();
    install(host, &provider);
    let folder = listed_with(host, files);
    disable_auto_preview(host);
    select(host, &Location::local(folder.path().join(name)));
    focus_view(host);
    space(host);
    provider.wait_for(host, 0);
    provider.answer_as(0, content_type, sandboxed(folder.path().join(name)));
    (provider, folder)
}

fn run_media_command(host: &mut Offscreen, command: MediaCommand) {
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        assert!(
            media::command(app, command, tx),
            "media command {command:?}"
        );
    });
    host.turn();
}

fn seek_to(host: &mut Offscreen, at: Duration) {
    run_media_command(host, MediaCommand::Seek(Seek::Start));
    if !at.is_zero() {
        run_media_command(host, MediaCommand::Seek(Seek::Forward(at)));
    }
    shows(
        host,
        |s| s.position() == at && s.has_frame(),
        "settled at sought position",
    );
}

fn call_prepare_handoff(host: &mut Offscreen, location: &Location) -> Option<Duration> {
    let location = location.clone();
    let result = Rc::new(RefCell::new(None));
    let slot = result.clone();
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        *slot.borrow_mut() = prepare_handoff(app, &location, tx);
    });
    host.turn();
    *result.borrow()
}

fn click(host: &mut Offscreen, key: &str) {
    let el = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key:?}"));
    let [x, y, w, h] = el.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    while host.turn() {}
}

fn hosted_with_video_players(name: &str, run: impl FnOnce(Offscreen, PathBuf, PathBuf, PathBuf)) {
    let data_dirs = tempfile::tempdir().expect("isolated XDG_DATA_DIRS");
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", data_dirs.path().join("mime"))
            .expect("link mime database");
    }
    in_own_process(
        &format!("{MODULE}::{name}"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            let (mpv_log, vlc_log, mimeapps) = install_fake_players();
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            run(Offscreen::new(ui, settings), mpv_log, vlc_log, mimeapps);
        },
    );
}

fn install_fake_players() -> (PathBuf, PathBuf, PathBuf) {
    let data = glib::user_data_dir();
    let apps = data.join("applications");
    let bin = data.join("bin");
    let config = glib::user_config_dir();
    std::fs::create_dir_all(&apps).expect("applications dir");
    std::fs::create_dir_all(&bin).expect("bin dir");
    std::fs::create_dir_all(&config).expect("config dir");

    let mpv_log = data.join("mpv.log");
    let vlc_log = data.join("vlc.log");
    for (player, log, desktop) in [
        ("mpv", &mpv_log, "strata-fake-mpv.desktop"),
        ("vlc", &vlc_log, "strata-fake-vlc.desktop"),
    ] {
        let script = bin.join(player);
        std::fs::write(
            &script,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n", log.display()),
        )
        .expect("player script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(
            apps.join(desktop),
            format!(
                "[Desktop Entry]\nType=Application\nName={player}\nExec={} %U\nMimeType=video/mp4;audio/mpeg;\n",
                script.display()
            ),
        )
        .expect("desktop file");
    }

    let mimeapps = config.join("mimeapps.list");
    set_default_video_desktop(&mimeapps, "strata-fake-mpv.desktop");
    (mpv_log, vlc_log, mimeapps)
}

fn set_default_video_desktop(mimeapps: &Path, desktop: &str) {
    std::fs::write(
        mimeapps,
        format!("[Default Applications]\nvideo/mp4={desktop};\n"),
    )
    .expect("mimeapps.list");
}

fn wait_for_log(host: &mut Offscreen, log: &Path) -> String {
    let written = host.run_until(PATIENCE, |_| {
        std::fs::read_to_string(log).is_ok_and(|content| !content.is_empty())
    });
    assert!(written, "external player wrote log at {}", log.display());
    std::fs::read_to_string(log).expect("recorded player args")
}

#[test]
fn handoffs_pause_shown_media_and_report_positions_away_from_ends() {
    hosted(
        MODULE,
        "media_handoff::handoffs_pause_shown_media_and_report_positions_away_from_ends",
        |mut host| {
            START_DECODER.set(Some(ten_second_video));
            let files = [("clip.mp4", MP4), ("other.mp4", MP4), ("song.mp3", MP3)];
            let (provider, folder) = open_media(&mut host, &files, "clip.mp4", "video/mp4");
            let clip = Location::local(folder.path().join("clip.mp4"));
            let other = Location::local(folder.path().join("other.mp4"));
            let song = Location::local(folder.path().join("song.mp3"));

            shows(
                &mut host,
                |s| s.has_frame() && s.duration() == Some(Duration::from_secs(10)),
                "video ready",
            );
            run_media_command(&mut host, MediaCommand::PlayPause);
            shows(&mut host, MediaState::playing, "video playing");

            assert_eq!(
                call_prepare_handoff(&mut host, &other),
                None,
                "only the previewed file hands off"
            );
            assert!(
                state(&host).is_some_and(MediaState::playing),
                "a foreign location leaves playback alone"
            );

            assert_eq!(
                call_prepare_handoff(&mut host, &clip),
                None,
                "the first second opens from the start"
            );
            shows(&mut host, |s| !s.playing(), "preview pauses for handoff");

            seek_to(&mut host, Duration::from_secs(5));
            run_media_command(&mut host, MediaCommand::PlayPause);
            shows(&mut host, MediaState::playing, "playing at 5s");
            let mid = call_prepare_handoff(&mut host, &clip).expect("mid-clip handoff position");
            assert!(
                mid >= Duration::from_secs(5) && mid < Duration::from_secs(6),
                "expected handoff near 5s, got {mid:?}"
            );
            shows(&mut host, |s| !s.playing(), "paused after mid-clip handoff");

            seek_to(&mut host, Duration::from_millis(9_500));
            assert_eq!(
                call_prepare_handoff(&mut host, &clip),
                None,
                "the last second opens from the start"
            );

            START_DECODER.set(Some(ten_second_audio));
            select(&mut host, &song);
            provider.wait_for(&mut host, 1);
            provider.answer_as(1, "audio/mpeg", sandboxed(folder.path().join("song.mp3")));
            shows(
                &mut host,
                |s| s.duration() == Some(Duration::from_secs(10)),
                "audio ready",
            );
            run_media_command(
                &mut host,
                MediaCommand::Seek(Seek::Forward(Duration::from_secs(5))),
            );
            run_media_command(&mut host, MediaCommand::PlayPause);
            shows(&mut host, MediaState::playing, "audio playing");
            assert_eq!(
                call_prepare_handoff(&mut host, &song),
                None,
                "audio always opens from the start"
            );
            shows(&mut host, |s| !s.playing(), "audio pauses for handoff");
            START_DECODER.set(None);
        },
    );
}

#[test]
fn external_handoff_passes_start_flag_via_player_header_and_listing() {
    hosted_with_video_players(
        "media_handoff::external_handoff_passes_start_flag_via_player_header_and_listing",
        |mut host, mpv_log, vlc_log, mimeapps| {
            START_DECODER.set(Some(ten_second_video));
            let (_provider, folder) =
                open_media(&mut host, &[("clip.mp4", MP4)], "clip.mp4", "video/mp4");
            let clip = Location::local(folder.path().join("clip.mp4"));
            shows(
                &mut host,
                |s| s.has_frame() && s.duration() == Some(Duration::from_secs(10)),
                "video ready",
            );

            // 1. Pressing Enter on the focused video frame (MediaIntent::HandOff) hands off to mpv.
            seek_to(&mut host, Duration::from_secs(5));
            run_media_command(&mut host, MediaCommand::PlayPause);
            shows(&mut host, MediaState::playing, "playing before frame Enter");
            press(&mut host, Key::Right, Mods::default());
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            let args = wait_for_log(&mut host, &mpv_log);
            assert!(
                args.contains("--start=5."),
                "mpv received start timestamp on frame Enter: {args:?}"
            );
            assert!(
                args.contains("clip.mp4"),
                "mpv received clip path: {args:?}"
            );
            shows(
                &mut host,
                |s| !s.playing(),
                "paused after frame Enter handoff",
            );

            // 2. Clicking the preview header Open button hands off the position to mpv.
            std::fs::remove_file(&mpv_log).expect("clear mpv log");
            seek_to(&mut host, Duration::from_secs(4));
            run_media_command(&mut host, MediaCommand::PlayPause);
            shows(&mut host, MediaState::playing, "playing before header Open");
            click(&mut host, "preview-open");
            let args = wait_for_log(&mut host, &mpv_log);
            assert!(
                args.contains("--start=4."),
                "mpv received start timestamp on header Open: {args:?}"
            );
            assert!(
                args.contains("clip.mp4"),
                "mpv received clip path: {args:?}"
            );
            shows(&mut host, |s| !s.playing(), "paused after header Open");

            // 3. Listing activation (OpenRequested) pauses preview and passes --start-time to VLC.
            set_default_video_desktop(&mimeapps, "strata-fake-vlc.desktop");
            seek_to(&mut host, Duration::from_secs(6));
            run_media_command(&mut host, MediaCommand::PlayPause);
            shows(
                &mut host,
                MediaState::playing,
                "playing before listing open",
            );
            let open_clip = clip.clone();
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                app.browser.open_location(open_clip);
                shell::settle(app, tx);
            });
            let args = wait_for_log(&mut host, &vlc_log);
            assert!(
                args.contains("--start-time=6."),
                "vlc received --start-time on listing activation: {args:?}"
            );
            assert!(
                args.contains("clip.mp4"),
                "vlc received clip path: {args:?}"
            );
            shows(
                &mut host,
                |s| !s.playing(),
                "paused after listing activation",
            );

            // 4. Near start (<= 1s) opens without a start flag.
            std::fs::remove_file(&vlc_log).expect("clear vlc log");
            seek_to(&mut host, Duration::from_millis(500));
            click(&mut host, "preview-open");
            let args = wait_for_log(&mut host, &vlc_log);
            assert!(
                !args.contains("--start-time="),
                "near-start open omits --start-time: {args:?}"
            );
            assert!(
                args.contains("clip.mp4"),
                "vlc received clip path: {args:?}"
            );
            START_DECODER.set(None);
        },
    );
}

#[test]
fn files_opened_externally_stay_paused_when_their_preview_lands() {
    hosted(
        MODULE,
        "media_handoff::files_opened_externally_stay_paused_when_their_preview_lands",
        |mut host| {
            START_DECODER.set(Some(ten_second_video));
            let provider = Recorded::default();
            install(&mut host, &provider);
            let files = [
                ("a.mp4", MP4),
                ("b.mp4", MP4),
                ("c.mp4", MP4),
                ("d.mp4", MP4),
            ];
            let folder = listed_with(&mut host, &files);
            disable_auto_preview(&mut host);
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|prefs| prefs.preview_autoplay = true);
            });
            while host.turn() {}

            let loc = |name: &str| Location::local(folder.path().join(name));
            let entry = |host: &Offscreen, name: &str| {
                (0..)
                    .map_while(|pos| host.app().browser().entry_at(0, pos))
                    .find(|e| e.display_name == name)
                    .expect("listed entry")
            };

            // 1. Opening a video while its preview load is in flight holds autoplay.
            let a_entry = entry(&host, "a.mp4");
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                session::show(app, a_entry, Some(0), tx);
            });
            provider.wait_for(&mut host, 0);
            assert_eq!(call_prepare_handoff(&mut host, &loc("a.mp4")), None);
            provider.answer_as(0, "video/mp4", sandboxed(folder.path().join("a.mp4")));
            shows(&mut host, MediaState::has_frame, "a.mp4 ready");
            assert!(
                state(&host).is_some_and(|s| !s.playing()),
                "video opened mid-load must not autoplay"
            );

            // 2. Opening a video during the 75 ms focus-change debounce also holds autoplay.
            let b_entry = entry(&host, "b.mp4");
            let b_entry_reopen = b_entry.clone();
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                session::show_after_focus_change(app, b_entry, Some(0), tx);
            });
            assert_eq!(call_prepare_handoff(&mut host, &loc("b.mp4")), None);
            provider.wait_for(&mut host, 1);
            provider.answer_as(1, "video/mp4", sandboxed(folder.path().join("b.mp4")));
            shows(&mut host, MediaState::has_frame, "b.mp4 ready");
            assert!(
                state(&host).is_some_and(|s| !s.playing()),
                "debounced double-click target must not autoplay"
            );

            // 3. Playing by hand lifts the hold, so closing and re-showing autoplays again.
            run_media_command(&mut host, MediaCommand::PlayPause);
            shows(&mut host, MediaState::playing, "manual play lifts the hold");
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                session::close(app, tx);
                session::show(app, b_entry_reopen, Some(0), tx);
            });
            provider.wait_for(&mut host, 2);
            provider.answer_as(2, "video/mp4", sandboxed(folder.path().join("b.mp4")));
            shows(
                &mut host,
                |s| s.has_frame() && s.playing(),
                "re-shown video autoplays after manual play lifted the hold",
            );

            // 4. Switching to another file lifts the hold for that file.
            let c_entry = entry(&host, "c.mp4");
            let d_entry = entry(&host, "d.mp4");
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                session::show(app, c_entry, Some(0), tx);
            });
            provider.wait_for(&mut host, 3);
            assert_eq!(call_prepare_handoff(&mut host, &loc("c.mp4")), None);
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                session::show(app, d_entry, Some(0), tx);
            });
            provider.wait_for(&mut host, 4);
            provider.answer_as(4, "video/mp4", sandboxed(folder.path().join("d.mp4")));
            shows(
                &mut host,
                |s| s.has_frame() && s.playing(),
                "moving to another file lifts the autoplay hold",
            );
            START_DECODER.set(None);
        },
    );
}

#[test]
fn chooser_mode_blocks_media_handoff_launch() {
    let data_dirs = tempfile::tempdir().expect("isolated XDG_DATA_DIRS");
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", data_dirs.path().join("mime"))
            .expect("link mime database");
    }
    in_own_process(
        &format!("{MODULE}::media_handoff::chooser_mode_blocks_media_handoff_launch"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            let (mpv_log, _, _) = install_fake_players();
            let folder = tempfile::tempdir().expect("folder");
            std::fs::write(folder.path().join("clip.mp4"), MP4).expect("clip");
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("UI thread");
            let chosen = Rc::new(RefCell::new(None));
            let slot = chosen.clone();
            let request = ChooserRequest {
                token: "media-handoff-chooser".into(),
                title: "Choose".into(),
                accept_label: "Open".into(),
                modal: true,
                parent: None,
                parent_size_hint: None,
                initial_directory: folder.path().to_path_buf(),
                kind: ChooserKind::Open {
                    multiple: false,
                    directory: false,
                },
                filters: Vec::new(),
                current_filter: None,
                choices: Vec::new(),
            };
            let app = App::new_chooser(
                &ui,
                settings,
                (
                    request,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(move |res| *slot.borrow_mut() = Some(res)),
                ),
            );
            let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
            host.app().open(Location::local(folder.path()));
            assert!(
                host.run_until(PATIENCE, |h| h
                    .app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some()),
                "chooser listing"
            );
            while host.turn() {}
            disable_auto_preview(&mut host);

            START_DECODER.set(Some(ten_second_video));
            let provider = Recorded::default();
            install(&mut host, &provider);
            let clip = Location::local(folder.path().join("clip.mp4"));
            select(&mut host, &clip);
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(0, "video/mp4", sandboxed(folder.path().join("clip.mp4")));
            shows(
                &mut host,
                |s| s.has_frame() && s.duration() == Some(Duration::from_secs(10)),
                "video ready in chooser",
            );
            seek_to(&mut host, Duration::from_secs(5));
            run_media_command(&mut host, MediaCommand::HandOff);
            for _ in 0..5 {
                host.turn();
            }
            START_DECODER.set(None);
            assert!(
                !mpv_log.exists(),
                "chooser mode must not launch external player on HandOff"
            );
            assert!(
                chosen.borrow().is_none(),
                "chooser mode must not accept on HandOff"
            );
        },
    );
}
