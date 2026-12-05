// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Key, Mods};
use serde_json::json;
use strata_core::model::Location;
use strata_qa::Remembered;

use super::{Rune, all_pass, launched, passes, staged_after, write_settings};
use crate::test_support::{
    PATIENCE,
    remote::{RemoteFileSource, remote_file_entry},
    view::{hosted_in_with_source, idle, press},
};

fn clean(b: &Rune, kept: &Remembered<Rune>, ctx: &str) {
    assert_eq!(
        passes(b, kept, &json!({ "invariants": {} })),
        json!([]),
        "{ctx}"
    );
}

#[test]
fn views_holds_filters_hidden_tab_chooser_and_anchor_mismatch() {
    staged_after(
        "invariants::views_holds_filters_hidden_tab_chooser_and_anchor_mismatch",
        None,
        || write_settings("browser_mode = \"columns\"\n"),
        test_invariants,
    );
}

fn test_invariants(b: Rune) {
    let _folder = launched(&b);
    let kept = Remembered::default();
    clean(&b, &kept, "launch");

    // Filter keeps load cursor across view switch & background creation; holds & hidden tab stay clean.
    all_pass(
        &b,
        &kept,
        &[
            json!({ "key": "ctrl+f" }),
            json!({ "type": "no" }),
            json!({ "key": "ctrl+2" }),
            json!({ "wait": { "view_mode": "Icons" } }),
            json!({ "key": "ctrl+1" }),
            json!({ "wait": { "view_mode": "Columns" } }),
            json!({ "key": "Escape" }),
        ],
    );
    clean(&b, &kept, "filter");
    assert!(b.browser().selection_is_load_cursor() && b.browser().location_at(1).is_none());

    all_pass(
        &b,
        &kept,
        &[
            json!({ "key": "Return" }),
            json!({ "wait": { "directory": "archive" } }),
        ],
    );
    let root = b
        .browser()
        .location_at(0)
        .unwrap()
        .native_path()
        .unwrap()
        .to_owned();
    std::fs::write(root.join("fuzz-a.txt"), "fuzz\n").unwrap();
    all_pass(
        &b,
        &kept,
        &[
            json!({ "wait": { "present": { "entry": "fuzz-a.txt" } } }),
            json!({ "key": "Left" }),
        ],
    );
    clean(&b, &kept, "bg change");

    for (step, then) in [
        (
            json!({ "click": { "entry": "readme.md" }, "button": 3 }),
            json!({ "wait": { "menu_items": {} } }),
        ),
        (
            json!({ "key": "Escape" }),
            json!({ "wait": { "menu_items": null } }),
        ),
        (
            json!({ "key": "shift+Delete" }),
            json!({ "wait": { "dialog": true } }),
        ),
        (
            json!({ "key": "Escape" }),
            json!({ "wait": { "not": { "dialog": true } } }),
        ),
    ] {
        passes(&b, &kept, &step);
        passes(&b, &kept, &then);
        clean(&b, &kept, "holds");
    }

    let hidden = b.browser();
    let at = hidden.active_location();
    b.update(|app, tx| {
        crate::shell::tabs::open(app, at, 1, tx);
    });
    for _ in 0..=crate::shell::tabs::HELD_EVENTS {
        hidden.toggle_hidden();
    }
    passes(&b, &kept, &json!({ "sleep": 100 }));
    clean(&b, &kept, "hidden tab");

    // Deliberate anchor desync is caught.
    passes(&b, &kept, &json!({ "click": { "entry": "readme.md" } }));
    let br = b.browser();
    let todo = br
        .with_column_entries(0, |e| e.iter().position(|x| x.display_name == "todo.txt"))
        .flatten()
        .unwrap();
    br.set_selection_anchor(0, todo);
    assert_eq!(
        passes(&b, &kept, &json!({ "invariants": {} })),
        json!([
            "browser-view: column 0's anchor is Some(\"readme.md\") in the view and Some(\"todo.txt\") in the browser"
        ])
    );

    // Chooser footer error does not trigger stray-dialog invariant while real dialog does.
    let mut counts = Vec::new();
    b.update(|app, _| {
        let req = crate::portal::ChooserRequest {
            token: "fuzz".into(),
            title: "Choose".into(),
            accept_label: "Open".into(),
            modal: false,
            parent: None,
            parent_size_hint: None,
            initial_directory: std::env::temp_dir(),
            kind: crate::portal::ChooserKind::Open {
                directory: false,
                multiple: true,
            },
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
        };
        crate::chooser::mount_request(
            app,
            req,
            crate::chooser::source::ChooserFileSource::new(None),
            (None, Box::new(|_| {})),
        );
        app.chooser.show_error("Choose a file");
        for dlg in ["Choose a file", "Delete"] {
            let obs = strata_qa::Observation {
                dialog: Some(dlg.into()),
                ..Default::default()
            };
            counts.push(
                crate::qa::invariants::check(app, &obs, true)
                    .iter()
                    .filter(|f| f.contains("a dialog"))
                    .count(),
            );
        }
    });
    assert_eq!(counts, [0, 1]);
}

#[test]
fn in_place_filter_passes_browser_view_and_handover_invariants() {
    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing(
        "trash:///",
        ["alpha.txt", "beta.txt", "gamma.md"]
            .map(|n| remote_file_entry(Location::uri(format!("trash:///{n}")), n))
            .into(),
    );
    hosted_in_with_source(
        (
            "qa::tests::invariants",
            "in_place_filter_passes_browser_view_and_handover_invariants",
        ),
        "columns",
        move || Rc::new(source),
        test_trash_filter,
    );
}

fn test_trash_filter(mut host: crate::host::offscreen::Offscreen) {
    host.app().open(Location::uri("trash:///"));
    assert!(host.run_until(PATIENCE, |h| h.app().columns.listed(0)));
    host.app().browser().select(0, 2);
    idle(&mut host);
    press(
        &mut host,
        Key::Text("f".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    for ch in "txt".chars() {
        press(&mut host, Key::Text(ch.to_string()), Mods::default());
    }
    assert_eq!(host.app().columns.rows_shown(0), 2);
    let obs = strata_qa::Observation {
        dialog: Some("skip-tree-check".into()),
        ..Default::default()
    };
    let bad: Vec<_> = crate::qa::invariants::check(host.app(), &obs, true)
        .into_iter()
        .filter(|f| f.starts_with("browser-view:") || f.starts_with("handover:"))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}
