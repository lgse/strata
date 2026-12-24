// SPDX-License-Identifier: MIT

use std::{any::TypeId, cell::Cell};

use rune::{El, GesturePhase, Key, Mods, Tx, WheelEvent, col, el, row};
use rune_kit::Button;
use strata_core::model::Location;
use strata_desktop::keys::{Binding, Key as DesktopKey, Map, bindings::ESCAPE};

use crate::{
    App,
    commands::Holds,
    host::offscreen::Offscreen,
    popover::{Kind, Parent, Plain, focus_left},
    slots::{Entry, Frame, Place},
    test_support::{
        PATIENCE, folder_of, hosted_over, idle_view,
        view::{self, browser_holds, hosted_in, idle, press, shift, top_of_first},
    },
};

const MODULE: &str = "popover::tests";
const BUTTON: &str = "header-appearance";
const FIRST: &str = "appearance-columns";
const LAST: &str = "appearance-hidden";
const SLIDER: &str = "appearance-thumbnail-size";
const DEFAULT: &str = "appearance-thumbnail-size-snap-0";
const MEDIUM: &str = "appearance-thumbnail-size-snap-1";
const LARGE: &str = "appearance-thumbnail-size-snap-2";

fn drawn(host: &Offscreen, key: &str) -> bool {
    !view::all(&host.tree(), &|n| n["key"] == key).is_empty()
}

fn focused(host: &mut Offscreen) -> Option<String> {
    focused_state(host).0
}

fn focused_state(host: &mut Offscreen) -> (Option<String>, bool) {
    let mut out = (None, false);
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        out = (tx.focused().map(str::to_owned), tx.focus_visible())
    });
    idle(host);
    out
}

fn centre(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn open_popover(host: &mut Offscreen) {
    let pt = centre(host, BUTTON);
    click_at(host, pt);
    assert!(host.run_until(PATIENCE, |h| drawn(h, SLIDER)));
    assert_eq!(focused_state(host), (Some(FIRST.into()), false));
}

fn assert_closed(host: &mut Offscreen, ring: bool) {
    assert!(host.run_until(PATIENCE, |h| !drawn(h, SLIDER)));
    assert_eq!(focused_state(host), (Some(BUTTON.into()), ring));
}

#[test]
fn popover_keyboard_outside_clicks_wheel_and_escape_alias() {
    hosted_in(
        MODULE,
        "icons",
        "popover_keyboard_outside_clicks_wheel_and_escape_alias",
        test_popover,
    );
}

fn test_popover(mut host: Offscreen) {
    let plain = Mods::default();
    host.runtime().update(|app: &mut App, _| {
        crate::shell::saved(app).change(|s| {
            s.keymap.set_bindings(
                Map::Default,
                ESCAPE,
                vec![
                    Binding::plain(DesktopKey::Escape),
                    Binding::ctrl(DesktopKey::bracketleft),
                ],
            );
        });
    });
    idle(&mut host);

    let names: Vec<_> = (1..=200).map(|n| format!("f{n:03}.txt")).collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let folder = folder_of(&refs);
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| view::drawn(h).contains(&"f003.txt".into())));
    idle(&mut host);

    let (before_sel, top) = (browser_holds(&host).0, top_of_first(&host));
    let tree = host.tree();
    let tile_key = view::text(
        view::all(&tree, &|n| {
            n["role"] == "grid-cell" && n["name"] == "f003.txt"
        })[0],
        "key",
    );
    let third = centre(&mut host, &tile_key);

    // Tab/Shift+Tab/Up/Down cycling, slider arrow adjustment, and Ctrl+[ escape alias.
    open_popover(&mut host);
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| tx.focus(SLIDER, true));
    idle(&mut host);
    for (k, m, lands) in [
        (Key::Tab, plain, DEFAULT),
        (Key::Down, plain, MEDIUM),
        (Key::Tab, plain, LARGE),
        (Key::Tab, shift(), MEDIUM),
        (Key::Up, plain, DEFAULT),
        (Key::Up, plain, SLIDER),
    ] {
        press(&mut host, k, m);
        assert_eq!(focused(&mut host).as_deref(), Some(lands));
    }
    let size = crate::icons::size::shown(host.app());
    press(&mut host, Key::Up, plain);
    assert!(host.run_until(PATIENCE, |h| crate::icons::size::shown(h.app()) > size));
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| tx.focus(LAST, true));
    idle(&mut host);
    for (k, m, lands) in [(Key::Tab, plain, FIRST), (Key::Tab, shift(), LAST)] {
        press(&mut host, k, m);
        assert_eq!(focused(&mut host).as_deref(), Some(lands));
    }
    press(
        &mut host,
        Key::Text("[".into()),
        Mods {
            ctrl: true,
            cmd: true,
            ..plain
        },
    );
    assert_closed(&mut host, true);

    // Focus blur, outside primary/secondary clicks (swallowed), and outside wheel (closes & scrolls).
    open_popover(&mut host);
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| tx.focus(crate::icons::VIEW, true));
    idle(&mut host);
    assert!(host.run_until(PATIENCE, |h| !drawn(h, SLIDER)));

    open_popover(&mut host);
    click_at(&mut host, third);
    assert_closed(&mut host, false);
    assert_eq!(browser_holds(&host).0, before_sel);

    open_popover(&mut host);
    host.runtime().pointer_move(third.0, third.1);
    host.runtime().secondary_down(third.0, third.1);
    host.runtime().secondary_up(third.0, third.1);
    idle(&mut host);
    assert_closed(&mut host, false);
    assert_eq!(view::open_menu(&host), None);

    open_popover(&mut host);
    let rt = host.runtime();
    rt.wheel_event(
        WheelEvent::new(0.0, -120.0)
            .at(third.0, third.1)
            .phase(GesturePhase::Began),
    );
    rt.wheel_event(
        WheelEvent::new(0.0, 0.0)
            .at(third.0, third.1)
            .phase(GesturePhase::Ended),
    );
    idle(&mut host);
    assert_closed(&mut host, false);
    assert!(host.run_until(PATIENCE, |h| top_of_first(h) != top));
}

#[test]
fn nested_popover_keeps_parent_on_child_focus_and_closes_both_on_outside_click() {
    const ANCHOR: &str = "made-anchor";
    const P: [&str; 2] = ["made-parent-a", "made-child-anchor"];
    const C: [&str; 1] = ["made-child-a"];
    thread_local! { static OPEN: Cell<(bool, bool)> = const { Cell::new((false, false)) }; }
    fn mk(
        key: &'static str,
        anchor: &str,
        stops: &[&'static str],
        close: fn(&mut App),
        parent: Option<Parent>,
    ) -> Plain {
        Plain {
            key,
            anchor: anchor.into(),
            kind: Kind::Dialog,
            label: key.into(),
            min_width: 0.0,
            stops: stops
                .iter()
                .copied()
                .map(std::borrow::Cow::Borrowed)
                .collect(),
            own_arrows: &[],
            listing: None,
            viewports: Vec::new(),
            close,
            parent,
        }
    }
    fn nest(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
        let btn = |k: &'static str| Button::new(k).build(&app.look.kit).key(k);
        let (p, c) = OPEN.get();
        if p {
            mk(
                "made-parent",
                ANCHOR,
                &P,
                |_| OPEN.set((false, OPEN.get().1)),
                None,
            )
            .build(
                &app.look,
                col().padding(16.0).child(btn(P[0])).child(btn(P[1])),
                frame,
            );
        }
        if c {
            let par = Some(Parent {
                close: |_| OPEN.set((false, OPEN.get().1)),
                anchor: ANCHOR,
            });
            mk(
                "made-child",
                P[1],
                &C,
                |_| OPEN.set((OPEN.get().0, false)),
                par,
            )
            .build(&app.look, col().padding(16.0).child(btn(C[0])), frame);
        }
        Some(row().absolute(400.0, 200.0).child(btn(ANCHOR)))
    }
    fn poll(_: &mut App, _: f64, tx: &mut Tx) -> bool {
        let (mut p, mut c) = OPEN.get();
        let before = (p, c);
        if c && focus_left(tx, P[1], &C, &[]) {
            c = false;
        }
        if p && focus_left(tx, ANCHOR, &P, if c { &C } else { &[] }) {
            p = false;
        }
        OPEN.set((p, c));
        (p, c) != before
    }
    fn parts() -> Vec<Entry<App>> {
        struct V;
        struct N;
        let e = |name, kind, place, poll| Entry {
            name,
            kind,
            place,
            poll,
            listen: |_| None,
            publish: |_| {},
            caught_up: |_| {},
            customized: |_| {},
            switched: |_, _| {},
            tab_hidden: |_, _| {},
            tab_shown: |_, _| {},
            commands: &[],
            keyboard: |_| (OPEN.get().0 || OPEN.get().1).then_some(Holds::Popover),
        };
        let v = idle_view(
            "made-view",
            |_, _| Some(el().key("made-view").w(40.0).h(20.0).focusable(true)),
            |_| true,
        );
        vec![
            e("made-view", TypeId::of::<V>, Place::View(v), |_, _, _| {
                false
            }),
            e("made-nest", TypeId::of::<N>, Place::Overlays(nest), poll),
        ]
    }

    hosted_over(
        MODULE,
        "nested_popover_keeps_parent_on_child_focus_and_closes_both_on_outside_click",
        parts,
        |mut host| {
            for (open, key) in [
                ((true, false), P[0]),
                ((true, false), P[1]),
                ((true, true), C[0]),
            ] {
                host.runtime().update(move |_, tx| {
                    OPEN.set(open);
                    tx.focus(key, true);
                });
                idle(&mut host);
            }
            for _ in 0..10 {
                host.turn();
            }
            assert_eq!(OPEN.get(), (true, true));
            let pt = centre(&mut host, P[0]);
            click_at(&mut host, pt);
            assert!(host.run_until(PATIENCE, |_| OPEN.get() == (false, false)));
            assert_eq!(focused_state(&mut host), (Some(ANCHOR.into()), false));
        },
    );
}
