// SPDX-License-Identifier: MIT

use super::{ROLES, at_spi, at_spi_toggled};

#[test]
fn toggled_buttons_groups_unknown_roles_and_uniqueness() {
    for (rune, toggled, exp) in [
        ("button", true, "toggle button"),
        ("button", false, "button"),
        ("default-button", true, "toggle button"),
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
