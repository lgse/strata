// SPDX-License-Identifier: MIT

use std::ops::Range;

use strata_kit::look::Look;

use super::NameMatches;

type Pair = (usize, usize);

fn ranges(matches: NameMatches) -> Vec<Pair> {
    matches.ranges().map(|r| (r.start, r.end)).collect()
}

fn of(pairs: &[Pair]) -> impl Iterator<Item = Range<usize>> + '_ {
    pairs.iter().map(|&(s, e)| s..e)
}

#[test]
fn new_and_spans_respect_reach_merging_and_accent() {
    assert!(NameMatches::new(of(&[(3, 3)])).is_empty());
    let many = NameMatches::new((0..40).map(|at| at * 2..at * 2 + 1));
    assert_eq!(
        ranges(many),
        (0..40).map(|at| (at * 2, at * 2 + 1)).collect::<Vec<_>>()
    );
    assert_eq!(
        ranges(NameMatches::new(of(&[(0, 2), (2, 4), (6, 7)]))),
        [(0, 4), (6, 7)]
    );
    let r = NameMatches::REACH;
    assert_eq!(
        ranges(NameMatches::new(of(&[(r - 1, r + 3), (r + 5, r + 9)]))),
        [(r - 1, r)]
    );

    let look = Look::default();
    let painted: Vec<_> = NameMatches::new(of(&[(0, 2), (5, 7)]))
        .spans(&look)
        .iter()
        .map(|s| (s.start, s.end, s.bg, s.color))
        .collect();
    let (accent, base) = (Some(look.kit.c.bg_accent), Some(look.kit.c.bg_base));
    assert_eq!(painted, [(0, 2, accent, base), (5, 7, accent, base)]);
}

#[test]
fn onto_maps_cut_and_multibyte_names() {
    let (name, shown) = ("report-draft-final.txt", "report-…l.txt");
    for (matched, expected) in [
        (&[(0, 6)][..], &[(0, 6)][..]),
        (&[(7, 12)], &[]),
        (&[(19, 22)], &[(12, 15)]),
        (&[(5, 9), (17, 19)], &[(5, 7), (10, 12)]),
        (&[], &[]),
    ] {
        assert_eq!(
            ranges(NameMatches::new(of(matched)).onto(name, shown)),
            expected
        );
    }
    let whole = NameMatches::new(of(&[(2, 4)]));
    assert_eq!(whole.onto(name, name), whole);
    assert_eq!(
        ranges(
            NameMatches::new(of(&[(0, 2), (17, 20)])).onto("Ärger-über-alles.md", "Ärger…es.md")
        ),
        [(0, 2), (10, 13)]
    );
}
