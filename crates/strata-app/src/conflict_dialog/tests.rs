// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use rune::{Key, Mods};
use strata_components::dialog::{BACKDROP_KEY, Focus};
use strata_core::model::Location;
use strata_fs::{
    adapters::TransferTargetCollision,
    services::{TransferConflict, VolumeRelation},
};

use super::{
    ConflictActions, ConflictChoice, ConflictFocus, ConflictPrompt, covered_by_answer,
    initial_focus, is_open, prompt, shown_name_of_open, toggle_apply_all,
};
use crate::{
    App, drop_dialog, error_dialog,
    host::offscreen::Offscreen,
    settings_dialog,
    test_support::{
        PATIENCE, hosted,
        view::{idle, press, shift},
    },
};

fn acts(replace: bool, keep_both: bool, discard: bool, focus: ConflictFocus) -> ConflictActions {
    ConflictActions {
        replace,
        keep_both,
        merge: false,
        discard,
        focus,
    }
}

fn simple(name: &str, apply_all: bool) -> ConflictPrompt {
    ConflictPrompt {
        name: name.to_owned(),
        explanation: "Already exists.".to_owned(),
        apply_to_all_visible: apply_all,
        skip_visible: apply_all,
        actions: acts(true, true, false, ConflictFocus::Replace),
    }
}

fn wait_open(host: &mut Offscreen, name: &str) {
    assert!(host.run_until(PATIENCE, |h| shown_name_of_open(h.app()) == Some(name)));
    idle(host);
}

#[test]
fn visibility_focus_and_apply_all_coverage() {
    assert_eq!(ConflictPrompt::visibility(0, 0), (false, false));
    assert_eq!(ConflictPrompt::visibility(0, 1), (false, true));
    assert_eq!(ConflictPrompt::visibility(2, 0), (true, true));
    for (a, exp) in [
        (
            acts(true, true, false, ConflictFocus::Replace),
            Focus::Primary,
        ),
        (
            acts(true, true, false, ConflictFocus::KeepBoth),
            Focus::Action("keep-both".into()),
        ),
        (
            acts(false, true, false, ConflictFocus::Replace),
            Focus::Action("keep-both".into()),
        ),
        (
            acts(false, false, true, ConflictFocus::Replace),
            Focus::Action("cancel".into()),
        ),
    ] {
        assert_eq!(initial_focus(a), exp);
    }
    let rem = vec![
        ("same", TransferTargetCollision::between(false, false)),
        ("diff", TransferTargetCollision::between(false, true)),
    ];
    let (cov, rest) = covered_by_answer(rem, TransferConflict::ReplaceExisting, |(_, k)| *k);
    assert_eq!((cov[0].0, rest[0].0), ("same", "diff"));
}

#[test]
fn chained_queued_callback_gap_and_shared_backdrop() {
    hosted(
        "conflict_dialog::tests",
        "chained_queued_callback_gap_and_shared_backdrop",
        test_flow,
    );
}

fn test_flow(mut host: Offscreen) {
    let plain = Mods::default();
    type ChoiceLog = Rc<RefCell<Vec<(&'static str, ConflictChoice, bool)>>>;
    let chosen: ChoiceLog = Rc::default();

    // Shift+Tab selects KeepBoth with apply-all; chained op1-b precedes queued op2 & resets apply-all; Esc cancels op2.
    let (c1, c2) = (chosen.clone(), chosen.clone());
    host.runtime().update(move |app, _| {
        let inner = c1.clone();
        prompt(app, simple("op1-a.txt", true), move |app, c, a| {
            inner.borrow_mut().push(("op1-a", c, a));
            let inner2 = inner.clone();
            prompt(app, simple("op1-b.txt", true), move |_, c2, a2| {
                inner2.borrow_mut().push(("op1-b", c2, a2))
            });
        });
        prompt(app, simple("op2.txt", false), move |_, c, a| {
            c2.borrow_mut().push(("op2", c, a))
        });
        toggle_apply_all(app);
    });
    idle(&mut host);
    let primary = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("conflict-1-primary"))
        .unwrap();
    assert!(is_open(host.app()) && primary.focused && !primary.focus_visible);
    press(&mut host, Key::Tab, shift());
    press(&mut host, Key::Enter, plain);
    wait_open(&mut host, "op1-b.txt");
    press(&mut host, Key::Enter, plain);
    wait_open(&mut host, "op2.txt");
    press(&mut host, Key::Escape, plain);
    assert!(!is_open(host.app()));
    assert_eq!(
        *chosen.borrow(),
        [
            ("op1-a", ConflictChoice::KeepBoth, true),
            ("op1-b", ConflictChoice::Replace, false)
        ]
    );

    // Competing prompt arriving during pending_callback gap stays behind chained collision.
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (l1, l2) = (log.clone(), log.clone());
    host.runtime().update(move |app, _| {
        let lb = l1.clone();
        prompt(app, simple("gap-a.txt", false), move |app, _, _| {
            l1.borrow_mut().push("gap-a");
            let inner = lb.clone();
            prompt(app, simple("gap-b.txt", false), move |_, _, _| {
                inner.borrow_mut().push("gap-b")
            });
        });
    });
    idle(&mut host);
    host.runtime().update(move |app, _| {
        super::choose(app, ConflictChoice::Replace);
        assert!(app.conflict_dialog.pending_callback);
        prompt(app, simple("gap-c.txt", false), move |_, _, _| {
            l2.borrow_mut().push("gap-c")
        });
        assert!(!is_open(app));
    });
    idle(&mut host);
    assert_eq!(shown_name_of_open(host.app()), Some("gap-b.txt"));
    press(&mut host, Key::Enter, plain);
    wait_open(&mut host, "gap-c.txt");
    press(&mut host, Key::Enter, plain);
    assert!(host.run_until(PATIENCE, |h| !is_open(h.app())));
    assert_eq!(*log.borrow(), ["gap-a", "gap-b", "gap-c"]);

    // Concurrent dialogs share one backdrop and keep focus on error-primary.
    let focused = |h: &mut Offscreen| {
        let mut k = None;
        h.runtime()
            .update(|_: &mut App, tx| k = tx.focused().map(str::to_owned));
        k
    };
    host.runtime().update(|app, tx| {
        prompt(app, simple("collide.txt", false), |_, _, _| {});
        drop_dialog::prompt(
            app,
            Location::local("/tmp/dest"),
            vec![Location::local("/tmp/src.txt")],
            VolumeRelation::Different,
        );
        settings_dialog::open_settings_tx(app, tx);
        error_dialog::show(app, error_dialog::Error::new("Failed", "Detail"));
    });
    idle(&mut host);
    let backdrops = host
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some(BACKDROP_KEY))
        .count();
    assert_eq!(
        (backdrops, focused(&mut host).as_deref()),
        (1, Some("error-primary"))
    );
    host.runtime().update(|app, _| super::dismiss(app));
    idle(&mut host);
    assert!(!is_open(host.app()) && focused(&mut host).as_deref() == Some("error-primary"));
}
