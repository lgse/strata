// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn updates_coalesce_per_scope_and_keep_post_snapshot_events_ordered() {
    let ev = |paths: Option<Vec<String>>, rev| Reply {
        version: 1,
        event: Some("invalidate".into()),
        paths,
        revision: Some(rev),
        ..Reply::default()
    };
    let snap = |id, rev| Reply {
        version: 1,
        id: Some(id),
        revision: Some(rev),
        decorations: Some(vec![]),
        ..Reply::default()
    };

    let updates = Updates::default();
    for (p, r) in [("/account-a", 1), ("/account-b", 50), ("/account-b", 100)] {
        updates.publish(ev(Some(vec![p.into()]), r));
    }
    updates.publish(snap(9, 1));
    let (batch, closed) = updates.drain();
    assert!(!closed);
    let events: Vec<_> = batch
        .iter()
        .filter_map(|u| match u {
            Update::Reply(r) if r.event.is_some() => Some((r.paths.clone(), r.revision)),
            _ => None,
        })
        .collect();
    assert_eq!(
        events,
        [
            (Some(vec!["/account-a".into()]), Some(1)),
            (Some(vec!["/account-b".into()]), Some(100))
        ]
    );
    assert!(matches!(batch.last(), Some(Update::Reply(r)) if r.id == Some(9)));

    for rev in 1..=32 {
        updates.publish(ev(None, rev));
        updates.publish(snap(rev, rev));
    }
    assert!(!updates.has_room());
    for rev in 33..=100 {
        updates.publish(ev(None, rev));
    }
    let (batch, _) = updates.drain();
    let (mut before, mut snapshots) = (None, 0);
    for u in batch {
        let Update::Reply(r) = u else {
            panic!("offline")
        };
        if r.event.is_some() {
            before = r.revision;
        } else {
            assert_eq!(r.revision, before);
            snapshots += 1;
        }
    }
    assert_eq!(
        (snapshots, before, updates.has_room()),
        (32, Some(100), true)
    );
}
