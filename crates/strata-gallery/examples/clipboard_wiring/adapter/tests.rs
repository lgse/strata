// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use super::{After, Board, Mark};

fn p(name: &str) -> PathBuf {
    PathBuf::from("/root").join(name)
}

#[test]
fn board_tracks_marks_foreign_takeover_late_reads_and_partial_cut() {
    let mut b = Board::<u32>::default();
    b.copied(1, vec![p("a"), p("b")], false);
    assert_eq!(
        (b.mark(&p("a")), b.mark(&p("c")), b.badge()),
        (Mark::Copied, Mark::None, true)
    );
    b.copied(2, vec![p("b")], true);
    b.lost(1);
    assert_eq!(
        (b.mark(&p("a")), b.mark(&p("b")), b.held()),
        (Mark::None, Mark::Cut, Some(2))
    );
    assert!(b.is_our_cut(&[p("b")]) && !b.is_our_cut(&[]));
    b.copied(3, vec![p("a"), p("b")], true);
    assert_eq!(b.moved(&[p("a")]), After::Recut(3, vec![p("b")]));
    assert_eq!(b.moved(&[p("b")]), After::Clear(3));
    assert_eq!(
        (b.mark(&p("b")), b.badge(), b.held()),
        (Mark::None, false, None)
    );

    let read = b.offered(true).expect("ok");
    b.files_read(read, true);
    assert!(b.badge());
    let late = b.offered(true).expect("ok");
    b.offered(false);
    b.files_read(late, true);
    assert!(!b.badge());
    b.copied(4, vec![p("a")], false);
    assert_eq!(b.release(), Some(4));
    assert_eq!(
        (b.mark(&p("a")), b.badge(), b.release()),
        (Mark::None, false, None)
    );
}
