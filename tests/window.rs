// SPDX-License-Identifier: MIT

#[path = "../crates/strata-platform/tests/support/mod.rs"]
#[expect(dead_code, reason = "shared strata-platform session harness")]
#[expect(
    unexpected_cfgs,
    unused_imports,
    reason = "strata-platform feature-gated helpers"
)]
mod support;

mod window {
    mod portal;
    #[cfg(feature = "qa")]
    mod qa;

    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use crate::support::{Display, Proc, Session, Window};

    fn wait_log(app: &Proc, from: usize, needle: &str) {
        app.wait_for(from, needle, |l| l.contains(needle).then_some(()));
    }

    fn wait_lists(app: &Proc, from: usize, rows: usize, folder: &str) {
        wait_log(
            app,
            from,
            &format!("the Columns view lists {rows} rows of {folder}"),
        );
    }

    fn wait_win(s: &Session, pid: u32, title: &str) -> Window {
        s.wait_window_where(title, |w| w.pid == pid && w.title == title)
    }

    fn kill(s: &Session, id: i64) {
        s.sway_command(&format!("[con_id={id}] kill"));
    }

    fn spawn_strata(s: &Session, name: &str, folder: Option<&Path>) -> Proc {
        let mut cmd = s.command(env!("CARGO_BIN_EXE_strata"), Display::Wayland);
        if let Some(f) = folder {
            cmd.arg(f);
        }
        cmd.env("RUST_LOG", "strata_app=trace,strata_core=info");
        cmd.env("NO_COLOR", "1");
        s.spawn(name, cmd)
    }

    fn suppress_prompts(s: &Session) {
        let dir = s.runtime_dir().join("home/.config/strata");
        std::fs::create_dir_all(&dir).expect("config");
        let path = dir.join("settings.toml");
        let prev = std::fs::read_to_string(&path).unwrap_or_default();
        if !prev.contains("check_for_updates") {
            std::fs::write(&path, format!("check_for_updates = false\n{prev}")).expect("settings");
        }
    }

    fn launch(s: &Session, folders: &[&str]) -> (Proc, Window, PathBuf) {
        suppress_prompts(s);
        let folder = s.runtime_dir().join("home/Projects");
        for name in folders {
            std::fs::create_dir_all(folder.join(name)).expect("folder");
        }
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("notes.txt"), "notes").expect("file");
        let app = spawn_strata(s, "strata", Some(&folder));
        let win = wait_win(s, app.pid(), "Projects — Strata");
        wait_log(&app, 0, "browser events reached the interface");
        wait_lists(&app, 0, folders.len() + 1, "Projects");
        (app, win, folder)
    }

    fn change_reaches_poll(app: &Proc, folder: &Path, name: &str) -> Duration {
        std::thread::sleep(Duration::from_millis(500));
        let before = app.line_count();
        let started = Instant::now();
        std::fs::write(folder.join(name), name).expect("file");
        wait_log(app, before, "browser events reached the interface");
        started.elapsed()
    }

    #[test]
    #[ignore = "needs a private session: mise run test-platform"]
    fn window_navigation_cover_handoff_background_watch_and_settings_sync() {
        let s = Session::start();
        let projects = s.runtime_dir().join("home/Projects");
        std::fs::create_dir_all(&projects).expect("folder");
        std::fs::write(projects.join(".dotfile"), "hidden").expect("file");
        let (mut app, win, folder) = launch(&s, &["alpha", "beta"]);
        assert_eq!(win.app_id.as_deref(), Some("io.github.lgse.Strata"));
        wait_log(&app, 0, "application window presented");
        wait_log(&app, 0, "first directory batch rendered entries=3 ");
        std::fs::write(folder.join("beta/inside.txt"), "inside").expect("file");

        s.wait_window_where("focused", |w| w.id == win.id && w.focused);
        let before = app.line_count();
        s.input().key("Down");
        wait_lists(&app, before, 1, "beta");

        let shown = change_reaches_poll(&app, &folder, "shown.txt");
        wait_lists(&app, 0, 4, "Projects");

        let cover = s.peer(Display::Wayland);
        cover.map("cover");
        let covering = s.wait_window(cover.pid());
        s.sway_command(&format!("[con_id={}] fullscreen enable", covering.id));
        s.wait_window_where("cover", |w| w.id == covering.id && w.focused);
        let covered = change_reaches_poll(&app, &folder, "covered.txt");
        assert!(covered < shown + Duration::from_millis(300));
        kill(&s, covering.id);

        let other = s.runtime_dir().join("home/Other");
        std::fs::create_dir_all(&other).expect("other");
        std::fs::write(other.join("plans.txt"), "plans").expect("plans");
        assert!(
            spawn_strata(&s, "later", Some(&other))
                .wait_exit()
                .success()
        );
        let second = wait_win(&s, app.pid(), "Other — Strata");
        wait_lists(&app, 0, 1, "Other");

        s.focus(&win);
        let _ = change_reaches_poll(&app, &other, "later.txt");
        wait_lists(&app, 0, 2, "Other");
        std::thread::sleep(Duration::from_millis(500));
        let before = app.line_count();
        s.input().key("ctrl+h");
        wait_log(
            &app,
            before,
            "followed another window's change of the settings",
        );

        kill(&s, win.id);
        let _ = change_reaches_poll(&app, &other, "after-close.txt");
        wait_lists(&app, 0, 3, "Other");
        kill(&s, second.id);
        assert!(app.wait_exit().success());
    }

    #[test]
    #[ignore = "needs a private session: mise run test-platform"]
    fn close_requested_by_wm_waits_for_running_custom_action_job() {
        let s = Session::start();
        let cfg = s.runtime_dir().join("home/.config/strata");
        let act = cfg.join("actions/wait");
        std::fs::create_dir_all(&act).expect("action");
        let manifest = "schema_version = 1\nid = \"wait\"\nname = \"Wait\"\nmenu = \"top\"\n[when]\nkinds = [\"file\", \"folder\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sleep\"\nargs = [\"3\"]\n";
        std::fs::write(act.join("action.toml"), manifest).expect("action");
        std::fs::write(
            cfg.join("settings.toml"),
            "[keymap.default]\n\"custom_action.1\" = [\"F9\"]\n",
        )
        .expect("settings");
        let (mut app, win, _) = launch(&s, &[]);
        std::thread::sleep(Duration::from_millis(1000));
        let before = app.line_count();
        s.input().key("F9");
        wait_log(&app, before, "a custom action's job was queued");

        let before = app.line_count();
        kill(&s, win.id);
        wait_log(&app, before, "the window manager's close was refused");
        std::thread::sleep(Duration::from_millis(200));
        let pid = app.pid();
        s.wait_window_where("stays open", |w| w.pid == pid && w.id == win.id);
        std::thread::sleep(Duration::from_millis(3300));
        kill(&s, win.id);
        assert!(app.wait_exit().success());
    }

    #[test]
    #[ignore = "needs a private session: mise run test-platform"]
    fn plain_launch_flushes_and_restores_tabs_across_restart() {
        let s = Session::start();
        suppress_prompts(&s);
        let alpha = s.runtime_dir().join("home/alpha");
        std::fs::create_dir_all(&alpha).expect("alpha");
        std::fs::write(alpha.join("notes.txt"), "notes").expect("file");

        let mut app = spawn_strata(&s, "first", None);
        let win = wait_win(&s, app.pid(), "~ — Strata");
        s.wait_window_where("focused", |w| w.id == win.id && w.focused);
        wait_lists(&app, 0, 1, "home");
        s.input().key("ctrl+Return");
        s.wait_window_where("tab 2", |w| w.id == win.id && w.title == "alpha — Strata");
        wait_lists(&app, 0, 1, "alpha");
        kill(&s, win.id);
        assert!(app.wait_exit().success());

        let restored = spawn_strata(&s, "second", None);
        let reopened = wait_win(&s, restored.pid(), "alpha — Strata");
        s.wait_window_where("focused", |w| w.id == reopened.id && w.focused);
        wait_lists(&restored, 0, 1, "alpha");
        s.input().key("ctrl+shift+1");
        s.wait_window_where("tab 1", |w| w.id == reopened.id && w.title == "~ — Strata");
    }
}
