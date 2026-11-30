// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, KeyEvent, Mods, Tx};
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
    test_support::{PATIENCE, folder_of, hosted, send_key},
};

const MODULE: &str = "location::completion::tests";

fn suggest(input: &str, current: Option<&Path>, home: &Path, show_hidden: bool) -> Vec<Suggestion> {
    match plan_completions(input, current, home, show_hidden) {
        Plan::Ready(suggestions) => suggestions,
        Plan::List(listing) => PrivateContext::new().block_on(listing.candidates()),
    }
}

fn names(suggestions: &[Suggestion]) -> Vec<&str> {
    suggestions
        .iter()
        .map(|suggestion| suggestion.display_name.as_str())
        .collect()
}

#[test]
fn suggest_completions_for_home_shorthand() {
    let temp = tempdir().expect("tempdir");
    let home = temp.path();
    for folder in ["Documents", "Downloads", "Desktop", ".config"] {
        fs::create_dir_all(home.join(folder)).expect("a folder");
    }
    fs::write(home.join("notes.txt"), b"hello").expect("a file");

    assert_eq!(
        suggest("~", None, home, false),
        vec![Suggestion {
            display_name: "~/".to_owned(),
            replacement: "~/".to_owned(),
            parent_hint: "home".to_owned(),
            match_len: 1,
        }]
    );
    let home_slash = suggest("~/", None, home, false);
    assert_eq!(names(&home_slash), ["Desktop/", "Documents/", "Downloads/"]);
    assert!(names(&suggest("~/", None, home, true)).contains(&".config/"));
    assert_eq!(
        suggest("~/Doc", None, home, false),
        vec![Suggestion {
            display_name: "Documents/".to_owned(),
            replacement: "~/Documents/".to_owned(),
            parent_hint: "~".to_owned(),
            match_len: 3,
        }]
    );
    assert_eq!(
        suggest("~/.co", None, home, false),
        vec![Suggestion {
            display_name: ".config/".to_owned(),
            replacement: "~/.config/".to_owned(),
            parent_hint: "~".to_owned(),
            match_len: 3,
        }]
    );
}

#[test]
fn suggest_completions_for_absolute_paths() {
    let temp = tempdir().expect("tempdir");
    let root = temp.path();
    fs::create_dir_all(root.join("sub/alpha")).expect("alpha");
    fs::create_dir_all(root.join("sub/beta")).expect("beta");
    fs::write(root.join("sub/albatross.txt"), b"bird").expect("a file");
    let sub = root.join("sub").to_string_lossy().into_owned();
    let dummy = Path::new("/dummy");

    assert_eq!(
        names(&suggest(&format!("{sub}/"), None, dummy, false)),
        ["alpha/", "beta/"]
    );
    assert_eq!(
        suggest(&format!("{sub}/al"), None, dummy, false),
        vec![Suggestion {
            display_name: "alpha/".to_owned(),
            replacement: format!("{sub}/alpha/"),
            parent_hint: sub.clone(),
            match_len: 2,
        }]
    );
    // A folder named in full, with no slash: its children.
    assert_eq!(
        names(&suggest(&sub, None, dummy, false)),
        ["alpha/", "beta/"]
    );
}

#[test]
fn suggest_completions_for_relative_paths() {
    let temp = tempdir().expect("tempdir");
    let current = temp.path();
    fs::create_dir_all(current.join("photos/vacation")).expect("vacation");
    fs::create_dir_all(current.join("photos/work")).expect("work");
    let dummy = Path::new("/dummy");

    let slash = suggest("photos/", Some(current), dummy, false);
    assert_eq!(names(&slash), ["vacation/", "work/"]);
    assert_eq!(
        slash[0].replacement,
        format!("{}/photos/vacation/", current.to_string_lossy())
    );
    assert_eq!(
        suggest("photos/va", Some(current), dummy, false),
        vec![Suggestion {
            display_name: "vacation/".to_owned(),
            replacement: format!("{}/photos/vacation/", current.to_string_lossy()),
            parent_hint: current.join("photos").to_string_lossy().into_owned(),
            match_len: 2,
        }]
    );
}

#[test]
fn suggest_completions_handles_empty_and_nonexistent_gracefully() {
    let temp = tempdir().expect("tempdir");
    let dummy = Path::new("/dummy");
    assert!(suggest("", None, dummy, false).is_empty());
    assert!(suggest("/definitely/not/a/real/path", None, dummy, false).is_empty());
    assert!(suggest("", Some(temp.path()), dummy, false).is_empty());
}

/// The accent covers the matched characters, a multibyte one whole.
#[test]
fn the_matched_characters_are_whole_bytes() {
    assert_eq!(matched_bytes("Écoles/", 2), Some(0..3));
    assert_eq!(matched_bytes("docs/", 0), None);
}

#[test]
fn a_superseded_listing_finishing_keeps_the_newer_one_cancellable() {
    let context = PrivateContext::new();
    context.block_on(async {
        let newer = glib::MainContext::default().spawn_local(std::future::pending::<()>());
        let mut completing = Completing {
            task: Some((2, newer)),
        };
        completing.finished(1);
        assert!(
            completing.task.is_some(),
            "the newer listing is still in flight"
        );
        completing.finished(2);
        assert!(completing.task.is_none(), "its own answer clears it");
    });
}

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn press_mods(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

fn press(host: &mut Offscreen, key: Key) {
    press_mods(host, key, Mods::default());
}

fn set_bindings(host: &mut Offscreen, map: Map, command: Command, bindings: Vec<Binding>) {
    host.runtime().update(|app: &mut App, _| {
        shell::saved(app).change(|settings| {
            settings.keymap.set_bindings(map, command, bindings);
        });
    });
    idle(host);
}

fn reopen_and_type(host: &mut Offscreen, text: &str) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        commands::run(app, "location", On::Focus, tx);
    });
    idle(host);
    for character in text.chars() {
        press(host, Key::Text(character.to_string()));
    }
}

/// Opens a folder with two folders in it, then the location entry, and types `text`.
fn typed(host: &mut Offscreen, text: impl Fn(&Path) -> String) -> tempfile::TempDir {
    let folder = folder_of(&["one.txt"]);
    for name in ["documents", "downloads"] {
        fs::create_dir(folder.path().join(name)).expect("a folder");
    }
    host.app().open(Location::local(folder.path()));
    let named = host.run_until(PATIENCE, |host| host.app().location.shown.is_some());
    assert!(named, "the bar named the folder");
    idle(host);
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        commands::run(app, "location", On::Focus, tx);
    });
    idle(host);
    for character in text(folder.path()).chars() {
        press(host, Key::Text(character.to_string()));
    }
    folder
}

fn suggested(host: &Offscreen) -> Vec<String> {
    let state = &host.app().location.state;
    state
        .suggestions()
        .iter()
        .map(|candidate| candidate.label.clone())
        .collect()
}

/// A typed path lists the folders that match its leaf, off Rune's thread.
#[test]
fn a_typed_path_lists_its_folders() {
    hosted(MODULE, "a_typed_path_lists_its_folders", |mut host| {
        let _folder = typed(&mut host, |folder| format!("{}/doc", folder.display()));
        let listed = host.run_until(PATIENCE, |host| suggested(host) == ["documents/"]);
        assert!(listed, "the suggestions: {:?}", suggested(&host));
        assert!(host.app().location.state.suggestions_open());
    });
}

#[test]
fn the_window_losing_activation_closes_the_suggestions() {
    let name = "the_window_losing_activation_closes_the_suggestions";
    hosted(MODULE, name, |mut host| {
        let folder = typed(&mut host, |folder| format!("{}/d", folder.display()));
        let listed = host.run_until(PATIENCE, |host| suggested(host).len() == 2);
        assert!(listed, "the suggestions: {:?}", suggested(&host));

        host.runtime().window_focus(false);
        idle(&mut host);

        let state = &host.app().location.state;
        assert!(!state.suggestions_open(), "the suggestions closed");
        assert_eq!(
            state.edit.text,
            format!("{}/d", folder.path().display()),
            "the typed text stays"
        );
    });
}

#[test]
fn rebound_focus_aliases_complete_and_step_once_without_double_firing() {
    let name = "rebound_focus_aliases_complete_and_step_once_without_double_firing";
    hosted(MODULE, name, |mut host| {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        let ctrl = Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        };
        // Rebind focus_next (F7, Ctrl+N) and focus_previous (Shift+F7), including removing Tab
        // from focus_next so completion still works when structural aliases replay Tab/Shift+Tab.
        set_bindings(
            &mut host,
            Map::Default,
            FOCUS_NEXT,
            vec![Binding::plain(DesktopKey::F7), Binding::ctrl(DesktopKey::n)],
        );
        set_bindings(
            &mut host,
            Map::Default,
            FOCUS_PREVIOUS,
            vec![
                Binding::shift(DesktopKey::Tab),
                Binding::shift(DesktopKey::F7),
            ],
        );

        let folder = typed(&mut host, |folder| format!("{}/do", folder.display()));
        let base = folder.path().display().to_string();
        assert!(
            host.run_until(PATIENCE, |host| suggested(host)
                == ["documents/", "downloads/"]),
            "both candidates listed: {:?}",
            suggested(&host)
        );

        // First F7 highlights candidate 0 without double-stepping into accepting it.
        press(&mut host, Key::Function(7));
        assert_eq!(host.app().location.state.highlighted(), Some(0));
        assert_eq!(
            host.app().location.state.edit.text,
            format!("{base}/do"),
            "F7 must step once rather than double-fire into acceptance"
        );

        // Shift+F7 (focus_previous) completes the highlighted candidate cleanly.
        press_mods(&mut host, Key::Function(7), shift);
        assert_eq!(
            host.app().location.state.edit.text,
            format!("{base}/documents/")
        );

        // Ctrl+N (focus_next) completes a unique prefix cleanly.
        reopen_and_type(&mut host, &format!("{base}/dow"));
        assert!(
            host.run_until(PATIENCE, |host| suggested(host) == ["downloads/"]),
            "unique candidate listed: {:?}",
            suggested(&host)
        );
        press_mods(&mut host, Key::Command('n'), ctrl);
        assert_eq!(
            host.app().location.state.edit.text,
            format!("{base}/downloads/")
        );
    });
}

#[test]
fn rebound_complete_key_is_honored_and_plain_printable_keys_stay_typed() {
    let name = "rebound_complete_key_is_honored_and_plain_printable_keys_stay_typed";
    hosted(MODULE, name, |mut host| {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        set_bindings(
            &mut host,
            Map::Default,
            COMPLETE,
            vec![
                Binding::plain(DesktopKey::F8),
                Binding::plain(DesktopKey::j),
            ],
        );
        set_bindings(
            &mut host,
            Map::Default,
            FOCUS_NEXT,
            vec![
                Binding::plain(DesktopKey::Tab),
                Binding::plain(DesktopKey::k),
            ],
        );

        let folder = typed(&mut host, |folder| format!("{}/do", folder.display()));
        let base = folder.path().display().to_string();
        assert!(
            host.run_until(PATIENCE, |host| suggested(host)
                == ["documents/", "downloads/"]),
            "both candidates listed: {:?}",
            suggested(&host)
        );

        // F8 highlights candidate 0 once; Shift+F8 accepts it (COMPLETE ignores Shift).
        press(&mut host, Key::Function(8));
        assert_eq!(host.app().location.state.highlighted(), Some(0));
        assert_eq!(host.app().location.state.edit.text, format!("{base}/do"));

        press_mods(&mut host, Key::Function(8), shift);
        assert_eq!(
            host.app().location.state.edit.text,
            format!("{base}/documents/")
        );

        // Removing Tab from COMPLETE stops Tab from completing in the location bar.
        reopen_and_type(&mut host, &format!("{base}/dow"));
        assert!(
            host.run_until(PATIENCE, |host| suggested(host) == ["downloads/"]),
            "unique candidate listed: {:?}",
            suggested(&host)
        );
        press(&mut host, Key::Tab);
        assert_ne!(
            host.app().location.state.edit.text,
            format!("{base}/downloads/"),
            "Tab no longer completes once removed from COMPLETE"
        );

        // Plain printable keys added to COMPLETE or FOCUS_NEXT stay typed in the entry.
        reopen_and_type(&mut host, &format!("{base}/d"));
        press(&mut host, Key::Text("j".into()));
        press(&mut host, Key::Text("k".into()));
        assert_eq!(host.app().location.state.edit.text, format!("{base}/djk"));
    });
}
