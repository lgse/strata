// SPDX-License-Identifier: MIT

use strata_kit::fonts::FAMILY;

use super::*;

/// The characters each test family maps; a family missing here is not installed.
fn mapped_chars(family: &str) -> Option<&'static str> {
    match family {
        "Logo" => Some("omarchy\u{e900}"),
        "Capitals" => Some("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"),
        "Thai" => Some("\u{e01}\u{e02}\u{e04}0123456789"),
        "Emoji" => Some("\u{1f600}\u{1f601}"),
        FAMILY => Some("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"),
        _ => None,
    }
}

fn coverage(family: &str) -> Option<usize> {
    let mapped = mapped_chars(family)?;
    Some(LETTERS.iter().filter(|&&c| mapped.contains(c)).count())
}

#[test]
fn picker_leaves_out_families_that_draw_only_some_letters() {
    let offered = choices(
        ["Logo", "Thai", "Not Installed", "Capitals", FAMILY, "Emoji"].map(str::to_owned),
        coverage,
    );

    assert_eq!(offered, ["Emoji", FAMILY, "Not Installed", "Thai"]);
}
