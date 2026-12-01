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

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut key = None;
    host.runtime()
        .update(|_, tx| key = tx.focused().map(str::to_owned));
    idle(host);
    key
}
fn offset(host: &Offscreen) -> f32 {
    host.app().list.single.pane.collection().scroll_offset()
}
fn reload(host: &mut Offscreen, len: usize) {
    let copied = host.app().rows_copied();
    press(host, Key::Function(5), Mods::default());
    assert!(host.run_until(PATIENCE, |h| {
        let p = &h.app().list.single.pane;
        h.app().rows_copied() > copied && p.load() == Some(&Load::Listed) && p.source().len() == len
    }));
    idle(host);
}

#[test]
fn f5_preserves_scroll_filter_focus_and_recursive_hits_scroll() {
    hosted_in(
        MODULE,
        "list",
        "refresh::f5_preserves_scroll_filter_focus_and_recursive_hits_scroll",
        |mut host| {
            let folder = tempfile::tempdir().expect("tall");
            for i in 1..=70 {
                std::fs::write(folder.path().join(format!("entry-{i:02}.txt")), "x").expect("w");
            }
            open(&mut host, LIST, folder.path());

            // 1) Mid-scroll offset, selection, keyboard mode, and view focus survive F5.
            press(&mut host, Key::Home, Mods::default());
            wheel(&mut host, -40.0, 5);
            let mid = offset(&host);
            assert!(mid >= 100.0);
            reload(&mut host, 70);
            assert!(
                (offset(&host) - mid).abs() < 1.0
                    && browser_holds(&host)
                        == (vec!["entry-01.txt".into()], Some("entry-01.txt".into()))
                    && focused_key(&mut host).as_deref() == Some(list::VIEW)
            );

            // 2) Ctrl+F filter focus and recursive hits scroll survive F5.
            press(
                &mut host,
                Key::Text("f".into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            assert!(host.run_until(PATIENCE, |h| field(h).is_some_and(|(_, f)| f)));
            let fk = focused_key(&mut host);
            assert!(fk.as_deref().is_some_and(|k| k.starts_with("filter-")));
            wheel(&mut host, -40.0, 5);
            let mid_f = offset(&host);
            assert!(mid_f >= 100.0);
            reload(&mut host, 70);
            assert!((offset(&host) - mid_f).abs() < 1.0 && focused_key(&mut host) == fk);

            for ch in "entry-".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            assert!(host.run_until(PATIENCE, |h| h.app().filter.pane.shows()
                && h.app().filter.pane.source().len() == 70));
            idle(&mut host);
            press(&mut host, Key::Down, Mods::default());
            wheel(&mut host, -40.0, 8);
            let hits = host.app().filter.pane.collection().scroll_offset();
            assert!(hits >= 250.0);
            reload(&mut host, 70);
            assert!(
                host.app().filter.pane.shows()
                    && !host.app().list.single.pane.collection().restore_pending()
                    && (host.app().filter.pane.collection().scroll_offset() - hits).abs() < 1.0
            );
        },
    );
}

type PendingReload = Option<(RequestId, Location, Rc<dyn Fn(DirectoryEvent)>)>;

#[derive(Clone)]
struct RemoteReloadSource(Rc<RefCell<PendingReload>>);

impl RemoteReloadSource {
    fn batch(&self, names: &[String]) {
        let (id, loc, emit) = self.0.borrow().as_ref().expect("pending").clone();
        let entries = names
            .iter()
            .map(|n| FileEntry {
                location: loc.child(std::ffi::OsStr::new(n)).expect("child"),
                thumbnail_path: None,
                native_name: OsString::from(n),
                display_name: n.clone(),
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
            })
            .collect();
        emit(DirectoryEvent::Batch {
            request_id: id,
            entries,
        });
    }
    fn finish(&self) {
        let (id, _, emit) = self.0.borrow().as_ref().expect("pending").clone();
        emit(DirectoryEvent::Finished {
            request_id: id,
            truncated: false,
            can_trash: Some(true),
            can_delete: Some(true),
        });
    }
}

impl FileSource for RemoteReloadSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        *self.0.borrow_mut() = Some((req.id, req.location, emit));
        LoadHandle::new(|| {})
    }
}

#[test]
fn remote_relist_preserves_scroll_across_batches_and_deleted_selection() {
    let source = RemoteReloadSource(Rc::new(RefCell::new(None)));
    let driver = source.clone();
    hosted_in_with_source(
        (
            MODULE,
            "refresh::remote_relist_preserves_scroll_across_batches_and_deleted_selection",
        ),
        "list",
        move || Rc::new(source),
        move |mut host| {
            let wait_listed = |h: &mut Offscreen, len: usize| {
                assert!(h.run_until(PATIENCE, |h| h.app().list.single.pane.load()
                    == Some(&Load::Listed)
                    && h.app().list.source().len() == len));
                idle(h);
            };
            host.app().open(Location::uri("sftp://server/tall"));
            assert!(host.run_until(PATIENCE, |_| driver.0.borrow().is_some()));
            let all: Vec<String> = (1..=70).map(|i| format!("entry-{i:02}.txt")).collect();
            driver.batch(&all);
            driver.finish();
            wait_listed(&mut host, 70);

            // 1) Multi-batch remote relist preserves scroll offset and selection.
            host.app().browser().select(0, 0);
            idle(&mut host);
            host.runtime()
                .update(|_, tx| tx.scroll_to_instant(viewport_path(list::VIEW), 0.0, 200.0));
            idle(&mut host);
            let before = offset(&host);
            *driver.0.borrow_mut() = None;
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |_| driver.0.borrow().is_some()));
            driver.batch(&all[..35]);
            assert!(host.run_until(PATIENCE, |h| h.app().list.source().len() == 35));
            driver.batch(&all[35..]);
            driver.finish();
            wait_listed(&mut host, 70);
            assert!(
                (offset(&host) - before).abs() < 1.0
                    && browser_holds(&host)
                        == (vec!["entry-01.txt".into()], Some("entry-01.txt".into()))
            );

            // 2) Selected item removed before F5 keeps scroll and settles cursor on neighbour.
            host.app().browser().select(0, 39);
            idle(&mut host);
            host.runtime()
                .update(|_, tx| tx.scroll_to_instant(viewport_path(list::VIEW), 0.0, 300.0));
            idle(&mut host);
            let before_del = offset(&host);
            *driver.0.borrow_mut() = None;
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |_| driver.0.borrow().is_some()));
            let without_40: Vec<String> = all
                .iter()
                .filter(|n| n.as_str() != "entry-40.txt")
                .cloned()
                .collect();
            driver.batch(&without_40);
            driver.finish();
            wait_listed(&mut host, 69);
            assert!(
                (offset(&host) - before_del).abs() < 1.0
                    && browser_holds(&host) == (Vec::new(), Some("entry-41.txt".into()))
            );
        },
    );
}
