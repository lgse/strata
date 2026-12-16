// SPDX-License-Identifier: MIT

use super::*;
use crate::services::fold_for_search;

#[test]
fn pattern_matching_handles_typos_multi_word_wildcards_and_unicode() {
    for (name, query, expected) in [
        ("strata-trash.svg", "trahs", true),
        ("strata-trash.svg", "trsh", true),
        ("strata-trash.svg", "traash", true),
        ("strata-trash.svg", "trazh", true),
        ("strata-trash.svg", "xtrashh", false),
        ("trashcan.svg", "trahs", false),
        ("strata-t-r-a-s-h.svg", "trash", false),
        ("cat.txt", "bat", false),
        ("trash.svg", "trahs*", false),
        ("RE\u{301}SUME\u{301}.txt", "résmué", true),
        ("café.svg", "cafe", true),
        ("café.svg", "caéx", false),
        ("旅行写真.jpg", "旅写真", false),
        ("旅行写真.jpg", "旅写行真", true),
        ("ducks_in_the_pool.txt", "duck txt", true),
        ("ducks_in_the_pool.txt", "duck goose", false),
        ("abc_tent.doc", "abc text", true),
        ("abc_tent.doc", "abc tex", false),
        ("IMG_001.MOV", "*.MOV", true),
        ("clip.MOV.bak", "*.MOV", false),
        ("IMG_001.jpg", "IMG*", true),
        ("my_IMG_001.jpg", "IMG*", false),
        ("a", "a*a", false),
        ("aa", "a*a", true),
        ("startart", "*start*art", true),
        ("one-two-end", "*two*one*", false),
        ("", "*", true),
        ("anything", "", true),
        ("report[1]?.txt", "*[1]?.txt", true),
        ("report1a.txt", "*[1]?.txt", false),
        ("a\\b.txt", "a\\*.txt", true),
        ("photo\nnotes.txt", "photo*.txt", true),
        ("RE\u{301}SUME\u{301}.TXT", "rés*.txt", true),
        ("旅行写真.jpg", "旅*写真.*", true),
        ("旅行写真.jpg", "旅*文書.*", false),
        ("İzmir.txt", "izmir*", true),
        ("izmir.txt", "İZMİR*", true),
        ("ILIK.txt", "ılık*", true),
        ("kapalı.txt", "kapali*", true),
    ] {
        assert_eq!(
            filter_name_matches(&fold_for_search(name), &fold_for_search(query)),
            expected,
            "{name:?} vs {query:?}"
        );
    }
}
