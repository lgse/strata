// SPDX-License-Identifier: MIT

use std::{
    future::Future,
    path::PathBuf,
    pin::pin,
    task::{Context, Poll, Waker},
};

use rune::Mods;
use serde_json::{Value, json};
use strata_core::model::Location;
use strata_qa::{Backend as _, Outcome, Remembered, execute, parse_request};

use super::{SIZE, backend::Rune, input_log::InputLog};
use crate::{
    application::{self, Asked, Opening},
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{fixture, hosted, in_own_process},
};

mod floating;
mod invariants;
mod snap_env_elements;

const INPUT_LOG: &str = "STRATA_INPUT_LOG";

fn staged_after(
    name: &str,
    input_log: Option<PathBuf>,
    prep: impl FnOnce(),
    run: impl FnOnce(Rune),
) {
    let log: Vec<_> = input_log
        .iter()
        .map(|p| (INPUT_LOG, p.as_os_str()))
        .collect();
    in_own_process(&format!("qa::tests::{name}"), &log, || {
        prep();
        let ui = UiThread::claim().unwrap();
        let host = Offscreen::sized(ui, startup::load_settings(), SIZE).without_animations();
        run(Rune::new(host, InputLog::from_environment().unwrap()));
    });
}

fn now<T>(fut: impl Future<Output = T>) -> T {
    let mut fut = pin!(fut);
    match fut.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("step parked"),
    }
}

fn run(b: &Rune, kept: &Remembered<Rune>, step: &Value) -> Outcome {
    now(execute(b, kept, parse_request(&step.to_string()).unwrap()))
}

fn passes(b: &Rune, kept: &Remembered<Rune>, step: &Value) -> Value {
    let out = run(b, kept, step);
    assert!(
        out.error.is_none() && out.failures.is_empty(),
        "{step} -> {out:?}"
    );
    out.result
}

fn all_pass(b: &Rune, kept: &Remembered<Rune>, steps: &[Value]) {
    for s in steps {
        passes(b, kept, s);
    }
}

fn launched(b: &Rune) -> tempfile::TempDir {
    let folder = fixture();
    b.open(folder.path());
    now(b.ready()).unwrap();
    folder
}

fn write_settings(body: &str) {
    let file = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, body).unwrap();
}

fn previews_off() {
    write_settings("mode = \"theme\"\ntheme = \"azure-glow\"\nsingle_click_previews = false\n");
}

#[test]
fn protocol_state_input_log_modifiers_wait_failure_and_errors() {
    let scratch = tempfile::tempdir().unwrap();
    staged_after(
        "protocol_state_input_log_modifiers_wait_failure_and_errors",
        Some(scratch.path().join("input.log")),
        previews_off,
        test_protocol,
    );
}

fn test_protocol(b: Rune) {
    let folder = launched(&b);
    let kept = Remembered::default();
    all_pass(
        &b,
        &kept,
        &[
            json!({ "expect": { "entries": ["archive", "documents", "pictures", "readme.md", "todo.txt"] } }),
            json!({ "select": { "entry": "readme.md" } }),
            json!({ "keymap": { "layouts": "us", "variants": "", "group": 0, "caps_lock": false } }),
            json!({ "key": "Down" }),
            json!({ "wait": { "selected": ["todo.txt"] } }),
            json!({ "key": "Up" }),
            json!({ "wait": { "focused": "readme.md" } }),
        ],
    );

    let state = passes(&b, &kept, &json!({ "query": "state" }));
    let name = Location::local(folder.path()).display_name();
    assert_eq!(state["view_mode"], "Columns");
    assert_eq!(
        state["panes"],
        json!([{ "name": name, "selected": ["readme.md"], "focused": "readme.md" }])
    );
    assert!(
        ["dialog", "menu", "preview", "field"]
            .iter()
            .all(|k| state[k].is_null())
    );

    let log = std::fs::read_to_string(std::env::var_os(INPUT_LOG).unwrap()).unwrap();
    let lines: Vec<_> = log.lines().collect();
    assert!(lines[0].starts_with("motion ") && lines.iter().any(|l| l.ends_with(" button 1 down")));
    assert_eq!(
        lines
            .into_iter()
            .filter(|l| l.starts_with("key "))
            .collect::<Vec<_>>(),
        ["key Down down", "key Down up", "key Up down", "key Up up"]
    );

    let fail = run(
        &b,
        &kept,
        &json!({ "wait": { "focused": "todo.txt" }, "timeout_ms": 200 }),
    );
    assert_eq!(fail.failures[0].actual, "readme.md");
    assert!(
        fail.result["tree"]
            .as_str()
            .unwrap()
            .starts_with("focus: list-box-option role=\"list item\" name=\"readme.md\"\n")
    );

    let none = Mods::default();
    let ctrl = Mods {
        cmd: true,
        ctrl: true,
        ..none
    };
    let both = Mods {
        shift: true,
        ..ctrl
    };
    let mut heard = Vec::new();
    for s in [
        json!({ "key_down": "ctrl" }),
        json!({ "key_down": "shift" }),
        json!({ "key": "Down" }),
        json!({ "key_up": "shift" }),
        json!({ "key_up": "ctrl" }),
        json!({ "key": "ctrl+shift+Down" }),
    ] {
        passes(&b, &kept, &s);
        heard.push(b.held_modifiers());
    }
    assert_eq!(heard, [ctrl, both, both, ctrl, none, none]);

    for bad in [
        json!({ "clipboard_set": "x" }),
        json!({ "clipboard": "x" }),
        json!({ "keymap": { "layouts": "no-such-layout" } }),
    ] {
        assert!(run(&b, &kept, &bad).error.is_some());
    }
}

#[test]
fn window_focus_clears_modifiers() {
    hosted("qa::tests", "window_focus_clears_modifiers", |mut host| {
        let held = Mods {
            shift: true,
            cmd: true,
            ctrl: true,
            ..Mods::default()
        };
        host.turn();
        host.modifiers(held);
        assert_eq!(shell::held_modifiers(host.app()), held);
        host.runtime().window_focus(false);
        host.turn();
        assert_eq!(shell::held_modifiers(host.app()), Mods::default());
    });
}

#[test]
fn unknown_browser_mode_refuses_ready() {
    staged_after(
        "unknown_browser_mode_refuses_ready",
        None,
        || write_settings("browser_mode = \"nonesuch\"\n"),
        |b| {
            let folder = fixture();
            b.open(folder.path());
            let err = now(b.ready()).unwrap_err();
            assert!(err.contains("\"nonesuch\"") && err.contains("Columns"));
        },
    );
}

#[test]
fn parts_rename_field_replaced_scrollbar_dialogs_and_other_window() {
    staged_after(
        "parts_rename_field_replaced_scrollbar_dialogs_and_other_window",
        None,
        previews_off,
        test_features_and_windows,
    );
}

fn test_features_and_windows(b: Rune) {
    let folder = fixture();
    let root = folder.path();
    let depth = ["a", "b", "c", "d", "e", "f", "g"];
    std::fs::create_dir_all(depth.iter().fold(root.to_path_buf(), |p, n| p.join(n))).unwrap();
    std::fs::create_dir(root.join("a/z")).unwrap();
    std::fs::write(root.join("zō日本.txt"), "keep").unwrap();
    b.open(root);
    now(b.ready()).unwrap();
    let root_name = Location::local(root).display_name();
    let kept = Remembered::default();

    // Entry parts (label/icon), shortcut description, field + Unicode type + editor_within_viewport, replaced on F5.
    all_pass(
        &b,
        &kept,
        &[
            json!({ "click": { "entry": "todo.txt", "part": "icon", "dir": root_name } }),
            json!({ "wait": { "selected": ["todo.txt"], "dir": root_name } }),
            json!({ "click": { "entry": "todo.txt" }, "button": 3 }),
            json!({ "expect": { "description": { "target": { "menu_item": "Copy" }, "text": "Ctrl+C" } } }),
            json!({ "key": "Escape" }),
            json!({ "select_with_keyboard": "zō日本.txt" }),
            json!({ "key": "F2" }),
            json!({ "wait": { "field": { "name": "Rename", "focused": true, "selection": [0, 4], "caret": 4 } } }),
            json!({ "remember": { "field": true }, "as": "rename" }),
            json!({ "key": "End" }),
            json!({ "type": "é" }),
            json!({ "wait": { "field": { "of": "rename", "text": "zō日本.txté", "caret": 9 } } }),
            json!({ "expect": { "editor_within_viewport": { "of": "rename" } } }),
            json!({ "key": "Return" }),
            json!({ "wait": { "entry": "zō日本.txté" } }),
        ],
    );

    let replaced = json!({ "replaced": { "target": { "entry": "todo.txt" }, "since": "listed" } });
    passes(
        &b,
        &kept,
        &json!({ "remember": { "entry": "todo.txt" }, "as": "listed" }),
    );
    std::fs::write(root.join("added.txt"), "new\n").unwrap();
    all_pass(
        &b,
        &kept,
        &[
            json!({ "wait": { "entry": "added.txt" } }),
            json!({ "sleep": 200 }),
        ],
    );
    assert_eq!(
        passes(&b, &kept, &json!({ "holds": replaced })),
        json!(false)
    );
    all_pass(
        &b,
        &kept,
        &[json!({ "key": "F5" }), json!({ "wait": replaced })],
    );

    // Horizontal strip scrollbar, nested dialog in state query, and second handed-over window.
    for name in depth {
        all_pass(
            &b,
            &kept,
            &[
                json!({ "select": { "entry": name } }),
                json!({ "wait": { "directory": name } }),
            ],
        );
    }
    let z = json!({ "entry": "z", "dir": "a" });
    let strip = json!({ "ancestor": "scroll pane", "of": { "pane": "a" } });
    all_pass(
        &b,
        &kept,
        &[
            json!({ "expect": { "not": { "inside": { "target": z, "of": strip, "axis": "x" } } } }),
            json!({ "set_scrollbar": "horizontal", "value": 0 }),
            json!({ "expect": { "inside": { "target": z, "of": strip, "axis": "x" } } }),
            json!({ "activate": { "role": "button", "name": "Settings" } }),
            json!({ "wait": { "present": { "role": "dialog", "name": "Settings" } } }),
        ],
    );
    assert_eq!(
        passes(&b, &kept, &json!({ "query": "state" }))["dialog"],
        json!("Settings")
    );
    passes(&b, &kept, &json!({ "key": "Escape" }));

    let docs = root.join("documents");
    application::queue_first([Asked {
        opening: Opening::Argument(Location::local(&docs)),
        token: None,
    }]);
    all_pass(
        &b,
        &kept,
        &[
            json!({ "wait": { "windows": { "title": "Strata", "count": 2 } } }),
            json!({ "wait": { "present": { "role": "list item", "name": "notes.txt", "within": { "other_window": "Strata" } } } }),
            json!({ "expect": { "absent": { "role": "list item", "name": "notes.txt" } } }),
            json!({ "activate": { "role": "button", "name": "Settings", "within": { "other_window": "Strata" } } }),
            json!({ "wait": { "present": { "role": "dialog", "name": "Settings", "within": { "other_window": "Strata" } } } }),
        ],
    );
}
