// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn search_folding_pairs_dotted_and_dotless_i() {
    for (text, folded) in [
        ("İlk bölmede", "ilk bölmede"),
        ("KAPALI", "kapali"),
        ("kapalı", "kapali"),
        ("Größe", "größe"),
    ] {
        assert_eq!(search_fold(text), folded, "{text:?}");
    }
}
