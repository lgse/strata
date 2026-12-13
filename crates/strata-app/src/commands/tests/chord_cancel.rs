// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, Tx, el};
use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ENTER};

use super::super::{Holds, on_key};
use super::routing::{HOLDS, note, noted, part, view};
use super::{MODULE, act, press};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    slots::{Entry, Place},
    tenxer::{ChordKind, PromptKind, arm_default_chord},
    test_support::hosted_over,
};

fn consume(_: &mut App, event: &KeyEvent, _: &mut Tx) -> bool {
    match &event.key {
        Key::Text(text) => note(text.to_string()),
        Key::Enter => note("Enter"),
        other => panic!("unexpected widget key {other:?}"),
    }
    true
}

fn parts() -> Vec<Entry<App>> {
    struct Owner;
    struct Preview;
    let owner = Entry {
        place: Place::Overlays(|_, _| {
            Some(
                el().key("sidebar-row")
                    .w(40.0)
                    .h(20.0)
                    .focusable(true)
                    .on_key(consume),
            )
        }),
        ..part::<Owner>("owner", &[], |_| HOLDS.get())
    };
    let preview = Entry {
        place: Place::Overlays(|_, _| {
            Some(el().key("preview-document").w(40.0).h(20.0).focusable(true))
        }),
        ..part::<Preview>("preview", &[], |_| None)
    };
    vec![view(), owner, preview]
}

fn check_owners(h: &mut Offscreen, focus: Option<&str>, open: bool, unowned: bool) {
    let event = KeyEvent {
        key: Key::Function(9),
        mods: Mods::default(),
    };
    act(h, |_, tx| match focus {
        Some(key) => tx.focus(key, false),
        None => tx.blur(),
    });
    for (holds, survives) in [
        (None, unowned),
        (Some(Holds::Prompt), true),
        (Some(Holds::Field), false),
        (Some(Holds::Filter), false),
        (Some(Holds::Location), false),
        (Some(Holds::Edit), false),
        (Some(Holds::Menu), false),
        (Some(Holds::Modal { field: false }), false),
        (Some(Holds::Modal { field: true }), false),
        (Some(Holds::Popover), false),
    ] {
        HOLDS.set(holds);
        act(h, |app, tx| {
            assert_eq!(tx.focused(), focus);
            arm_default_chord(app, ChordKind::Go);
            on_key(app, &event, tx);
        });
        assert_eq!(
            h.app().tenxer.armed,
            survives.then_some(ChordKind::Go),
            "{holds:?}, focus {focus:?}, prompt open {open}"
        );
    }
}

#[test]
fn armed_chord_survives_only_over_the_listing_and_the_prompt() {
    hosted_over(
        MODULE,
        "chord_cancel::armed_chord_survives_only_over_the_listing_and_the_prompt",
        parts,
        |mut h| {
            for open in [false, true] {
                if open {
                    let kind = PromptKind::Find;
                    act(&mut h, |app, _| {
                        let _ = app.tenxer.prompt.open(kind, kind.spec(), "", None);
                    });
                }
                for (focus, unowned) in [
                    (None, true),
                    (Some("made-view"), true),
                    (Some("preview-document"), true),
                    (Some("sidebar-row"), open),
                ] {
                    check_owners(&mut h, focus, open, unowned);
                }
            }
        },
    );
}

#[test]
fn widget_consumed_keys_cancel_before_structural_aliases() {
    hosted_over(
        MODULE,
        "chord_cancel::widget_consumed_keys_cancel_before_structural_aliases",
        parts,
        |mut h| {
            act(&mut h, |app, tx| {
                shell::saved(app).change(|s| {
                    s.tenxer_mode = true;
                    let mut bindings = ENTER.defaults(Map::Tenxer).to_vec();
                    bindings.push(Binding::plain(DesktopKey::F8));
                    s.keymap.set_bindings(Map::Tenxer, ENTER, bindings);
                });
                tx.focus("sidebar-row", false);
            });
            for (holds, key, received) in [
                (None, Key::Text("j".into()), "j"),
                (Some(Holds::Field), Key::Text("x".into()), "x"),
                (Some(Holds::Menu), Key::Function(8), "Enter"),
            ] {
                HOLDS.set(holds);
                act(&mut h, |app, _| arm_default_chord(app, ChordKind::Go));
                press(&mut h, key, Mods::default());
                assert_eq!(noted(), [received], "{holds:?}");
                assert_eq!(h.app().tenxer.armed, None, "{holds:?}");
            }
        },
    );
}
