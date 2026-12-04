// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::keys::{
    Binding, Command, Key as DesktopKey, Map,
    bindings::{COMPLETE, FOCUS_NEXT, FOCUS_PREVIOUS},
};
use strata_test_support::PrivateContext;
use tempfile::tempdir;

use super::{Completing, Plan, Suggestion, matched_bytes, plan_completions};
use crate::{
    App,
    commands::{self, On},
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of, hosted,
        view::{idle, press},
    },
};

const MODULE: &str = "location::completion::tests";

fn suggest(input: &str, current: Option<&Path>, home: &Path, hidden: bool) -> Vec<Suggestion> {
    match plan_completions(input, current, home, hidden) {
        Plan::Ready(s) => s,
        Plan::List(l) => PrivateContext::new().block_on(l.candidates()),
    }
}
fn names(s: &[Suggestion]) -> Vec<&str> {
    s.iter().map(|c| c.display_name.as_str()).collect()
}

#[test]
fn plan_completions_handles_home_absolute_relative_empty_multibyte_and_superseded() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for d in [
        "Documents",
        "Downloads",
        ".config",
        "sub/alpha",
        "sub/beta",
        "photos/work",
    ] {
        fs::create_dir_all(root.join(d)).unwrap();
    }
    fs::write(root.join("notes.txt"), b"hi").unwrap();
    let dummy = Path::new("/dummy");
    let sub = root.join("sub").to_string_lossy().into_owned();

    assert_eq!(suggest("~", None, root, false)[0].replacement, "~/");
    assert_eq!(
        names(&suggest("~/", None, root, false)),
        ["Documents/", "Downloads/", "photos/", "sub/"]
    );
    assert!(names(&suggest("~/", None, root, true)).contains(&".config/"));
    assert_eq!(
        suggest("~/Doc", None, root, false)[0].replacement,
        "~/Documents/"
    );
    assert_eq!(
        suggest("~/.co", None, root, false)[0].replacement,
        "~/.config/"
    );
    assert_eq!(
        names(&suggest(&format!("{sub}/"), None, dummy, false)),
        ["alpha/", "beta/"]
    );
    assert_eq!(
        suggest(&format!("{sub}/al"), None, dummy, false)[0].replacement,
        format!("{sub}/alpha/")
    );
    assert_eq!(
        suggest("photos/", Some(root), dummy, false)[0].replacement,
        format!("{}/photos/work/", root.to_string_lossy())
    );

    let empty = tempdir().unwrap();
    assert!(
        suggest("", None, dummy, false).is_empty()
            && suggest("", Some(empty.path()), dummy, false).is_empty()
            && suggest("/definitely/not/real", None, dummy, false).is_empty()
    );
    assert_eq!(
        (matched_bytes("Écoles/", 2), matched_bytes("docs/", 0)),
        (Some(0..3), None)
    );

    PrivateContext::new().block_on(async {
        let mut c = Completing {
            task: Some((
                2,
                glib::MainContext::default().spawn_local(std::future::pending::<()>()),
            )),
        };
        c.finished(1);
        assert!(c.task.is_some());
        c.finished(2);
        assert!(c.task.is_none());
    });
}

fn set_bindings(host: &mut Offscreen, cmd: Command, bindings: Vec<Binding>) {
    host.runtime().update(|a: &mut App, _| {
        shell::saved(a).change(|s| s.keymap.set_bindings(Map::Default, cmd, bindings))
    });
    idle(host);
}
fn reopen_and_type(host: &mut Offscreen, text: &str) {
    host.runtime().update(|a: &mut App, tx: &mut Tx| {
        commands::run(a, "location", On::Focus, tx);
    });
    idle(host);
    for ch in text.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
}
fn suggested(host: &Offscreen) -> Vec<String> {
    host.app()
        .location
        .state
        .suggestions()
        .iter()
        .map(|c| c.label.clone())
        .collect()
}

#[test]
fn hosted_completion_blur_and_rebound_focus_or_complete_keys() {
    hosted(
        MODULE,
        "hosted_completion_blur_and_rebound_focus_or_complete_keys",
        |mut host| {
            let folder = folder_of(&["one.txt"]);
            for name in ["documents", "downloads"] {
                fs::create_dir(folder.path().join(name)).unwrap();
            }
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| h.app().location.shown.is_some()));
            idle(&mut host);
            let base = folder.path().display().to_string();
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };

            reopen_and_type(&mut host, &format!("{base}/d"));
            assert!(host.run_until(PATIENCE, |h| suggested(h) == ["documents/", "downloads/"]));
            host.runtime().window_focus(false);
            idle(&mut host);
            assert!(
                !host.app().location.state.suggestions_open()
                    && host.app().location.state.edit.text == format!("{base}/d")
            );
            host.runtime().window_focus(true);
            idle(&mut host);

            set_bindings(&mut host, FOCUS_NEXT, vec![Binding::plain(DesktopKey::F7)]);
            set_bindings(
                &mut host,
                FOCUS_PREVIOUS,
                vec![Binding::shift(DesktopKey::F7)],
            );
            reopen_and_type(&mut host, &format!("{base}/do"));
            assert!(host.run_until(PATIENCE, |h| suggested(h) == ["documents/", "downloads/"]));
            press(&mut host, Key::Function(7), Mods::default());
            assert_eq!(
                (
                    host.app().location.state.highlighted(),
                    host.app().location.state.edit.text.as_str()
                ),
                (Some(0), format!("{base}/do").as_str())
            );
            press(&mut host, Key::Function(7), shift);
            assert_eq!(
                host.app().location.state.edit.text,
                format!("{base}/documents/")
            );

            set_bindings(
                &mut host,
                COMPLETE,
                vec![
                    Binding::plain(DesktopKey::F8),
                    Binding::plain(DesktopKey::j),
                ],
            );
            set_bindings(
                &mut host,
                FOCUS_NEXT,
                vec![
                    Binding::plain(DesktopKey::Tab),
                    Binding::plain(DesktopKey::k),
                ],
            );
            reopen_and_type(&mut host, &format!("{base}/dow"));
            assert!(host.run_until(PATIENCE, |h| suggested(h) == ["downloads/"]));
            press(&mut host, Key::Tab, Mods::default());
            assert_ne!(
                host.app().location.state.edit.text,
                format!("{base}/downloads/")
            );
            reopen_and_type(&mut host, &format!("{base}/dow"));
            assert!(host.run_until(PATIENCE, |h| suggested(h) == ["downloads/"]));
            press(&mut host, Key::Function(8), Mods::default());
            assert_eq!(
                host.app().location.state.edit.text,
                format!("{base}/downloads/")
            );

            reopen_and_type(&mut host, &format!("{base}/d"));
            press(&mut host, Key::Text("j".into()), Mods::default());
            press(&mut host, Key::Text("k".into()), Mods::default());
            assert_eq!(host.app().location.state.edit.text, format!("{base}/djk"));
        },
    );
}
