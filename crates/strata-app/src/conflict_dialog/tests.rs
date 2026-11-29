// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use strata_components::dialog::Focus;
use strata_fs::{adapters::TransferTargetCollision, services::TransferConflict};

use super::{
    ConflictActions, ConflictChoice, ConflictFocus, ConflictPrompt, covered_by_answer,
    initial_focus, is_open, prompt, shown_name_of_open, toggle_apply_all,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted, send_key},
};

const MODULE: &str = "conflict_dialog::tests";

fn press(host: &mut Offscreen, key: Key, shift: bool) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        },
    );
    host.turn();
    while host.turn() {}
}

#[test]
fn visibility_initial_focus_and_apply_to_all_coverage_follow_gtk_rules() {
    assert_eq!(ConflictPrompt::visibility(0, 0), (false, false));
    assert_eq!(ConflictPrompt::visibility(0, 1), (false, true));
    assert_eq!(ConflictPrompt::visibility(2, 0), (true, true));

    for (actions, expected) in [
        (
            ConflictActions {
                replace: true,
                keep_both: true,
                merge: false,
                focus: ConflictFocus::Replace,
            },
            Focus::Primary,
        ),
        (
            ConflictActions {
                replace: true,
                keep_both: true,
                merge: false,
                focus: ConflictFocus::KeepBoth,
            },
            Focus::Action("keep-both".to_owned()),
        ),
        (
            ConflictActions {
                replace: false,
                keep_both: true,
                merge: false,
                focus: ConflictFocus::Replace,
            },
            Focus::Action("keep-both".to_owned()),
        ),
        (
            ConflictActions {
                replace: false,
                keep_both: false,
                merge: false,
                focus: ConflictFocus::Replace,
            },
            Focus::Action("cancel".to_owned()),
        ),
    ] {
        assert_eq!(initial_focus(actions), expected, "{actions:?}");
    }

    let remaining = vec![
        ("same-kind", TransferTargetCollision::between(false, false)),
        ("mismatched", TransferTargetCollision::between(false, true)),
    ];
    let (covered, rest) =
        covered_by_answer(remaining, TransferConflict::ReplaceExisting, |(_, k)| *k);
    assert_eq!(covered.len(), 1);
    assert_eq!(covered[0].0, "same-kind");
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].0, "mismatched");
}

#[test]
fn keyboard_navigation_apply_to_all_and_escape_dismissal_work_across_chained_prompts() {
    hosted(
        MODULE,
        "keyboard_navigation_apply_to_all_and_escape_dismissal_work_across_chained_prompts",
        |mut host| {
            let chosen: Rc<RefCell<Vec<(ConflictChoice, bool)>>> = Rc::default();
            let chosen_esc = chosen.clone();
            host.runtime().update(move |app: &mut App, _| {
                prompt(
                    app,
                    ConflictPrompt {
                        name: "todo.txt".to_owned(),
                        explanation: "Already exists.".to_owned(),
                        apply_to_all_visible: true,
                        skip_visible: true,
                        actions: ConflictActions {
                            replace: true,
                            keep_both: true,
                            merge: false,
                            focus: ConflictFocus::Replace,
                        },
                    },
                    move |_, choice, apply| chosen_esc.borrow_mut().push((choice, apply)),
                );
            });
            while host.turn() {}
            assert!(is_open(host.app()));

            press(&mut host, Key::Escape, false);
            assert!(!is_open(host.app()));
            assert!(chosen.borrow().is_empty(), "Escape must abandon");

            let chosen_chain = chosen.clone();
            host.runtime().update(move |app: &mut App, _| {
                let inner = chosen_chain.clone();
                prompt(
                    app,
                    ConflictPrompt {
                        name: "first.txt".to_owned(),
                        explanation: "First.\n\nSecond paragraph.".to_owned(),
                        apply_to_all_visible: true,
                        skip_visible: true,
                        actions: ConflictActions {
                            replace: true,
                            keep_both: true,
                            merge: false,
                            focus: ConflictFocus::Replace,
                        },
                    },
                    move |app, choice, apply| {
                        inner.borrow_mut().push((choice, apply));
                        let inner2 = inner.clone();
                        prompt(
                            app,
                            ConflictPrompt {
                                name: "second.txt".to_owned(),
                                explanation: "Second.".to_owned(),
                                apply_to_all_visible: true,
                                skip_visible: false,
                                actions: ConflictActions {
                                    replace: true,
                                    keep_both: true,
                                    merge: false,
                                    focus: ConflictFocus::Replace,
                                },
                            },
                            move |_, choice2, apply2| {
                                inner2.borrow_mut().push((choice2, apply2));
                            },
                        );
                    },
                );
                toggle_apply_all(app);
            });
            while host.turn() {}

            // Shift+Tab from Replace lands on Keep Both; Return activates Keep Both.
            press(&mut host, Key::Tab, true);
            press(&mut host, Key::Enter, false);
            assert!(host.run_until(PATIENCE, |_| !chosen.borrow().is_empty()));
            while host.turn() {}
            assert_eq!(*chosen.borrow(), vec![(ConflictChoice::KeepBoth, true)]);
            assert!(is_open(host.app()), "chained prompt opens immediately");

            // The chained prompt resets Apply to All to false and starts on Replace.
            press(&mut host, Key::Enter, false);
            assert!(host.run_until(PATIENCE, |_| chosen.borrow().len() == 2));
            while host.turn() {}
            assert_eq!(
                *chosen.borrow(),
                vec![
                    (ConflictChoice::KeepBoth, true),
                    (ConflictChoice::Replace, false),
                ]
            );
            assert!(!is_open(host.app()));
        },
    );
}

fn simple_prompt(name: &str) -> ConflictPrompt {
    ConflictPrompt {
        name: name.to_owned(),
        explanation: "Already exists.".to_owned(),
        apply_to_all_visible: false,
        skip_visible: false,
        actions: ConflictActions {
            replace: true,
            keep_both: true,
            merge: false,
            focus: ConflictFocus::Replace,
        },
    }
}

#[test]
fn queued_conflict_prompts_preserve_open_prompt_and_keep_chained_prompts_together() {
    hosted(
        MODULE,
        "queued_conflict_prompts_preserve_open_prompt_and_keep_chained_prompts_together",
        |mut host| {
            let log: Rc<RefCell<Vec<(&'static str, ConflictChoice)>>> = Rc::default();
            let op1_log = log.clone();
            let op2_log = log.clone();
            host.runtime().update(move |app: &mut App, _| {
                let op1_chained = op1_log.clone();
                prompt(app, simple_prompt("op1-a.txt"), move |app, choice, _| {
                    op1_chained.borrow_mut().push(("op1-a", choice));
                    let op1_b = op1_chained.clone();
                    prompt(app, simple_prompt("op1-b.txt"), move |_, choice2, _| {
                        op1_b.borrow_mut().push(("op1-b", choice2));
                    });
                });
                prompt(app, simple_prompt("op2.txt"), move |_, choice, _| {
                    op2_log.borrow_mut().push(("op2", choice));
                });
            });
            while host.turn() {}
            assert_eq!(shown_name_of_open(host.app()), Some("op1-a.txt"));

            // Confirming op1-a opens op1-b before the separately queued op2.
            press(&mut host, Key::Enter, false);
            assert!(host.run_until(PATIENCE, |h| {
                shown_name_of_open(h.app()) == Some("op1-b.txt")
            }));
            while host.turn() {}

            // Finishing op1-b advances to the queued op2 prompt.
            press(&mut host, Key::Enter, false);
            assert!(host.run_until(PATIENCE, |h| {
                shown_name_of_open(h.app()) == Some("op2.txt")
            }));
            while host.turn() {}

            // Cancelling op2 closes the dialog without invoking op2's callback.
            press(&mut host, Key::Escape, false);
            assert!(!is_open(host.app()));
            assert_eq!(
                *log.borrow(),
                vec![
                    ("op1-a", ConflictChoice::Replace),
                    ("op1-b", ConflictChoice::Replace),
                ]
            );
        },
    );
}
