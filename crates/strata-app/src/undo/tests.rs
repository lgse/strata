// SPDX-License-Identifier: MIT

use std::{collections::HashSet, path::Path};

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::{
    adapters::TransferTargetCollision,
    services::{MoveRecord, PasteItem, TransferConflict, TypedPath},
};

use super::replay::{
    ReplayCollision, ReplayPromptOptions, replay_conflict_explanation, replay_prompt_options,
};
use crate::{
    App,
    commands::{On, Outcome, run},
    conflict_dialog,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, hosted, send_key},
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
