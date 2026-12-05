// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};

use serde_json::json;

use super::super::{
    COMMANDS, Chord, Command, EnvUpdate, Keymap, Modifier, Predicate, Query, TextMatch, ThemeMode,
    changed_keys, parse_command, parse_request,
};

#[test]
fn commands_parse_reject_invalid_and_keep_35_command_freeze() {
    assert_eq!(
        Chord::parse("ctrl++"),
        Ok(Chord {
            modifiers: vec![Modifier::Ctrl],
            key: "+".into()
        })
    );
    assert_eq!(
        Chord::parse("+"),
        Ok(Chord {
            modifiers: vec![],
            key: "+".into()
        })
    );
    assert!(
        matches!(parse_command(r#"{"key":"ctrl+shift+n"}"#), Ok(Command::Key { chord, repeat: 1 }) if chord.modifiers == [Modifier::Ctrl, Modifier::Shift] && chord.key == "n")
    );
    assert!(
        matches!(parse_command(r#"{"wait":{"focused":"todo.txt"}}"#), Ok(Command::Wait { timeout, samples: 1, settle: None, never: None, .. }) if timeout == Duration::from_millis(15_000))
    );
    assert_eq!(
        parse_command(r#"{"query":"tree"}"#),
        Ok(Command::Query(Query::Tree))
    );
    assert_eq!(
        parse_command(r#"{"query":"elements"}"#),
        Ok(Command::Query(Query::Elements))
    );

    for valid in [
        r#"{"click":{"entry":"readme.md","dir":"docs"}}"#,
        r#"{"wheel":{"viewport":null},"at":["50%",-14],"direction":"up"}"#,
        r#"{"clipboard":"cut\nfile:///a","mime":"x-special/gnome-copied-files"}"#,
        r#"{"clipboard_set":{"offers":[{"mime":"text/uri-list","text":"file:///a\r\n"}]}}"#,
        r#"{"clipboard_set":"selection-cleared"}"#,
        r#"{"activate_window":{"title":"docs — Strata"}}"#,
        r#"{"note":"middle_visible","unless_first":"a","until_found":true,"as":"x"}"#,
        r#"{"open_menu":{"role":"button","name":"A"},"until":{"menu_items":{}}}"#,
        r#"{"click_result_rows":{"selected":true},"mods":["ctrl"]}"#,
        r#"{"select":{"entry":"readme.md"}}"#,
        r#"{"expect":[{"selected":["a"],"dir":"x"},{"focused":null}]}"#,
        r#"{"drag":{"from":{"pane":"a"},"from_at":["50%",-60],"to":{"entry":"b"}},"after_press":[{"wait":{"entry":"a"}}]}"#,
        r#"{"during":[{"check":{"preview":true}}],"ms":100}"#,
        r#"{"keys_until":{"focused":true},"keys":["Tab"],"times":["a","b"],"check_first":true}"#,
        r#"{"note":"number","expr":{"pref":"w"},"until":[{"op":">","than":300}],"until_found":true,"as":"n"}"#,
        r#"{"adopt":"Picker","timeout_ms":20000}"#,
        r#"{"keep":[1,2,3,4],"as":"foreign"}"#,
        r#"{"resize":{"width":600}}"#,
    ] {
        assert!(parse_command(valid).is_ok(), "{valid}");
    }

    let before = json!({ "directory": "a", "focused": "x", "panes": [] });
    let after = json!({ "directory": "a", "focused": "y", "panes": [] });
    assert!(
        changed_keys(Some(&before), &after) == ["focused"]
            && changed_keys(None, &before).len() == 3
    );
    let m: TextMatch = serde_json::from_value(json!({"starts_with": "alpha", "longer_than": 5}))
        .expect("text match");
    assert!(m.matches("alpha bravo") && !m.matches("alpha"));

    for bad in [
        r#"{"key":"Down","wait":{"focused":"a"}}"#,
        r#"{"key":"hyper+a"}"#,
        r#"{"type":""}"#,
        r#"{"expect":[]}"#,
        r#"{"expect":{"focused":null},"hold_ms":400}"#,
        r#"{"wait":{"directory":"b","dir":"c"}}"#,
        r#"{"wait":{"focused":"a"},"samples":0}"#,
        r#"{"wait":{"preview":true},"never_message":"m"}"#,
        r#"{"click":{"entry":"a"},"button":2}"#,
        r#"{"click":{"entry":"a"},"at":["101%",0]}"#,
        r#"{"wheel":{"viewport":null},"clicks":0}"#,
        r#"{"drag":{"from":{"entry":"a"},"to":{"entry":"b"}},"after_press":[]}"#,
        r#"{"resize":{"width":0,"height":300}}"#,
        r#"{"activate":{"entry":"a"}}"#,
        r#"{"note":"entries"}"#,
        r#"{"adopt":""}"#,
        "[]",
    ] {
        assert!(parse_command(bad).is_err(), "{bad}");
    }
    for bad in [
        json!({"pref": {"key": "k", "value": 1, "contains": "x"}}),
        json!({"present": {"role": "label", "name_matches": "("}}),
    ] {
        assert!(serde_json::from_value::<Predicate>(bad).is_err());
    }

    // 35-command freeze + request-only commands (`keymap`, `invariants`, `snap`, `env`, `step_ms`).
    assert_eq!(COMMANDS.len(), 35);
    for excluded in ["keymap", "invariants", "snap", "env", "step_ms"] {
        assert!(!COMMANDS.contains(&excluded));
    }
    assert_eq!(
        parse_request(r#"{"keymap":{"layouts":"us,ru","group":1}}"#),
        Ok(Command::Keymap(Keymap {
            layouts: "us,ru".into(),
            variants: String::new(),
            group: 1,
            caps_lock: false
        }))
    );
    assert_eq!(
        parse_request(r#"{"invariants":{}}"#),
        Ok(Command::Invariants)
    );
    assert_eq!(
        parse_request(r#"{"snap":{"path":"/tmp/out.png","scale":2.0}}"#),
        Ok(Command::Snap {
            path: PathBuf::from("/tmp/out.png"),
            scale: Some(2.0)
        })
    );
    assert_eq!(
        parse_request(
            r#"{"env":{"theme":"light","scale":1.5,"reduced_motion":false,"animations":true}}"#
        ),
        Ok(Command::Env(EnvUpdate {
            theme: Some(ThemeMode::Light),
            scale: Some(1.5),
            reduced_motion: Some(false),
            animations: Some(true)
        }))
    );
    assert_eq!(
        parse_request(r#"{"step_ms":16}"#),
        Ok(Command::StepMs { ms: 16, frames: 1 })
    );
    assert_eq!(
        parse_request(r#"{"step_ms":{"ms":600000,"frames":10000}}"#),
        Ok(Command::StepMs {
            ms: 600_000,
            frames: 10_000
        })
    );
    assert!(
        parse_request(r#"{"key":"ctrl+Return"}"#) == parse_command(r#"{"key":"ctrl+Return"}"#)
            && parse_request("not json").is_err()
    );

    for req_only in [
        r#"{"keymap":{"layouts":"ru"}}"#,
        r#"{"invariants":{}}"#,
        r#"{"snap":"/tmp/out.png"}"#,
        r#"{"env":{"theme":"dark"}}"#,
        r#"{"step_ms":16}"#,
    ] {
        assert!(parse_command(req_only).is_err());
    }
    for (invalid, want) in [
        (r#"{"keymap":{"layouts":""}}"#, "keymap"),
        (r#"{"invariants":true}"#, "invariants"),
        (r#"{"snap":{"path":"/tmp/a.png","scale":0.0}}"#, "snap"),
        (r#"{"env":{}}"#, "env"),
        (r#"{"env":{"scale":8.5}}"#, "env"),
        (r#"{"step_ms":{"ms":16,"frames":0}}"#, "step_ms"),
        (r#"{"step_ms":600001}"#, "step_ms"),
    ] {
        assert!(parse_request(invalid).expect_err(invalid).contains(want));
    }
}
