// SPDX-License-Identifier: MIT

use serde_json::json;

use super::{
    super::{
        self as state, EntryObservation, FieldCheck, FieldState, Observation, PaneObservation,
        PointAxis,
    },
    predicate,
};

fn entry(name: &str, selected: bool, focused: bool) -> EntryObservation {
    EntryObservation {
        name: name.into(),
        selected,
        focused,
    }
}

fn pane(name: &str, entries: Vec<EntryObservation>) -> PaneObservation {
    PaneObservation {
        name: name.into(),
        view: "Columns",
        entries,
    }
}

#[test]
fn observation_predicates_field_checks_and_geometry() {
    let obs = Observation {
        panes: vec![
            pane(
                "root",
                vec![
                    entry("archive", true, false),
                    entry("todo.txt", false, false),
                ],
            ),
            pane(
                "archive",
                vec![
                    entry("notes.txt", false, true),
                    entry("old.txt", true, false),
                ],
            ),
        ],
        focused_entry: Some("notes.txt".into()),
        focused_pane: Some(0),
        window_width: Some(420),
        dialog: Some("Unable to rename item".into()),
        menu: Some(vec!["New File".into(), "New Folder".into()]),
        preview: Some(vec!["Preview".into(), "beta source\n".into()]),
        results: Some(vec!["notes.txt".into(), "notes.txt".into()]),
        field: Some(FieldState {
            name: "Rename".into(),
            text: "todo.txt".into(),
            caret: 8,
            selection: Some([0, 4]),
            focused: true,
            showing: true,
        }),
        ..Observation::default()
    };

    assert!(
        obs.directory() == Some("root")
            && obs.entry_selected("archive", None)
            && !obs.entry_selected("archive", Some("archive"))
    );
    for holding in [
        json!({ "directory": "root" }),
        json!({ "panes": { "ends_with": ["root", "archive"], "excludes": ["other"] } }),
        json!({ "entries": { "contains": ["todo.txt"] }, "dir": "root" }),
        json!({ "entry_gone": "todo.txt", "dir": "archive" }),
        json!({ "all_selected": ["archive", "old.txt"] }),
        json!({ "focused": { "one_of": ["x", "notes.txt"] } }),
        json!({ "focused_pane": "root" }),
        json!({ "dialog": "Unable to rename item" }),
        json!({ "menu_items": { "contains": ["New Folder"], "excludes": ["Quick preview"] } }),
        json!({ "preview": "beta source" }),
        json!({ "matches": { "count": 2, "at_least": 2, "ends_with": ["notes.txt"] } }),
        json!({ "not": { "selected": [], "dir": "root" } }),
        json!({ "any": [{ "dialog": null }, { "focused_pane": true }] }),
    ] {
        assert!(
            obs.evaluate(&predicate(holding.clone())).is_ok(),
            "{holding}"
        );
    }
    for failing in [
        json!({ "directory": "archive" }),
        json!({ "entries": ["todo.txt", "archive"], "dir": "root" }),
        json!({ "focused": null }),
        json!({ "any": [{ "dialog": null }, { "peek": true }] }),
    ] {
        assert!(
            obs.evaluate(&predicate(failing.clone())).is_err(),
            "{failing}"
        );
    }
    assert_eq!(
        obs.evaluate(&predicate(
            json!({ "selected": ["todo.txt"], "dir": "root" })
        ))
        .expect_err("mismatch")
        .actual,
        json!(["archive"])
    );
    let snap = serde_json::to_value(obs.app_state()).expect("serialize");
    assert_eq!(
        (
            &snap["directory"],
            &snap["panes"][1]["focused"],
            &snap["field"]["selection"]
        ),
        (&json!("root"), &json!("notes.txt"), &json!([0, 4]))
    );

    let field = FieldState {
        name: "Rename".into(),
        text: "report.txt".into(),
        caret: 6,
        selection: None,
        focused: true,
        showing: true,
    };
    for (spec, want) in [
        (
            json!({ "name": "Rename", "text": { "starts_with": "rep", "ends_with": ".txt" }, "caret": { "min": 1, "max": 9 }, "selection": null, "focused": true }),
            true,
        ),
        (json!({ "text": "report" }), false),
        (json!({ "caret": { "min": 7, "max": 9 } }), false),
        (json!({ "selection": [0, 6] }), false),
    ] {
        assert_eq!(
            state::field_matches(
                &serde_json::from_value::<FieldCheck>(spec).expect("field check"),
                Some(&field)
            ),
            want
        );
    }
    assert!(!state::field_matches(
        &serde_json::from_value(json!({})).expect("empty check"),
        None
    ));

    let win = [0, 0, 1200, 760];
    assert!(
        state::on_screen([10, 700, 100, 60], win) && !state::on_screen([10, 701, 100, 60], win)
    );
    assert!(
        state::contains([10, 20, 30, 40], (10, 59)) && !state::contains([10, 20, 30, 40], (40, 30))
    );
    let rows: Vec<_> = (0..8)
        .map(|i| (format!("folder-{i:03}"), [0, i * 30, 100, 30]))
        .collect();
    assert_eq!(
        state::middle_visible(&rows, [0, 40, 100, 120], "folder-000"),
        Some("folder-003".into())
    );
    assert_eq!(
        state::middle_visible(&rows, [0, -10, 100, 120], "folder-000"),
        None
    );
    assert!(
        state::within_viewport([200, 40, 220, 24], 200, 420)
            && !state::within_viewport([190, 40, 100, 24], 200, 420)
    );
    assert!(
        state::within_window([0, 40, 2, 24], -30, 420)
            && !state::within_window([-1, 40, 100, 24], -30, 420)
    );
    let vp = [200, 100, 400, 300];
    assert!(
        state::inside([210, 110, 100, 20], vp, None)
            && state::inside([150, 110, 100, 20], vp, Some(PointAxis::Y))
            && !state::inside([210, 110, 0, 20], vp, Some(PointAxis::Y))
    );
    assert_eq!(
        state::collapse_whitespace(" doesn't\n support  Trash "),
        "doesn't support Trash"
    );
}
