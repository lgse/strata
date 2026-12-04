// SPDX-License-Identifier: MIT

use serde_json::json;

use super::{
    super::{Aim, LookupError, Mark, Rect, Remembered, Scope, Target},
    fake::{Fake, Node, WINDOW, drawn},
};

fn target(json: serde_json::Value) -> Target {
    serde_json::from_value(json).expect("target")
}

fn scope<'a>(fake: &'a Fake, kept: &'a Remembered<Fake>) -> Scope<'a, Fake> {
    Scope {
        backend: fake,
        window: WINDOW,
        kept,
    }
}

#[test]
fn locate_entries_roles_dialogs_viewports_and_results() {
    let mut fake = Fake::new();
    let (_, list) = fake.add_pane("home", "List", 0.0);
    let row = fake.add_entry(list, "notes", [0.0, 40.0], false);
    fake.add(row, drawn("image", "", [4.0, 44.0, 22.0, 22.0]));
    fake.add(row, drawn("label", "notes", [30.0, 44.0, 100.0, 22.0]));
    fake.add(row, drawn("label", "3 items", [300.0, 44.0, 90.0, 22.0]));
    let bar = fake.add(
        WINDOW,
        drawn("tool bar", "Actions", [0.0, 0.0, 800.0, 40.0]),
    );
    let first = fake.add(bar, drawn("button", "Open", [0.0, 0.0, 80.0, 40.0]));
    let last = fake.add(bar, drawn("button", "Open", [200.0, 0.0, 80.0, 40.0]));

    let kept = Remembered::default();
    kept.boxes.borrow_mut().insert(
        "spot".into(),
        Rect {
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 40.0,
        },
    );
    let sc = scope(&fake, &kept);
    let loc = |j, aim| {
        let l = sc.locate_now(&target(j), None, aim).expect("locate");
        (l.node, l.rect.pixels(), l.point)
    };
    assert_eq!(
        loc(json!({ "entry": "notes" }), Aim::Point),
        (row, [0, 40, 90, 30], (45.0, 55.0))
    );
    assert_eq!(
        loc(json!({ "entry": "notes", "part": "metadata" }), Aim::Point).1,
        [300, 44, 90, 22]
    );
    assert_eq!(
        loc(json!({ "entry": "notes" }), Aim::DragOrigin),
        (row, [4, 44, 22, 22], (15.0, 55.0))
    );
    assert_eq!(
        sc.locate_now(&target(json!({ "entry": "gone" })), None, Aim::Point)
            .map(|l| l.node),
        Err(LookupError::Missing("no entry \"gone\" on screen".into()))
    );
    assert_eq!(
        sc.resolve(&target(json!({ "role": "button", "name": "Open" }))),
        Ok(Some(first))
    );
    assert_eq!(sc.resolve(&target(json!({ "role": "button", "name": "Open", "nth": -1, "within": { "role": "tool bar", "name": "Actions" } }))), Ok(Some(last)));
    assert_eq!(
        loc(json!({ "kept": "spot" }), Aim::Point).1,
        [10, 20, 30, 40]
    );
    assert!(sc.resolve(&target(json!({ "kept": "nothing" }))).is_err());

    for nests in [true, false] {
        let mut fake = Fake::new();
        fake.nests_dialogs = nests;
        let outer = fake.add(
            WINDOW,
            drawn("dialog", "Settings", [0.0, 0.0, 800.0, 600.0]),
        );
        let own = fake.add(outer, drawn("button", "Cancel", [10.0, 10.0, 80.0, 30.0]));
        let inner = fake.add(
            outer,
            drawn("dialog", "Reset?", [200.0, 200.0, 400.0, 200.0]),
        );
        let its = fake.add(inner, drawn("button", "Cancel", [300.0, 350.0, 80.0, 30.0]));
        assert_eq!(
            scope(&fake, &Remembered::default())
                .resolve(&target(json!({ "dialog_button": "Cancel" }))),
            Ok(Some(if nests { its } else { own }))
        );
    }

    // Viewport picks nearest scroll pane above rows and ignores scrollers inside rows.
    for (around, inside, in_row, want_idx) in [
        (true, false, false, Some(0)),
        (true, true, false, Some(1)),
        (false, false, true, None),
    ] {
        let mut fake = Fake::new();
        let frame = [0.0, 40.0, 400.0, 560.0];
        let mut panes = Vec::new();
        let mut maybe_scroll = |f: &mut Fake, p: usize, on: bool| {
            if on {
                let s = f.add(p, drawn("scroll pane", "", frame));
                panes.push(s);
                s
            } else {
                p
            }
        };
        let pane = fake.add(
            WINDOW,
            Node {
                mark: Some(Mark::Pane("List")),
                ..drawn("grouping", "home", [0.0, 0.0, 400.0, 600.0])
            },
        );
        let p = maybe_scroll(&mut fake, pane, around);
        let list = fake.add(
            p,
            Node {
                mark: Some(Mark::EntryContainer),
                ..drawn("list", "home", frame)
            },
        );
        let p = maybe_scroll(&mut fake, list, inside);
        let row = fake.add(
            p,
            Node {
                mark: Some(Mark::Entry),
                ..drawn("list item", "notes", [0.0, 40.0, 400.0, 30.0])
            },
        );
        maybe_scroll(&mut fake, row, in_row);
        let got = scope(&fake, &Remembered::default())
            .locate_now(&target(json!({ "viewport": null })), None, Aim::Point)
            .map(|l| l.node);
        assert_eq!(
            got,
            want_idx
                .map(|i| panes[i])
                .ok_or_else(|| LookupError::Missing(
                    "the entry list has no scroll viewport".into()
                ))
        );
    }

    let mut fake = Fake::new();
    let list = fake.add(
        WINDOW,
        drawn("list", "Search results", [0.0, 40.0, 400.0, 500.0]),
    );
    let mut add = |desc, y| {
        fake.add(
            list,
            Node {
                description: desc,
                ..drawn("list item", "match-note.txt", [0.0, y, 400.0, 28.0])
            },
        )
    };
    add("not-alpha/match-note.txt", 40.0);
    let sub = add("alpha/match-note.txt, Synced", 68.0);
    let root = add("match-note.txt, Synced", 96.0);
    let rem = Remembered::default();
    let sc = scope(&fake, &rem);
    assert_eq!(
        sc.resolve(&target(json!({ "result": "match-note.txt" }))),
        Ok(Some(root))
    );
    assert_eq!(
        sc.resolve(&target(json!({ "result": "alpha/match-note.txt" }))),
        Ok(Some(sub))
    );
}
