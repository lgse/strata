// SPDX-License-Identifier: MIT

use std::ffi::OsStr;

use super::super::Location;

#[test]
fn bracketed_device_root_slash_parity_and_placeholder_segment() {
    let sub = "mtp://[usb:001,002]/Internal%20Storage";
    let root_slash = "mtp://[usb:001,002]/";
    let root_bare = "mtp://[usb:001,002]";
    for (child, parent, expected) in [
        (sub, root_slash, true),
        (sub, root_bare, true),
        (root_slash, root_bare, true),
        (root_bare, root_slash, true),
        (sub, "mtp://[usb:001,003]/", false),
        (root_slash, sub, false),
    ] {
        assert_eq!(
            Location::uri(child).is_within(&Location::uri(parent)),
            expected,
            "{child} in {parent}"
        );
    }

    let literal = Location::uri("mtp://[usb:001,002]/strata-bracketed-device/a.txt");
    let parent = literal.parent().expect("parent");
    assert_eq!(
        (
            literal.display_path(),
            parent.clone(),
            parent.child(OsStr::new("a.txt")),
        ),
        (
            "mtp://[usb:001,002]/strata-bracketed-device/a.txt".into(),
            Location::uri("mtp://[usb:001,002]/strata-bracketed-device"),
            Some(literal),
        )
    );
}

#[test]
fn bracketed_device_schemes_display_and_join_children_with_their_own_host() {
    for (uri, exp_display, exp_child) in [
        (
            "MTP://[usb:001,002]/",
            "mtp://[usb:001,002]/",
            "mtp://[usb:001,002]/DCIM",
        ),
        (
            "afc://[usb:001,004]/",
            "afc://[usb:001,004]/",
            "afc://[usb:001,004]/DCIM",
        ),
        (
            "obex://[00:0F:DE:72:22:D5]/",
            "obex://[00:0F:DE:72:22:D5]/",
            "obex://[00:0F:DE:72:22:D5]/DCIM",
        ),
    ] {
        let root = Location::uri(uri);
        assert_eq!(
            (
                root.display_path(),
                root.diagnostic_path(),
                root.child(OsStr::new("DCIM")),
            ),
            (
                exp_display.into(),
                exp_display.into(),
                Some(Location::uri(exp_child)),
            ),
            "{uri}"
        );
    }
}
