// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Runtime, col};

use super::*;

#[test]
#[expect(
    clippy::single_range_in_vec_init,
    reason = "comparing single-range slice expectations"
)]
fn matched_ranges_fuzzy_ranking_and_plain_a11y() {
    assert_eq!(
        normalize_ranges("documents", [5..7, 0..2, 1..3, 3..4, 8..20, 4..4, 30..40]),
        [0..4, 5..7, 8..9]
    );
    assert_eq!(normalize_ranges("Café", Some(4..5)), [3..5]);
    assert_eq!(normalize_ranges("Café", Some(3..4)), [3..5]);
    assert!(normalize_ranges("", Some(0..3)).is_empty());

    assert_eq!(
        char_ranges("日本語のファイル", [0, 1, 4, 99]),
        [0..6, 12..15]
    );
    assert_eq!(char_ranges("abc", [2, 0]), [0..1, 2..3]);

    assert_eq!(fuzzy("DOC", "Documents").unwrap().ranges, [0..3]);
    assert_eq!(
        fuzzy("stc", "strata-components").unwrap().ranges,
        [0..2, 7..8]
    );
    assert_eq!(fuzzy("dé", "Café déjà vu").unwrap().ranges, [6..9]);
    assert_eq!(
        (fuzzy("xyz", "Documents"), fuzzy("docs", "doc")),
        (None, None)
    );
    let all = fuzzy("  ", "anything").unwrap();
    assert_eq!((all.score, all.ranges.len()), (0, 0));

    let score = |text| fuzzy("doc", text).unwrap().score;
    assert!(score("Documents") > score("dark-orange-cat"));
    assert!(score("dark-orange-cat") > score("addendum-of-c"));
    assert!(score("doc") > score("documents"));

    fn view(_: &(), _: &mut Cx<()>) -> El {
        col().child(
            MatchedText::new("Café déjà vu", Some(6..9))
                .key("label")
                .build(&Kit::neutral(false)),
        )
    }
    let mut rt = Runtime::new((), view, (400.0, 100.0), Env::new(true, 1.0));
    rt.frame(0.0);
    let mut stack = vec![rt.accessibility_json()];
    let mut node = None;
    while let Some(n) = stack.pop() {
        if let Some(ch) = n.get("children").and_then(|c| c.as_array()) {
            stack.extend(ch.iter().cloned());
        }
        if n["key"] == "label" {
            node = Some(n);
        }
    }
    let node = node.expect("label node");
    assert!(
        node["role"] == "label" && node["name"] == "Café déjà vu" && node.get("children").is_none()
    );
}

#[test]
#[expect(
    clippy::single_range_in_vec_init,
    reason = "comparing single-range slice expectations"
)]
fn search_folding_pairs_dotted_and_dotless_i() {
    for (text, folded) in [
        ("İlk bölmede", "ilk bölmede"),
        ("KAPALI", "kapali"),
        ("kapalı", "kapali"),
        ("Größe", "größe"),
    ] {
        assert_eq!(search_fold(text), folded, "{text:?}");
    }
    assert_eq!(fuzzy("ilk", "İlk bölmede").unwrap().ranges, [0..4]);
    assert_eq!(fuzzy("ILIK", "ılık").unwrap().ranges, [0..6]);
    assert_eq!(fuzzy("sıra", "SIRALAMA ÖLÇÜTÜ").unwrap().ranges, [0..4]);
}
