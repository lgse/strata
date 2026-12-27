// SPDX-License-Identifier: MIT

use std::sync::Arc;

use super::*;
use crate::services::file_activity::{self, OperationScope};

struct Fixture {
    browser: Rc<Browser>,
    events: Rc<RefCell<Vec<BrowserEvent>>>,
    source: Rc<ScriptedSource>,
}

impl Fixture {
    fn new(initial: MetadataValue<u64>) -> Self {
        let mut src = ScriptedSource::scripted(vec!["doc.txt"], Vec::new());
        src.dirs = vec!["dest", "src", "other"];
        src.watched = true;
        let (browser, events, source) = scripted_browser(src);
        browser.navigate(loc("/fixture"));
        for e in &mut browser.state.borrow_mut().columns[0].entries {
            if e.is_directory() {
                Arc::make_mut(e).child_count = initial.clone();
            }
        }
        events.borrow_mut().clear();
        Self {
            browser,
            events,
            source,
        }
    }

    fn pos(&self, name: &str) -> usize {
        self.browser.state.borrow().columns[0]
            .entries
            .iter()
            .position(|e| e.display_name == name)
            .expect("ok")
    }

    fn count(&self, name: &str) -> MetadataValue<u64> {
        self.browser
            .entry_at(0, self.pos(name))
            .expect("ok")
            .child_count
    }

    fn req(&self, name: &str) {
        self.browser.request_visible_metadata_fill(
            0,
            self.pos(name),
            self.source.entry_location(name),
            true,
        );
    }

    fn dispatch(&self) {
        pump_until(|| self.browser.metadata_idle.borrow().is_none());
    }

    fn answer(&self, call: usize, rows: &[(&str, u64)], done: bool) {
        let (id, emit) = {
            let c = &self.source.fill_calls.borrow()[call];
            (c.id, c.emit.clone())
        };
        let updates = rows
            .iter()
            .map(|(n, c)| MetadataUpdate {
                child_count: MetadataValue::Known(*c),
                ..meta_update(self.source.entry_location(n))
            })
            .collect();
        emit(DirectoryEvent::MetadataFilled {
            request_id: id,
            updates,
        });
        if done {
            emit(DirectoryEvent::MetadataFinished {
                request_id: id,
                outcome: MetadataOutcome::Complete,
            });
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.browser.clear_observer();
        self.browser.cancel_deferred_work();
    }
}

#[test]
fn operation_invalidation_stale_fill_rejection_tree_scope_and_post_op_listings() {
    let _guard = lock_async();

    // 1. Cross-browser invalidation without reload/focus change, preserving untouched counts.
    let (a, b) = (
        Fixture::new(MetadataValue::Known(26)),
        Fixture::new(MetadataValue::Unknown),
    );
    a.browser.select(0, a.pos("dest"));
    a.events.borrow_mut().clear();
    drop(file_activity::begin(OperationScope {
        roots: vec!["/fixture/src/doc.txt".into()],
        folders: vec![
            "/fixture/src".into(),
            "/fixture/dest".into(),
            "/fixture/dest".into(),
            "/elsewhere".into(),
        ],
    }));
    for f in [&a, &b] {
        assert_eq!(
            (f.count("dest"), f.count("src")),
            (MetadataValue::Unknown, MetadataValue::Unknown)
        );
        assert!(!has_ev!(
            f.events,
            BrowserEvent::ColumnReloaded { .. }
                | BrowserEvent::EntriesReplaced { .. }
                | BrowserEvent::FocusChanged { .. }
        ));
        f.req("dest");
        f.req("src");
        f.dispatch();
        f.answer(0, &[("dest", 27), ("src", 25)], true);
        assert_eq!(
            (f.count("dest"), f.count("src")),
            (MetadataValue::Known(27), MetadataValue::Known(25))
        );
    }
    assert_eq!(
        (a.count("other"), b.count("other")),
        (MetadataValue::Known(26), MetadataValue::Unknown)
    );

    // 2. Stale in-flight fill rejected for invalidated folder without cancelling unrelated fill.
    let f = Fixture::new(MetadataValue::Known(26));
    f.req("dest");
    f.req("other");
    f.dispatch();
    drop(file_activity::begin(OperationScope {
        roots: vec!["/fixture/dest".into()],
        folders: vec!["/fixture".into()],
    }));
    f.answer(0, &[("dest", 26), ("other", 28)], false);
    assert_eq!(
        (f.count("dest"), f.count("other")),
        (MetadataValue::Unknown, MetadataValue::Known(28))
    );
    f.req("dest");
    f.dispatch();
    assert_eq!(f.source.fill_calls.borrow().len(), 1);
    f.answer(0, &[], true);
    f.dispatch();
    assert_eq!(
        f.source.fill_calls.borrow()[1].entries,
        [loc("/fixture/dest")]
    );
    f.answer(1, &[("dest", 27)], true);
    assert_eq!(f.count("dest"), MetadataValue::Known(27));

    // 3. Recursive tree invalidation clears descendant counts while non-recursive folder scope keeps them.
    let f = Fixture::new(MetadataValue::Known(26));
    let dest = loc("/fixture/dest");
    f.browser.show_child(0, dest.clone());
    for e in &mut f.browser.state.borrow_mut().columns[1].entries {
        let e = Arc::make_mut(e);
        e.location = dest.child(&e.native_name).expect("ok");
        e.child_count = MetadataValue::Known(26);
    }
    let all_dirs = |expected| {
        f.browser.state.borrow().columns[1]
            .entries
            .iter()
            .filter(|e| e.is_directory())
            .all(|e| e.child_count == expected)
    };
    drop(file_activity::begin(OperationScope {
        roots: Vec::new(),
        folders: vec!["/fixture/dest".into()],
    }));
    assert!(all_dirs(MetadataValue::Known(26)));
    let merge = file_activity::begin(OperationScope::default());
    merge.include_trees([dest]);
    drop(merge);
    assert!(all_dirs(MetadataValue::Unknown));

    // 4. Listing finishing after an operation drops stale counts whether batched before or after.
    for before in [false, true] {
        let (browser, _, source) = scripted_browser(ScriptedSource::manual(Vec::new(), Vec::new()));
        browser.navigate(loc("/fixture"));
        let (id, emit) = source.enumerate_calls.borrow()[0].clone();
        let mut entry = source.listed_entry("dest", true);
        entry.child_count = MetadataValue::Known(26);
        let batch = batch_event(id, vec![entry]);
        if before {
            emit(batch.clone());
        }
        drop(file_activity::begin(OperationScope {
            roots: Vec::new(),
            folders: vec!["/fixture/dest".into()],
        }));
        if !before {
            emit(batch);
        }
        emit(finish_event(id));
        pump_until(|| browser.column_snapshot(0).is_some_and(|c| !c.loading));
        assert_eq!(
            browser.entry_at(0, 0).expect("ok").child_count,
            MetadataValue::Unknown
        );
    }
}
