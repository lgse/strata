// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn local_conversion_preserves_native_path_bytes() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};
    let path = Path::new(OsStr::from_bytes(b"/fixture/non-utf8-\xff"));
    let location = Location::local(path);
    let file = gio_file_for_location(&location);
    assert_eq!(file.path().as_deref(), Some(path));
    assert_eq!(location_for_file(&file), Some(location));
}

#[test]
fn remote_conversion_preserves_gio_identity() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    for (file, name) in [
        (gio::File::for_uri("smb://host/share"), Some(&b"share"[..])),
        (
            gio::File::for_uri("sftp://host/path%20with%20spaces"),
            Some(&b"path with spaces"[..]),
        ),
        (gio::File::for_uri("trash:///"), None),
        (
            gio::File::for_uri("trash:///").child(OsStr::from_bytes(b"caf\xe9.txt")),
            Some(&b"caf\xe9.txt"[..]),
        ),
        (
            gio::File::for_uri("sftp://host/share").child(OsStr::from_bytes(b"\xff name")),
            Some(&b"\xff name"[..]),
        ),
        (gio::File::for_uri("sftp://host/share/a%2Fb"), None),
        (
            gio::File::for_uri("smb://host/caf%C3%A9"),
            Some("café".as_bytes()),
        ),
    ] {
        let uri = file.uri();
        let round_trip = location_for_file(&file).unwrap_or_else(|| panic!("{uri} has a location"));
        assert!(gio_file_for_location(&round_trip).equal(&file), "{uri}");
        assert_eq!(round_trip, Location::uri(uri.as_str()), "{uri}");
        if let Some(name) = name {
            assert_eq!(
                round_trip.file_name().as_deref().map(OsStrExt::as_bytes),
                Some(name),
                "{uri}"
            );
        }
    }
}

#[test]
fn native_files_are_located_by_their_real_path() {
    let file = gio::File::for_path("/tmp");
    assert_eq!(location_for_file(&file), Some(Location::local("/tmp")));
}

#[test]
fn gvfs_backed_files_use_their_uri_even_when_a_fuse_path_exists() {
    let file = gio::File::for_uri("smb://host/share");
    assert!(!file.is_native(), "smb:// should never be reported native");
    assert_eq!(location_for_file(&file), Some(Location::uri(file.uri())));
}

#[test]
fn bracketed_usb_gvfs_mounts_round_trip_without_being_dropped() {
    for uri in [
        "gphoto2://[usb:001,004]/",
        "gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG",
        "gphoto2://%5Busb:001,004%5D/",
        "gphoto2://%5Busb%3A001%2C004%5D/",
        "mtp://[usb:002,005]/",
        "mtp://[usb:002,005]/Internal%20storage/",
        "mtp://%5Busb:002,005%5D/Internal%20storage/",
    ] {
        let file = gio::File::for_uri(uri);
        let location =
            location_for_file(&file).unwrap_or_else(|| panic!("{uri} should not be dropped"));
        assert_eq!(location, Location::uri(file.uri().as_str()), "{uri}");
        assert!(gio_file_for_location(&location).equal(&file), "{uri}");
    }
}

#[test]
fn gio_files_with_embedded_credentials_are_sanitized() {
    let location = location_for_file(&gio::File::for_uri("smb://user:secret@host/share"))
        .expect("credential URI should produce a sanitized location");
    assert_eq!(
        location
            .uri_value()
            .expect("remote location should have a URI")
            .trim_end_matches('/'),
        "smb://user@host/share"
    );

    let domain_secret = location_for_file(&gio::File::for_uri(
        "smb://DOMAIN;alice:secret@corp.local/share",
    ))
    .expect("SMB domain credential URI should produce a sanitized location");
    assert_eq!(
        domain_secret
            .uri_value()
            .expect("remote location should have a URI")
            .trim_end_matches('/'),
        "smb://DOMAIN;alice@corp.local/share"
    );
}

#[test]
fn smb_domain_user_mounts_stay_distinct_through_location_for_file() {
    let alice_file = gio::File::for_uri("smb://DOMAIN;alice@corp.local/share");
    let bob_file = gio::File::for_uri("smb://DOMAIN;bob@corp.local/share");
    let alice = location_for_file(&alice_file).expect("alice mount location");
    let bob = location_for_file(&bob_file).expect("bob mount location");

    assert_eq!(
        alice.uri_value().expect("alice URI").trim_end_matches('/'),
        "smb://DOMAIN;alice@corp.local/share"
    );
    assert_eq!(
        bob.uri_value().expect("bob URI").trim_end_matches('/'),
        "smb://DOMAIN;bob@corp.local/share"
    );
    assert_ne!(alice, bob);
    assert!(gio_file_for_location(&alice).equal(&alice_file));
    assert!(gio_file_for_location(&bob).equal(&bob_file));
}

#[test]
fn reveal_target_for_file_spells_the_child_like_the_listing() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};
    let native = Path::new(OsStr::from_bytes(b"/tmp/x/bad\xe8.txt"));
    assert_eq!(
        reveal_target_for_file(&gio::File::for_path(native)),
        Some((Location::local("/tmp/x"), Location::local(native)))
    );

    let listed = gio::File::for_uri("sftp://host/a%20b").child("c.txt");
    assert_eq!(
        reveal_target_for_file(&gio::File::for_uri("sftp://host/a%20b/c.txt")),
        Some((
            Location::uri("sftp://host/a%20b"),
            Location::uri(listed.uri())
        ))
    );

    assert_eq!(
        reveal_target_for_file(&gio::File::for_uri(
            "gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG"
        )),
        Some((
            Location::uri("gphoto2://[usb:001,004]/DCIM/100CANON"),
            Location::uri("gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG"),
        ))
    );
    assert_eq!(
        reveal_target_for_file(&gio::File::for_uri(
            "mtp://[usb:002,005]/Internal%20storage/photo%201.jpg"
        )),
        Some((
            Location::uri("mtp://[usb:002,005]/Internal%20storage"),
            Location::uri("mtp://[usb:002,005]/Internal%20storage/photo%201.jpg"),
        ))
    );
    assert_eq!(
        reveal_target_for_file(&gio::File::for_uri(
            "mtp://[usb:002,005]/Internal%20storage"
        )),
        Some((
            Location::uri("mtp://[usb:002,005]"),
            Location::uri("mtp://[usb:002,005]/Internal%20storage"),
        ))
    );
    assert_eq!(
        reveal_target_for_file(&gio::File::for_uri("gphoto2://[usb:001,004]/")),
        None
    );
}

#[test]
fn content_type_falls_back_to_the_fast_type_gvfs_smb_reports_for_uncertain_names() {
    for (content_type, fast_content_type, expected) in [
        (
            Some("text/x-markdown"),
            Some("text/markdown"),
            Some("text/x-markdown"),
        ),
        (None, Some("text/markdown"), Some("text/markdown")),
        (None, None, None),
    ] {
        let info = gio::FileInfo::new();
        if let Some(content_type) = content_type {
            info.set_content_type(content_type);
        }
        if let Some(fast_content_type) = fast_content_type {
            info.set_attribute_string(
                gio::FILE_ATTRIBUTE_STANDARD_FAST_CONTENT_TYPE,
                fast_content_type,
            );
        }
        assert_eq!(content_type_of(&info).as_deref(), expected);
    }
}
