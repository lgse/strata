// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, Tx};
use serde_json::Value;
use strata_components::dialog::CLOSING_SHIELD_KEY;
use strata_core::{
    i18n::tr,
    model::{Location, hidden_names::HiddenName},
};
use strata_fs::services::file_activity::{self, OperationScope};

use crate::{
    App,
    commands::{self, On},
    host::offscreen::Offscreen,
    menus::Request,
    test_support::{
        PATIENCE, send_key,
        view::{self, hosted_in, hosted_with},
    },
};

const MODULE: &str = "leftovers::tests";

fn pump(host: &mut Offscreen) {
    while host.turn_virtual_zero() {}
    host.step_virtual(0.0);
}

fn wait_shield_clear(host: &mut Offscreen) {
    let has = |h: &Offscreen| {
        h.runtime_ref()
            .elements()
            .iter()
            .any(|el| el.key.as_deref() == Some(CLOSING_SHIELD_KEY))
    };
    assert!(has(host));
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
        if !has(host) {
            return;
        }
    }
    panic!("closing shield did not unmount");
}

fn esc_and_wait(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    pump(host);
    wait_shield_clear(host);
}

fn open_folder(host: &mut Offscreen, path: &Path) {
    let loc = Location::local(path);
    host.app().open(loc.clone());
    assert!(host.run_until(PATIENCE, |h| {
        let b = h.app().browser();
        b.open_depth(&loc)
            .is_some_and(|d| b.column_snapshot(d).is_some_and(|s| !s.loading))
    }));
    pump(host);
}

fn find_btn<'a>(tree: &'a Value, label: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["role"] == "button" && n["name"] == label)
        .into_iter()
        .next()
}

fn has_header(host: &Offscreen) -> bool {
    find_btn(&host.tree(), &tr("Items left by an interrupted operation")).is_some()
}

fn shows_text(host: &Offscreen, needle: &str) -> bool {
    let tree = host.tree();
    !view::all(&tree, &|n| {
        ["name", "description", "value"]
            .iter()
            .any(|f| n[f].as_str().is_some_and(|t| t.contains(needle)))
    })
    .is_empty()
}

fn click_key(host: &mut Offscreen, key: &str) {
    pump(host);
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    pump(host);
}

fn click_btn(host: &mut Offscreen, label: &str) {
    let key = view::text(find_btn(&host.tree(), label).unwrap(), "key");
    click_key(host, &key);
}

#[test]
fn header_button_chooser_mode_dock_card_and_restore() {
    hosted_in(
        MODULE,
        "columns",
        "header_button_chooser_mode_dock_card_and_restore",
        test_header_and_dock,
    );
}

fn test_header_and_dock(mut host: Offscreen) {
    let root = tempfile::tempdir().unwrap();
    let (clean, affected, second) = (
        root.path().join("clean"),
        root.path().join("music"),
        root.path().join("second"),
    );
    std::fs::create_dir(&clean).unwrap();
    let originals = affected.join(HiddenName::Originals.fresh());
    std::fs::create_dir_all(&originals).unwrap();
    std::fs::write(originals.join("song.flac"), b"old").unwrap();
    std::fs::create_dir_all(second.join(HiddenName::Merge.fresh())).unwrap();

    // Clean folder & chooser mode suppress header/card; refresh reveals dock card; focus pauses it; Restore cleans up.
    open_folder(&mut host, &clean);
    assert!(!has_header(&host));
    host.app().browser().set_chooser_mode(true);
    open_folder(&mut host, &affected);
    assert!(!has_header(&host) && find_btn(&host.tree(), &tr("Review")).is_none());

    host.app().browser().set_chooser_mode(false);
    host.runtime().update(|app, tx| {
        assert_eq!(
            commands::run(app, "refresh", On::Focus, tx),
            commands::Outcome::Ran
        )
    });
    pump(&mut host);
    assert!(host.run_until(PATIENCE, |h| find_btn(&h.tree(), &tr("Review")).is_some()));
    let key = view::text(find_btn(&host.tree(), &tr("Review")).unwrap(), "key");
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    pump(&mut host);
    assert!(host.run_until(PATIENCE, |h| shows_text(h, &tr("paused"))));

    click_btn(&mut host, &tr("Review"));
    assert!(
        find_btn(&host.tree(), &tr("Review")).is_none()
            && host.run_until(PATIENCE, |h| shows_text(h, "song.flac"))
    );
    esc_and_wait(&mut host);
    assert!(!host.app().leftovers.open);

    click_btn(&mut host, &tr("Items left by an interrupted operation"));
    assert!(host.run_until(PATIENCE, |h| shows_text(h, "song.flac")));
    click_btn(&mut host, &tr("Restore"));
    let restored = affected.join("song.flac");
    assert!(host.run_until(PATIENCE, |_| restored.exists() && !originals.exists()));
    assert_eq!(std::fs::read(&restored).unwrap(), b"old");
    assert!(host.run_until(PATIENCE, |h| !has_header(h)));
    wait_shield_clear(&mut host);

    // Review card navigates back to announced folder after user leaves it.
    open_folder(&mut host, &second);
    assert!(host.run_until(PATIENCE, |h| find_btn(&h.tree(), &tr("Review")).is_some()));
    open_folder(&mut host, &clean);
    click_btn(&mut host, &tr("Review"));
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(&Location::local(&second)))
    );
}

#[test]
fn review_dialog_actions_busy_refusal_and_context_menu() {
    hosted_with(
        MODULE,
        "list",
        "show_hidden = false\n".into(),
        "review_dialog_actions_busy_refusal_and_context_menu",
        test_actions_and_menu,
    );
}

fn test_actions_and_menu(mut host: Offscreen) {
    let root = tempfile::tempdir().unwrap();
    let flat = ".strata-replaced-11111111-2222-3333-4444-555555555555";
    let stage = HiddenName::Copy.fresh().to_string_lossy().into_owned();
    let orig = HiddenName::Originals.fresh().to_string_lossy().into_owned();
    std::fs::write(root.path().join(flat), b"original").unwrap();
    std::fs::write(root.path().join(&stage), b"partial").unwrap();
    std::fs::create_dir(root.path().join(&orig)).unwrap();
    std::fs::write(root.path().join(&orig).join("photo.png"), b"img").unwrap();
    std::fs::write(root.path().join(".ordinary"), b"plain").unwrap();

    let open_review = |h: &mut Offscreen| {
        click_btn(h, &tr("Items left by an interrupted operation"));
        assert!(h.run_until(PATIENCE, |h| h.app().leftovers.open));
    };

    // Show enables show_hidden & focuses incomplete copy; busy folder refuses Restore.
    open_folder(&mut host, root.path());
    open_review(&mut host);
    let show_key = host
        .app()
        .leftovers
        .review
        .as_ref()
        .and_then(|r| {
            let i = r
                .items
                .iter()
                .position(|it| it.entry.display_name == stage)?;
            Some(format!("leftover-review-{}-item-{i}-show", r.generation))
        })
        .unwrap();
    click_key(&mut host, &show_key);
    wait_shield_clear(&mut host);
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().preferences().show_hidden
            && h.app()
                .browser()
                .cursor_entry(0)
                .is_some_and(|e| e.display_name == stage)
    }));

    open_review(&mut host);
    let busy = file_activity::begin(OperationScope {
        roots: Vec::new(),
        folders: vec![root.path().to_path_buf()],
    });
    click_btn(&mut host, &tr("Restore"));
    assert!(host.run_until(PATIENCE, |h| shows_text(
        h,
        &tr("Wait for the running operation to finish, then try again.")
    )));
    assert!(root.path().join(flat).exists());
    drop(busy);
    esc_and_wait(&mut host);

    // Context menu offers Restore only for eligible leftovers; restore recovers photo.png & flat legacy opens rename.
    let restore_lbl = tr("Restore");
    for (entry, expected) in [(&orig[..], true), (&stage[..], false), (".ordinary", false)] {
        let id = crate::shell::id_of(host.app(), &Location::local(root.path().join(entry)));
        host.runtime().update(move |app, tx| {
            crate::menus::open(
                app,
                Request {
                    depth: 0,
                    entry: Some(id),
                    anchor: strata_components::contract::Rect::new(100.0, 100.0, 1.0, 1.0),
                },
                tx,
            );
        });
        pump(&mut host);
        let has = host.app().menu.state.model().is_some_and(|m| {
            m.sections
                .iter()
                .flat_map(|s| &s.items)
                .any(|i| i.label == restore_lbl)
        });
        assert_eq!(has, expected, "{entry}");
        send_key(
            &mut host,
            KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
        );
        pump(&mut host);
    }
    let id = crate::shell::id_of(host.app(), &Location::local(root.path().join(&orig)));
    host.runtime().update(move |app, tx| {
        assert_eq!(
            commands::run(app, "restore", On::Row((0, id)), tx),
            commands::Outcome::Ran
        )
    });
    pump(&mut host);
    assert!(host.run_until(PATIENCE, |_| root.path().join("photo.png").exists()));

    assert!(host.run_until(PATIENCE, has_header));
    open_review(&mut host);
    click_btn(&mut host, &tr("Restore"));
    let recovered = root.path().join(tr("Recovered item"));
    assert!(host.run_until(PATIENCE, |_| recovered.exists()
        && !root.path().join(flat).exists()));
    assert!(host.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
}
