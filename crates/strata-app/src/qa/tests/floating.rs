// SPDX-License-Identifier: MIT

use serde_json::json;
use strata_core::model::Location;
use strata_qa::{Backend as _, Remembered};

use super::{Rune, all_pass, launched, passes, staged_after, write_settings};
use crate::{
    commands::{self, On},
    shell,
};

#[test]
fn floating_chooser_toplevel_and_move_within() {
    staged_after(
        "floating::floating_chooser_toplevel_and_move_within",
        None,
        || write_settings("tenxer_mode = false\n"),
        test_floating,
    );
}

fn test_floating(b: Rune) {
    let folder = launched(&b);
    let kept = Remembered::default();
    let todo = Location::local(folder.path().join("todo.txt"));
    b.update(move |app, tx| {
        let id = shell::id_of(app, &todo);
        commands::run(app, "copy-to", On::Row((0, id)), tx);
    });
    passes(
        &b,
        &kept,
        &json!({ "wait": { "present": { "role": "button", "name": "Copy here", "within": { "toplevel": "Copy to" } } } }),
    );

    let main = b.window().unwrap();
    let floating = b.toplevels().into_iter().find(|w| *w != main).unwrap();
    assert_eq!(b.title(&floating).as_deref(), Some("Copy to"));
    assert_eq!(b.focus(&main), None);
    assert_eq!(b.origin(&floating).map(|(x, _)| x), Ok(8000.0));
    assert_eq!(passes(&b, &kept, &json!({ "invariants": {} })), json!([]));

    all_pass(
        &b,
        &kept,
        &[
            json!({ "key": "Escape" }),
            json!({ "wait": { "absent": { "toplevel": "Copy to" } } }),
        ],
    );
    assert!(b.toplevels() == [main.clone()] && b.focus(&main).is_some());

    let archive = folder.path().join("archive");
    let within = json!({ "toplevel": "Move to" });
    all_pass(
        &b,
        &kept,
        &[
            json!({ "click": { "entry": "todo.txt" }, "button": 3 }),
            json!({ "click": { "menu_item": "Move to…" } }),
            json!({ "wait": { "present": { "toplevel": "Move to" } } }),
            json!({ "key": "ctrl+l" }),
            json!({ "key": "ctrl+a" }),
            json!({ "type": archive.display().to_string() }),
            json!({ "key": "Return" }),
            json!({ "wait": { "present": { "role": "label", "name": "archive", "within": within } } }),
            json!({ "click": { "role": "button", "name": "Move here", "within": within } }),
            json!({ "wait": { "absent": { "toplevel": "Move to" } } }),
            json!({ "wait": { "present": { "entry": "todo.txt", "dir": "archive" } } }),
        ],
    );
    assert!(archive.join("todo.txt").exists());
    assert_eq!(passes(&b, &kept, &json!({ "invariants": {} })), json!([]));
}
