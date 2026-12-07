// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, os::unix::fs::PermissionsExt, path::Path};

use rune::{Key, Mods};
use strata_core::model::Location;

use crate::{
    App,
    commands::{On, Outcome, run},
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of, hosted_with_env,
        view::{all, idle, press},
    },
};

const MODULE: &str = "run::tests";

fn executable(folder: &Path, name: &str, body: &str) -> Location {
    let path = folder.join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Location::local(&path)
}

fn open_dir(host: &mut Offscreen, path: &Path) {
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(host);
}

fn wait_run_focused(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| {
        !all(&h.tree(), &|n| {
            n["name"] == "Run"
                && n["states"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|v| v == "focused"))
        })
        .is_empty()
    }));
    let btn = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("run-confirm-") && k.ends_with("-primary"))
        })
        .unwrap();
    assert!(btn.focused && !btn.focus_visible);
}

#[test]
fn executable_confirmation_and_terminal_script_execution() {
    let (launcher_dir, empty_data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    executable(
        launcher_dir.path(),
        "xdg-terminal-exec",
        "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"--\" ]; then shift; exec \"$@\" < /dev/null; fi\n  shift\ndone\nexit 1\n",
    );
    hosted_with_env(
        (
            MODULE,
            "executable_confirmation_and_terminal_script_execution",
        ),
        &[
            ("PATH", launcher_dir.path().as_os_str()),
            ("TERMINAL", OsStr::new("")),
            ("XDG_DATA_DIRS", empty_data.path().as_os_str()),
        ],
        test_confirm_and_script,
    );
}

fn test_confirm_and_script(mut host: Offscreen) {
    let plain = Mods::default();
    let folder = folder_of(&["todo.txt"]);
    let run_me = executable(folder.path(), "run-me", "#!/bin/sh\nprintf ran > ran\n");
    let script = executable(
        folder.path(),
        "script.sh",
        "#!/bin/sh\nprintf ok > term_ran\n",
    );
    open_dir(&mut host, folder.path());

    host.app()
        .browser()
        .open_location(Location::local(folder.path().join("todo.txt")));
    assert!(host.run_until(PATIENCE, |h| h.app().open_with.is_open()) && !host.app().run.open);
    press(&mut host, Key::Escape, plain);

    host.app().browser().open_location(run_me.clone());
    wait_run_focused(&mut host);
    press(&mut host, Key::Escape, plain);
    assert!(host.run_until(PATIENCE, |h| !h.app().run.open) && !folder.path().join("ran").exists());

    host.runtime().update(|app: &mut App, tx| {
        assert_eq!(
            run(
                app,
                "run",
                On::Row((0, crate::shell::id_of(app, &run_me))),
                tx
            ),
            Outcome::Ran
        )
    });
    idle(&mut host);
    wait_run_focused(&mut host);
    press(&mut host, Key::Enter, plain);
    assert!(host.run_until(PATIENCE, |_| folder.path().join("ran").exists()));

    host.app().browser().open_location(script);
    wait_run_focused(&mut host);
    press(&mut host, Key::Enter, plain);
    assert!(host.run_until(PATIENCE, |_| folder.path().join("term_ran").exists()));
}

#[test]
fn unstartable_program_and_missing_terminal_report_errors() {
    let (empty_path, empty_data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    hosted_with_env(
        (
            MODULE,
            "unstartable_program_and_missing_terminal_report_errors",
        ),
        &[
            ("PATH", empty_path.path().as_os_str()),
            ("TERMINAL", OsStr::new("")),
            ("XDG_DATA_DIRS", empty_data.path().as_os_str()),
        ],
        test_errors,
    );
}

fn test_errors(mut host: Offscreen) {
    let plain = Mods::default();
    let folder = folder_of(&[]);
    let broken = executable(folder.path(), "broken", "#!/no/such/interpreter\n");
    let script = executable(folder.path(), "script.sh", "#!/bin/sh\nprintf ran > ran\n");
    open_dir(&mut host, folder.path());
    let has_err = |h: &Offscreen| {
        !all(&h.tree(), &|n| {
            n["role"] == "dialog" && n["name"] == "Unable to run program"
        })
        .is_empty()
    };

    let failure = |host: &mut Offscreen, target: &Location| {
        host.app().browser().open_location(target.clone());
        wait_run_focused(host);
        press(host, Key::Enter, plain);
        assert!(host.run_until(PATIENCE, has_err));
        let detail = error_dialog::shown_details(host.app())
            .unwrap()
            .4
            .to_owned();
        press(host, Key::Escape, plain);
        assert!(host.run_until(PATIENCE, |h| !has_err(h)));
        detail
    };

    failure(&mut host, &broken);
    let detail = failure(&mut host, &script);
    assert!(detail.contains("No terminal emulator"), "{detail}");

    host.runtime().update(|app, _| {
        shell::saved(app).change(|prefs| {
            prefs.terminal = "custom".to_owned();
            prefs.terminal_custom_command = "no-such-term".to_owned();
        });
    });
    let detail = failure(&mut host, &script);
    assert!(detail.contains("no-such-term"), "{detail}");
    assert!(!folder.path().join("ran").exists());
}
