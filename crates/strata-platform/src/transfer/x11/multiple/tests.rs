// SPDX-License-Identifier: MIT

use x11rb::NONE;

use super::{answered_pairs, distinct, parse_pairs};

#[test]
fn multiple_pair_parsing_dedup_and_refusal() {
    assert_eq!(parse_pairs(&[1, 2, 3, 4]), Some(vec![(1, 2), (3, 4)]));
    assert_eq!(parse_pairs(&[]), Some(vec![]));
    assert_eq!(parse_pairs(&[1, 2, 3]), None);
    assert_eq!(
        answered_pairs(&[(10, 20), (11, 21), (12, 22)], &[false, true, false]),
        [10, 20, 11, NONE, 12, 22]
    );
    assert_eq!(
        distinct(&[(7, 1), (8, 2), (7, 3), (7, 4), (9, 5)]),
        [7, 8, 9]
    );
}
