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
const IN_THEIR_COMPONENT: [&str; 12] = [
    "footer-shortcuts",
    "header-close",
    "header-maximize",
    "header-minimize",
    "list-columns-button",
    "location-crumb-",
    "location-copy",
    "preview-",
    "tabs-new",
    "window-close",
    "window-maximize",
    "window-minimize",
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

#[test]
fn open_on_down_and_arrow_strips_route_through_keymap() {
    static OPENED: AtomicUsize = AtomicUsize::new(0);
    static IS_OPEN: AtomicBool = AtomicBool::new(false);

    fn overlays(app: &App, _frame: &mut Frame<'_, App>) -> Option<El> {
        let kit = &app.look.kit;
        let trigger = super::open_on_down(
            Button::new("Trigger").build(kit).key("kb-trigger"),
            |_: &App| IS_OPEN.load(Ordering::SeqCst),
            |_: &mut App, _| {
                IS_OPEN.store(true, Ordering::SeqCst);
                OPENED.fetch_add(1, Ordering::SeqCst);
            },
        );
        let h_keys: Vec<String> = ["kb-h0", "kb-h1", "kb-h2"]
            .into_iter()
            .map(String::from)
            .collect();
        let h_strip = super::horizontal_arrows::<App>(
            row()
                .child(Button::new("H0").build(kit).key("kb-h0"))
                .child(Button::new("H1").build(kit).key("kb-h1"))
                .child(Button::new("H2").build(kit).key("kb-h2")),
            h_keys,
        );
        let v_keys: Vec<String> = ["kb-v0", "kb-v1", "kb-v2"]
            .into_iter()
            .map(String::from)
            .collect();
        let v_strip = super::vertical_arrows::<App>(
            col()
                .child(Button::new("V0").build(kit).key("kb-v0"))
                .child(Button::new("V1").build(kit).key("kb-v1"))
                .child(Button::new("V2").build(kit).key("kb-v2")),
            v_keys,
            "kb-v-scroll",
        );
        Some(col().child(trigger).child(h_strip).child(v_strip))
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
        "open_on_down_and_arrow_strips_route_through_keymap",
        parts,
        |mut host| {
            OPENED.store(0, Ordering::SeqCst);
            IS_OPEN.store(false, Ordering::SeqCst);
            host.runtime().update(|app, _| {
                crate::shell::saved(app).change(|prefs| {
                    prefs.keymap.default.insert(
                        "down".into(),
                        toml::Value::Array(vec!["Down".into(), "<Control>n".into()]),
                    );
                    prefs.keymap.default.insert(
                        "right".into(),
                        toml::Value::Array(vec!["Right".into(), "<Control>f".into()]),
                    );
                });
                crate::shell::live_keys(app).follow(crate::shell::preferences(app));
            });
            idle(&mut host);

            let focus_k = |h: &mut Offscreen, key: &'static str| {
                h.runtime().update(move |_, tx| tx.focus(key, true));
                idle(h);
            };
            let focused = |h: &mut Offscreen| h.runtime().presented_focus_key().map(str::to_owned);
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };

            // open_on_down ignores Shift+Down, honors remapped Ctrl+N, and ignores while open.
            focus_k(&mut host, "kb-trigger");
            press(&mut host, Key::Down, shift);
            assert_eq!(OPENED.load(Ordering::SeqCst), 0);
            press(&mut host, Key::Command('n'), ctrl);
            assert_eq!(OPENED.load(Ordering::SeqCst), 1);
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(OPENED.load(Ordering::SeqCst), 1);

            // horizontal_arrows honors remapped Ctrl+F, End, Home, Left, and ignores Shift+Right.
            focus_k(&mut host, "kb-h0");
            press(&mut host, Key::Right, shift);
            assert_eq!(focused(&mut host).as_deref(), Some("kb-h0"));
            press(&mut host, Key::Command('f'), ctrl);
            assert_eq!(focused(&mut host).as_deref(), Some("kb-h1"));
            press(&mut host, Key::End, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some("kb-h2"));
            press(&mut host, Key::Home, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some("kb-h0"));

            // vertical_arrows honors remapped Ctrl+N, Up, End, Home.
            focus_k(&mut host, "kb-v0");
            press(&mut host, Key::Command('n'), ctrl);
            assert_eq!(focused(&mut host).as_deref(), Some("kb-v1"));
            press(&mut host, Key::End, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some("kb-v2"));
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some("kb-v1"));
            press(&mut host, Key::Home, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some("kb-v0"));
        },
    );
}
