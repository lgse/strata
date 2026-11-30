// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::{
    adapters::{FsOp, FsQuirks, Quirks, TransferTargetCollision},
    services::{MoveRecord, PasteItem, TransferConflict, TypedPath},
};

use super::replay::{
    ReplayCollision, ReplayPromptOptions, replay_conflict_explanation, replay_prompt_options,
};
use crate::{
    App,
    commands::{On, Outcome, run},
    conflict_dialog, error_dialog,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, hosted, in_own_process, send_key},
    transfer,
};

const MODULE: &str = "undo::tests";

/// Opens the fixture and waits for the browser to list it.
fn listed(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "the folder's listing");
    while host.turn() {}
    folder
}

fn act(host: &mut Offscreen, act: impl FnOnce(&mut App)) {
    host.runtime().update(|app, _| act(app));
    while host.turn() {}
}

/// Ctrl with `letter`, and Shift when `shift`, as Rune's window host sends a chord.
fn chord(host: &mut Offscreen, letter: char, shift: bool) {
    let mods = Mods {
        ctrl: true,
        cmd: true,
        shift,
        ..Mods::default()
    };
    send_key(
        host,
        KeyEvent {
            key: Key::Command(letter),
            mods,
        },
    );
    while host.turn() {}
}

/// Turns the host until `name` is in `folder` on disk, or is not.
fn wait_on_disk(host: &mut Offscreen, folder: &Path, name: &str, there: bool) {
    let path = folder.join(name);
    let reached = host.run_until(PATIENCE, |_| path.exists() == there);
    assert!(
        reached,
        "{name} still {}",
        if there { "absent" } else { "there" }
    );
}

/// The entry the browser lists under `name`.
fn entry(app: &App, name: &str) -> strata_core::model::FileEntry {
    let names = HashSet::from([name.to_owned()]);
    let mut entries = app.browser.entries_named(&names);
    entries.pop().expect("the entry")
}

#[test]
fn a_rename_is_undone_by_its_key_and_redone_by_either_of_redos() {
    hosted(
        MODULE,
        "a_rename_is_undone_by_its_key_and_redone_by_either_of_redos",
        |mut host| {
            let folder = listed(&mut host);
            act(&mut host, |app| {
                let todo = entry(app, "todo.txt");
                app.browser.rename(todo, "undo-target".to_owned());
            });
            wait_on_disk(&mut host, folder.path(), "undo-target", true);

            for (redo, shift) in [('z', true), ('y', false)] {
                chord(&mut host, 'z', false);
                wait_on_disk(&mut host, folder.path(), "todo.txt", true);
                assert!(!folder.path().join("undo-target").exists());

                chord(&mut host, redo, shift);
                wait_on_disk(&mut host, folder.path(), "undo-target", true);
                assert!(!folder.path().join("todo.txt").exists(), "Ctrl+{redo}");
            }
        },
    );
}

fn moved_into_notes(host: &mut Offscreen, folder: &Path) {
    let parent = Location::local(folder);
    act(host, |app| {
        let todo = entry(app, "todo.txt");
        let path = TypedPath::parse("notes/todo.txt", false, false).expect("a path");
        app.browser.place_entry(todo, path.within(&parent), false);
    });
    wait_on_disk(host, folder, "notes/todo.txt", true);
    assert!(!folder.join("todo.txt").exists());
}

/// What the undo command answers where the keyboard is, as Ctrl+Z asks it.
fn undo_now(host: &mut Offscreen) -> Option<Outcome> {
    let mut outcome = None;
    host.runtime().update(|app, tx| {
        outcome = Some(run(app, "undo", On::Focus, tx));
    });
    outcome
}

#[test]
fn a_move_into_a_folder_it_made_is_undone_after_the_check() {
    hosted(
        MODULE,
        "a_move_into_a_folder_it_made_is_undone_after_the_check",
        |mut host| {
            let folder = listed(&mut host);
            moved_into_notes(&mut host, folder.path());

            chord(&mut host, 'z', false);

            wait_on_disk(&mut host, folder.path(), "todo.txt", true);
            wait_on_disk(&mut host, folder.path(), "notes", false);
        },
    );
}

#[test]
fn an_undo_with_an_item_in_the_way_prompts_dismisses_and_replaces() {
    hosted(
        MODULE,
        "an_undo_with_an_item_in_the_way_prompts_dismisses_and_replaces",
        |mut host| {
            let folder = listed(&mut host);
            moved_into_notes(&mut host, folder.path());
            let in_the_way = folder.path().join("todo.txt");
            std::fs::write(&in_the_way, "in the way").expect("the item in the way");

            assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
            assert!(host.run_until(PATIENCE, |host| conflict_dialog::is_open(host.app())));
            while host.turn() {}

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert!(!conflict_dialog::is_open(host.app()));
            assert_eq!(
                std::fs::read_to_string(folder.path().join("notes/todo.txt")).ok(),
                Some("todo.txt".to_owned()),
                "the moved item stays where the move put it"
            );
            assert_eq!(
                std::fs::read_to_string(&in_the_way).ok(),
                Some("in the way".to_owned())
            );
            assert!(host.app().browser().pending_undo_group().is_some());

            assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
            assert!(host.run_until(PATIENCE, |host| conflict_dialog::is_open(host.app())));
            while host.turn() {}
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            wait_on_disk(&mut host, folder.path(), "notes", false);
            assert_eq!(
                std::fs::read_to_string(&in_the_way).ok(),
                Some("todo.txt".to_owned())
            );
        },
    );
}

/// With nothing to undo the key is not taken, and the next stage may read it.
#[test]
fn with_nothing_to_undo_the_key_is_not_taken() {
    hosted(
        MODULE,
        "with_nothing_to_undo_the_key_is_not_taken",
        |mut host| {
            let _folder = listed(&mut host);
            assert_eq!(undo_now(&mut host), Some(Outcome::Declined));
        },
    );
}

fn move_into_archive(host: &mut Offscreen, folder: &Path, name: &str) {
    let destination = Location::local(folder.join("archive"));
    let source = Location::local(folder.join(name));
    act(host, |app| {
        app.browser.transfer(
            destination,
            vec![PasteItem {
                source,
                conflict: TransferConflict::FailIfExists,
                target_name: None,
            }],
            true,
            false,
        );
    });
    wait_on_disk(host, folder, &format!("archive/{name}"), true);
    wait_on_disk(host, folder, name, false);
}

fn press_key(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
}

fn has_live_element_with_suffix(host: &mut Offscreen, suffix: &str) -> bool {
    host.runtime().elements().into_iter().any(|el| {
        !el.exiting
            && el
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("conflict-") && key.ends_with(suffix))
    })
}

fn is_focused_element_with_suffix(host: &mut Offscreen, suffix: &str) -> bool {
    host.runtime().elements().into_iter().any(|el| {
        !el.exiting
            && el.focused
            && el
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("conflict-") && key.ends_with(suffix))
    })
}

#[test]
fn an_opposite_kind_move_undo_offers_discard_and_unblocks_older_history() {
    hosted(
        MODULE,
        "an_opposite_kind_move_undo_offers_discard_and_unblocks_older_history",
        |mut host| {
            let folder = listed(&mut host);
            // Older undo entry beneath the move.
            act(&mut host, |app| {
                let todo = entry(app, "todo.txt");
                app.browser.rename(todo, "older-rename.txt".to_owned());
            });
            wait_on_disk(&mut host, folder.path(), "older-rename.txt", true);

            // Top undo entry: move the `pictures` folder into `archive/`.
            move_into_archive(&mut host, folder.path(), "pictures");

            // Create a regular file at the original folder path so every item collides
            // with an opposite-kind occupant.
            let blocker = folder.path().join("pictures");
            std::fs::write(&blocker, "blocker").expect("blocker file");

            // First Ctrl+Z opens the conflict dialog offering Cancel (focused) and Discard,
            // with neither Skip nor Replace.
            assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
            assert!(host.run_until(PATIENCE, |host| conflict_dialog::is_open(host.app())));
            while host.turn() {}
            assert!(is_focused_element_with_suffix(&mut host, "-cancel"));
            assert!(has_live_element_with_suffix(&mut host, "-discard"));
            assert!(!has_live_element_with_suffix(&mut host, "-skip"));
            assert!(!has_live_element_with_suffix(&mut host, "-primary"));

            // Cancelling leaves the stuck move entry intact without touching disk.
            press_key(&mut host, Key::Escape);
            assert!(!conflict_dialog::is_open(host.app()));
            assert!(host.app().browser().pending_undo_move().is_some());
            assert_eq!(
                std::fs::read_to_string(&blocker).ok().as_deref(),
                Some("blocker")
            );
            assert!(folder.path().join("archive/pictures").is_dir());

            // Re-opening and choosing Discard pops the unresolvable move entry without
            // modifying files on disk.
            assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
            assert!(host.run_until(PATIENCE, |host| conflict_dialog::is_open(host.app())));
            while host.turn() {}
            press_key(&mut host, Key::Tab);
            assert!(is_focused_element_with_suffix(&mut host, "-discard"));
            press_key(&mut host, Key::Enter);
            assert!(host.run_until(PATIENCE, |host| !conflict_dialog::is_open(host.app())));
            while host.turn() {}
            assert!(host.app().browser().pending_undo_move().is_none());
            assert!(host.app().browser().pending_undo_rename().is_some());
            assert_eq!(
                std::fs::read_to_string(&blocker).ok().as_deref(),
                Some("blocker")
            );
            assert!(folder.path().join("archive/pictures").is_dir());
            assert!(folder.path().join("older-rename.txt").exists());

            // Next Ctrl+Z now reaches and executes the preceding rename undo.
            chord(&mut host, 'z', false);
            wait_on_disk(&mut host, folder.path(), "todo.txt", true);
            wait_on_disk(&mut host, folder.path(), "older-rename.txt", false);
        },
    );
}

#[test]
fn an_opposite_kind_move_redo_offers_discard_and_unblocks_older_redo() {
    hosted(
        MODULE,
        "an_opposite_kind_move_redo_offers_discard_and_unblocks_older_redo",
        |mut host| {
            let folder = listed(&mut host);
            // Push Move first, then Rename, then undo both so the redo stack has
            // [Rename (older), Move (top)].
            move_into_archive(&mut host, folder.path(), "pictures");
            act(&mut host, |app| {
                let todo = entry(app, "todo.txt");
                app.browser.rename(todo, "older-redo.txt".to_owned());
            });
            wait_on_disk(&mut host, folder.path(), "older-redo.txt", true);

            chord(&mut host, 'z', false);
            wait_on_disk(&mut host, folder.path(), "todo.txt", true);
            chord(&mut host, 'z', false);
            wait_on_disk(&mut host, folder.path(), "pictures", true);
            wait_on_disk(&mut host, folder.path(), "archive/pictures", false);

            // Create a regular file at the redo destination so redoing the folder move
            // collides with an opposite-kind occupant.
            let blocker = folder.path().join("archive/pictures");
            std::fs::write(&blocker, "redo blocker").expect("redo blocker file");

            // Redo prompts with Cancel (focused) and Discard.
            chord(&mut host, 'y', false);
            assert!(host.run_until(PATIENCE, |host| conflict_dialog::is_open(host.app())));
            while host.turn() {}
            assert!(is_focused_element_with_suffix(&mut host, "-cancel"));
            assert!(has_live_element_with_suffix(&mut host, "-discard"));
            assert!(!has_live_element_with_suffix(&mut host, "-skip"));
            assert!(!has_live_element_with_suffix(&mut host, "-primary"));

            // Escape preserves the redo stack and disk.
            press_key(&mut host, Key::Escape);
            assert!(!conflict_dialog::is_open(host.app()));
            assert!(host.app().browser().pending_redo_move().is_some());
            assert_eq!(
                std::fs::read_to_string(&blocker).ok().as_deref(),
                Some("redo blocker")
            );
            assert!(folder.path().join("pictures").is_dir());

            // Choosing Discard pops the stuck redo entry without touching disk.
            chord(&mut host, 'y', false);
            assert!(host.run_until(PATIENCE, |host| conflict_dialog::is_open(host.app())));
            while host.turn() {}
            press_key(&mut host, Key::Tab);
            assert!(is_focused_element_with_suffix(&mut host, "-discard"));
            press_key(&mut host, Key::Enter);
            assert!(host.run_until(PATIENCE, |host| !conflict_dialog::is_open(host.app())));
            while host.turn() {}
            assert!(host.app().browser().pending_redo_move().is_none());
            assert!(host.app().browser().pending_redo_rename().is_some());
            assert_eq!(
                std::fs::read_to_string(&blocker).ok().as_deref(),
                Some("redo blocker")
            );
            assert!(folder.path().join("pictures").is_dir());

            // Next Ctrl+Y executes the older redo entry.
            chord(&mut host, 'y', false);
            wait_on_disk(&mut host, folder.path(), "older-redo.txt", true);
            wait_on_disk(&mut host, folder.path(), "todo.txt", false);
        },
    );
}

#[test]
fn replay_prompt_options_distinguish_discardable_partial_and_replaceable_cases() {
    let collision = |name: &str, source_folder: bool, existing_folder: bool| ReplayCollision {
        record: MoveRecord {
            original: Location::local(format!("/tmp/test/{name}")),
            current: Location::local(format!("/tmp/test/dest/{name}")),
            renamed: Vec::new(),
            replaced: None,
        },
        kinds: TransferTargetCollision::between(source_folder, existing_folder),
    };
    let opposite = collision("dir", true, false);
    let opposite_other = collision("dir2", true, false);
    let replaceable = collision("file.txt", false, false);

    // Every remaining item is opposite-kind with nothing accepted -> Discard offered.
    assert_eq!(
        replay_prompt_options(&opposite, &[], 0),
        ReplayPromptOptions {
            apply_to_all: false,
            skip: false,
            replace: false,
            discard: true,
        }
    );
    assert_eq!(
        replay_prompt_options(&opposite, std::slice::from_ref(&opposite_other), 0),
        ReplayPromptOptions {
            apply_to_all: false,
            skip: false,
            replace: false,
            discard: true,
        }
    );

    // Partial-applicable: a later replaceable item or already-accepted item keeps Skip, not Discard.
    assert_eq!(
        replay_prompt_options(&opposite, std::slice::from_ref(&replaceable), 0),
        ReplayPromptOptions {
            apply_to_all: true,
            skip: true,
            replace: false,
            discard: false,
        }
    );
    assert_eq!(
        replay_prompt_options(&opposite, &[], 1),
        ReplayPromptOptions {
            apply_to_all: false,
            skip: true,
            replace: false,
            discard: false,
        }
    );

    // Replaceable items keep Replace, not Discard.
    assert_eq!(
        replay_prompt_options(&replaceable, std::slice::from_ref(&opposite), 0),
        ReplayPromptOptions {
            apply_to_all: false,
            skip: false,
            replace: true,
            discard: false,
        }
    );
    assert_eq!(
        replay_prompt_options(&replaceable, &[], 0),
        ReplayPromptOptions {
            apply_to_all: false,
            skip: false,
            replace: true,
            discard: false,
        }
    );

    // Discardable explanation names undo vs redo history; non-discardable omits the note.
    let undo_discard_text = replay_conflict_explanation(&opposite, false, true);
    let redo_discard_text = replay_conflict_explanation(&opposite, true, true);
    let non_discard_text = replay_conflict_explanation(&opposite, false, false);
    assert!(undo_discard_text.contains("undo history"));
    assert!(redo_discard_text.contains("redo history"));
    assert!(!non_discard_text.contains("Discard"));
}

/// Blocks the first `Stat` on `name` inside `dir` until `release` is called.
struct SlowProbe {
    _quirks: FsQuirks,
    release: Option<mpsc::Sender<()>>,
    answered: Arc<AtomicBool>,
}

impl SlowProbe {
    fn on(dir: &Path, name: &'static str) -> Self {
        let (release, held) = mpsc::channel::<()>();
        let answered = Arc::new(AtomicBool::new(false));
        let looked_up = answered.clone();
        let quirks = FsQuirks::install(
            dir,
            Quirks {
                before: vec![(
                    FsOp::Stat,
                    name,
                    0,
                    Box::new(move || {
                        let _ = held.recv();
                        looked_up.store(true, Ordering::SeqCst);
                    }),
                )],
                ..Quirks::ext4()
            },
        );
        Self {
            _quirks: quirks,
            release: Some(release),
            answered,
        }
    }

    fn release(&mut self) {
        if let Some(tx) = self.release.take() {
            let _ = tx.send(());
        }
    }

    fn wait_answered(&self, host: &mut Offscreen, what: &str) {
        let ok = host.run_until(PATIENCE, |_| self.answered.load(Ordering::SeqCst));
        assert!(ok, "timed out waiting for {what}");
        while host.turn() {}
    }

    fn wait_answered_glib(&self, what: &str) {
        let context = glib::MainContext::default();
        let deadline = Instant::now() + PATIENCE;
        while !self.answered.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..20 {
            context.iteration(false);
        }
    }
}

impl Drop for SlowProbe {
    fn drop(&mut self) {
        self.release();
    }
}

fn tree_contains_text(node: &serde_json::Value, needle: &str) -> bool {
    if node["text"].as_str() == Some(needle) || node["name"].as_str() == Some(needle) {
        return true;
    }
    node["children"].as_array().is_some_and(|children| {
        children
            .iter()
            .any(|child| tree_contains_text(child, needle))
    })
}

fn collect_buttons<'a>(node: &'a serde_json::Value, out: &mut Vec<&'a serde_json::Value>) {
    if matches!(node["role"].as_str(), Some("button" | "default-button")) {
        out.push(node);
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            collect_buttons(child, out);
        }
    }
}

fn click_button_named(host: &mut Offscreen, name: &str) {
    let tree = host.tree();
    let mut buttons = Vec::new();
    collect_buttons(&tree, &mut buttons);
    let key = buttons
        .iter()
        .find(|node| node["name"] == name)
        .unwrap_or_else(|| panic!("no button named {name:?} in {buttons:?}"))["key"]
        .as_str()
        .expect("button has key")
        .to_owned();
    let elements = host.runtime().elements();
    let drawn = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .unwrap_or_else(|| panic!("button {key} is drawn"));
    let [x, y, w, h] = drawn.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
}

fn assert_listing_focused(host: &mut Offscreen, context: &str) {
    let expected = shell::view_focus(host.app()).expect("active view focus key");
    let focused: Vec<String> = host
        .runtime()
        .elements()
        .into_iter()
        .filter(|el| !el.exiting && el.focused)
        .filter_map(|el| el.key)
        .collect();
    assert!(
        focused.iter().any(|key| key == expected),
        "{context}: expected listing focus {expected:?}, got {focused:?}"
    );
}

fn assert_preparing_dialog_open(host: &mut Offscreen, context: &str) {
    assert!(
        transfer::dialog_open(host.app()),
        "{context}: preparing dialog must be open"
    );
    let tree = host.tree();
    assert!(
        tree_contains_text(&tree, "Preparing items…"),
        "{context}: dialog must show \"Preparing items…\""
    );
    let mut buttons = Vec::new();
    collect_buttons(&tree, &mut buttons);
    assert!(
        buttons.iter().any(|node| node["name"] == "Cancel"),
        "{context}: dialog must offer a Cancel button"
    );
}

fn setup_slow_move_history(host: &mut Offscreen, redo: bool) -> (tempfile::TempDir, PathBuf) {
    let folder = listed(host);
    move_into_archive(host, folder.path(), "todo.txt");
    if redo {
        chord(host, 'z', false);
        wait_on_disk(host, folder.path(), "todo.txt", true);
        wait_on_disk(host, folder.path(), "archive/todo.txt", false);
    }
    let watched_dir = if redo {
        folder.path().to_path_buf()
    } else {
        folder.path().join("archive")
    };
    (folder, watched_dir)
}

#[test]
fn slow_undo_and_redo_show_preparing_dialog_and_cancel_via_button_or_escape() {
    hosted(
        MODULE,
        "slow_undo_and_redo_show_preparing_dialog_and_cancel_via_button_or_escape",
        |mut host| {
            for (redo, use_escape) in [(false, false), (false, true), (true, false), (true, true)] {
                let (folder, watched_dir) = setup_slow_move_history(&mut host, redo);
                let mut probe = SlowProbe::on(&watched_dir, "todo.txt");
                let tab = shell::tabs::shown_tab(host.app());
                let label = format!("redo={redo} escape={use_escape}");

                // Trigger Undo (Ctrl+Z) or Redo (Ctrl+Shift+Z) without advancing virtual time.
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Command('z'),
                        mods: Mods {
                            ctrl: true,
                            cmd: true,
                            shift: redo,
                            ..Mods::default()
                        },
                    },
                );
                host.step_virtual(0.0);

                assert_eq!(
                    host.app().undo.checking.len(),
                    1,
                    "{label}: checking task registered"
                );
                let cancellable = host.app().undo.checking[0].cancellable.clone();
                assert!(
                    shell::tabs::is_busy(host.app(), tab),
                    "{label}: tab is busy while checking"
                );
                assert!(
                    !transfer::dialog_open(host.app()),
                    "{label}: dialog stays hidden before reveal delay"
                );

                // Still hidden at 200 ms; revealed past the 350 ms threshold.
                host.step_virtual(0.2);
                assert!(
                    !transfer::dialog_open(host.app()),
                    "{label}: dialog still hidden at 200 ms"
                );
                host.step_virtual(0.2);
                assert_preparing_dialog_open(&mut host, &label);

                // Duplicate replay while checking does not register a second task.
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Command('z'),
                        mods: Mods {
                            ctrl: true,
                            cmd: true,
                            shift: redo,
                            ..Mods::default()
                        },
                    },
                );
                host.step_virtual(0.0);
                assert_eq!(host.app().undo.checking.len(), 1);

                // Cancel via Escape or clicking the Cancel button.
                if use_escape {
                    send_key(
                        &mut host,
                        KeyEvent {
                            key: Key::Escape,
                            mods: Mods::default(),
                        },
                    );
                    host.step_virtual(0.0);
                } else {
                    click_button_named(&mut host, "Cancel");
                }

                assert!(
                    cancellable.is_cancelled(),
                    "{label}: cancel triggers gio::Cancellable"
                );
                assert!(
                    host.app().undo.checking.is_empty(),
                    "{label}: cancelled entry removed from checking"
                );
                assert!(
                    !transfer::dialog_open(host.app()),
                    "{label}: preparing dialog dismissed"
                );
                assert!(
                    !shell::tabs::is_busy(host.app(), tab),
                    "{label}: tab no longer busy after cancel"
                );
                assert_listing_focused(&mut host, &label);

                // Unblocking the cancelled probe must skip resume and leave files untouched.
                probe.release();
                probe.wait_answered(&mut host, "cancelled presence probe");
                if redo {
                    assert!(
                        folder.path().join("todo.txt").exists()
                            && !folder.path().join("archive/todo.txt").exists(),
                        "{label}: cancelled redo probe leaves files untouched"
                    );
                    assert!(host.app().browser().pending_redo_move().is_some());
                } else {
                    assert!(
                        folder.path().join("archive/todo.txt").exists()
                            && !folder.path().join("todo.txt").exists(),
                        "{label}: cancelled undo probe leaves files untouched"
                    );
                    assert!(host.app().browser().pending_undo_move().is_some());
                }
                assert!(!conflict_dialog::is_open(host.app()));
                assert!(error_dialog::shown_details(host.app()).is_none());

                // Retrying Ctrl+Z / Ctrl+Shift+Z succeeds cleanly after cancellation.
                chord(&mut host, 'z', redo);
                if redo {
                    wait_on_disk(&mut host, folder.path(), "archive/todo.txt", true);
                    wait_on_disk(&mut host, folder.path(), "todo.txt", false);
                } else {
                    wait_on_disk(&mut host, folder.path(), "todo.txt", true);
                    wait_on_disk(&mut host, folder.path(), "archive/todo.txt", false);
                }
                let settled = host.run_until(PATIENCE, |h| {
                    !shell::tabs::is_busy(h.app(), tab) && !transfer::dialog_open(h.app())
                });
                assert!(settled, "{label}: tab settles after retry");
                while host.turn() {}
            }
        },
    );
}

#[test]
fn fast_local_undo_completes_without_flashing_preparing_dialog() {
    hosted(
        MODULE,
        "fast_local_undo_completes_without_flashing_preparing_dialog",
        |mut host| {
            let folder = listed(&mut host);
            move_into_archive(&mut host, folder.path(), "todo.txt");

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('z'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            let mut ever_opened = false;
            let deadline = Instant::now() + PATIENCE;
            while !folder.path().join("todo.txt").exists() {
                assert!(Instant::now() < deadline, "fast undo timed out");
                host.turn_virtual_zero();
                if transfer::dialog_open(host.app()) {
                    ever_opened = true;
                }
                host.wait_glib(Duration::from_millis(5));
            }
            while host.turn_virtual_zero() {
                if transfer::dialog_open(host.app()) {
                    ever_opened = true;
                }
            }
            assert!(
                !ever_opened,
                "fast local undo completing before reveal delay must never flash the dialog"
            );
            assert!(host.app().undo.checking.is_empty());
            assert!(!folder.path().join("archive/todo.txt").exists());
        },
    );
}

#[test]
fn slow_undo_conflict_dismisses_preparing_dialog_before_prompt() {
    hosted(
        MODULE,
        "slow_undo_conflict_dismisses_preparing_dialog_before_prompt",
        |mut host| {
            let (folder, watched_dir) = setup_slow_move_history(&mut host, false);
            std::fs::write(folder.path().join("todo.txt"), "blocker").expect("blocker file");
            let mut probe = SlowProbe::on(&watched_dir, "todo.txt");

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('z'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            host.step_virtual(0.0);
            host.step_virtual(0.4);
            assert_preparing_dialog_open(&mut host, "slow undo conflict");

            probe.release();
            let prompted = host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app()));
            assert!(prompted, "conflict dialog opens once slow probe answers");
            while host.turn() {}

            assert!(
                !transfer::dialog_open(host.app()),
                "preparing dialog is dismissed before conflict prompt"
            );
            assert!(host.app().undo.checking.is_empty());
        },
    );
}

#[test]
fn slow_undo_completes_and_restores_item_once_probe_answers() {
    hosted(
        MODULE,
        "slow_undo_completes_and_restores_item_once_probe_answers",
        |mut host| {
            let (folder, watched_dir) = setup_slow_move_history(&mut host, false);
            let tab = shell::tabs::shown_tab(host.app());
            let mut probe = SlowProbe::on(&watched_dir, "todo.txt");

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('z'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            host.step_virtual(0.0);
            host.step_virtual(0.4);
            assert_preparing_dialog_open(&mut host, "slow undo completion");

            probe.release();
            wait_on_disk(&mut host, folder.path(), "todo.txt", true);
            wait_on_disk(&mut host, folder.path(), "archive/todo.txt", false);
            let settled = host.run_until(PATIENCE, |h| {
                !shell::tabs::is_busy(h.app(), tab) && !transfer::dialog_open(h.app())
            });
            assert!(settled, "slow undo settles and dismisses progress dialog");
            assert!(host.app().undo.checking.is_empty());
        },
    );
}

#[test]
fn closing_tab_while_checking_undo_cancels_probe_and_skips_resume() {
    hosted(
        MODULE,
        "closing_tab_while_checking_undo_cancels_probe_and_skips_resume",
        |mut host| {
            let (folder, watched_dir) = setup_slow_move_history(&mut host, false);
            let tab1 = shell::tabs::shown_tab(host.app());
            let other = tempfile::tempdir().expect("other tab");
            let other_loc = Location::local(other.path());
            host.runtime().update(move |app, tx| {
                let tab2 = shell::tabs::open(app, Some(other_loc), 1, tx);
                assert_ne!(tab2, tab1);
                shell::tabs::show(app, tab1, tx);
            });
            host.step_virtual(0.0);

            let mut probe = SlowProbe::on(&watched_dir, "todo.txt");
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('z'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            host.step_virtual(0.0);
            let cancellable = host.app().undo.checking[0].cancellable.clone();
            host.step_virtual(0.4);
            assert_preparing_dialog_open(&mut host, "closing tab");

            host.runtime().update(move |app, tx| {
                assert!(shell::tabs::close(app, tab1, tx));
            });
            host.step_virtual(0.0);

            assert!(
                cancellable.is_cancelled(),
                "closing the tab cancels the in-flight undo presence probe"
            );
            assert!(!transfer::dialog_open(host.app()));
            assert!(host.app().undo.checking.is_empty());

            probe.release();
            probe.wait_answered(&mut host, "tab-closed undo probe");
            assert!(
                folder.path().join("archive/todo.txt").exists()
                    && !folder.path().join("todo.txt").exists(),
                "closing tab skips undo resume"
            );
            assert!(!conflict_dialog::is_open(host.app()));
            assert!(error_dialog::shown_details(host.app()).is_none());
        },
    );
}

#[test]
fn dropping_window_while_checking_undo_cancels_probe_and_skips_resume() {
    in_own_process(
        &format!("{MODULE}::dropping_window_while_checking_undo_cancels_probe_and_skips_resume"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let (folder, watched_dir) = setup_slow_move_history(&mut host, false);
            let mut probe = SlowProbe::on(&watched_dir, "todo.txt");

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('z'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            host.step_virtual(0.0);
            let cancellable = host.app().undo.checking[0].cancellable.clone();
            host.step_virtual(0.4);
            assert_preparing_dialog_open(&mut host, "dropping window");

            drop(host);
            assert!(
                cancellable.is_cancelled(),
                "dropping the window cancels the in-flight undo presence probe"
            );

            probe.release();
            probe.wait_answered_glib("window-closed undo probe");
            assert!(
                folder.path().join("archive/todo.txt").exists()
                    && !folder.path().join("todo.txt").exists(),
                "dropping window skips undo resume"
            );
        },
    );
}

fn replacing_move_into_archive(
    host: &mut Offscreen,
    folder: &Path,
    name: &str,
    incoming: &str,
    original: &str,
) {
    let source_path = folder.join(name);
    let target_path = folder.join("archive").join(name);
    std::fs::write(&source_path, incoming).expect("seed incoming file");
    std::fs::write(&target_path, original).expect("seed replaced file");
    let destination = Location::local(folder.join("archive"));
    let source = Location::local(&source_path);
    act(host, |app| {
        app.browser.transfer(
            destination,
            vec![PasteItem {
                source,
                conflict: TransferConflict::ReplaceExisting,
                target_name: None,
            }],
            true,
            false,
        );
    });
    wait_on_disk(host, folder, name, false);
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app()
                .browser()
                .pending_undo_move()
                .is_some_and(|(_, records)| {
                    records.iter().any(|record| {
                        record.current == Location::local(&target_path) && record.replaced.is_some()
                    })
                })
        }),
        "replacing move recorded with staged Trash identity"
    );
    while host.turn() {}
}

#[test]
fn undoing_a_replacing_move_with_gone_item_notifies_and_can_restore_or_dismiss() {
    hosted(
        MODULE,
        "undoing_a_replacing_move_with_gone_item_notifies_and_can_restore_or_dismiss",
        |mut host| {
            let folder = listed(&mut host);
            // Older undo entry beneath the replacing moves to verify dismissal unblocks history.
            act(&mut host, |app| {
                let todo = entry(app, "todo.txt");
                app.browser.rename(todo, "older-rename.txt".to_owned());
            });
            wait_on_disk(&mut host, folder.path(), "older-rename.txt", true);

            // First replacing move: user dismisses the notice (Escape) -> original stays in Trash.
            replacing_move_into_archive(
                &mut host,
                folder.path(),
                "dismissed.txt",
                "incoming-1",
                "original-1",
            );
            let dismissed_target = folder.path().join("archive/dismissed.txt");
            std::fs::remove_file(&dismissed_target).expect("delete moved item");

            // Second replacing move on top: user chooses Restore from Trash (Enter) -> original returns.
            replacing_move_into_archive(
                &mut host,
                folder.path(),
                "restored.txt",
                "incoming-2",
                "original-2",
            );
            let restored_target = folder.path().join("archive/restored.txt");
            std::fs::remove_file(&restored_target).expect("delete moved item");

            // Ctrl+Z on the top replacing move shows the notice instead of silently discarding.
            assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
            assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
            while host.turn() {}
            let (_, _, title, summary, message) =
                error_dialog::shown_details(host.app()).expect("stranded original notice");
            assert_eq!(title, "Replaced original is still in Trash");
            assert_eq!(summary, Some("The moved item could not be found"));
            assert!(message.contains("restored.txt"), "{message}");
            assert!(message.contains("Trash"), "{message}");

            // Confirming Restore from Trash brings the replaced original back from Trash.
            press_key(&mut host, Key::Enter);
            wait_on_disk(&mut host, folder.path(), "archive/restored.txt", true);
            assert_eq!(
                std::fs::read_to_string(&restored_target).ok().as_deref(),
                Some("original-2")
            );
            assert!(error_dialog::shown_details(host.app()).is_none());

            // Undo the restore we just performed so the dismissed replacing move is back on top.
            chord(&mut host, 'z', false);
            wait_on_disk(&mut host, folder.path(), "archive/restored.txt", false);

            // Ctrl+Z on the dismissed replacing move notifies; pressing Escape leaves original in Trash
            // and discards the unreplayable move entry, unblocking the older rename entry.
            assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
            assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
            while host.turn() {}
            let (_, _, title, _, message) =
                error_dialog::shown_details(host.app()).expect("second stranded notice");
            assert_eq!(title, "Replaced original is still in Trash");
            assert!(message.contains("dismissed.txt"), "{message}");

            press_key(&mut host, Key::Escape);
            assert!(error_dialog::shown_details(host.app()).is_none());
            assert!(!dismissed_target.exists());
            assert!(host.app().browser().pending_undo_rename().is_some());

            // Next Ctrl+Z reaches the older rename undo cleanly.
            chord(&mut host, 'z', false);
            wait_on_disk(&mut host, folder.path(), "todo.txt", true);
            wait_on_disk(&mut host, folder.path(), "older-rename.txt", false);
        },
    );
}

#[test]
fn undoing_a_replacing_move_with_gone_item_and_emptied_trash_discards_without_notice() {
    hosted(
        MODULE,
        "undoing_a_replacing_move_with_gone_item_and_emptied_trash_discards_without_notice",
        |mut host| {
            let folder = listed(&mut host);
            replacing_move_into_archive(
                &mut host,
                folder.path(),
                "emptied.txt",
                "incoming",
                "original",
            );
            let target = folder.path().join("archive/emptied.txt");
            std::fs::remove_file(&target).expect("delete moved item");

            // Empty the isolated Trash before pressing Ctrl+Z.
            let xdg_data = std::env::var_os("XDG_DATA_HOME").expect("isolated XDG_DATA_HOME");
            let trash = PathBuf::from(xdg_data).join("Trash");
            if trash.exists() {
                std::fs::remove_dir_all(&trash).expect("empty isolated Trash");
            }

            assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().undo.checking.is_empty()
                        && h.app().browser().pending_undo_move().is_none()
                }),
                "unreplayable move entry discarded once check finishes"
            );
            while host.turn() {}
            assert!(error_dialog::shown_details(host.app()).is_none());
            assert!(!target.exists());
        },
    );
}
