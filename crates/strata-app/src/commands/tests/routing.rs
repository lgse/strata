// SPDX-License-Identifier: MIT

use std::{
    any::TypeId,
    cell::{Cell, RefCell},
};

use rune::{El, Key as Logical, KeyEvent, Mods, Tx, el};
use strata_desktop::keys::{Binding, Key, KeyPress, Map, Modifiers, bindings::TAB_NUMBERS};

use super::super::{
    Action, Call, Holds, Keys, On, Outcome, Reads, Situation, Stage, always, on_key, read, run,
};
use super::{MODULE, act, mods, press};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    slots::{Entry, Frame, Place},
    test_support::{hosted_over, idle_view},
};

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    pub(super) static HOLDS: Cell<Option<Holds>> = const { Cell::new(None) };
    static BUILT: Cell<u32> = const { Cell::new(0) };
}

pub(super) fn note(line: impl Into<String>) {
    LOG.with_borrow_mut(|l| l.push(line.into()));
}
pub(super) fn noted() -> Vec<String> {
    LOG.with_borrow_mut(std::mem::take)
}

macro_rules! says {
    ($($name:ident: $line:literal => $out:expr;)*) => {
        $(fn $name(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome { note($line); $out })*
    };
}

fn f6(p: &KeyPress) -> bool {
    p.is(Binding::plain(Key::F6))
}
fn f8(p: &KeyPress) -> bool {
    p.is(Binding::plain(Key::F8))
}
pub(super) fn f9(p: &KeyPress) -> bool {
    p.is(Binding::plain(Key::F9))
}
fn f9_held(p: &KeyPress) -> bool {
    p.is(Binding::plain(Key::F9).ignoring(Modifiers::CONTROL_MASK.union(Modifiers::ALT_MASK)))
}

pub(super) const fn at(stage: Stage, reads: fn(&KeyPress) -> bool) -> Keys<App> {
    Keys {
        stage,
        reads: Reads::Press(reads),
        when: always,
    }
}

pub(super) fn part<P: 'static>(
    name: &'static str,
    commands: &'static [Action<App>],
    keyboard: fn(&App) -> Option<Holds>,
) -> Entry<App> {
    Entry {
        name,
        kind: TypeId::of::<P>,
        place: Place::Overlays(|_, _| None),
        listen: |_| None,
        publish: |_| {},
        caught_up: |_| {},
        customized: |_| {},
        poll: |_, _, _| false,
        switched: |_, _| {},
        tab_hidden: |_, _| {},
        tab_shown: |_, _| {},
        commands,
        keyboard,
    }
}

fn made_view(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    BUILT.set(BUILT.get() + 1);
    Some(
        el().key("made-view")
            .w(40.0)
            .h(20.0)
            .focusable(true)
            .child(rune::text("alpha beta").key("made-copy").selectable(true)),
    )
}

pub(super) fn view() -> Entry<App> {
    struct Files;
    Entry {
        place: Place::View(idle_view("made-view", made_view, |_| true)),
        ..part::<Files>("made-view", &[], |_| None)
    }
}

says! {
    runs_late: "late" => Outcome::Ran;
    declines_early: "early1" => Outcome::Declined;
    leaves: "left" => Outcome::Left;
    runs_early: "early2" => Outcome::Ran;
    after_left: "after-left" => Outcome::Ran;
    in_view: "in-view" => Outcome::Declined;
    in_made: "within-made" => Outcome::Declined;
    in_mad: "within-mad" => Outcome::Declined;
    st_tab: "tab" => Outcome::Declined;
    st_entry: "entry" => Outcome::Declined;
    st_zoom: "zoom" => Outcome::Declined;
    st_def_tab: "def-tab" => Outcome::Declined;
    st_inline: "inline" => Outcome::Declined;
    st_text: "text" => Outcome::Declined;
    st_files: "files" => Outcome::Declined;
    st_filter: "filter" => Outcome::Declined;
    st_after: "after" => Outcome::Declined;
    st_own: "own" => Outcome::Declined;
    st_unclaimed: "unclaimed" => Outcome::Declined;
}

fn digit(_: &mut App, c: &Call<'_>, _: &mut Tx) -> Outcome {
    note(format!(
        "tab {:?}",
        c.press.and_then(|p| p.digit_in(TAB_NUMBERS))
    ));
    Outcome::Ran
}
fn queues(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    app.later().then(|_, _| {
        note("applied");
        true
    });
    Outcome::Declined
}

const FIRST: &[Action<App>] = &[
    Action::new("late", runs_late).keys(&[at(Stage::ItemNavigation, f9)]),
    Action::new("early1", declines_early).keys(&[at(Stage::WindowCommands, f9)]),
    Action::new("leaves", leaves).keys(&[at(Stage::Entry, f8)]),
    Action::new("digit", digit).keys(&[Keys {
        stage: Stage::TabStrip,
        reads: Reads::Digits(TAB_NUMBERS),
        when: always,
    }]),
    Action::new("queues", queues).keys(&[at(Stage::Entry, |p| p.is(Binding::plain(Key::F7)))]),
    Action::new("in-view", in_view)
        .keys(&[at(Stage::ItemNavigation, f6).when(|_, s: &Situation| s.in_view())]),
    Action::new("within", in_made)
        .keys(&[at(Stage::ItemNavigation, f6).when(|_, s: &Situation| s.within("made"))]),
    Action::new("within-mad", in_mad)
        .keys(&[at(Stage::ItemNavigation, f6).when(|_, s: &Situation| s.within("mad"))]),
];
const SECOND: &[Action<App>] = &[
    Action::new("early2", runs_early).keys(&[at(Stage::WindowCommands, f9)]),
    Action::new("after-left", after_left).keys(&[at(Stage::ItemNavigation, f8)]),
];
macro_rules! stage_act {
    ($fn:ident, $name:literal, $stage:ident) => {
        Action::new($name, $fn).keys(&[at(Stage::$stage, f9_held)])
    };
}
const OWNER: &[Action<App>] = &[Action::new("own", st_own).keys(&[at(Stage::AfterYield, f9)])];
const STAGES: &[Action<App>] = &[
    stage_act!(st_tab, "tab", TabStrip),
    stage_act!(st_entry, "entry", Entry),
    stage_act!(st_zoom, "zoom", ZoomShortcut),
    stage_act!(st_def_tab, "def-tab", DefaultTabNavigation),
    stage_act!(st_inline, "inline", InlineEditing),
    stage_act!(st_text, "text", TextInput),
    Action::new("files", st_files).keys(&[at(Stage::FileCommands, f9_held).when(|_, s| !s.text())]),
    Action::new("filter", st_filter)
        .keys(&[at(Stage::FileCommands, f9_held).when(|_, s| s.filter())]),
    stage_act!(st_after, "after", AfterYield),
    stage_act!(st_unclaimed, "unclaimed", Unclaimed),
];

fn dispatch_parts() -> Vec<Entry<App>> {
    struct First;
    struct Second;
    vec![
        view(),
        part::<First>("first", FIRST, |_| None),
        part::<Second>("second", SECOND, |_| None),
    ]
}

fn owner_parts() -> Vec<Entry<App>> {
    struct Owner;
    struct Stages;
    struct Btn;
    let btn = Entry {
        place: Place::Overlays(|_, _| {
            Some(el().key("made-button").w(40.0).h(20.0).focusable(true))
        }),
        ..part::<Btn>("made-button", &[], |_| None)
    };
    vec![
        view(),
        part::<Owner>("owner", OWNER, |_| HOLDS.get()),
        part::<Stages>("stages", STAGES, |_| None),
        btn,
    ]
}

#[test]
fn stage_order_left_outcome_queued_updates_and_focus_guards() {
    hosted_over(
        MODULE,
        "routing::stage_order_left_outcome_queued_updates_and_focus_guards",
        dispatch_parts,
        |mut h: Offscreen| {
            press(&mut h, Logical::Function(9), Mods::default());
            assert_eq!(noted(), ["early1", "early2"]);
            press(&mut h, Logical::Function(8), Mods::default());
            assert_eq!(noted(), ["left"]);
            press(&mut h, Logical::Command('3'), mods(true, true, false));
            assert_eq!(noted(), ["tab Some(3)"]);
            assert_eq!(
                act(&mut h, |a, tx| run(a, "late", On::Focus, tx)),
                Outcome::Ran
            );
            assert_eq!(noted(), ["late"]);

            while h.turn() {}
            let b0 = BUILT.get();
            press(&mut h, Logical::Function(7), Mods::default());
            assert_eq!(noted(), ["applied"]);
            assert!(BUILT.get() > b0);

            press(&mut h, Logical::Function(6), Mods::default());
            assert!(noted().is_empty());
            act(&mut h, |a, tx| {
                tx.focus(shell::view_focus(a).unwrap(), false)
            });
            press(&mut h, Logical::Function(6), Mods::default());
            assert_eq!(noted(), ["in-view", "within-made"]);
            act(&mut h, |_, tx| {
                tx.blur();
                tx.select_text("made-view/made-copy", 0..5);
            });
            press(&mut h, Logical::Function(6), Mods::default());
            assert_eq!(noted(), ["within-made"]);
        },
    );
}

#[test]
fn keyboard_owners_stage_filtering_focus_aliases_and_live_map() {
    let ch = |mid: &[&'static str]| {
        [
            &["tab", "entry", "zoom"][..],
            mid,
            &["own", "after", "unclaimed"],
        ]
        .concat()
    };
    let field = ch(&["def-tab", "inline", "text"]);
    let whole = ch(&["def-tab", "inline", "text", "files"]);
    let modal = vec!["entry", "zoom", "own"];
    let cases = [
        (None, whole.clone(), false),
        (Some(Holds::Popover), vec![], false),
        (Some(Holds::Field), field.clone(), false),
        (
            Some(Holds::Filter),
            ch(&["def-tab", "inline", "text", "filter"]),
            false,
        ),
        (Some(Holds::Location), field.clone(), false),
        (
            Some(Holds::Edit),
            vec!["tab", "entry", "zoom", "def-tab", "inline"],
            true,
        ),
        (Some(Holds::Menu), ch(&[]), false),
        (Some(Holds::Modal { field: false }), modal.clone(), true),
        (Some(Holds::Modal { field: true }), modal, true),
    ];

    hosted_over(
        MODULE,
        "routing::keyboard_owners_stage_filtering_focus_aliases_and_live_map",
        owner_parts,
        move |mut h: Offscreen| {
            let f9_ev = |m| KeyEvent {
                key: Logical::Function(9),
                mods: m,
            };
            for (holds, asked, taken) in cases {
                HOLDS.set(holds);
                let took = act(&mut h, move |a, tx| on_key(a, &f9_ev(Mods::default()), tx));
                assert_eq!(
                    (noted(), took),
                    (asked.iter().map(|s| (*s).into()).collect(), taken),
                    "{holds:?}"
                );
            }

            HOLDS.set(Some(Holds::Popover));
            act(&mut h, move |a, tx| {
                on_key(a, &f9_ev(mods(true, false, false)), tx)
            });
            assert!(noted().is_empty());

            for (foc, holds, want) in [
                (None, None, &whole),
                (Some("made-view"), None, &whole),
                (Some("made-button"), Some(Holds::Field), &field),
            ] {
                HOLDS.set(holds);
                act(&mut h, |_, tx| {
                    if let Some(k) = foc {
                        tx.focus(k, false)
                    } else {
                        tx.blur()
                    }
                });
                press(&mut h, Logical::Function(9), Mods::default());
                assert_eq!(noted(), *want, "{foc:?}/{holds:?}");
            }

            act(&mut h, |a, _| {
                shell::saved(a).change(|s| s.type_to_search = false)
            });
            let j = KeyEvent {
                key: Logical::Text("j".into()),
                mods: Mods::default(),
            };
            for (holds, is_down) in [
                (None, true),
                (Some(Holds::Field), false),
                (Some(Holds::Modal { field: false }), true),
                (Some(Holds::Modal { field: true }), false),
            ] {
                HOLDS.set(holds);
                let p = act(&mut h, |a, tx| read(a, &j, &Situation::of(a, tx), tx));
                assert_eq!(p.is(Binding::plain(Key::Down)), is_down, "{holds:?}");
            }

            HOLDS.set(Some(Holds::Field));
            let map = act(&mut h, |a, tx| {
                shell::saved(a).change(|s| s.tenxer_mode = true);
                read(a, &f9_ev(Mods::default()), &Situation::of(a, tx), tx);
                Map::active()
            });
            assert_eq!(map, Map::Tenxer);
        },
    );
}
