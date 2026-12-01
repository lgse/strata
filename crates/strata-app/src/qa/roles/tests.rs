// SPDX-License-Identifier: MIT

use super::{ROLES, at_spi, at_spi_toggled};

#[test]
fn role_mappings_toggled_buttons_groups_and_uniqueness() {
    for (rune, exp) in [
        ("window", "frame"),
        ("list-box-option", "list item"),
        ("switch", "toggle button"),
        ("text-input", "text"),
        ("menu-item-radio", "radio menu item"),
        ("tree-grid", "tree table"),
    ] {
        assert_eq!(
            (at_spi(rune, true), at_spi(rune, false)),
            (exp, exp),
            "{rune}"
        );
    }
    for (rune, toggled, exp) in [
        ("button", true, "toggle button"),
        ("button", false, "button"),
        ("default-button", true, "toggle button"),
        ("check-box", true, "check box"),
        ("menu-item-check-box", true, "check menu item"),
    ] {
        assert_eq!(at_spi_toggled(rune, true, toggled), exp);
    }
    assert_eq!(
        (
            at_spi("group", true),
            at_spi("group", false),
            at_spi("future", true)
        ),
        ("grouping", "panel", "filler")
    );

    let mut names: Vec<_> = ROLES.iter().map(|(r, _)| *r).collect();
    names.sort_unstable();
    let len = names.len();
    names.dedup();
    assert_eq!(names.len(), len);
}
