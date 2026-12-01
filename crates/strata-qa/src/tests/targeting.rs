// SPDX-License-Identifier: MIT

use serde_json::json;

use super::super::{Command, Rect, Target, parse_command, step_towards, travel, wheel_clicks};

fn parse_target(json: &str) -> Target {
    let Ok(Command::Move { target, .. }) = parse_command(&format!(r#"{{"move":{json}}}"#)) else {
        panic!("{json}");
    };
    target
}

#[test]
fn targets_offsets_drag_steps_and_wheel_clicks() {
    for json in [
        r#"{"entry":"todo.txt","dir":"archive"}"#,
        r#"{"entry":"todo.txt","part":"metadata"}"#,
        r#"{"viewport":"archive"}"#,
        r#"{"field":true,"within":{"toplevel":"Copy to"}}"#,
        r#"{"result":"beta/match-note.txt"}"#,
        r#"{"named":"Apply to All","within":{"dialog":true}}"#,
        r#"{"ancestor":"scroll pane","of":{"pane":"deep"}}"#,
        r#"{"role":"list item","name_ends_with":["/a","/b"],"nth":-1}"#,
        r#"{"point":[{"extent":{"window":true},"plus":-4},{"mid":[{"of":{"kept":"a"},"at":"end+0"},{"of":{"kept":"b"}}],"plus":40}]}"#,
    ] {
        assert_eq!(
            parse_target(json).to_json(),
            serde_json::from_str::<serde_json::Value>(json).expect("json"),
            "{json}"
        );
    }
    for (line, expected) in [
        (
            r#"{"click":{"entry":"a","name":"b"}}"#,
            "invalid entry target",
        ),
        (r#"{"click":{"name":"b"}}"#, "a target needs exactly one of"),
        (r#"{"click":"todo.txt"}"#, "a target is an object"),
        (
            r#"{"click":{"result_row":0,"containing":"a","name":"b"}}"#,
            "containing or name, not both",
        ),
        (r#"{"click":{"focused_widget":false}}"#, "must be true"),
    ] {
        assert!(parse_command(line).expect_err(line).contains(expected));
    }
    for bad in [
        r#"{"point":[{"of":{"pane":null}}]}"#,
        r#"{"parent":{"sidebar":"Home"},"dir":"a"}"#,
        r#"{"field":"a","within":{"dialog":true}}"#,
    ] {
        assert!(parse_command(&format!(r#"{{"move":{bad}}}"#)).is_err());
    }
    assert_eq!(
        serde_json::from_value::<Target>(json!({"other_window": "Strata"})).ok(),
        Some(Target::OtherWindow("Strata".into()))
    );

    let bounds = Rect {
        x: 100.0,
        y: 40.0,
        width: 301.0,
        height: 95.0,
    };
    assert_eq!(bounds.point(None), (250.0, 87.0));
    for (spec, want) in [
        (r#"["50%","80%"]"#, (250.0, 116.0)),
        (r#"[4,-14]"#, (104.0, 121.0)),
        (r#"["2/3+3","end-1/6"]"#, (303.0, 120.0)),
        (r#"["end+60","end-8"]"#, (461.0, 127.0)),
    ] {
        let Ok(Command::Move { at: Some(at), .. }) =
            parse_command(&format!(r#"{{"move":{{"pane":null}},"at":{spec}}}"#))
        else {
            panic!()
        };
        assert_eq!(bounds.point(Some(&at)), want);
    }
    for bad in [r#"["3/2",0]"#, r#"["end2",0]"#, r#"["end+1/6",0]"#] {
        assert!(parse_command(&format!(r#"{{"move":{{"pane":null}},"at":{bad}}}"#)).is_err());
    }
    assert_eq!(
        (1..=4)
            .map(|s| step_towards(100, 10, s, 4))
            .collect::<Vec<_>>(),
        [77, 55, 32, 10]
    );
    for (start, len, pt, want) in [
        (150.0, 40.0, 170.0, None),
        (-1400.0, 290.0, -1255.0, Some(-1500.0)),
        (520.0, 60.0, 550.0, Some(180.0)),
    ] {
        assert_eq!(travel((start, len), pt, (100.0, 300.0)), want);
    }
    for (d, c) in [(1.0, 1), (150.0, 2), (-450.0, 5), (5000.0, 12)] {
        assert_eq!(wheel_clicks(d, 1000.0), c);
    }
}
