// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{contract::Rect, dialog::Tone};
use strata_core::model::Location;
use strata_kit::icons::IconName;

use super::{
    Emulator, OMARCHY_PRESENTATION_LAUNCHER,
    launcher::{PREFERRED_LAUNCHER, preferred_command, spawn_reaped_receiver},
    omarchy_presentation_command, open_focused_folder,
};
use crate::{
    App,
    commands::{self, Holds, On, Outcome, Situation},
    error_dialog::{self, Error},
    host::offscreen::Offscreen,
    menus::{self, Request},
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, in_own_process,
        remote::{RemoteFileSource, remote_directory_entry},
        send_key,
    },
};

const MODULE: &str = "terminal::tests";

fn launches(log: &Path) -> Vec<PathBuf> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t').map(|(d, _)| PathBuf::from(d)))
        .collect()
}
fn expect_launch(h: &mut Offscreen, log: &Path, count: usize, expected: &Path) {
    assert!(
        h.run_until(PATIENCE, |_| launches(log).len() == count)
            && launches(log)[count - 1] == expected
    );
}
fn open_and_list(h: &mut Offscreen, target: Location, n: usize) {
    h.app().open(target.clone());
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0).as_ref() == Some(&target)
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total == n)
    }));
    while h.turn() {}
}
fn key(h: &mut Offscreen, k: Key, mods: Mods) {
    send_key(h, KeyEvent { key: k, mods });
    while h.turn() {}
}
fn ctrl_alt_t(h: &mut Offscreen) {
    key(
        h,
        Key::Command('t'),
        Mods {
            ctrl: true,
            cmd: true,
            alt: true,
            ..Mods::default()
        },
    );
}
fn click_row(h: &mut Offscreen, folder: &Path, name: &str) {
    let row = strata_components::collection::element::row_key(shell::id_of(
        h.app(),
        &Location::local(folder.join(name)),
    ));
    while h.turn() {}
    let [x, y, w, bh] = h
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(row.as_str()))
        .unwrap()
        .visible;
    h.runtime().pointer_move(x + w / 2.0, y + bh / 2.0);
    h.runtime().pointer_down(x + w / 2.0, y + bh / 2.0);
    h.turn();
    h.runtime().pointer_up(x + w / 2.0, y + bh / 2.0);
    while h.turn() {}
}
fn holds(h: &mut Offscreen) -> Option<Holds> {
    let mut out = None;
    h.runtime()
        .update(|app: &mut App, tx: &mut Tx| out = Situation::of(app, tx).holds());
    out
}
fn set_tenxer(h: &mut Offscreen, on: bool) {
    h.runtime().update(|app, _| {
        shell::saved(app).change(|s| s.tenxer_mode = on);
        shell::live_keys(app).follow(shell::preferences(app));
    });
    while h.turn() {}
}
fn assert_err(h: &mut Offscreen, msg: &str) {
    assert_eq!(
        error_dialog::shown_details(h.app()).map(|(i, t, ti, _, d)| (i, t, ti, d)),
        Some((
            IconName::Close,
            Tone::Danger,
            "Unable to open terminal",
            msg
        ))
    );
    key(h, Key::Escape, Mods::default());
}

#[test]
fn spawn_reaped_omarchy_launcher_and_ghostty_resolution() {
    let (on_ui, pid, missing) = std::thread::spawn(|| {
        strata_core::util::ui_thread::mark();
        let (tx, rx) = mpsc::channel();
        let exited = spawn_reaped_receiver(move || {
            let c = Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let _ = tx.send((strata_core::util::ui_thread::is_current(), c.id()));
            Ok(c)
        })
        .recv()
        .unwrap();
        assert_eq!(exited, Ok(()));
        let (ui, pid) = rx.recv().unwrap();
        (
            ui,
            pid,
            spawn_reaped_receiver(|| {
                Command::new("/nonexistent/strata-terminal")
                    .spawn()
                    .map_err(|e| format!("{:?}", e.kind()))
            })
            .recv()
            .unwrap(),
        )
    })
    .join()
    .unwrap();
    assert!(!on_ui && missing == Err("NotFound".into()));

    let (parent, dl) = (
        format!("PPid:\t{}\n", std::process::id()),
        Instant::now() + Duration::from_secs(5),
    );
    while let Ok(st) = fs::read_to_string(format!("/proc/{pid}/status")) {
        if !st.contains(&parent) {
            break;
        }
        assert!(Instant::now() < dl);
        std::thread::sleep(Duration::from_millis(10));
    }

    let dir = tempfile::tempdir().unwrap();
    let launcher = dir.path().join(OMARCHY_PRESENTATION_LAUNCHER);
    fs::write(&launcher, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(omarchy_presentation_command(Some(dir.path().as_os_str()), "omarchy-update").is_none());
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let cmd = omarchy_presentation_command(Some(dir.path().as_os_str()), "omarchy-update").unwrap();
    assert_eq!(
        (cmd.get_program(), cmd.get_args().collect::<Vec<_>>()),
        (launcher.as_os_str(), vec![OsStr::new("omarchy-update")])
    );

    const DIR: &str = "--working-directory=/tmp/work";
    const CLS: &str = "--class=com.example.strata";
    for (ver, tv, da, ea) in [
        (
            "Ghostty 1.3.1",
            "ghostty --class=com.example.strata",
            &["+new-window", CLS, DIR][..],
            &[CLS, "-e", "htop"][..],
        ),
        ("Ghostty 1.2.3", "ghostty", &[DIR], &["-e", "htop"]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("ghostty");
        fs::write(&p, format!("#!/bin/sh\necho '{ver}'\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        let t =
            Emulator::resolve_with(Some(d.path().as_os_str()), Some(OsStr::new(tv)), None).unwrap();
        assert_eq!(
            t.directory_command(Path::new("/tmp/work"))
                .get_args()
                .collect::<Vec<_>>(),
            da.iter().map(OsStr::new).collect::<Vec<_>>()
        );
        assert_eq!(
            t.exec_command(&["htop"]).get_args().collect::<Vec<_>>(),
            ea.iter().map(OsStr::new).collect::<Vec<_>>()
        );
    }
}

#[test]
fn terminal_shortcuts_commands_focus_yield_and_tenxer_mode() {
    let bin = tempfile::tempdir().unwrap();
    let (parent_log, launcher) = (
        bin.path().join("launches.log"),
        bin.path().join(PREFERRED_LAUNCHER),
    );
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nprintf '%s\\t%s\\n' \"$(pwd)\" \"$*\" >> '{}'\nexit 0\n",
            parent_log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();

    in_own_process(
        &format!("{MODULE}::terminal_shortcuts_commands_focus_yield_and_tenxer_mode"),
        &[
            ("PATH", bin.path().as_os_str()),
            ("TERMINAL", OsStr::new("")),
        ],
        || {
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            let log = PathBuf::from(std::env::var_os("PATH").unwrap()).join("launches.log");
            let folder = fixture();
            let (root, docs, pics, todo) = (
                folder.path(),
                folder.path().join("documents"),
                folder.path().join("pictures"),
                folder.path().join("todo.txt"),
            );
            open_and_list(&mut host, Location::local(root), 5);

            ctrl_alt_t(&mut host);
            expect_launch(&mut host, &log, 1, &root.join("archive"));
            click_row(&mut host, root, "todo.txt");
            ctrl_alt_t(&mut host);
            expect_launch(&mut host, &log, 2, root);
            click_row(&mut host, root, "documents");
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().location_at(1).as_ref()
                    == Some(&Location::local(&docs)))
            );
            ctrl_alt_t(&mut host);
            expect_launch(&mut host, &log, 3, &docs);

            host.runtime().update(|app, tx| {
                let todo_r = On::Row((0, shell::id_of(app, &Location::local(&todo))));
                let pics_r = On::Row((0, shell::id_of(app, &Location::local(&pics))));
                assert_eq!(
                    commands::run(app, "terminal", todo_r, tx),
                    Outcome::Declined
                );
                assert_eq!(commands::run(app, "terminal", pics_r, tx), Outcome::Ran);
                assert_eq!(
                    commands::run(app, "terminal", On::Column(0), tx),
                    Outcome::Ran
                );
                assert!(open_focused_folder(app));
            });
            assert!(host.run_until(PATIENCE, |_| launches(&log).len() == 6));
            let mut got = launches(&log)[3..6].to_vec();
            let mut want = vec![root.to_path_buf(), pics.clone(), docs.clone()];
            got.sort();
            want.sort();
            assert_eq!(got, want);

            host.runtime().update(|app, tx| {
                app.columns.clear_selection();
                shell::publish(app);
                menus::open(
                    app,
                    Request {
                        depth: 0,
                        entry: None,
                        anchor: Rect::new(10.0, 10.0, 0.0, 0.0),
                    },
                    tx,
                );
            });
            while host.turn() {}
            ctrl_alt_t(&mut host);
            assert_eq!(holds(&mut host), Some(Holds::Menu));
            key(&mut host, Key::Escape, Mods::default());

            key(
                &mut host,
                Key::Command('l'),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            );
            set_tenxer(&mut host, true);
            ctrl_alt_t(&mut host);
            assert_eq!(holds(&mut host), Some(Holds::Location));
            set_tenxer(&mut host, false);
            ctrl_alt_t(&mut host);
            expect_launch(&mut host, &log, 7, &docs);

            host.runtime()
                .update(|app, _| error_dialog::show(app, Error::new("Busy", "Modal")));
            while host.turn() {}
            ctrl_alt_t(&mut host);
            assert_eq!(launches(&log).len(), 7);
            key(&mut host, Key::Escape, Mods::default());

            click_row(&mut host, root, "todo.txt");
            host.runtime()
                .update(|_, tx| tx.focus(crate::columns::VIEW, true));
            while host.turn() {}
            set_tenxer(&mut host, true);
            ctrl_alt_t(&mut host);
            for ch in [";", "t"] {
                key(&mut host, Key::Text(ch.into()), Mods::default());
            }
            expect_launch(&mut host, &log, 8, root);
        },
    );
}

#[test]
fn missing_emulator_and_virtual_locations_report_terminal_errors() {
    let empty_dir = tempfile::tempdir().unwrap();
    in_own_process(
        &format!("{MODULE}::missing_emulator_and_virtual_locations_report_terminal_errors"),
        &[
            ("PATH", empty_dir.path().as_os_str()),
            ("TERMINAL", OsStr::new("")),
        ],
        || {
            let src = RemoteFileSource::new();
            for uri in [
                "trash:///",
                "trash:///folder",
                "recent:///",
                "sftp://example.com/work",
            ] {
                src.mark_mounted(uri);
                src.set_listing(uri, Vec::new());
            }
            src.set_listing(
                "trash:///",
                vec![remote_directory_entry("trash:///folder", "old-project")],
            );

            let mut host = Offscreen::with_source(
                Rc::new(src),
                UiThread::claim().unwrap(),
                startup::load_settings(),
            );
            let folder = fixture();
            open_and_list(&mut host, Location::local(folder.path()), 5);
            ctrl_alt_t(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                error_dialog::shown_details(h.app()).is_some_and(|(_, t, ti, _, d)| {
                    t == Tone::Danger
                        && ti == "Unable to open terminal"
                        && d.contains("No terminal emulator")
                })
            }));
            key(&mut host, Key::Escape, Mods::default());

            open_and_list(&mut host, Location::uri("trash:///"), 1);
            host.app().browser().select(0, 0);
            while host.turn() {}
            ctrl_alt_t(&mut host);
            assert_err(&mut host, "Terminal cannot be opened in Trash");
            for (uri, exp) in [
                ("trash:///folder", "Terminal cannot be opened in Trash"),
                ("recent:///", "This location is not a local folder"),
                (
                    "sftp://example.com/work",
                    "This location is not a local folder",
                ),
            ] {
                open_and_list(&mut host, Location::uri(uri), 0);
                ctrl_alt_t(&mut host);
                assert_err(&mut host, exp);
            }
        },
    );
}

fn write_script(directory: &Path, name: &str, body: &str) -> PathBuf {
    let script = directory.join(name);
    fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[test]
fn known_terminal_scan_order_exec_and_working_directory() {
    const EXEC: &[&str] = &["-e", "htop"];
    const INHERITED: &[&str] = &[];
    const XDG_EXEC: &[&str] = &["--", "htop"];
    const XDG_DIR: &[&str] = &["--dir=/tmp"];
    type ScanCase = (
        &'static [&'static str],
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    );
    let cases: &[ScanCase] = &[
        (&["st"], "st", INHERITED, EXEC),
        (
            &["x-terminal-emulator"],
            "x-terminal-emulator",
            INHERITED,
            EXEC,
        ),
        (
            &["konsole", "x-terminal-emulator"],
            "x-terminal-emulator",
            INHERITED,
            EXEC,
        ),
        (
            &["x-terminal-emulator", PREFERRED_LAUNCHER],
            PREFERRED_LAUNCHER,
            XDG_DIR,
            XDG_EXEC,
        ),
        (&["st", "xterm"], "xterm", INHERITED, EXEC),
    ];
    let harness = tempfile::tempdir().unwrap();
    let log = harness.path().join("launches.log");
    let logging = format!("pwd >> '{}'", log.display());
    let logger = write_script(harness.path(), "logger", &logging);
    for (programs, winner, directory_args, exec_args) in cases {
        let directory = tempfile::tempdir().unwrap();
        for program in *programs {
            fs::hard_link(&logger, directory.path().join(program)).unwrap();
        }
        fs::write(&log, "").unwrap();
        let context = format!("{programs:?} resolves to {winner}");
        let resolved = Emulator::resolve_with(
            Some(directory.path().as_os_str()),
            Some(OsStr::new("")),
            None,
        )
        .unwrap();
        assert_eq!(
            Path::new(resolved.program()).file_name(),
            Some(OsStr::new(winner)),
            "{context}"
        );

        let mut open = resolved.directory_command(Path::new("/tmp"));
        assert_eq!(
            open.get_args().collect::<Vec<_>>(),
            directory_args.iter().map(OsStr::new).collect::<Vec<_>>(),
            "{context}"
        );
        let status = open
            .status()
            .unwrap_or_else(|error| panic!("{context}: {error}"));
        assert!(status.success(), "{context}");
        assert_eq!(fs::read_to_string(&log).unwrap(), "/tmp\n", "{context}");
        assert_eq!(
            resolved
                .exec_command(&["htop"])
                .get_args()
                .collect::<Vec<_>>(),
            exec_args.iter().map(OsStr::new).collect::<Vec<_>>(),
            "{context}"
        );
    }

    let message = super::no_terminal_message();
    assert!(
        message.contains("xterm, st"),
        "fallback list names st after xterm: {message}"
    );
    assert!(
        !message.contains("x-terminal-emulator"),
        "fallback list omits the Debian alternatives dispatcher: {message}"
    );
}

#[test]
fn launcher_hands_directories_to_ghostty_only_for_its_stock_entry() {
    const STOCK: &str = "ghostty --gtk-single-instance=true";
    const NEW_WINDOW: &[&str] = &["+new-window", "--working-directory=/tmp/work"];
    const LAUNCHER: &[&str] = &["--dir=/tmp/work"];
    const APP_ID: &[&str] = &["--app-id=strata", "--dir=/tmp/work"];
    let (plain, app_id) = (None, Some("xdg-terminal-exec --app-id=strata"));
    let (v14, v13, v12) = (
        Some("Ghostty 1.4.0"),
        Some("Ghostty 1.3.1"),
        Some("Ghostty 1.2.3"),
    );
    for (launch, ghostty, terminal, opens) in [
        (Some(STOCK), v14, plain, NEW_WINDOW),
        (Some("{dir}/ghostty"), v13, plain, NEW_WINDOW),
        (Some(STOCK), v12, plain, LAUNCHER),
        (Some(STOCK), None, plain, LAUNCHER),
        (Some("ghostty --config-file=/tmp/x"), v14, plain, LAUNCHER),
        (
            Some("flatpak run com.mitchellh.ghostty"),
            v14,
            plain,
            LAUNCHER,
        ),
        (Some("kitty"), v14, plain, LAUNCHER),
        (None, v14, plain, LAUNCHER),
        (Some(STOCK), v14, app_id, APP_ID),
    ] {
        let context = format!("{launch:?} with {ghostty:?} via {terminal:?}");
        let directory = tempfile::tempdir().unwrap();
        let launched = directory.path().join("launched");
        let prints_cmd = launch
            .map(|launch| launch.replace("{dir}", &directory.path().to_string_lossy()))
            .map(|launch| format!("[ \"$1\" = --print-cmd ] && printf '%s\\n' {launch} && exit 0"))
            .unwrap_or_default();
        let launcher = write_script(
            directory.path(),
            PREFERRED_LAUNCHER,
            &format!("{prints_cmd}\ntouch '{}'", launched.display()),
        );
        let ghostty = ghostty
            .map(|version| write_script(directory.path(), "ghostty", &format!("echo '{version}'")));
        let resolved = Emulator::resolve_with(
            Some(directory.path().as_os_str()),
            terminal.map(OsStr::new),
            None,
        )
        .unwrap();

        let opener = resolved.clone().for_directories();
        let open = opener.directory_command(Path::new("/tmp/work"));
        let program = match &ghostty {
            Some(ghostty) if opens == NEW_WINDOW => ghostty,
            _ => &launcher,
        };
        assert_eq!(open.get_program(), program.as_os_str(), "{context}");
        assert_eq!(
            open.get_args().collect::<Vec<_>>(),
            opens.iter().map(OsStr::new).collect::<Vec<_>>(),
            "{context}"
        );
        assert_eq!(resolved.program(), launcher.as_os_str(), "{context}");
        assert!(!launched.exists(), "probing opened a terminal: {context}");
    }
}

#[test]
fn preference_resolution_order_custom_args_and_missing_choice() {
    // preferred_command maps the saved pair onto the effective command line.
    assert_eq!(preferred_command("auto", "st"), None);
    assert_eq!(preferred_command("", "st"), None);
    assert_eq!(preferred_command("custom", "  "), None);
    assert_eq!(
        preferred_command("custom", "st -f mono"),
        Some(std::ffi::OsString::from("st -f mono"))
    );
    assert_eq!(
        preferred_command("kitty", "ignored"),
        Some(std::ffi::OsString::from("kitty"))
    );

    let bin = tempfile::tempdir().unwrap();
    for program in ["konsole", "myterm"] {
        let script = write_script(bin.path(), program, "exit 0");
        assert!(script.exists());
    }
    let path = Some(bin.path().as_os_str());

    // Resolution order: preference beats $TERMINAL, which beats the scan.
    let chosen = Emulator::resolve_with(
        path,
        Some(OsStr::new("konsole")),
        Some(OsStr::new("myterm")),
    )
    .unwrap();
    assert_eq!(
        Path::new(chosen.program()).file_name(),
        Some(OsStr::new("myterm"))
    );
    let explicit = Emulator::resolve_with(path, Some(OsStr::new("konsole")), None).unwrap();
    assert_eq!(
        Path::new(explicit.program()).file_name(),
        Some(OsStr::new("konsole"))
    );
    let scanned = Emulator::resolve_with(path, Some(OsStr::new("")), None).unwrap();
    assert_eq!(
        Path::new(scanned.program()).file_name(),
        Some(OsStr::new("konsole"))
    );

    // A custom command keeps its arguments; an unlisted program inherits the
    // working directory and runs commands behind `-e`.
    let custom = Emulator::resolve_with(path, None, Some(OsStr::new("myterm --opt val"))).unwrap();
    assert_eq!(
        custom
            .exec_command(&["htop"])
            .get_args()
            .collect::<Vec<_>>(),
        ["--opt", "val", "-e", "htop"]
            .iter()
            .map(OsStr::new)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        custom
            .directory_command(Path::new("/tmp/work"))
            .get_args()
            .count(),
        2,
        "no --working-directory style flag for an unlisted program"
    );

    // A chosen known terminal keeps its own flags.
    let known = Emulator::resolve_with(path, None, Some(OsStr::new("konsole"))).unwrap();
    assert_eq!(
        known
            .directory_command(Path::new("/tmp/work"))
            .get_args()
            .collect::<Vec<_>>(),
        ["--workdir", "/tmp/work"]
            .iter()
            .map(OsStr::new)
            .collect::<Vec<_>>()
    );

    // A missing chosen terminal still resolves to it, instead of falling back
    // to an installed one, so the launch error names the choice.
    let missing = Emulator::resolve_with(path, None, Some(OsStr::new("no-such-term"))).unwrap();
    assert_eq!(missing.program(), OsStr::new("no-such-term"));
    let error = missing.exec_command(&["true"]).spawn().unwrap_err();
    let failure = missing.launch_failure(&error);
    assert!(
        failure.contains("no-such-term"),
        "error names the choice: {failure}"
    );

    // Text shell parsing rejects still resolves, to the text itself.
    let broken = Emulator::resolve_with(path, None, Some(OsStr::new("st \"unclosed"))).unwrap();
    assert_eq!(broken.program(), OsStr::new("st \"unclosed"));

    // Blank preference text is no choice and falls through.
    let blank =
        Emulator::resolve_with(path, Some(OsStr::new("konsole")), Some(OsStr::new("   "))).unwrap();
    assert_eq!(
        Path::new(blank.program()).file_name(),
        Some(OsStr::new("konsole"))
    );
}

#[test]
fn saved_and_live_terminal_preference_and_missing_choice() {
    let bin = tempfile::tempdir().unwrap();
    let log = bin.path().join("launches.log");
    let logging = format!(
        "printf '%s\\t%s\\n' \"$(pwd)\" \"$*\" >> '{}'\nexit 0",
        log.display()
    );
    for program in ["myterm", "konsole"] {
        write_script(bin.path(), program, &logging);
    }

    in_own_process(
        &format!("{MODULE}::saved_and_live_terminal_preference_and_missing_choice"),
        &[
            ("PATH", bin.path().as_os_str()),
            ("TERMINAL", OsStr::new("")),
        ],
        || {
            let log = PathBuf::from(std::env::var_os("PATH").unwrap()).join("launches.log");
            // A saved non-default choice applies at startup, before any edit.
            let settings = strata_desktop::settings::settings_path();
            fs::create_dir_all(settings.parent().unwrap()).unwrap();
            fs::write(
                &settings,
                "terminal = \"custom\"\nterminal_custom_command = \"myterm --opt val\"\n",
            )
            .unwrap();
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            let folder = fixture();
            let root = folder.path();
            open_and_list(&mut host, Location::local(root), 5);

            ctrl_alt_t(&mut host);
            expect_launch(&mut host, &log, 1, &root.join("archive"));
            let line = fs::read_to_string(&log).unwrap();
            assert!(
                line.contains("--opt val"),
                "custom arguments are passed: {line}"
            );

            // A live change takes effect on the next launch, without restart.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|prefs| prefs.terminal = "konsole".to_owned());
            });
            while host.turn() {}
            ctrl_alt_t(&mut host);
            expect_launch(&mut host, &log, 2, &root.join("archive"));
            let lines = fs::read_to_string(&log).unwrap();
            let konsole_args = lines.lines().nth(1).unwrap();
            assert!(
                konsole_args.contains("--workdir"),
                "konsole keeps its own flags: {konsole_args}"
            );

            // A chosen terminal that cannot be launched errors, naming the
            // choice, and never falls back to an installed terminal.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|prefs| {
                    prefs.terminal = "custom".to_owned();
                    prefs.terminal_custom_command = "no-such-term".to_owned();
                });
            });
            while host.turn() {}
            ctrl_alt_t(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                error_dialog::shown_details(h.app()).is_some_and(|(_, t, ti, _, d)| {
                    t == Tone::Danger
                        && ti == "Unable to open terminal"
                        && d.contains("no-such-term")
                })
            }));
            assert_eq!(
                launches(&log).len(),
                2,
                "no fallback launch behind the error"
            );
            key(&mut host, Key::Escape, Mods::default());
        },
    );
}
