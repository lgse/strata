// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{ElementInfo, Key, Mods, Tx};
use strata_desktop::keys::{Modifiers, bindings::OPEN_IN_NEW_TAB};

use super::{OPERATIONS_ACTIVE, act, ctrl, dialog, held, opened};
use crate::{
    App,
    columns::Columns,
    commands::{Action, Keys, On, Outcome, Stage, run},
    host::offscreen::Offscreen,
    shell::{self, tabs::tabs},
    slots::{Entry, Part, Place, Setup},
    tab_strip::TabStrip,
    test_support::{
        PATIENCE, fixture, hosted, hosted_over,
        view::{idle, press},
    },
};

const MODULE: &str = "tab_strip::tests::badges";

fn has_ancestor(els: &[ElementInfo], mut idx: Option<usize>, ancestor: usize) -> bool {
    while let Some(at) = idx {
        if at == ancestor {
            return true;
        }
        idx = els[at].parent;
    }
    false
}
fn tab_badges(host: &mut Offscreen) -> Vec<Option<String>> {
    let els = host.runtime().elements();
    els.iter()
        .enumerate()
        .filter(|(_, e)| !e.exiting && e.role == "tab")
        .map(|(tab, _)| {
            let badge = els.iter().enumerate().find_map(|(i, e)| {
                (!e.exiting
                    && e.key.as_deref() == Some("badge")
                    && has_ancestor(&els, e.parent, tab))
                .then_some(i)
            })?;
            els.iter()
                .find(|c| !c.exiting && c.parent == Some(badge))
                .and_then(|c| c.text.clone())
        })
        .collect()
}

fn hold(host: &mut Offscreen, mods: Mods) -> Vec<Option<String>> {
    host.modifiers(mods);
    idle(host);
    tab_badges(host)
}

#[test]
fn ctrl_shift_badges_number_first_ten_tabs_hide_on_blur_and_stay_live_over_modals() {
    hosted(
        MODULE,
        "ctrl_shift_badges_number_first_ten_tabs_hide_on_blur_and_stay_live_over_modals",
        |mut host| {
            let folder = fixture();
            opened(&mut host, folder.path());
            for _ in 0..10 {
                assert_eq!(
                    act(&mut host, |app, tx| run(app, "tab-new", On::Focus, tx)),
                    Outcome::Ran
                );
            }
            let none = vec![None; 11];
            let cs = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };
            for m in [
                Mods::default(),
                ctrl(),
                Mods {
                    shift: true,
                    ..Mods::default()
                },
                Mods { alt: true, ..cs },
                Mods { logo: true, ..cs },
            ] {
                assert_eq!(hold(&mut host, m), none);
            }
            let expected: Vec<_> = (1..=9)
                .chain([0])
                .map(|n| Some(n.to_string()))
                .chain([None])
                .collect();
            assert_eq!(hold(&mut host, cs), expected);
            assert_eq!(hold(&mut host, ctrl()), none);
            assert_eq!(hold(&mut host, cs), expected);
            host.runtime().window_focus(false);
            idle(&mut host);
            assert_eq!(tab_badges(&mut host), none);
            host.runtime().window_focus(true);
            idle(&mut host);

            act(&mut host, |app, _| held::busy(&app.browser, "todo.txt"));
            act(&mut host, |app, tx| run(app, "tab-close", On::Focus, tx));
            assert!(host.run_until(PATIENCE, |h| dialog(h).as_deref()
                == Some(OPERATIONS_ACTIVE)));
            press(&mut host, Key::Text("t".into()), ctrl());
            assert_eq!(tabs(host.app()).len(), 11);
            assert_eq!(hold(&mut host, cs), expected);
            assert_eq!(hold(&mut host, Mods::default()), none);
        },
    );
}

thread_local! { static UNCLAIMED: Cell<u32> = const { Cell::new(0) }; }

struct Watch;
impl Part for Watch {
    const PLACE: Place<App> = Place::Overlays(|_, _| None);
    const COMMANDS: &'static [Action<App>] = &[Action::new("watch-ctrl-enter", |_, _, _| {
        UNCLAIMED.set(UNCLAIMED.get() + 1);
        Outcome::Ran
    })
    .keys(&[Keys::at(
        Stage::Unclaimed,
        &[OPEN_IN_NEW_TAB.ignoring(Modifiers::SHIFT_MASK)],
    )])];
    fn new(_: &Setup<'_>) -> Self {
        Self
    }
}

#[test]
fn ctrl_enter_on_a_file_stops_even_when_activate_declines() {
    hosted_over(
        MODULE,
        "ctrl_enter_on_a_file_stops_even_when_activate_declines",
        || {
            vec![
                Entry::of::<Columns>("columns"),
                Entry::of::<TabStrip>("tab_strip"),
                Entry::of::<Watch>("watch"),
            ]
        },
        |mut host| {
            UNCLAIMED.set(0);
            let empty = tempfile::tempdir().unwrap();
            opened(&mut host, empty.path());
            let view = shell::view_focus(host.app()).unwrap();
            act(&mut host, |_, tx| tx.focus(view, true));
            press(&mut host, Key::Enter, ctrl());
            assert_eq!(UNCLAIMED.get(), 1);

            let folder = fixture();
            opened(&mut host, folder.path());
            act(&mut host, |app, tx| {
                assert_eq!(
                    run(app, "activate", On::Focus, &mut Tx::default()),
                    Outcome::Declined
                );
                app.browser
                    .select_entries_by_name_at(0, &["todo.txt".into()]);
                tx.focus(view, true);
            });
            press(&mut host, Key::Enter, ctrl());
            assert_eq!((UNCLAIMED.get(), tabs(host.app()).len()), (1, 1));
        },
    );
}
