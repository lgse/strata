// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Key as Logical, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::keys::{Binding, Key, KeyPress};

use super::super::{Action, Call, Outcome, Stage};
use super::routing::{at, f9, note, noted, part};
use super::{MODULE, act, focus_listing, listed, mods, press};
use crate::{
    App, shell,
    slots::Entry,
    test_support::{
        PATIENCE, folder_of,
        view::{browser_holds, field, hosted_over_in},
    },
};

thread_local! {
    static TAKES_END: Cell<bool> = const { Cell::new(false) };
}

fn reads_end(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    note("End, ahead");
    if TAKES_END.get() {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}
fn ahead(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    note("ahead");
    Outcome::Declined
}
fn after(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    note("after");
    Outcome::Declined
}
fn last(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    note("unclaimed");
    Outcome::Declined
}
fn after_rename(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    note("F2, after rename");
    Outcome::Declined
}

const PROBE: &[Action<App>] = &[
    Action::new("reads-end", reads_end).keys(&[at(Stage::Entry, |p: &KeyPress| {
        p.is(Binding::plain(Key::End))
    })]),
    Action::new("ahead", ahead).keys(&[at(Stage::Dismissal, f9)]),
    Action::new("after", after).keys(&[at(Stage::ItemNavigation, f9)]),
    Action::new("last", last).keys(&[at(Stage::Unclaimed, f9)]),
    Action::new("after-rename", after_rename).keys(&[at(Stage::ItemNavigation, |p: &KeyPress| {
        p.is(Binding::plain(Key::F2))
    })]),
];

fn probe_parts() -> Vec<Entry<App>> {
    struct Probe;
    crate::parts_and(vec![part::<Probe>("probe", PROBE, |_| None)])
}

#[test]
fn stage_span_boundaries_and_view_command_precedence_across_views() {
    hosted_over_in(
        (
            MODULE,
            "views::stage_span_boundaries_and_view_command_precedence_across_views",
        ),
        "columns",
        probe_parts,
        |mut h| {
            let folder = listed(&mut h);
            let ctrl = mods(true, false, false);
            for (mode, mode_key) in [("columns", '1'), ("icons", '2'), ("list", '3')] {
                press(&mut h, Logical::Command(mode_key), ctrl);
                assert_eq!(shell::preferences(h.app()).browser_mode, mode);
                focus_listing(&mut h);

                press(&mut h, Logical::Home, Mods::default());
                let first = browser_holds(&h).1;
                assert!(first.is_some());
                noted();

                TAKES_END.set(true);
                press(&mut h, Logical::End, Mods::default());
                assert_eq!(
                    (noted(), browser_holds(&h).1),
                    (vec!["End, ahead".into()], first.clone())
                );

                TAKES_END.set(false);
                press(&mut h, Logical::End, Mods::default());
                assert_eq!(noted(), ["End, ahead"]);
                assert_ne!(browser_holds(&h).1, first);

                press(&mut h, Logical::Function(9), Mods::default());
                assert_eq!(noted(), ["ahead", "after", "unclaimed"]);

                let copied = h.app().rows_copied();
                press(&mut h, Logical::Function(5), Mods::default());
                assert!(h.run_until(PATIENCE, |h| h.app().rows_copied() > copied));

                if mode == "columns" {
                    let empty = folder_of(&[]);
                    h.app().open(Location::local(empty.path()));
                    assert!(h.run_until(PATIENCE, |h| {
                        h.app().browser().active_location() == Some(Location::local(empty.path()))
                            && h.app().browser().column_entry_counts(0).is_some()
                    }));
                    while h.turn() {}
                    noted();
                    press(&mut h, Logical::Function(2), Mods::default());
                    assert_eq!(
                        (noted(), field(&h)),
                        (vec!["F2, after rename".into()], None)
                    );
                    h.app().open(Location::local(folder.path()));
                    assert!(h.run_until(PATIENCE, |h| {
                        h.app().browser().active_location() == Some(Location::local(folder.path()))
                            && h.app().browser().column_entry_counts(0).is_some()
                    }));
                    act(&mut h, |_, _| {});
                }
            }
        },
    );
}
