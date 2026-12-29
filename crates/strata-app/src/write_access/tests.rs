// SPDX-License-Identifier: MIT

use std::{borrow::Cow, cell::Cell, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_components::contract::dnd::{DropActions, DropOffer};
use strata_core::model::Location;

use crate::{
    clipboard,
    commands::{self, On, Outcome},
    dnd,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, hosted_with_source,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        send_key,
        view::{all, idle, text},
    },
    trash,
};

const MODULE: &str = "write_access::tests";
const DOCS: &str = "sftp://read.test/docs";
const REPORT: &str = "sftp://read.test/docs/report.txt";
const REFUSED: &str = "docs: This location is read-only.";

fn with_docs(name: &str, writable: Option<bool>, run: impl FnOnce(Offscreen)) {
    let source = RemoteFileSource::new();
    source.mark_mounted(DOCS);
    source.set_listing(
        DOCS,
        vec![
            remote_directory_entry("sftp://read.test/docs/sub", "sub"),
            remote_file_entry(Location::uri(REPORT), "report.txt"),
        ],
    );
    if let Some(writable) = writable {
        source.set_writable(DOCS, writable);
    }
    hosted_with_source(
        MODULE,
        name,
        move || Rc::new(source),
        move |mut host| {
            host.app().open(Location::uri(DOCS));
            assert!(host.run_until(PATIENCE, |h| {
                let counts = h.app().browser().column_entry_counts(0);
                counts.is_some_and(|counts| counts.total == 2)
            }));
            idle(&mut host);
            run(host);
        },
    );
}

fn dialogs(host: &Offscreen) -> Vec<Value> {
    let tree = host.tree();
    all(&tree, &|node| text(node, "role").ends_with("dialog"))
        .into_iter()
        .cloned()
        .collect()
}

fn select_report(host: &mut Offscreen) {
    let report = Location::uri(REPORT);
    host.runtime().update(move |app, _| {
        let at = (0..2).find(|&at| {
            let entry = app.browser.entry_at(0, at);
            entry.is_some_and(|entry| entry.location == report)
        });
        app.browser.set_selection(0, &[at.expect("listed")], at);
    });
    idle(host);
}

fn menu_rows(host: &mut Offscreen, entry: bool) -> Vec<String> {
    let entry = entry.then(|| shell::id_of(host.app(), &Location::uri(REPORT)));
    host.runtime().update(move |app, tx| {
        let anchor = strata_components::contract::Rect::new(20.0, 20.0, 0.0, 0.0);
        let request = crate::menus::Request {
            depth: 0,
            entry,
            anchor,
        };
        crate::menus::open(app, request, tx);
    });
    idle(host);
    let model = host.app().menu.state.model().expect("an open menu");
    let rows = model.sections.iter().flat_map(|section| &section.items);
    let rows = rows
        .filter(|item| item.enabled)
        .map(|item| item.action.to_string())
        .collect();
    send_key(host, KeyEvent::from(Key::Escape));
    idle(host);
    rows
}

fn copy_a_local_file(host: &mut Offscreen) {
    host.runtime().update(|app, _| {
        clipboard::write_test_files(app, &[Location::local("/tmp/elsewhere.txt")]);
    });
}

#[test]
fn a_read_only_remote_folder_refuses_changes_from_menus_shortcuts_paste_and_drops() {
    with_docs(
        "a_read_only_remote_folder_refuses_changes_from_menus_shortcuts_paste_and_drops",
        Some(false),
        |mut host| {
            let docs = Location::uri(DOCS);
            copy_a_local_file(&mut host);
            assert!(!clipboard::may_paste(host.app(), &docs));
            let mut dropped = DropOffer::new([Cow::from("text/uri-list")], DropActions::COPY);
            dropped.uris = Some(vec!["file:///tmp/elsewhere.txt".to_owned()]);
            assert!(dnd::drop_action(host.app(), &docs, &dropped, Mods::default()).is_none());

            let rows = menu_rows(&mut host, false);
            for hidden in ["new-folder", "new-file", "paste"] {
                assert!(!rows.iter().any(|row| row == hidden), "{hidden}: {rows:?}");
            }
            let rows = menu_rows(&mut host, true);
            for hidden in [
                "new-folder",
                "group",
                "cut",
                "duplicate",
                "rename",
                "move-to",
                "trash",
                "delete",
            ] {
                assert!(!rows.iter().any(|row| row == hidden), "{hidden}: {rows:?}");
            }
            for shown in ["copy", "copy-to", "properties"] {
                assert!(rows.iter().any(|row| row == shown), "{shown}: {rows:?}");
            }

            for action in [
                "new-folder",
                "new-file",
                "group",
                "rename",
                "duplicate",
                "cut",
                "paste",
                "trash",
                "delete",
            ] {
                select_report(&mut host);
                let ran = Rc::new(Cell::new(false));
                let outcome = ran.clone();
                host.runtime().update(move |app, tx| {
                    outcome.set(commands::run(app, action, On::Focus, tx) == Outcome::Ran);
                });
                assert!(ran.get(), "{action} has the window redrawn");
                assert!(
                    host.run_until(PATIENCE, |h| !dialogs(h).is_empty()),
                    "{action} says why nothing happened"
                );
                let shown = dialogs(&host)[0].to_string();
                assert!(shown.contains(REFUSED), "{action}: {shown}");
                send_key(&mut host, KeyEvent::from(Key::Escape));
                assert!(host.run_until(PATIENCE, |h| dialogs(h).is_empty()));
            }
            assert!(host.app().browser().last_started_operation().is_none());
        },
    );
}

#[test]
fn a_remote_folder_that_does_not_say_stays_writable_and_offers_no_trash() {
    with_docs(
        "a_remote_folder_that_does_not_say_stays_writable_and_offers_no_trash",
        None,
        |mut host| {
            let docs = Location::uri(DOCS);
            copy_a_local_file(&mut host);
            assert!(clipboard::may_paste(host.app(), &docs));
            let rows = menu_rows(&mut host, false);
            assert!(rows.iter().any(|row| row == "new-folder"), "{rows:?}");
            let rows = menu_rows(&mut host, true);
            assert!(rows.iter().any(|row| row == "rename"), "{rows:?}");

            let remote = [remote_file_entry(Location::uri(REPORT), "report.txt")];
            let local = [remote_file_entry(Location::local("/tmp/a.txt"), "a.txt")];
            for (can_trash, entries, offered) in [
                (None, &remote, false),
                (Some(true), &remote, true),
                (Some(false), &remote, false),
                (None, &local, true),
            ] {
                assert_eq!(trash::offers_trash(can_trash, entries), offered);
            }
        },
    );
}
