// SPDX-License-Identifier: MIT

use std::{
    any::TypeId,
    collections::BTreeSet,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use rune::{El, Key, Mods, col, el, row};
use rune_kit::{Button, Popover};
use strata_core::model::Location;

use crate::{
    App,
    commands::{self, On},
    error_dialog::{self, Error},
    host::offscreen::Offscreen,
    slots::{Entry, Frame, Place},
    test_support::{
        PATIENCE, fixture, hosted_over, idle_view,
        view::{self, hosted_in, idle, press},
    },
};

const MODULE: &str = "buttons::tests";
const IN_THEIR_COMPONENT: [&str; 9] = [
    "footer-shortcuts",
    "header-close",
    "header-maximize",
    "header-minimize",
    "list-columns-button",
    "location-crumb-",
    "location-copy",
    "preview-",
    "tabs-new",
];

static TAKING_RETURN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(super) fn taking_return(key: &str) {
    TAKING_RETURN.lock().unwrap().insert(key.to_owned());
}

fn return_on(host: &mut Offscreen, key: &'static str) {
    host.runtime()
        .update(move |_: &mut App, tx| tx.focus(key, true));
    idle(host);
    press(host, Key::Enter, Mods::default());
}

fn left_to_group(els: &[rune::ElementInfo], button: &rune::ElementInfo) -> bool {
    let mut at = button.parent;
    while let Some(i) = at {
        let e = &els[i];
        let c15 = e.role == "dialog"
            && e.key
                .as_deref()
                .and_then(|k| k.strip_suffix("-dialog"))
                .is_some_and(|b| {
                    e.parent.and_then(|p| els[p].key.as_deref())
                        == Some(format!("{b}-layer").as_str())
                });
        if matches!(e.role, "list" | "listbox" | "menu" | "tree" | "grid") || c15 {
            return true;
        }
        if e.focusable {
            return false;
        }
        at = e.parent;
    }
    false
}

fn deaf_to_return(host: &mut Offscreen) -> Vec<String> {
    TAKING_RETURN.lock().unwrap().clear();
    host.runtime().update(|_: &mut App, _| {});
    idle(host);
    let els = host.runtime().elements();
    let taking = TAKING_RETURN.lock().unwrap();
    els.iter()
        .filter(|e| {
            matches!(e.role, "button" | "menuitem")
                && e.focusable
                && !e.inert
                && !e.exiting
                && !left_to_group(&els, e)
        })
        .map(|e| e.key.clone().unwrap_or_else(|| e.path.clone()))
        .filter(|k| !taking.contains(k) && !IN_THEIR_COMPONENT.iter().any(|p| k.starts_with(p)))
        .collect()
}

#[test]
fn return_presses_buttons_and_every_view_popover_and_dialog_button_takes_return() {
    hosted_in(
        MODULE,
        "columns",
        "return_presses_buttons_and_every_view_popover_and_dialog_button_takes_return",
        test_views_and_buttons,
    );
}

fn test_views_and_buttons(mut host: Offscreen) {
    let folder = fixture();
    let (root, docs) = (
        Location::local(folder.path()),
        Location::local(folder.path().join("documents")),
    );
    for loc in [&root, &docs] {
        host.app().open(loc.clone());
        assert!(
            host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                == Some(loc))
        );
    }
    assert!(host.run_until(PATIENCE, |h| {
        !view::all(&h.tree(), &|n| n["key"] == "sidebar-place-home").is_empty()
    }));
    idle(&mut host);
    assert!(deaf_to_return(&mut host).is_empty());

    for cmd in ["view-list", "view-icons"] {
        host.runtime().update(move |app, tx| {
            assert_eq!(
                commands::run(app, cmd, On::Focus, tx),
                commands::Outcome::Ran
            )
        });
        idle(&mut host);
        assert!(deaf_to_return(&mut host).is_empty(), "{cmd}");
    }

    let drawn = |h: &Offscreen, k: &str| !view::all(&h.tree(), &|n| n["key"] == k).is_empty();
    return_on(&mut host, "icons-thumbnail-size");
    assert!(host.run_until(PATIENCE, |h| drawn(h, "icons-thumbnail-slider")));
    host.runtime()
        .update(|_, tx| tx.focus("icons-thumbnail-slider", true));
    idle(&mut host);
    press(&mut host, Key::Right, Mods::default());
    assert!(host.run_until(PATIENCE, |h| drawn(h, "icons-thumbnail-make-default")));
    assert!(deaf_to_return(&mut host).is_empty());
    press(&mut host, Key::Escape, Mods::default());

    host.runtime()
        .update(|app, _| error_dialog::show(app, Error::new("Title", "Message")));
    idle(&mut host);
    assert!(deaf_to_return(&mut host).is_empty());
    press(&mut host, Key::Escape, Mods::default());

    return_on(&mut host, "icons-up");
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(&root))
    );
}

#[test]
fn window_wide_press_on_return_and_guard_container_rules() {
    static BARE_HITS: AtomicUsize = AtomicUsize::new(0);
    static POPOVER_OPEN: AtomicBool = AtomicBool::new(true);

    fn overlays(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
        let kit = &app.look.kit;
        let btn = |k: &str| Button::new(k).build(kit).key(k);
        let bare = Button::new("Bare")
            .on_press(|_: &mut App| {
                BARE_HITS.fetch_add(1, Ordering::SeqCst);
            })
            .build(kit)
            .key("cx-bare-btn");
        let pop = Popover::new("cx-pop")
            .title("Details")
            .trigger(el().key("cx-pop-trigger").size(10.0, 10.0))
            .open(POPOVER_OPEN.load(Ordering::SeqCst))
            .on_close(|_: &mut App| POPOVER_OPEN.store(false, Ordering::SeqCst))
            .child(btn("made-popover-bare"))
            .child(crate::buttons::on_return(
                "made-popover-taking",
                Button::new("Taking").build(kit),
            ))
            .build(kit, frame.layer);
        let item = row()
            .key("made-item")
            .role("listitem")
            .focusable(true)
            .child(btn("made-in-item"));
        let groups = col()
            .child(col().role("list").child(btn("made-in-list")))
            .child(col().role("list").child(item));
        Some(col().child(bare).child(pop).child(groups))
    }

    fn parts() -> Vec<Entry<App>> {
        struct V;
        struct O;
        let e = |name, kind, place| Entry {
            name,
            kind,
            place,
            listen: |_| None,
            publish: |_| {},
            caught_up: |_| {},
            customized: |_| {},
            poll: |_, _, _| false,
            switched: |_, _| {},
            tab_hidden: |_, _| {},
            tab_shown: |_, _| {},
            commands: &[],
            keyboard: |_| None,
        };
        let v = idle_view(
            "v",
            |_, _| Some(el().key("v-root").size(40.0, 20.0).focusable(true)),
            |_| true,
        );
        vec![
            e("v", TypeId::of::<V>, Place::View(v)),
            e("o", TypeId::of::<O>, Place::Overlays(overlays)),
        ]
    }

    hosted_over(
        MODULE,
        "window_wide_press_on_return_and_guard_container_rules",
        parts,
        |mut host| {
            BARE_HITS.store(0, Ordering::SeqCst);
            POPOVER_OPEN.store(true, Ordering::SeqCst);
            idle(&mut host);

            let mut deaf = deaf_to_return(&mut host);
            deaf.sort();
            assert_eq!(
                deaf,
                ["close", "cx-bare-btn", "made-in-item", "made-popover-bare"]
            );

            return_on(&mut host, "cx-bare-btn");
            assert_eq!(BARE_HITS.load(Ordering::SeqCst), 1);
            return_on(&mut host, "close");
            assert!(!POPOVER_OPEN.load(Ordering::SeqCst));
        },
    );
}
