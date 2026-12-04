// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

use super::*;
use crate::services::{SearchEvent, SearchLimits, index_filter};

fn await_paths(events: &Receiver<SearchEvent>, expected: &[PathBuf]) {
    let want: BTreeSet<_> = expected.iter().cloned().collect();
    let dl = Instant::now() + Duration::from_secs(5);
    let mut last = None;
    while Instant::now() < dl {
        if let Ok(SearchEvent::Results {
            items, indexing, ..
        }) = events.recv_timeout(Duration::from_millis(100))
        {
            let paths: BTreeSet<_> = items.into_iter().map(|i| i.path).collect();
            if !indexing && paths == want {
                return;
            }
            last = Some(paths);
        }
    }
    panic!("expected {want:?}, last {last:?}");
}

#[test]
fn watched_changes_and_external_renames_refresh_or_rebase_filter_indexes() {
    for case in ["upsert", "remove", "rescan", "rescan_op"] {
        let fix = tempfile::tempdir().expect("ok");
        let (dir, needle) = (fix.path().to_path_buf(), fix.path().join("needle.txt"));
        let removes = case == "remove";
        if removes {
            std::fs::write(&needle, "body").expect("ok");
        }
        let notify = Rc::new(RefCell::new(None::<WatchCallback>));
        let browser = Browser::new(Rc::new(WatchingFileSource {
            notify: notify.clone(),
        }));
        let events = observe_events(&browser);
        browser.navigate(Location::local(&dir));
        let (handle, results) = index_filter(dir, false, false, SearchLimits::default());
        handle.query("needle");
        await_paths(
            &results,
            if removes {
                std::slice::from_ref(&needle)
            } else {
                &[]
            },
        );
        events.borrow_mut().clear();
        let cb = notify.borrow().clone().expect("ok");
        match case {
            "upsert" => {
                std::fs::write(&needle, "body").expect("ok");
                cb(DirectoryChange::Upsert(fixture_entry(
                    needle.to_str().expect("ok"),
                )));
            }
            "remove" => {
                std::fs::remove_file(&needle).expect("ok");
                cb(DirectoryChange::Remove(Location::local(&needle)));
            }
            "rescan" => {
                std::fs::write(&needle, "body").expect("ok");
                cb(DirectoryChange::Rescan);
                assert!(has_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 }));
            }
            _ => {
                std::fs::write(&needle, "body").expect("ok");
                browser.refresh_operation_columns(&[0]);
            }
        }
        await_paths(
            &results,
            if removes {
                &[]
            } else {
                std::slice::from_ref(&needle)
            },
        );
        drop(handle);
    }

    for via_parent in [true, false] {
        let fix = tempfile::tempdir().expect("ok");
        let (dir, old, new) = (
            fix.path().to_path_buf(),
            fix.path().join("old"),
            fix.path().join("new"),
        );
        std::fs::create_dir(&old).expect("ok");
        std::fs::write(old.join("needle.txt"), "body").expect("ok");
        let (old_loc, new_loc) = (Location::local(&old), Location::local(&new));
        let source = Rc::new(DepartingSource::default());
        source.identities.identify(&old_loc);
        let browser = Browser::new(source.clone());
        browser.navigate(Location::local(if via_parent { &dir } else { &old }));
        let (handle, results) = index_filter(old.clone(), false, true, SearchLimits::default());
        handle.query("needle");
        await_paths(&results, &[old.join("needle.txt")]);
        std::fs::rename(&old, &new).expect("ok");
        source.rename(&old_loc, &new_loc);
        if via_parent {
            let mv = DirectoryChange::Move {
                from: old_loc,
                entry: directory_entry(new.to_str().expect("ok")),
            };
            source.directory_monitor(&Location::local(&dir))(mv);
        } else {
            source.directory_monitor(&old_loc)(DirectoryChange::Remove(old_loc));
        }
        await_paths(&results, &[new.join("needle.txt")]);
        drop(handle);
    }
}
