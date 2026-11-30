// SPDX-License-Identifier: MIT

use std::{cell::RefCell, ffi::OsString, rc::Rc};

use rune::{Key, Mods};
use strata_components::collection::element::viewport_path;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError, RequestId,
};

use super::{LIST, MODULE};
use crate::{
    host::offscreen::Offscreen,
    list,
    listing::Load,
    test_support::{
        PATIENCE,
        view::{browser_holds, field, hosted_in, hosted_in_with_source, idle, open, press, wheel},
    },
};

fn tall_folder(count: usize) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("tall folder");
    for index in 1..=count {
        std::fs::write(folder.path().join(format!("entry-{index:02}.txt")), "x")
            .expect("entry file");
    }
    folder
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_, tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}

fn scroll_offset(host: &Offscreen) -> f32 {
    host.app().list.single.pane.collection().scroll_offset()
}

fn wait_reload(host: &mut Offscreen, copied_before: u64, expected_len: usize) {
    let reloaded = host.run_until(PATIENCE, |host| {
        let pane = &host.app().list.single.pane;
        host.app().rows_copied() > copied_before
            && pane.load() == Some(&Load::Listed)
            && pane.source().len() == expected_len
    });
    assert!(
        reloaded,
        "List F5 reload finished with {expected_len} entries"
    );
    idle(host);
}

#[test]
fn f5_preserves_mid_scroll_and_end_scroll_offsets() {
    hosted_in(
        MODULE,
        "list",
        "refresh::f5_preserves_mid_scroll_and_end_scroll_offsets",
        |mut host| {
            let folder = tall_folder(70);
            open(&mut host, LIST, folder.path());

            press(&mut host, Key::Home, Mods::default());
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-01.txt".to_owned()],
                    Some("entry-01.txt".to_owned())
                ),
                "entry-01.txt selected before wheel scroll"
            );

            wheel(&mut host, -40.0, 5);
            let before = scroll_offset(&host);
            assert!(
                before >= 100.0,
                "expected mid-scroll offset >= 100.0 before F5, got {before}"
            );

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            wait_reload(&mut host, copied, 70);

            let after = scroll_offset(&host);
            assert!(
                (after - before).abs() < 1.0,
                "List F5 must preserve mid-scroll offset ({before} -> {after})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-01.txt".to_owned()],
                    Some("entry-01.txt".to_owned())
                ),
                "selection and cursor stay on entry-01.txt after F5"
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(list::VIEW),
                "keyboard focus stays on the list after F5"
            );

            // End scrolls to the bottom; F5 must preserve the bottom offset and keyboard mode.
            press(&mut host, Key::End, Mods::default());
            let bottom = scroll_offset(&host);
            assert!(
                bottom > before,
                "End scrolled past mid-scroll offset ({before} -> {bottom})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-70.txt".to_owned()],
                    Some("entry-70.txt".to_owned())
                )
            );

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            wait_reload(&mut host, copied, 70);

            let after_end = scroll_offset(&host);
            assert!(
                (after_end - bottom).abs() < 1.0,
                "List End -> F5 must preserve bottom scroll offset ({bottom} -> {after_end})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-70.txt".to_owned()],
                    Some("entry-70.txt".to_owned())
                )
            );
            assert!(
                host.app().list.single.pane.collection().keyboard_mode(),
                "List End -> F5 keeps keyboard cursor mode"
            );
        },
    );
}

#[test]
fn f5_with_ctrl_f_focused_preserves_scroll_offset_and_filter_focus() {
    hosted_in(
        MODULE,
        "list",
        "refresh::f5_with_ctrl_f_focused_preserves_scroll_offset_and_filter_focus",
        |mut host| {
            let folder = tall_folder(70);
            open(&mut host, LIST, folder.path());

            press(&mut host, Key::Home, Mods::default());
            press(&mut host, Key::Text("f".to_owned()), ctrl());
            let filter_focused = host.run_until(PATIENCE, |host| {
                field(host).is_some_and(|(_, focused)| focused)
            });
            assert!(filter_focused, "Ctrl+F focused the pane filter field");
            let filter_key = focused_key(&mut host);
            assert!(
                filter_key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("filter-")),
                "expected filter field focus, got {filter_key:?}"
            );

            wheel(&mut host, -40.0, 5);
            let before = scroll_offset(&host);
            assert!(before >= 100.0, "scrolled with Ctrl+F focused: {before}");

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            wait_reload(&mut host, copied, 70);

            let after = scroll_offset(&host);
            assert!(
                (after - before).abs() < 1.0,
                "List F5 with Ctrl+F focused must preserve scroll offset ({before} -> {after})"
            );
            assert_eq!(
                focused_key(&mut host),
                filter_key,
                "List F5 must preserve focus on the Ctrl+F filter field"
            );
        },
    );
}

struct PendingLoad {
    request_id: RequestId,
    location: Location,
    emit: Rc<dyn Fn(DirectoryEvent)>,
}

#[derive(Clone)]
struct RemoteReloadSource {
    pending: Rc<RefCell<Option<PendingLoad>>>,
}

impl RemoteReloadSource {
    fn new() -> Self {
        Self {
            pending: Rc::new(RefCell::new(None)),
        }
    }

    fn emit_batch(&self, names: &[String]) {
        let (request_id, entries, emit) = {
            let pending = self.pending.borrow();
            let load = pending.as_ref().expect("pending directory load");
            let entries = names
                .iter()
                .map(|name| remote_entry(&load.location, name))
                .collect();
            (load.request_id, entries, Rc::clone(&load.emit))
        };
        emit(DirectoryEvent::Batch {
            request_id,
            entries,
        });
    }

    fn emit_finished(&self) {
        let (request_id, emit) = {
            let pending = self.pending.borrow();
            let load = pending.as_ref().expect("pending directory load");
            (load.request_id, Rc::clone(&load.emit))
        };
        emit(DirectoryEvent::Finished {
            request_id,
            truncated: false,
            can_trash: Some(true),
            can_delete: Some(true),
        });
    }
}

fn remote_entry(parent: &Location, name: &str) -> FileEntry {
    FileEntry {
        location: parent.child(std::ffi::OsStr::new(name)).expect("child"),
        thumbnail_path: None,
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Known(16),
        modified_unix_seconds: MetadataValue::Unavailable,
        created_unix_seconds: MetadataValue::Unavailable,
        recent_unix_seconds: MetadataValue::Unavailable,
        recent_uri: None,
        mode: MetadataValue::Unavailable,
        image_dimensions: MetadataValue::Unavailable,
        child_count: MetadataValue::Unavailable,
        duration_seconds: MetadataValue::Unavailable,
        listable: MetadataValue::Unavailable,
        is_hidden: false,
    }
}

impl FileSource for RemoteReloadSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        *self.pending.borrow_mut() = Some(PendingLoad {
            request_id: request.id,
            location: request.location,
            emit,
        });
        LoadHandle::new(|| {})
    }
}

#[test]
fn remote_relist_preserves_scroll_across_batches_and_deleted_selection() {
    let source = RemoteReloadSource::new();
    let driver = source.clone();
    hosted_in_with_source(
        (
            MODULE,
            "refresh::remote_relist_preserves_scroll_across_batches_and_deleted_selection",
        ),
        "list",
        move || Rc::new(source),
        move |mut host| {
            let remote = Location::uri("sftp://server/tall");
            host.app().open(remote.clone());
            assert!(host.run_until(PATIENCE, |_| driver.pending.borrow().is_some()));

            let all: Vec<String> = (1..=70).map(|i| format!("entry-{i:02}.txt")).collect();
            driver.emit_batch(&all);
            driver.emit_finished();
            assert!(host.run_until(PATIENCE, |host| {
                let pane = &host.app().list.single.pane;
                pane.load() == Some(&Load::Listed) && pane.source().len() == 70
            }));
            idle(&mut host);

            // 1. Multi-batch relist while entry-01.txt is selected above a mid-scroll viewport.
            host.app().browser().select(0, 0);
            idle(&mut host);
            host.runtime().update(|_, tx| {
                tx.scroll_to_instant(viewport_path(list::VIEW), 0.0, 200.0);
            });
            idle(&mut host);
            let before = scroll_offset(&host);
            assert!((before - 200.0).abs() < 1.0, "initial scroll: {before}");

            *driver.pending.borrow_mut() = None;
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |_| driver.pending.borrow().is_some()));
            idle(&mut host);

            driver.emit_batch(&all[..35]);
            assert!(host.run_until(PATIENCE, |host| host.app().list.source().len() == 35));
            idle(&mut host);

            driver.emit_batch(&all[35..]);
            driver.emit_finished();
            assert!(host.run_until(PATIENCE, |host| {
                let pane = &host.app().list.single.pane;
                pane.load() == Some(&Load::Listed) && pane.source().len() == 70
            }));
            idle(&mut host);

            let after_relist = scroll_offset(&host);
            assert!(
                (after_relist - before).abs() < 1.0,
                "multi-batch remote relist must preserve scroll ({before} -> {after_relist})"
            );
            assert_eq!(
                browser_holds(&host),
                (
                    vec!["entry-01.txt".to_owned()],
                    Some("entry-01.txt".to_owned())
                )
            );

            // 2. Selected item removed externally before F5: scroll stays put and cursor settles on neighbour.
            host.app().browser().select(0, 39);
            idle(&mut host);
            host.runtime().update(|_, tx| {
                tx.scroll_to_instant(viewport_path(list::VIEW), 0.0, 300.0);
            });
            idle(&mut host);
            let before_delete = scroll_offset(&host);
            assert!(
                (before_delete - 300.0).abs() < 1.0,
                "scroll before deleted-item refresh: {before_delete}"
            );

            *driver.pending.borrow_mut() = None;
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |_| driver.pending.borrow().is_some()));
            idle(&mut host);

            let without_40: Vec<String> = all
                .iter()
                .filter(|name| name.as_str() != "entry-40.txt")
                .cloned()
                .collect();
            driver.emit_batch(&without_40);
            driver.emit_finished();
            assert!(host.run_until(PATIENCE, |host| {
                let pane = &host.app().list.single.pane;
                pane.load() == Some(&Load::Listed) && pane.source().len() == 69
            }));
            idle(&mut host);

            let after_delete = scroll_offset(&host);
            assert!(
                (after_delete - before_delete).abs() < 1.0,
                "refresh after deleting selected entry must preserve scroll ({before_delete} -> {after_delete})"
            );
            assert_eq!(
                browser_holds(&host),
                (Vec::new(), Some("entry-41.txt".to_owned())),
                "cursor settles cleanly on neighbour when selected entry disappeared"
            );
        },
    );
}

#[test]
fn reloading_underlying_folder_while_recursive_filter_hits_show_keeps_hits_scroll() {
    hosted_in(
        MODULE,
        "list",
        "refresh::reloading_underlying_folder_while_recursive_filter_hits_show_keeps_hits_scroll",
        |mut host| {
            let folder = tall_folder(70);
            open(&mut host, LIST, folder.path());

            press(&mut host, Key::Home, Mods::default());
            wheel(&mut host, -40.0, 3);

            press(&mut host, Key::Text("f".to_owned()), ctrl());
            for ch in "entry-".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            let hits_shown = host.run_until(PATIENCE, |host| {
                host.app().filter.pane.shows() && host.app().filter.pane.source().len() == 70
            });
            assert!(hits_shown, "recursive Ctrl+F results populated");
            idle(&mut host);

            // Move focus into the recursive filter results and scroll them to a distinct offset.
            press(&mut host, Key::Down, Mods::default());
            wheel(&mut host, -40.0, 8);
            let before_hits = host.app().filter.pane.collection().scroll_offset();
            assert!(
                before_hits >= 250.0,
                "expected filter results scrolled >= 250.0, got {before_hits}"
            );

            let copied = host.app().rows_copied();
            press(&mut host, Key::Function(5), Mods::default());
            wait_reload(&mut host, copied, 70);

            assert!(host.app().filter.pane.shows(), "filter results remain open");
            assert!(
                !host.app().list.single.pane.collection().restore_pending(),
                "hidden pane has no pending restore while filter results show"
            );
            let after_hits = host.app().filter.pane.collection().scroll_offset();
            assert!(
                (after_hits - before_hits).abs() < 1.0,
                "reloading hidden folder must not touch recursive filter-results scroll ({before_hits} -> {after_hits})"
            );
        },
    );
}
