// SPDX-License-Identifier: MIT

use super::buttons_visible_for_desktop;

#[test]
fn window_buttons_follow_desktop_names() {
    for (desktop, visible) in [
        ("ubuntu:GNOME", true),
        ("Hyprland", false),
        ("Sway", false),
        ("KDE: Sway ", false),
        ("hYpRlAnD", false),
        ("", true),
        ("not-Hyprland", true),
    ] {
        assert_eq!(buttons_visible_for_desktop(desktop), visible, "{desktop:?}");
    }
}
