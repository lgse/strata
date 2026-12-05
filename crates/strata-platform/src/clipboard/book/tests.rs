// SPDX-License-Identifier: MIT

use super::Book;
use crate::clipboard::api::{Change, CopyId, CopyState, Lost, Offered, Selection};

const C: Selection = Selection::Clipboard;
const P: Selection = Selection::Primary;

fn m(types: &[&str]) -> Vec<String> {
    types.iter().map(|t| (*t).to_owned()).collect()
}

fn hold(s: Selection, id: u64) -> Change {
    Change::Holding {
        selection: s,
        copy: CopyId(id),
    }
}

fn lost(s: Selection, id: u64, why: Lost) -> Change {
    Change::Lost {
        selection: s,
        copy: CopyId(id),
        why,
    }
}

fn off(s: Selection, ts: &[&str]) -> Change {
    Change::Offered {
        selection: s,
        mimes: m(ts),
    }
}

#[test]
fn book_copy_echo_cancellation_serving_isolation_and_pruning() {
    let mut b = Book::default();
    b.copied(C, CopyId(1), m(&["a", "b"]));
    assert_eq!(b.state(CopyId(1)), Some(CopyState::Pending));
    assert_eq!(
        b.selection(C, Some(m(&["b", "a"])), &|_| true),
        [hold(C, 1)]
    );
    assert_eq!(b.state(CopyId(1)), Some(CopyState::Holding));
    let want = Offered {
        mimes: m(&["b", "a"]),
        ours: Some(CopyId(1)),
    };
    assert_eq!(b.offered(C), Some(&want));

    assert_eq!(b.cancelled(CopyId(1), false), [lost(C, 1, Lost::Taken)]);
    assert_eq!(b.offered(C).and_then(|o| o.ours), None);
    assert_eq!(
        b.selection(C, Some(m(&["a"])), &|_| false),
        [off(C, &["a"])]
    );
    b.copied(C, CopyId(2), m(&["x"]));
    assert_eq!(
        b.selection(C, Some(m(&["x"])), &|_| false),
        [off(C, &["x"])]
    );
    assert_eq!(b.state(CopyId(2)), Some(CopyState::Pending));

    let mut b = Book::default();
    b.copied(C, CopyId(1), m(&["a"]));
    b.copied(C, CopyId(2), m(&["a", "b"]));
    assert_eq!(b.selection(C, Some(m(&["a"])), &|_| true), [hold(C, 1)]);
    assert_eq!(b.cancelled(CopyId(1), false), [lost(C, 1, Lost::Replaced)]);
    assert_eq!(
        b.selection(C, Some(m(&["a", "b"])), &|_| true),
        [hold(C, 2)]
    );

    for (dropped, why) in [(true, Lost::Refused), (false, Lost::Taken)] {
        let mut b = Book::default();
        b.copied(C, CopyId(1), m(&["a"]));
        assert_eq!(b.cancelled(CopyId(1), dropped), [lost(C, 1, why)]);
    }

    let mut b = Book::default();
    b.copied(C, CopyId(1), m(&["a"]));
    b.selection(C, Some(m(&["a"])), &|_| true);
    assert!(b.clearing(CopyId(1), true));
    assert_eq!(b.cancelled(CopyId(1), false), [lost(C, 1, Lost::Cleared)]);
    assert!(b.cancelled(CopyId(1), false).is_empty() && !b.clearing(CopyId(1), true));
    b.selection(C, Some(m(&["a"])), &|_| false);
    assert_eq!(
        b.selection(C, None, &|_| true),
        [Change::Emptied { selection: C }]
    );
    assert!(b.selection(C, None, &|_| true).is_empty());

    let mut b = Book::default();
    b.copied(C, CopyId(1), m(&["a"]));
    assert_eq!(b.serving(C), Some(CopyId(1)));
    b.selection(C, Some(m(&["theirs"])), &|_| false);
    assert_eq!(b.serving(C), None);
    b.copied(C, CopyId(2), m(&["b"]));
    b.selection(C, Some(m(&["b"])), &|_| true);
    assert_eq!(b.serving(C), Some(CopyId(2)));

    let mut b = Book::default();
    b.copied(P, CopyId(1), m(&["a"]));
    assert_eq!(b.selection(C, Some(m(&["a"])), &|_| true), [off(C, &["a"])]);
    assert_eq!(b.selection(P, Some(m(&["a"])), &|_| true), [hold(P, 1)]);
    b.copied(C, CopyId(2), m(&["b"]));
    let e = |selection| Change::Emptied { selection };
    assert_eq!(
        b.failed(),
        [
            lost(P, 1, Lost::Failed),
            lost(C, 2, Lost::Failed),
            e(C),
            e(P)
        ]
    );
    assert!(b.live(C).is_empty());
    for i in 1..=300 {
        b.copied(C, CopyId(i), m(&["a"]));
        b.cancelled(CopyId(i), false);
    }
    assert_eq!(b.state(CopyId(1)), None);
    assert_eq!(b.state(CopyId(300)), Some(CopyState::Lost(Lost::Taken)));
}
