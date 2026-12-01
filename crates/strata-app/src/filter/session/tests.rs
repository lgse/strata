// SPDX-License-Identifier: MIT

use std::sync::mpsc;

use strata_fs::services::{SearchCoverage, SearchEvent};

use super::drain;

fn results(query: &str, candidates: usize) -> SearchEvent {
    SearchEvent::Results {
        query: query.to_owned(),
        items: Vec::new(),
        indexing: false,
        coverage: SearchCoverage::default(),
        has_more: false,
        candidates,
    }
}

#[test]
fn drain_keeps_latest_matching_caps_eight_handles_disconnect_and_empty_query() {
    let (tx, rx) = mpsc::channel();
    for (q, c) in [("note", 1), ("old", 2), ("note", 3), ("", 4)] {
        tx.send(results(q, c)).unwrap();
    }
    let (latest, disc) = drain(&rx, "note", false);
    assert_eq!((latest.map(|b| b.candidates), disc), (Some(3), false));

    let (tx, rx) = mpsc::channel();
    for c in 1..=10 {
        tx.send(results("note", c)).unwrap();
    }
    assert_eq!(drain(&rx, "note", false).0.map(|b| b.candidates), Some(8));
    assert_eq!(drain(&rx, "note", false).0.map(|b| b.candidates), Some(10));

    let (tx, rx) = mpsc::channel();
    tx.send(results("note", 1)).unwrap();
    drop(tx);
    let (latest, disc) = drain(&rx, "note", false);
    assert!(latest.is_some() && disc);

    for (lists_empty, want) in [(false, None), (true, Some(1))] {
        let (tx, rx) = mpsc::channel();
        tx.send(results("", 1)).unwrap();
        assert_eq!(drain(&rx, "", lists_empty).0.map(|b| b.candidates), want);
    }
}
