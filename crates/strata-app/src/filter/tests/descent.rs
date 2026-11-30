// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{contract::EntrySource, filter_bar::filter::Shows};
use strata_core::model::{FileEntry, Location};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError, RequestId,
};

use super::super::{DEBOUNCE, Where, bar, descent, has_pending_search, is_open};
use crate::{
    App,
    host::offscreen::Offscreen,
    listing::Load,
    tenxer::{PromptKind, finish_filter_descent, has_pending_filter_descent},
    test_support::{
        PATIENCE, fixture,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        view::{
            field, hosted_in, hosted_in_with_source, hosted_on_with_source_and_settings, idle,
            press,
        },
    },
};

const MODULE: &str = "filter::tests::descent";

type PendingLoad = (RequestId, Rc<dyn Fn(DirectoryEvent)>);

#[derive(Clone, Default)]
struct DeferredRemoteSource {
    inner: RemoteFileSource,
    deferred: Rc<RefCell<HashMap<String, Option<PendingLoad>>>>,
}

impl DeferredRemoteSource {
    fn new() -> Self {
        Self::default()
    }

    fn normalize(uri: &str) -> String {
        uri.trim_end_matches('/').to_owned()
    }

    fn mark_mounted(&self, uri: &str) {
        self.inner.mark_mounted(uri);
    }

    fn set_listing(&self, uri: &str, entries: Vec<FileEntry>) {
        self.inner.set_listing(uri, entries);
    }

    fn hold_loading(&self, uri: &str) {
        self.deferred
            .borrow_mut()
            .insert(Self::normalize(uri), None);
    }

    fn emit_batch(&self, uri: &str, entries: Vec<FileEntry>) {
        let key = Self::normalize(uri);
        let pending = self
            .deferred
            .borrow()
            .get(&key)
            .and_then(Clone::clone)
            .expect("held load");
        (pending.1)(DirectoryEvent::Batch {
            request_id: pending.0,
            entries,
        });
    }

    fn finish(&self, uri: &str) {
        let key = Self::normalize(uri);
        let pending = self
            .deferred
            .borrow_mut()
            .remove(&key)
            .flatten()
            .expect("held load");
        (pending.1)(DirectoryEvent::Finished {
            request_id: pending.0,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
    }

    fn fail(&self, uri: &str, message: &str) {
        let key = Self::normalize(uri);
        let pending = self
            .deferred
            .borrow_mut()
            .remove(&key)
            .flatten()
            .expect("held load");
        (pending.1)(DirectoryEvent::Failed {
            request_id: pending.0,
            message: message.to_owned(),
            refused: false,
            denied: false,
        });
    }
}

impl FileSource for DeferredRemoteSource {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        self.inner.validate_location(location)
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if let Some(uri) = request.location.uri_value() {
            let key = Self::normalize(uri);
            let mut deferred = self.deferred.borrow_mut();
            if let Some(slot) = deferred.get_mut(&key) {
                *slot = Some((request.id, emit));
                return LoadHandle::new(|| {});
            }
        }
        self.inner.enumerate(request, emit)
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn type_text(host: &mut Offscreen, input: &str) {
    for ch in input.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
}

fn type_fast(host: &mut Offscreen, input: &str) {
    for ch in input.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    host.runtime().frame(0.0);
}

fn open_local(host: &mut Offscreen, place: Where) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    assert!(
        host.run_until(PATIENCE, |h| place.listed(h.app(), 0)),
        "{place:?}: fixture was not listed"
    );
    idle(host);
    focus_view(host, place);
    folder
}

fn open_non_local(host: &mut Offscreen, place: Where, uri: &str, expected: usize) {
    host.app().open(Location::uri(uri));
    let listed = host.run_until(PATIENCE, |h| {
        place.listed(h.app(), 0)
            && place
                .listing(h.app(), 0)
                .is_some_and(|listing| listing.len() == expected)
    });
    assert!(listed, "{place:?}: `{uri}` did not list {expected} entries");
    idle(host);
    focus_view(host, place);
}

fn focus_view(host: &mut Offscreen, place: Where) {
    host.runtime().update(|_: &mut App, tx: &mut Tx| {
        tx.focus(place.view_key(), true);
    });
    idle(host);
}

#[test]
fn ctrl_f_swallows_empty_and_whitespace_slash_and_restores_mid_query_caret() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_f_swallows_empty_and_whitespace_slash_and_restores_mid_query_caret",
        |mut host| {
            let folder = open_local(&mut host, Where::Columns);
            let root = Location::local(folder.path());

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            assert!(is_open(host.app()));

            // Empty query: `/` is swallowed without inserting or searching.
            type_text(&mut host, "/");
            assert_eq!(host.app().filter.state.text(), "");
            assert_eq!(host.app().filter.state.edit.range(), (0, 0));
            assert!(!host.app().filter.session.is_active());
            assert_eq!(host.app().browser().active_location(), Some(root.clone()));

            // Whitespace-only query: `/` is swallowed, spaces and caret preserved.
            type_text(&mut host, "   /");
            assert_eq!(host.app().filter.state.text(), "   ");
            assert_eq!(host.app().filter.state.edit.range(), (3, 3));
            assert!(!host.app().filter.session.is_active());
            assert_eq!(host.app().browser().active_location(), Some(root.clone()));

            // Mid-query caret restoration when top match is a file (no descent).
            press(&mut host, Key::Command('a'), ctrl());
            type_text(&mut host, "readme");
            assert!(
                host.run_until(PATIENCE, |h| !h.app().filter.found.is_empty()),
                "readme match did not arrive"
            );
            for _ in 0..4 {
                press(&mut host, Key::Left, Mods::default());
            }
            assert_eq!(host.app().filter.state.edit.range(), (2, 2));
            type_text(&mut host, "/");
            assert_eq!(host.app().filter.state.text(), "readme");
            assert_eq!(
                host.app().filter.state.edit.range(),
                (2, 2),
                "Ctrl+F must restore mid-query caret when `/` does not descend"
            );
            assert_eq!(host.app().browser().active_location(), Some(root));

            // Multi-char pasted text containing `/` is typed literally rather than stripped.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                app.filter.state.edit.replace_text("foo/bar".to_owned());
                let polled = app.filter.state.text_edited(Default::default());
                bar(app).route(app, polled, tx);
            });
            idle(&mut host);
            assert_eq!(host.app().filter.state.text(), "foo/bar");
        },
    );
}

#[test]
fn tenxer_f_swallows_empty_and_whitespace_slash_and_restores_mid_query_caret() {
    hosted_on_with_source_and_settings(
        (
            MODULE,
            "tenxer_f_swallows_empty_and_whitespace_slash_and_restores_mid_query_caret",
        ),
        "columns",
        "tenxer_mode = true\n".to_owned(),
        || Rc::new(RemoteFileSource::new()),
        |mut host| {
            let folder = open_local(&mut host, Where::Columns);
            let root = Location::local(folder.path());

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Filter));

            // Empty prompt: `/` is swallowed.
            type_text(&mut host, "/");
            assert_eq!(host.app().tenxer.prompt.text(), "");
            assert_eq!(host.app().tenxer.prompt.edit.range(), (0, 0));
            assert!(!has_pending_filter_descent(host.app()));
            assert_eq!(host.app().browser().active_location(), Some(root.clone()));

            // Whitespace-only prompt: `/` is swallowed, spaces and caret preserved.
            type_text(&mut host, "   /");
            assert_eq!(host.app().tenxer.prompt.text(), "   ");
            assert_eq!(host.app().tenxer.prompt.edit.range(), (3, 3));
            assert!(!has_pending_filter_descent(host.app()));
            assert_eq!(host.app().browser().active_location(), Some(root.clone()));

            // Mid-query caret restoration over a file match.
            press(&mut host, Key::Command('a'), ctrl());
            type_text(&mut host, "readme");
            assert!(
                host.run_until(PATIENCE, |h| !h.app().filter.found.is_empty()),
                "readme match did not arrive"
            );
            for _ in 0..4 {
                press(&mut host, Key::Left, Mods::default());
            }
            assert_eq!(host.app().tenxer.prompt.edit.range(), (2, 2));
            type_text(&mut host, "/");
            assert_eq!(host.app().tenxer.prompt.text(), "readme");
            assert_eq!(
                host.app().tenxer.prompt.edit.range(),
                (2, 2),
                "10xer `f` must restore mid-query caret when `/` does not descend"
            );
            assert_eq!(host.app().browser().active_location(), Some(root));
        },
    );
}

fn remote_folder_source() -> RemoteFileSource {
    let source = RemoteFileSource::new();
    source.mark_mounted("sftp://server/share");
    source.mark_mounted("sftp://server/share/docs-alpha");
    source.mark_mounted("sftp://server/share/docs-beta");
    source.set_listing(
        "sftp://server/share",
        vec![
            remote_directory_entry("sftp://server/share/docs-alpha", "docs-alpha"),
            remote_directory_entry("sftp://server/share/docs-beta", "docs-beta"),
            remote_file_entry(Location::uri("sftp://server/share/readme.md"), "readme.md"),
        ],
    );
    source.set_listing(
        "sftp://server/share/docs-alpha",
        vec![remote_file_entry(
            Location::uri("sftp://server/share/docs-alpha/plan.txt"),
            "plan.txt",
        )],
    );
    source.set_listing(
        "sftp://server/share/docs-beta",
        vec![remote_file_entry(
            Location::uri("sftp://server/share/docs-beta/notes.txt"),
            "notes.txt",
        )],
    );
    source.mark_mounted("trash:///");
    source.mark_mounted("trash:///opaque-dir");
    source.set_listing(
        "trash:///",
        vec![
            remote_directory_entry("trash:///opaque-dir", "Old Project"),
            remote_file_entry(Location::uri("trash:///opaque-file"), "notes.txt"),
        ],
    );
    source.set_listing(
        "trash:///opaque-dir",
        vec![remote_file_entry(
            Location::uri("trash:///opaque-dir/inside.txt"),
            "inside.txt",
        )],
    );
    source
}

fn assert_ctrl_f_non_local_descent(mode: &'static str, place: Where, name: &str) {
    let source = remote_folder_source();
    hosted_in_with_source(
        (MODULE, name),
        mode,
        move || Rc::new(source),
        |mut host| {
            open_non_local(&mut host, place, "sftp://server/share", 3);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "docs/");
            let docs = Location::uri("sftp://server/share/docs-alpha");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(0) == Some(docs.clone())
                        && place.listed(h.app(), 0)
                        && field(h) == Some((String::new(), true))
                }),
                "{mode}: Ctrl+F `/` should descend into remote folder with focused empty field"
            );
            assert_eq!(host.app().filter.state.shows(), Shows::InPlace);

            // Also works in Trash by matching display name.
            open_non_local(&mut host, place, "trash:///", 2);
            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "project/");
            let trashed = Location::uri("trash:///opaque-dir");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(0) == Some(trashed.clone())
                        && place.listed(h.app(), 0)
                        && field(h) == Some((String::new(), true))
                }),
                "{mode}: Ctrl+F `/` should descend into a matching trashed directory"
            );
        },
    );
}

#[test]
fn ctrl_f_slash_descends_non_local_folders_in_columns() {
    assert_ctrl_f_non_local_descent(
        "columns",
        Where::Columns,
        "ctrl_f_slash_descends_non_local_folders_in_columns",
    );
}

#[test]
fn ctrl_f_slash_descends_non_local_folders_in_list() {
    assert_ctrl_f_non_local_descent(
        "list",
        Where::List,
        "ctrl_f_slash_descends_non_local_folders_in_list",
    );
}

#[test]
fn ctrl_f_slash_descends_non_local_folders_in_icons() {
    assert_ctrl_f_non_local_descent(
        "icons",
        Where::Icons,
        "ctrl_f_slash_descends_non_local_folders_in_icons",
    );
}

fn assert_tenxer_non_local_descent(mode: &'static str, place: Where, name: &str) {
    let source = remote_folder_source();
    hosted_on_with_source_and_settings(
        (MODULE, name),
        mode,
        "tenxer_mode = true\n".to_owned(),
        move || Rc::new(source),
        |mut host| {
            // Top match descent on SFTP.
            open_non_local(&mut host, place, "sftp://server/share", 3);
            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "docs/");
            let alpha = Location::uri("sftp://server/share/docs-alpha");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(alpha.clone())
                        && h.app().tenxer.prompt.kind() == Some(PromptKind::Filter)
                        && h.app().tenxer.prompt.text().is_empty()
                }),
                "{mode}: 10xer `f` `/` should descend into first matching remote folder"
            );

            // Stepping cursor with Down picks the second remote folder instead of the first.
            press(&mut host, Key::Escape, Mods::default());
            open_non_local(&mut host, place, "sftp://server/share", 3);
            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "docs");
            press(&mut host, Key::Down, Mods::default());
            type_text(&mut host, "/");
            let beta = Location::uri("sftp://server/share/docs-beta");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(beta.clone())
                        && h.app().tenxer.prompt.kind() == Some(PromptKind::Filter)
                        && h.app().tenxer.prompt.text().is_empty()
                }),
                "{mode}: 10xer `f` Down + `/` should descend into the cursor remote folder"
            );

            // Trash folder descent by display name.
            press(&mut host, Key::Escape, Mods::default());
            open_non_local(&mut host, place, "trash:///", 2);
            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "project/");
            let trashed = Location::uri("trash:///opaque-dir");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(trashed.clone())
                        && h.app().tenxer.prompt.kind() == Some(PromptKind::Filter)
                        && h.app().tenxer.prompt.text().is_empty()
                }),
                "{mode}: 10xer `f` `/` should descend into a matching trashed directory"
            );
        },
    );
}

#[test]
fn tenxer_f_slash_descends_non_local_folders_in_columns() {
    assert_tenxer_non_local_descent(
        "columns",
        Where::Columns,
        "tenxer_f_slash_descends_non_local_folders_in_columns",
    );
}

#[test]
fn tenxer_f_slash_descends_non_local_folders_in_list() {
    assert_tenxer_non_local_descent(
        "list",
        Where::List,
        "tenxer_f_slash_descends_non_local_folders_in_list",
    );
}

#[test]
fn ctrl_f_blur_then_refocus_cancels_pending_descent() {
    hosted_in(
        MODULE,
        "list",
        "ctrl_f_blur_then_refocus_cancels_pending_descent",
        |mut host| {
            let folder = open_local(&mut host, Where::List);
            let root = Location::local(folder.path());

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            // Type query and `/` before debounce settles so descent is pending.
            type_fast(&mut host, "pictures/");
            assert!(
                host.app().filter.descent.is_some(),
                "expected pending Ctrl+F descent before debounce settles: text={:?}, typed={:?}, open={}, focused={}, field_key={:?}, active={:?}",
                host.app().filter.state.text(),
                host.app().filter.typed,
                host.app().filter.state.is_open(),
                host.app().filter.state.field_focused(),
                bar(host.app()).field_key(),
                host.app().browser().active_location(),
            );

            // Blur to the sidebar, step two frames (apply focus, then run Filter::poll), and
            // refocus the field before debounce/results arrive.
            let field_key = bar(host.app()).field_key();
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus("sidebar-place-home", true);
            });
            host.runtime().frame(0.0);
            host.runtime().frame(0.0);
            assert!(
                !host.app().filter.state.field_focused(),
                "sidebar focus must blur the Ctrl+F field"
            );
            assert!(
                host.app().filter.descent.is_none(),
                "blurring Ctrl+F must immediately cancel pending descent"
            );
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                app.filter.state.focus_field();
                tx.focus(field_key, false);
            });
            host.runtime().frame(0.0);

            // Wait for search results to settle; descent must NOT execute.
            assert!(
                host.run_until(PATIENCE, |h| !h.app().filter.found.is_empty()),
                "pictures match did not arrive"
            );
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location(),
                Some(root),
                "stale Ctrl+F descent must not fire after blur-then-refocus"
            );
        },
    );
}

#[test]
fn tenxer_f_blur_then_refocus_cancels_pending_descent() {
    hosted_on_with_source_and_settings(
        (MODULE, "tenxer_f_blur_then_refocus_cancels_pending_descent"),
        "columns",
        "tenxer_mode = true\n".to_owned(),
        || Rc::new(RemoteFileSource::new()),
        |mut host| {
            let folder = open_local(&mut host, Where::Columns);
            let root = Location::local(folder.path());

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            // Type query and `/` before debounce settles so descent is pending.
            type_fast(&mut host, "pictures/");
            assert!(
                has_pending_filter_descent(host.app()),
                "expected pending 10xer filter descent before debounce settles: kind={:?}, text={:?}, focused={}, active={:?}",
                host.app().tenxer.prompt.kind(),
                host.app().tenxer.prompt.text(),
                host.app().tenxer.prompt.focused(),
                host.app().browser().active_location(),
            );

            // Open the shortcuts reference so the prompt stays held open while blurred, then
            // close it with Escape so focus returns to the prompt before search results settle.
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                app.shortcuts.reference.open();
            });
            host.runtime().frame(0.0);
            host.runtime().frame(0.0);
            assert!(
                !host.app().tenxer.prompt.focused(),
                "opening shortcuts reference must blur the prompt field"
            );
            assert!(
                !has_pending_filter_descent(host.app()),
                "Tenxer::poll must clear pending filter descent on focus loss"
            );

            // Close the reference and return focus to the prompt before search results settle.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                app.shortcuts.reference.toggle();
                app.tenxer.prompt.edit.focused = true;
                tx.focus("prompt-field", false);
            });
            host.runtime().frame(0.0);
            host.runtime().frame(0.0);
            assert!(
                !host.app().shortcuts.reference.is_open(),
                "shortcuts reference should be closed"
            );
            assert!(
                host.app().tenxer.prompt.focused(),
                "prompt should be focused again before results arrive"
            );

            assert!(
                host.run_until(PATIENCE, |h| !h.app().filter.found.is_empty()),
                "pictures match did not arrive"
            );
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location(),
                Some(root),
                "stale 10xer descent must not fire after blur-then-refocus"
            );
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Filter));
            assert_eq!(host.app().tenxer.prompt.text(), "pictures");
        },
    );
}

#[test]
fn ctrl_f_slash_waits_while_folder_is_loading_then_descends_or_clears() {
    let source = DeferredRemoteSource::new();
    source.mark_mounted("sftp://server/slow");
    source.mark_mounted("sftp://server/slow/docs");
    source.set_listing(
        "sftp://server/slow/docs",
        vec![remote_file_entry(
            Location::uri("sftp://server/slow/docs/plan.txt"),
            "plan.txt",
        )],
    );
    source.hold_loading("sftp://server/slow");

    source.mark_mounted("sftp://server/empty");
    source.hold_loading("sftp://server/empty");

    source.mark_mounted("sftp://server/failing");
    source.hold_loading("sftp://server/failing");

    let driver = source.clone();
    hosted_in_with_source(
        (
            MODULE,
            "ctrl_f_slash_waits_while_folder_is_loading_then_descends_or_clears",
        ),
        "columns",
        move || Rc::new(source),
        move |mut host| {
            // 1. Folder still Load::Loading with only a file match so far -> waits, then descends on LoadFinished.
            let slow = Location::uri("sftp://server/slow");
            host.app().open(slow.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().columns.load(0) == Some(&Load::Loading)
            }));
            idle(&mut host);
            driver.emit_batch(
                "sftp://server/slow",
                vec![remote_file_entry(
                    Location::uri("sftp://server/slow/docs.txt"),
                    "docs.txt",
                )],
            );
            idle(&mut host);
            focus_view(&mut host, Where::Columns);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "docs/");
            assert!(
                host.app().filter.descent.is_some(),
                "Ctrl+F descent must stay pending while active column is Load::Loading"
            );
            assert_eq!(host.app().browser().location_at(0), Some(slow));

            driver.emit_batch(
                "sftp://server/slow",
                vec![remote_directory_entry("sftp://server/slow/docs", "docs")],
            );
            driver.finish("sftp://server/slow");
            let docs = Location::uri("sftp://server/slow/docs");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(0) == Some(docs.clone())
                        && Where::Columns.listed(h.app(), 0)
                }),
                "pending Ctrl+F descent should execute once LoadFinished arrives"
            );

            // 2. Empty LoadFinished clears pending descent without looping.
            let empty = Location::uri("sftp://server/empty");
            host.app().open(empty.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(0) == Some(empty.clone())
                    && h.app().columns.load(0) == Some(&Load::Loading)
            }));
            idle(&mut host);
            focus_view(&mut host, Where::Columns);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "docs/");
            assert!(host.app().filter.descent.is_some());
            driver.finish("sftp://server/empty");
            assert!(
                host.run_until(PATIENCE, |h| {
                    Where::Columns.listed(h.app(), 0) && h.app().filter.descent.is_none()
                }),
                "empty LoadFinished must clear pending Ctrl+F descent"
            );
            assert_eq!(host.app().browser().location_at(0), Some(empty));

            // 3. LoadFailed clears pending descent without looping.
            let failing = Location::uri("sftp://server/failing");
            host.app().open(failing.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(0) == Some(failing.clone())
                    && h.app().columns.load(0) == Some(&Load::Loading)
            }));
            idle(&mut host);
            focus_view(&mut host, Where::Columns);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "docs/");
            assert!(host.app().filter.descent.is_some());
            driver.fail("sftp://server/failing", "connection lost");
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(h.app().columns.load(0), Some(Load::Failed(_)))
                        && h.app().filter.descent.is_none()
                }),
                "LoadFailed must clear pending Ctrl+F descent"
            );
            assert_eq!(host.app().browser().location_at(0), Some(failing));
        },
    );
}

#[test]
fn tenxer_f_slash_waits_while_folder_is_loading_then_descends_or_clears() {
    let source = DeferredRemoteSource::new();
    source.mark_mounted("sftp://server/slow");
    source.mark_mounted("sftp://server/slow/docs");
    source.set_listing(
        "sftp://server/slow/docs",
        vec![remote_file_entry(
            Location::uri("sftp://server/slow/docs/plan.txt"),
            "plan.txt",
        )],
    );
    source.hold_loading("sftp://server/slow");

    source.mark_mounted("sftp://server/empty");
    source.hold_loading("sftp://server/empty");

    source.mark_mounted("sftp://server/failing");
    source.hold_loading("sftp://server/failing");

    let driver = source.clone();
    hosted_on_with_source_and_settings(
        (
            MODULE,
            "tenxer_f_slash_waits_while_folder_is_loading_then_descends_or_clears",
        ),
        "list",
        "tenxer_mode = true\n".to_owned(),
        move || Rc::new(source),
        move |mut host| {
            // 1. Waits while Load::Loading, then descends once docs + LoadFinished arrive.
            let slow = Location::uri("sftp://server/slow");
            host.app().open(slow.clone());
            assert!(host.run_until(PATIENCE, |h| {
                Where::List
                    .listing(h.app(), 0)
                    .is_some_and(|c| *c.load() == Load::Loading)
            }));
            idle(&mut host);
            focus_view(&mut host, Where::List);

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "docs/");
            assert!(
                has_pending_filter_descent(host.app()),
                "10xer `f` descent must stay pending while active pane is Load::Loading"
            );
            assert_eq!(host.app().browser().location_at(0), Some(slow));

            driver.emit_batch(
                "sftp://server/slow",
                vec![remote_directory_entry("sftp://server/slow/docs", "docs")],
            );
            driver.finish("sftp://server/slow");
            let docs = Location::uri("sftp://server/slow/docs");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(0) == Some(docs.clone())
                        && h.app().tenxer.prompt.kind() == Some(PromptKind::Filter)
                        && h.app().tenxer.prompt.text().is_empty()
                }),
                "pending 10xer `f` descent should execute once LoadFinished arrives"
            );

            // 2. Empty LoadFinished clears pending descent without looping.
            press(&mut host, Key::Escape, Mods::default());
            let empty = Location::uri("sftp://server/empty");
            host.app().open(empty.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(0) == Some(empty.clone())
                    && Where::List
                        .listing(h.app(), 0)
                        .is_some_and(|c| *c.load() == Load::Loading)
            }));
            idle(&mut host);
            focus_view(&mut host, Where::List);

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "docs/");
            assert!(has_pending_filter_descent(host.app()));
            driver.finish("sftp://server/empty");
            assert!(
                host.run_until(PATIENCE, |h| {
                    Where::List.listed(h.app(), 0) && !has_pending_filter_descent(h.app())
                }),
                "empty LoadFinished must clear pending 10xer descent"
            );
            assert_eq!(host.app().browser().location_at(0), Some(empty));

            // 3. LoadFailed clears pending descent without looping.
            press(&mut host, Key::Escape, Mods::default());
            let failing = Location::uri("sftp://server/failing");
            host.app().open(failing.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(0) == Some(failing.clone())
                    && Where::List
                        .listing(h.app(), 0)
                        .is_some_and(|c| *c.load() == Load::Loading)
            }));
            idle(&mut host);
            focus_view(&mut host, Where::List);

            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "docs/");
            assert!(has_pending_filter_descent(host.app()));
            driver.fail("sftp://server/failing", "connection lost");
            assert!(
                host.run_until(PATIENCE, |h| {
                    Where::List
                        .listing(h.app(), 0)
                        .is_some_and(|c| matches!(c.load(), Load::Failed(_)))
                        && !has_pending_filter_descent(h.app())
                }),
                "LoadFailed must clear pending 10xer descent"
            );
            assert_eq!(host.app().browser().location_at(0), Some(failing));
        },
    );
}

fn open_two_folder_dir(host: &mut Offscreen, place: Where) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join("alpha")).expect("alpha dir");
    std::fs::create_dir(dir.path().join("beta")).expect("beta dir");
    host.app().open(Location::local(dir.path()));
    assert!(
        host.run_until(PATIENCE, |h| place.listed(h.app(), 0)),
        "{place:?}: tempdir was not listed"
    );
    idle(host);
    focus_view(host, place);
    dir
}

#[test]
fn tenxer_f_slash_waits_between_debounce_fire_and_queued_search() {
    hosted_on_with_source_and_settings(
        (
            MODULE,
            "tenxer_f_slash_waits_between_debounce_fire_and_queued_search",
        ),
        "columns",
        "tenxer_mode = true\n".to_owned(),
        || Rc::new(RemoteFileSource::new()),
        |mut host| {
            let dir = open_two_folder_dir(&mut host, Where::Columns);
            let root = Location::local(dir.path());
            let beta = Location::local(dir.path().join("beta"));

            // Settle an initial query ("alpha") so results currently hold `alpha/`.
            press(&mut host, Key::Text("f".to_owned()), Mods::default());
            type_text(&mut host, "alpha");
            assert!(
                host.run_until(PATIENCE, |h| h.app().filter.found.len() == 1),
                "initial alpha match did not arrive"
            );

            // Switch to "beta/" so descent is pending while "beta" is debounced.
            press(&mut host, Key::Command('a'), ctrl());
            type_fast(&mut host, "beta/");
            assert!(has_pending_filter_descent(host.app()));

            // Fire the GLib debounce timer without running a Rune frame so `debounce` is None
            // and `later.then(search("beta"))` is queued before `session.awaiting` is set.
            std::thread::sleep(DEBOUNCE * 3);
            while glib::MainContext::default().iteration(false) {}

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert!(app.filter.debounce.borrow().is_none());
                assert!(!app.filter.session.has_pending());
                assert!(has_pending_search(app));
                finish_filter_descent(app, tx);
            });
            assert!(
                has_pending_filter_descent(host.app()),
                "10xer descent must wait while debounced search is queued to run"
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(root),
                "10xer descent must not enter stale alpha match before queued beta search runs"
            );

            // Once frames drain and the queued beta search finishes, descent enters `beta/`.
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(beta.clone())
                        && h.app().tenxer.prompt.kind() == Some(PromptKind::Filter)
                        && h.app().tenxer.prompt.text().is_empty()
                }),
                "10xer descent should enter beta once queued search finishes"
            );
        },
    );
}

#[test]
fn ctrl_f_slash_waits_between_debounce_fire_and_queued_search() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_f_slash_waits_between_debounce_fire_and_queued_search",
        |mut host| {
            let dir = open_two_folder_dir(&mut host, Where::Columns);
            let root = Location::local(dir.path());
            let beta = Location::local(dir.path().join("beta"));

            // Settle an initial query ("alpha") so the local session is already active.
            press(&mut host, Key::Text("f".to_owned()), ctrl());
            type_text(&mut host, "alpha");
            assert!(
                host.run_until(PATIENCE, |h| h.app().filter.found.len() == 1),
                "initial alpha match did not arrive"
            );

            // Replace with "beta/" so descent is pending while "beta" is debounced.
            press(&mut host, Key::Command('a'), ctrl());
            type_fast(&mut host, "beta/");
            assert!(host.app().filter.descent.is_some());

            // Fire the GLib debounce timer without running a Rune frame.
            std::thread::sleep(DEBOUNCE * 3);
            while glib::MainContext::default().iteration(false) {}

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert!(app.filter.debounce.borrow().is_none());
                assert!(!app.filter.session.has_pending());
                assert!(has_pending_search(app));
                descent::finish(app, tx);
            });
            assert!(
                host.app().filter.descent.is_some(),
                "Ctrl+F descent must not be dropped while debounced search is queued to run"
            );
            assert_eq!(host.app().browser().active_location(), Some(root));

            // Once frames drain and the queued beta search finishes, descent enters `beta/`.
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(0) == Some(beta.clone())
                        && Where::Columns.listed(h.app(), 0)
                        && field(h) == Some((String::new(), true))
                }),
                "Ctrl+F descent should enter beta once queued search finishes"
            );
        },
    );
}
