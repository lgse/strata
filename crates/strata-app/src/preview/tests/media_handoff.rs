// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, KeyEvent, Mods};
use strata_components::media_player::{MediaCommand, MediaState, Seek};
use strata_core::model::Location;
use strata_preview::sandbox::media::Session;

use super::{media_state as state, wait_media as shows, *};
use crate::{
    host::offscreen::Offscreen,
    preview::{
        media::{self, START_DECODER},
        prepare_handoff, session,
    },
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process, send_key},
};

fn media_cmd(h: &mut Offscreen, cmd: MediaCommand) {
    h.runtime()
        .update(move |a, tx| assert!(media::command(a, cmd, tx), "{cmd:?}"));
    h.turn();
}
fn seek_to(h: &mut Offscreen, at: Duration) {
    media_cmd(h, MediaCommand::Seek(Seek::Start));
    if !at.is_zero() {
        media_cmd(h, MediaCommand::Seek(Seek::Forward(at)));
    }
    shows(h, |s| s.position() == at && s.has_frame(), "sought");
}
fn call_handoff(h: &mut Offscreen, loc: &Location) -> Option<Duration> {
    let (loc, res) = (loc.clone(), Rc::new(RefCell::new(None)));
    let slot = res.clone();
    h.runtime()
        .update(move |a, tx| *slot.borrow_mut() = prepare_handoff(a, &loc, tx));
    h.turn();
    *res.borrow()
}
fn set_video_app(mimeapps: &Path, desktop: &str) {
    std::fs::write(
        mimeapps,
        format!("[Default Applications]\nvideo/mp4={desktop};\n"),
    )
    .unwrap();
}
fn install_fake_players() -> (PathBuf, PathBuf, PathBuf) {
    let (data, config) = (glib::user_data_dir(), glib::user_config_dir());
    let (apps, bin) = (data.join("applications"), data.join("bin"));
    for d in [&apps, &bin, &config] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (mpv_log, vlc_log) = (data.join("mpv.log"), data.join("vlc.log"));
    for (name, log, desktop) in [
        ("mpv", &mpv_log, "strata-fake-mpv.desktop"),
        ("vlc", &vlc_log, "strata-fake-vlc.desktop"),
    ] {
        let sh = bin.join(name);
        std::fs::write(
            &sh,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(apps.join(desktop), format!("[Desktop Entry]\nType=Application\nName={name}\nExec={} %U\nMimeType=video/mp4;audio/mpeg;\n", sh.display())).unwrap();
    }
    let mimeapps = config.join("mimeapps.list");
    set_video_app(&mimeapps, "strata-fake-mpv.desktop");
    (mpv_log, vlc_log, mimeapps)
}
/// Clicks without waiting for the window to go quiet, which a playing clip may never let it do.
fn click_while_playing(h: &mut Offscreen, key: &str) {
    let (x, y) = element_center(h, key);
    let runtime = h.runtime();
    runtime.pointer_move(x, y);
    runtime.pointer_down(x, y);
    h.turn();
    h.runtime().pointer_up(x, y);
}
fn key_while_playing(h: &mut Offscreen, key: Key) {
    send_key(
        h,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    h.turn();
}
fn wait_log(h: &mut Offscreen, log: &Path) -> String {
    assert!(h.run_until(PATIENCE, |_| {
        std::fs::read_to_string(log).is_ok_and(|c| !c.is_empty())
    }));
    std::fs::read_to_string(log).unwrap()
}

hosted_test!(
    prepare_handoff_positions_and_external_open_autoplay_hold,
    |h| {
        START_DECODER.set(Some(video_10s as fn(_, _) -> Result<Session, String>));
        let files = [
            ("clip.mp4", MP4),
            ("other.mp4", MP4),
            ("song.mp3", MP3),
            ("a.mp4", MP4),
            ("b.mp4", MP4),
            ("c.mp4", MP4),
            ("d.mp4", MP4),
        ];
        let (p, dir) = open_media(&mut h, &files, "clip.mp4", "video/mp4");
        let loc = |n: &str| Location::local(dir.path().join(n));
        let entry = |h: &Offscreen, n: &str| {
            (0..)
                .map_while(|i| h.app().browser().entry_at(0, i))
                .find(|e| e.display_name == n)
                .unwrap()
        };

        shows(
            &mut h,
            |s| s.has_frame() && s.duration() == Some(Duration::from_secs(10)),
            "ready",
        );
        media_cmd(&mut h, MediaCommand::PlayPause);
        shows(&mut h, MediaState::playing, "playing");

        // Foreign ignored; first & last second -> None; mid-clip -> timestamp; pauses playback.
        assert_eq!(call_handoff(&mut h, &loc("other.mp4")), None);
        assert!(state(&h).is_some_and(MediaState::playing));
        assert_eq!(call_handoff(&mut h, &loc("clip.mp4")), None);
        shows(&mut h, |s| !s.playing(), "paused");

        seek_to(&mut h, Duration::from_secs(5));
        media_cmd(&mut h, MediaCommand::PlayPause);
        shows(&mut h, MediaState::playing, "playing 5s");
        let mid = call_handoff(&mut h, &loc("clip.mp4")).unwrap();
        assert!((Duration::from_secs(5)..Duration::from_secs(6)).contains(&mid));
        shows(&mut h, |s| !s.playing(), "paused mid");

        seek_to(&mut h, Duration::from_millis(9_500));
        assert_eq!(call_handoff(&mut h, &loc("clip.mp4")), None);

        // Audio pauses and always opens from start.
        START_DECODER.set(Some(audio_10s));
        select(&mut h, &loc("song.mp3"));
        answer_media(&mut h, &p, 1, "song.mp3", "audio/mpeg", false);
        shows(
            &mut h,
            |s| s.duration() == Some(Duration::from_secs(10)),
            "audio",
        );
        media_cmd(
            &mut h,
            MediaCommand::Seek(Seek::Forward(Duration::from_secs(5))),
        );
        media_cmd(&mut h, MediaCommand::PlayPause);
        shows(&mut h, MediaState::playing, "audio playing");
        assert_eq!(call_handoff(&mut h, &loc("song.mp3")), None);
        shows(&mut h, |s| !s.playing(), "audio paused");

        // External open mid-load or during debounce holds autoplay; manual play or file switch lifts hold.
        START_DECODER.set(Some(video_10s));
        set_prefs(&mut h, |p| p.preview_autoplay = true);

        let a = entry(&h, "a.mp4");
        h.runtime()
            .update(move |app, tx| session::show(app, a, Some(0), tx));
        p.wait_for(&mut h, 2);
        assert_eq!(call_handoff(&mut h, &loc("a.mp4")), None);
        p.answer_as(2, "video/mp4", sandboxed(dir.path().join("a.mp4"), false));
        shows(&mut h, |s| s.clip().name == "a.mp4" && s.has_frame(), "a");
        assert!(state(&h).is_some_and(|s| !s.playing()));

        let b = entry(&h, "b.mp4");
        let b2 = b.clone();
        h.runtime()
            .update(move |app, tx| session::show_after_focus_change(app, b, Some(0), tx));
        assert_eq!(call_handoff(&mut h, &loc("b.mp4")), None);
        answer_media(&mut h, &p, 3, "b.mp4", "video/mp4", false);
        shows(&mut h, |s| s.clip().name == "b.mp4" && s.has_frame(), "b");
        assert!(state(&h).is_some_and(|s| !s.playing()));

        media_cmd(&mut h, MediaCommand::PlayPause);
        shows(&mut h, MediaState::playing, "lifts hold");
        h.runtime().update(move |app, tx| {
            session::close(app, tx);
            session::show(app, b2, Some(0), tx);
        });
        answer_media(&mut h, &p, 4, "b.mp4", "video/mp4", false);
        shows(
            &mut h,
            |s| s.has_frame() && s.playing(),
            "re-shown b autoplays",
        );

        let (c, d) = (entry(&h, "c.mp4"), entry(&h, "d.mp4"));
        h.runtime()
            .update(move |app, tx| session::show(app, c, Some(0), tx));
        p.wait_for(&mut h, 5);
        assert_eq!(call_handoff(&mut h, &loc("c.mp4")), None);
        h.runtime()
            .update(move |app, tx| session::show(app, d, Some(0), tx));
        answer_media(&mut h, &p, 6, "d.mp4", "video/mp4", false);
        shows(
            &mut h,
            |s| s.clip().name == "d.mp4" && s.has_frame() && s.playing(),
            "d autoplays",
        );
        START_DECODER.set(None);
    }
);

#[test]
fn external_handoff_passes_start_flag_to_mpv_and_vlc() {
    let data_dirs = tempfile::tempdir().unwrap();
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", data_dirs.path().join("mime")).unwrap();
    }
    in_own_process(
        &format!("{MODULE}::media_handoff::external_handoff_passes_start_flag_to_mpv_and_vlc"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            let (mpv_log, vlc_log, mimeapps) = install_fake_players();
            let ui = UiThread::claim().unwrap();
            let mut h = Offscreen::new(ui, startup::load_settings());
            START_DECODER.set(Some(video_10s));
            let (_p, dir) = open_media(&mut h, &[("clip.mp4", MP4)], "clip.mp4", "video/mp4");
            let clip = Location::local(dir.path().join("clip.mp4"));
            shows(
                &mut h,
                |s| s.has_frame() && s.duration() == Some(Duration::from_secs(10)),
                "ready",
            );

            let check_open = |h: &mut Offscreen,
                              log: &Path,
                              at: Duration,
                              expect_flag: Option<&str>,
                              trigger: &dyn Fn(&mut Offscreen)| {
                let _ = std::fs::remove_file(log);
                seek_to(h, at);
                if expect_flag.is_some() {
                    media_cmd(h, MediaCommand::PlayPause);
                    shows(h, MediaState::playing, "playing");
                }
                trigger(h);
                let args = wait_log(h, log);
                assert!(args.contains("clip.mp4"), "{args:?}");
                match expect_flag {
                    Some(f) => {
                        assert!(args.contains(f), "{args:?}");
                        shows(h, |s| !s.playing(), "paused");
                    }
                    None => assert!(!args.contains("--start-time="), "{args:?}"),
                }
            };

            // 1. Enter on focused frame & header Open -> mpv --start=N.
            check_open(
                &mut h,
                &mpv_log,
                Duration::from_secs(5),
                Some("--start=5."),
                &|h| {
                    key_while_playing(h, Key::Right);
                    key_while_playing(h, Key::Enter);
                },
            );
            check_open(
                &mut h,
                &mpv_log,
                Duration::from_secs(4),
                Some("--start=4."),
                &|h| click_while_playing(h, "preview-open"),
            );

            // 2. Listing open -> VLC --start-time=6.; near-start omits flag.
            set_video_app(&mimeapps, "strata-fake-vlc.desktop");
            check_open(
                &mut h,
                &vlc_log,
                Duration::from_secs(6),
                Some("--start-time=6."),
                &|h| {
                    let c = clip.clone();
                    h.runtime().update(move |a, tx| {
                        a.browser.open_location(c);
                        shell::settle(a, tx);
                    });
                },
            );
            check_open(&mut h, &vlc_log, Duration::from_millis(500), None, &|h| {
                click_key(h, "preview-open");
            });
            START_DECODER.set(None);
        },
    );
}
