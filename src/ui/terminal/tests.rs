// SPDX-License-Identifier: MIT

use super::*;
use std::time::{Duration, Instant};
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn spawn_reaped_starts_children_off_the_ui_thread_and_reaps_them() {
    let (started_on_ui_thread, pid, missing) = std::thread::spawn(|| {
        crate::util::ui_thread::mark();
        let (sender, receiver) = std::sync::mpsc::channel();
        let exited = futures_lite::future::block_on(spawn_reaped(move || {
            let on_ui_thread = crate::util::ui_thread::is_current();
            let child = Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| error.to_string())?;
            let _ = sender.send((on_ui_thread, child.id()));
            Ok(child)
        }));
        assert_eq!(exited, Ok(()));
        let (started_on_ui_thread, pid) = receiver.recv().expect("started child");
        let missing = futures_lite::future::block_on(spawn_reaped(|| {
            Command::new("/nonexistent/strata-terminal")
                .spawn()
                .map_err(|error| format!("{:?}", error.kind()))
        }));
        (started_on_ui_thread, pid, missing)
    })
    .join()
    .expect("UI thread");
    assert!(!started_on_ui_thread, "children start on the reaper thread");
    assert_eq!(missing, Err("NotFound".to_owned()));

    let parent = format!("PPid:\t{}\n", std::process::id());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            return;
        };
        if !status.contains(&parent) {
            return;
        }
        if Instant::now() >= deadline {
            let state = status
                .lines()
                .find(|line| line.starts_with("State:"))
                .unwrap_or("State: unknown");
            panic!("child {pid} was not reaped; last {state}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn omarchy_presentation_command_runs_the_launcher_only_when_installed() {
    let directory = tempfile::tempdir().expect("PATH fixture");
    let path = Some(directory.path().as_os_str());
    assert!(omarchy_presentation_command(path, "omarchy-update").is_none());

    let launcher = directory.path().join(OMARCHY_PRESENTATION_LAUNCHER);
    fs::write(&launcher, "#!/bin/sh\n").expect("launcher");
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).expect("executable");

    let command = omarchy_presentation_command(path, "omarchy-update").expect("installed launcher");
    assert_eq!(command.get_program(), launcher.as_os_str());
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [OsStr::new("omarchy-update")]
    );
}

fn write_script(directory: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let script = directory.join(name);
    fs::write(&script, format!("#!/bin/sh\n{body}\n")).expect("script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");
    script
}

#[test]
fn ghostty_opens_directories_through_new_window_only_from_1_3() {
    const DIRECTORY: &str = "--working-directory=/tmp/work";
    const CLASS: &str = "--class=com.example.strata";
    let cases: [(&str, &str, &[&str], &[&str]); 6] = [
        (
            "Ghostty 1.3.1",
            "ghostty",
            &["+new-window", DIRECTORY],
            &["-e", "htop"],
        ),
        (
            "Ghostty 1.4.0-main+5c3c7a2",
            "ghostty",
            &["+new-window", DIRECTORY],
            &["-e", "htop"],
        ),
        (
            "Ghostty 1.3.1",
            "ghostty --class=com.example.strata",
            &["+new-window", CLASS, DIRECTORY],
            &[CLASS, "-e", "htop"],
        ),
        ("Ghostty 1.2.3", "ghostty", &[DIRECTORY], &["-e", "htop"]),
        ("Ghostty 1.1.3", "ghostty", &[DIRECTORY], &["-e", "htop"]),
        ("", "ghostty", &[DIRECTORY], &["-e", "htop"]),
    ];
    for (version_output, terminal_var, directory_args, exec_args) in cases {
        let directory = tempfile::tempdir().expect("PATH fixture");
        write_script(
            directory.path(),
            "ghostty",
            &format!("echo '{version_output}'"),
        );

        let terminal = Terminal::resolve_with(
            Some(directory.path().as_os_str()),
            Some(OsStr::new(terminal_var)),
        )
        .expect("ghostty");

        let open = terminal.directory_command(Path::new("/tmp/work"));
        assert_eq!(
            open.get_args().collect::<Vec<_>>(),
            directory_args.iter().map(OsStr::new).collect::<Vec<_>>(),
            "{version_output:?} via {terminal_var:?}"
        );
        let run = terminal.exec_command(&["htop"]);
        assert_eq!(
            run.get_args().collect::<Vec<_>>(),
            exec_args.iter().map(OsStr::new).collect::<Vec<_>>(),
            "{version_output:?} via {terminal_var:?}"
        );
    }
}

struct LauncherCase {
    launch: Option<&'static str>,
    ghostty: Option<&'static str>,
    terminal: Option<&'static str>,
    opens: &'static [&'static str],
}

#[test]
fn launcher_hands_directories_to_ghostty_only_for_its_stock_entry() {
    const STOCK: &str = "ghostty --gtk-single-instance=true";
    const NEW_WINDOW: &[&str] = &["+new-window", "--working-directory=/tmp/work"];
    const LAUNCHER: &[&str] = &["--dir=/tmp/work"];
    let case = |launch, ghostty, opens| LauncherCase {
        launch,
        ghostty,
        terminal: None,
        opens,
    };
    let cases = [
        case(Some(STOCK), Some("Ghostty 1.4.0"), NEW_WINDOW),
        case(Some("ghostty"), Some("Ghostty 1.3.1"), NEW_WINDOW),
        case(Some(STOCK), Some("Ghostty 1.2.3"), LAUNCHER),
        case(Some(STOCK), None, LAUNCHER),
        case(
            Some("ghostty --config-file=/tmp/x"),
            Some("Ghostty 1.4.0"),
            LAUNCHER,
        ),
        case(
            Some("flatpak run com.mitchellh.ghostty"),
            Some("Ghostty 1.4.0"),
            LAUNCHER,
        ),
        case(Some("kitty"), Some("Ghostty 1.4.0"), LAUNCHER),
        case(None, Some("Ghostty 1.4.0"), LAUNCHER),
        LauncherCase {
            terminal: Some("xdg-terminal-exec --app-id=strata"),
            ..case(
                Some(STOCK),
                Some("Ghostty 1.4.0"),
                &["--app-id=strata", "--dir=/tmp/work"],
            )
        },
    ];
    for LauncherCase {
        launch,
        ghostty,
        terminal,
        opens,
    } in cases
    {
        let context = format!("{launch:?} with {ghostty:?} via {terminal:?}");
        let directory = tempfile::tempdir().expect("PATH fixture");
        let launched = directory.path().join("launched");
        let prints_cmd = launch
            .map(|launch| format!("[ \"$1\" = --print-cmd ] && printf '%s\\n' {launch} && exit 0"))
            .unwrap_or_default();
        let launcher = write_script(
            directory.path(),
            PREFERRED_LAUNCHER,
            &format!("{prints_cmd}\ntouch '{}'", launched.display()),
        );
        let ghostty = ghostty
            .map(|version| write_script(directory.path(), GHOSTTY, &format!("echo '{version}'")));
        let resolved =
            Terminal::resolve_with(Some(directory.path().as_os_str()), terminal.map(OsStr::new))
                .expect("launcher");

        let opener = resolved.clone().for_directories();
        let open = opener.directory_command(Path::new("/tmp/work"));
        let program = match &ghostty {
            Some(ghostty) if opens == NEW_WINDOW => ghostty,
            _ => &launcher,
        };
        assert_eq!(open.get_program(), program.as_os_str(), "{context}");
        assert_eq!(opener.program(), program.as_os_str(), "{context}");
        assert_eq!(
            open.get_args().collect::<Vec<_>>(),
            opens.iter().map(OsStr::new).collect::<Vec<_>>(),
            "{context}"
        );
        assert_eq!(resolved.program(), launcher.as_os_str(), "{context}");
        assert!(!launched.exists(), "probing opened a terminal: {context}");
    }
}
