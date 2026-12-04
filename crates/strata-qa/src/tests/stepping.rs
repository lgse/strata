// SPDX-License-Identifier: MIT

use std::{future::Future, pin::pin, task};

use serde_json::{Value, json};

use super::{
    super::{
        Backend, Failure, Mark, Outcome, Rect, Remembered, Scope, States, execute, parse_request,
    },
    fake::{Fake, Node, WINDOW, drawn},
    predicate,
};

fn run(fake: &Fake, kept: &Remembered<Fake>, step: Value) -> Outcome {
    let cmd = parse_request(&step.to_string()).expect("request");
    let mut cx = task::Context::from_waker(task::Waker::noop());
    match pin!(execute(fake, kept, cmd)).poll(&mut cx) {
        task::Poll::Ready(out) => out,
        task::Poll::Pending => panic!("fake backend never waits"),
    }
}

#[test]
fn execute_steps_live_checks_keyboard_select_and_window_matching() {
    let mut fake = Fake::new();
    let bar = fake.add(
        WINDOW,
        drawn("tool bar", "Actions", [0.0, 180.0, 800.0, 80.0]),
    );
    let open = fake.add(
        bar,
        Node {
            states: States {
                sensitive: true,
                pressed: true,
                ..States::default()
            },
            ..drawn("toggle button", "Open", [100.0, 200.0, 80.0, 40.0])
        },
    );
    fake.add(
        WINDOW,
        Node {
            role: "button",
            name: "Offscreen",
            ..Node::default()
        },
    );
    let kept = Remembered::default();

    let btn = json!({ "role": "toggle button", "name": "Open" });
    let check = |j: Value| {
        Scope {
            backend: &fake,
            window: WINDOW,
            kept: &kept,
        }
        .check(&predicate(j))
        .map(|h| h.map_err(|Failure { actual, .. }| actual))
    };
    for holding in [
        json!({ "state": { "target": btn, "pressed": true, "sensitive": true } }),
        json!({ "present": btn }),
        json!({ "absent": { "role": "button", "name": "Close" } }),
        json!({ "inside": { "target": btn, "of": { "role": "tool bar", "name": "Actions" } } }),
        json!({ "windows": { "title": "Strata", "count": 1 } }),
    ] {
        assert_eq!(check(holding), Ok(Ok(())));
    }
    assert_eq!(
        check(json!({ "absent": btn })),
        Ok(Err(json!([100, 200, 80, 40])))
    );
    let moved = json!({ "moved": { "target": btn, "since": "before", "direction": "left" } });
    assert!(check(moved.clone()).is_err());
    kept.boxes.borrow_mut().insert(
        "before".into(),
        Rect {
            x: 200.0,
            y: 200.0,
            width: 80.0,
            height: 40.0,
        },
    );
    assert_eq!(check(moved), Ok(Ok(())));

    let out = run(
        &fake,
        &kept,
        json!({ "click": btn, "mods": ["ctrl"], "count": 2 }),
    );
    assert!(out.error.is_none() && out.failures.is_empty());
    assert_eq!(
        *fake.sent.borrow(),
        [
            "move 134 214",
            "move 140 220",
            "hold [Ctrl]",
            "button 1 down",
            "button 1 up",
            "button 1 down",
            "button 1 up",
            "release [Ctrl]"
        ]
    );

    fake.sent.borrow_mut().clear();
    assert!(
        run(
            &fake,
            &kept,
            json!({ "wheel": btn, "clicks": 2, "direction": "down" })
        )
        .error
        .is_none()
    );
    assert_eq!(
        fake.sent.borrow()[2..],
        [
            "button 5 down",
            "button 5 up",
            "button 5 down",
            "button 5 up"
        ]
    );

    assert!(
        run(&fake, &kept, json!({ "remember": btn, "as": "open" }))
            .error
            .is_none()
    );
    assert_eq!(kept.nodes.borrow().get("open"), Some(&fake.keep(&open)));
    assert!(
        run(&fake, &kept, json!({ "keep": [1, 2, 3, 4], "as": "spot" }))
            .error
            .is_none()
    );
    assert_eq!(run(&fake, &kept, json!({ "holds": { "moved": { "target": btn, "since": "spot", "direction": "right" } } })).result, json!(true));

    fake.sent.borrow_mut().clear();
    for step in [
        json!({ "activate": { "role": "button", "name": "Offscreen" } }),
        json!({ "type": "ab" }),
        json!({ "key": "ctrl+Return" }),
    ] {
        assert!(run(&fake, &kept, step).error.is_none());
    }
    assert_eq!(
        *fake.sent.borrow(),
        ["activate Offscreen", "type a", "type b", "chord Return"]
    );
    for (step, msg) in [
        (
            json!({ "reveal": { "role": "button", "name": "Offscreen" } }),
            "reveal is not supported on this target",
        ),
        (
            json!({ "keymap": { "layouts": "us,ru", "group": 1 } }),
            "keymap is not supported on this target",
        ),
    ] {
        assert_eq!(run(&fake, &kept, step).error.as_deref(), Some(msg));
    }

    // Keyboard select rehomes when a late entry appears above the cursor.
    let mut fake = Fake::new();
    let (_, list) = fake.add_pane("home", "List", 0.0);
    let mut mk = |name, y, hidden| {
        fake.add(
            list,
            Node {
                mark: Some(Mark::Entry),
                hidden,
                ..drawn("list item", name, [0.0, y, 300.0, 26.0])
            },
        )
    };
    let (first, target, middle, last) = (
        mk("alpha.txt", 40.0, false),
        mk("scrolling", 66.0, true),
        mk("readme.md", 92.0, false),
        mk("todo.txt", 118.0, false),
    );
    fake.on_chord = Some(Box::new(move |f, c| match c.key.as_str() {
        "Home" => f.live_focus.set(Some(first)),
        "Down" => {
            let cur = f.live_focus.get();
            if cur == Some(last) {
                f.shown_later.borrow_mut().push(target);
            }
            let next = match cur {
                Some(n) if n == first => {
                    if f.shown_later.borrow().contains(&target) {
                        target
                    } else {
                        middle
                    }
                }
                Some(n) if n == middle => last,
                _ => return,
            };
            f.live_focus.set(Some(next));
        }
        _ => {}
    }));
    let out = run(
        &fake,
        &Remembered::default(),
        json!({ "select_with_keyboard": "scrolling" }),
    );
    assert!(
        out.error.is_none() && out.failures.is_empty() && fake.live_focus.get() == Some(target)
    );
    assert_eq!(
        *fake.sent.borrow(),
        [
            "chord Home",
            "chord Down",
            "chord Down",
            "chord Down",
            "chord Home",
            "chord Down"
        ]
    );

    // adopt & activate_window unique match check.
    let mut fake = Fake::new();
    fake.add_window(drawn("frame", "docs — Strata", [900.0, 0.0, 600.0, 400.0]));
    let act = json!({ "activate_window": { "title": "docs — Strata" }, "timeout_ms": 50 });
    assert_eq!(
        run(&fake, &kept, act.clone()).error.as_deref(),
        Some("activate_window is not supported on this target")
    );
    assert!(
        run(
            &fake,
            &kept,
            json!({ "adopt": "docs — Strata", "timeout_ms": 50 })
        )
        .failures
        .is_empty()
    );
    fake.add_window(drawn("frame", "docs — Strata", [1600.0, 0.0, 600.0, 400.0]));
    assert_eq!(
        run(&fake, &kept, act).failures[0].actual,
        json!({ "windows": 2 })
    );
}
