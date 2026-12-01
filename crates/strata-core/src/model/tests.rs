// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn only_camera_mount_roots_present_as_flat_photo_libraries() {
    for uri in [
        "gphoto2://camera/",
        "gphoto2://Apple_Inc._iPhone_fixture/",
        "gphoto2://[usb:001,004]/",
        "gphoto2://%5Busb:001,004%5D/",
    ] {
        let root = Location::uri(uri);
        assert!(root.is_camera_photo_root(), "{uri}");
        assert_eq!(root.display_name(), "Photos", "{uri}");
        assert_eq!(root.uri_value(), Some(uri));
        assert_eq!(root.display_path(), uri);
        let child = root
            .child(std::ffi::OsStr::new("202409_a"))
            .expect("child folder");
        assert!(!child.is_camera_photo_root(), "{child:?}");
        assert_eq!(child.display_name(), "202409_a", "{child:?}");
        assert!(root.contains_camera_photo_location(&child), "{child:?}");
        assert!(
            root.contains_camera_photo_location(
                &child.child(std::ffi::OsStr::new("IMG.JPG")).expect("photo")
            ),
            "{uri}"
        );
        for other in [
            "gphoto2://different-device/IMG.JPG",
            "gphoto2://[usb:001,005]/IMG.JPG",
        ] {
            assert!(
                !root.contains_camera_photo_location(&Location::uri(other)),
                "{uri} should not contain {other}"
            );
        }
    }
    for uri in [
        "mtp://phone/",
        "mtp://[usb:002,005]/",
        "afc://phone/",
        "sftp://server/",
        "file:///",
        "trash:///",
    ] {
        assert!(!Location::uri(uri).is_camera_photo_root());
    }
    assert!(!Location::local("/camera").is_camera_photo_root());
}

#[test]
fn bracketed_usb_gvfs_locations_preserve_parents_breadcrumbs_and_display_paths() {
    let photo = Location::uri("gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG");
    assert!(!photo.is_camera_photo_root());
    assert_eq!(
        photo.breadcrumbs(),
        [
            "gphoto2://[usb:001,004]",
            "gphoto2://[usb:001,004]/DCIM",
            "gphoto2://[usb:001,004]/DCIM/100CANON",
            "gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG",
        ]
        .map(Location::uri)
    );
    assert_eq!(
        photo.display_path(),
        "gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG"
    );
    assert_eq!(
        Location::uri("gphoto2://[usb:001,004]/DCIM/IMG.JPG?tok=x#frag").diagnostic_path(),
        "gphoto2://[usb:001,004]/DCIM/IMG.JPG"
    );

    let storage = Location::uri("mtp://[usb:002,005]/Internal%20storage/DCIM");
    assert_eq!(
        storage.breadcrumbs(),
        [
            "mtp://[usb:002,005]",
            "mtp://[usb:002,005]/Internal%20storage",
            "mtp://[usb:002,005]/Internal%20storage/DCIM",
        ]
        .map(Location::uri)
    );
    assert_eq!(
        storage.display_path(),
        "mtp://[usb:002,005]/Internal%20storage/DCIM"
    );
    assert_eq!(
        Location::uri("mtp://[usb:002,005]/caf%C3%A9/DCIM").display_path(),
        "mtp://[usb:002,005]/café/DCIM"
    );
    assert_eq!(
        uri_display_name("mtp://[usb:002,005]/", None),
        "[usb:002,005]"
    );
    assert_eq!(
        uri_display_name("mtp://[usb:002,005]/Internal%20storage/", None),
        "Internal storage"
    );
}

#[test]
fn breadcrumbs_preserve_each_native_ancestor() {
    let location = Location::local("/home/user/project");

    assert_eq!(
        location.breadcrumbs(),
        vec![
            Location::local("/"),
            Location::local("/home"),
            Location::local("/home/user"),
            Location::local("/home/user/project"),
        ]
    );
}

#[test]
fn lexical_normalization_resolves_dot_segments_without_touching_the_filesystem() {
    for (input, expected) in [
        (
            &b"/fixture/documents/../pictures"[..],
            &b"/fixture/pictures"[..],
        ),
        (b"/tmp/./../tmp", b"/tmp"),
        (b"/..", b"/"),
        (b"/../..", b"/"),
        (b"/a/b/../../..", b"/"),
        (b"/fixture/\xff\xfe/../\xfd", b"/fixture/\xfd"),
    ] {
        let input = Path::new(OsStr::from_bytes(input));
        assert_eq!(
            lexically_normalized(input).as_os_str(),
            OsStr::from_bytes(expected),
            "{input:?}"
        );
    }
}

#[test]
fn uri_locations_remain_explicit_and_have_one_breadcrumb() {
    for (uri, name) in [("trash:///", "Trash"), ("network:///", "Network")] {
        let location = Location::uri(uri);

        assert_eq!(location.native_path(), None, "{uri}");
        assert_eq!(location.uri_value(), Some(uri));
        assert_eq!(location.display_name(), name, "{uri}");
        assert_eq!(location.display_path(), uri);
        assert_eq!(location.breadcrumbs(), vec![location.clone()], "{uri}");
        assert_eq!(location.parent(), None, "{uri}");
    }
}

#[test]
fn recent_root_is_named_and_has_no_product_parent() {
    let recent = Location::uri("recent:///");

    assert!(recent.is_recent_root());
    assert_eq!(recent.display_name(), "Recent");
    assert_eq!(recent.parent(), None);
    assert_eq!(recent.breadcrumbs(), vec![recent.clone()]);
}

#[test]
fn every_recent_root_spelling_is_treated_as_the_collection_root() {
    for uri in ["recent:///", "recent://", "RECENT:///"] {
        let location = Location::uri(uri);
        assert!(location.is_recent_root(), "{uri} should be the Recent root");
        assert!(
            location.is_recent_location(),
            "{uri} should be a Recent URI"
        );
        assert_eq!(location.display_name(), "Recent");
        assert_eq!(location.parent(), None);
    }
}

#[test]
fn a_recent_child_is_a_recent_location_but_never_the_root() {
    let child = Location::uri("recent:///entry-id");

    assert!(child.is_recent_location());
    assert!(!child.is_recent_root());
}

#[test]
fn non_recent_locations_are_not_mistaken_for_the_collection() {
    for location in [
        Location::uri("trash:///"),
        Location::uri("sftp://host/recent"),
        Location::local("/home/user/recent"),
    ] {
        assert!(!location.is_recent_location());
        assert!(!location.is_recent_root());
    }
}

#[test]
fn native_folders_reopen_through_admin_with_their_path_escaped() {
    use std::os::unix::ffi::OsStrExt;

    for (path, uri) in [
        (
            std::ffi::OsStr::new("/run/media/user/drive/backups"),
            "admin:///run/media/user/drive/backups",
        ),
        (
            std::ffi::OsStr::new("/run/media/user/Photos RAW/100%"),
            "admin:///run/media/user/Photos%20RAW/100%25",
        ),
        (
            std::ffi::OsStr::from_bytes(b"/srv/caf\xe9"),
            "admin:///srv/caf%E9",
        ),
    ] {
        let administrator = Location::local(path).as_administrator().expect(uri);
        assert_eq!(administrator.uri_value(), Some(uri));
        assert!(administrator.is_administrator());
        assert!(!Location::local(path).is_administrator());
    }
    for location in [
        Location::local("relative/backups"),
        Location::uri("sftp://host/backups"),
        Location::uri("admin:///backups"),
    ] {
        assert_eq!(location.as_administrator(), None, "{location:?}");
    }
}

#[test]
fn admin_locations_walk_up_to_a_named_administrator_root() {
    let backups = Location::uri("admin:///run/media/user/backups");

    assert_eq!(
        backups.breadcrumbs(),
        [
            "admin:///",
            "admin:///run",
            "admin:///run/media",
            "admin:///run/media/user",
            "admin:///run/media/user/backups",
        ]
        .map(Location::uri)
    );
    assert_eq!(Location::uri("admin:///").display_name(), "Administrator");
    assert_eq!(backups.display_name(), "backups");
}

#[test]
fn uri_display_names_are_percent_decoded() {
    assert_eq!(
        Location::uri("smb://server/share/My%20Share").display_name(),
        "My Share"
    );
    assert_eq!(
        Location::uri("sftp://host/caf%C3%A9/").display_name(),
        "café"
    );
    assert_eq!(Location::uri("sftp://host/").display_name(), "host");
}

#[test]
fn mount_roots_without_a_gio_leaf_name_are_named_by_their_decoded_uri() {
    for (uri, name) in [
        ("smb://host/My%20Share", "My Share"),
        ("smb://host/My%20Share/", "My Share"),
        ("smb://host/%C3%9Cn%C3%AFc%C3%B8d%C3%A9/", "Ünïcødé"),
        ("smb://user@host:445/share", "share"),
        ("dav://host/remote.php/dav%20files/", "dav files"),
        ("sftp://host/served?tok=SECRET#frag", "served"),
        ("smb://host/", "host"),
        ("sftp://host/?tok=SECRET", "host"),
        ("sftp://[::1]:2222/", "::1"),
        ("mtp://caf%C3%A9_phone/", "café_phone"),
        ("smb://user@h%C3%B6st:445/", "höst"),
        ("smb://host/caf%FF", "caf\u{fffd}"),
        ("smb://host/bad%zz", "bad%zz"),
    ] {
        assert_eq!(uri_display_name(uri, None), name, "{uri}");
    }
}

#[test]
fn remote_locations_keep_uri_parents_and_breadcrumbs() {
    let location = Location::uri("smb://server/share/folder");

    assert_eq!(location.parent(), Some(Location::uri("smb://server/share")));
    for (uri, parent) in [
        ("sftp://host/share/a%2Fb", "sftp://host/share"),
        ("sftp://host/share/a%2Fb/child", "sftp://host/share/a%2Fb"),
        ("sftp://host/share/100%25/child", "sftp://host/share/100%25"),
        ("trash:///caf%E9.txt", "trash:///"),
    ] {
        assert_eq!(Location::uri(uri).parent(), Some(Location::uri(parent)));
    }
    let breadcrumbs = location.breadcrumbs();
    assert_eq!(breadcrumbs.last(), Some(&location));
    assert!(breadcrumbs.contains(&Location::uri("smb://server/share")));
    assert!(
        breadcrumbs
            .iter()
            .all(|crumb| crumb.native_path().is_none())
    );
}

#[test]
fn uri_parents_strip_credentials_and_preserve_non_ascii_and_non_dns_hosts() {
    let long_device = format!("mtp://Xiaomi_{}_1/DCIM/a.jpg", "X".repeat(70));
    let long_device_parent = format!("mtp://Xiaomi_{}_1/DCIM", "X".repeat(70));
    for (uri, expected_parent) in [
        (
            "sftp://user:secret@büro.local/dir/file",
            "sftp://büro.local/dir",
        ),
        (
            "sftp://user:secret@büro.local:2222/dir/file",
            "sftp://büro.local:2222/dir",
        ),
        (
            "smb://alice%3Asecret@büro.local/share/file",
            "smb://büro.local/share",
        ),
        (
            "smb://alice;password=secret@büro.local/share/file",
            "smb://büro.local/share",
        ),
        (
            "smb://alice%3Bpassword=secret@büro.local/share/file",
            "smb://büro.local/share",
        ),
        (
            "smb://DOMAIN;alice@corp.local/share/sub",
            "smb://DOMAIN;alice@corp.local/share",
        ),
        (
            "smb://DOMAIN;alice@corp.local/share",
            "smb://DOMAIN;alice@corp.local",
        ),
        (
            "smb://DOMAIN;alice@büro.local/share/sub",
            "smb://DOMAIN;alice@büro.local/share",
        ),
        (
            "smb://DOMAIN;alice:secret@corp.local/share/sub",
            "smb://corp.local/share",
        ),
        (
            "smb://DOMAIN;alice%3Asecret@corp.local/share/sub",
            "smb://corp.local/share",
        ),
        (
            "smb://DOMAIN;password=secret@corp.local/share/sub",
            "smb://corp.local/share",
        ),
        ("sftp://alice;auth=secret@host/dir/file", "sftp://host/dir"),
        (
            "sftp://user:secret@[::1]:2222/dir/file",
            "sftp://[::1]:2222/dir",
        ),
        (
            "sftp://alice@büro.local/dir/file",
            "sftp://alice@büro.local/dir",
        ),
        (
            "sftp://xn--bro-hoa.local@büro.local/dir/file",
            "sftp://xn--bro-hoa.local@büro.local/dir",
        ),
        ("sftp://büro.local/dir/file", "sftp://büro.local/dir"),
        ("mtp://München_Phone/DCIM/a.jpg", "mtp://München_Phone/DCIM"),
        ("mtp://München_Phone/DCIM", "mtp://München_Phone"),
        (
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe/DCIM/a.jpg",
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe/DCIM",
        ),
        (
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe/DCIM",
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe",
        ),
        ("mtp://Phone%C2%A0X/DCIM/a.jpg", "mtp://Phone%C2%A0X/DCIM"),
        (long_device.as_str(), long_device_parent.as_str()),
    ] {
        assert_eq!(
            Location::uri(uri).parent(),
            Some(Location::uri(expected_parent)),
            "{uri}"
        );
    }

    assert_eq!(Location::uri("mtp://München_Phone").parent(), None);
    assert_eq!(Location::uri("mtp://München_Phone/").parent(), None);
    assert_eq!(
        Location::uri("sftp://user:secret@büro.local/dir/file").breadcrumbs(),
        [
            "sftp://büro.local",
            "sftp://büro.local/dir",
            "sftp://user:secret@büro.local/dir/file",
        ]
        .map(Location::uri)
    );
}

#[test]
fn rebasing_preserves_descendants_across_location_kinds_and_rejects_unrelated_ones() {
    for scheme in ["smb", "sftp"] {
        let from = Location::uri(format!("{scheme}://host/share/old"));
        let to = Location::uri(format!("{scheme}://host/share/new%20folder"));
        for suffix in ["", "/nested/report%20%231.txt"] {
            let original = Location::uri(format!("{scheme}://host/share/old{suffix}"));
            let rebased = original.rebase(&from, &to).expect("rebased URI");
            let expected =
                gio::File::for_uri(&format!("{scheme}://host/share/new%20folder{suffix}"));
            assert!(gio::File::for_uri(rebased.uri_value().expect("rebased URI")).equal(&expected));
            assert!(rebased.native_path().is_none());
        }
        for unrelated in [
            format!("{scheme}://host/share/older/nested"),
            format!("{scheme}://other/share/old/nested"),
            format!("{scheme}://host/elsewhere/old"),
        ] {
            assert!(Location::uri(unrelated).rebase(&from, &to).is_none());
        }
        let local = Location::local("/fixture/new");
        let nested = Location::uri(format!("{scheme}://host/share/old/nested/a:b"));
        assert_eq!(from.rebase(&from, &local), Some(local.clone()));
        assert_eq!(
            nested.rebase(&from, &local),
            Some(Location::local("/fixture/new/nested/a:b"))
        );
        let back = Location::local("/fixture/new/nested/a:b")
            .rebase(&local, &from)
            .expect("rebased onto the share");
        assert!(
            gio::File::for_uri(back.uri_value().expect("a URI"))
                .equal(&gio::File::for_uri(nested.uri_value().expect("a URI")))
        );
        assert!(
            Location::local("/fixture/newer/a:b")
                .rebase(&local, &from)
                .is_none()
        );
    }
    let from = Location::local("/fixture/old");
    let to = Location::local("/fixture/new");
    assert_eq!(from.rebase(&from, &to), Some(to.clone()));
    assert_eq!(
        Location::local("/fixture/old/nested").rebase(&from, &to),
        Some(Location::local("/fixture/new/nested"))
    );
    assert!(
        Location::local("/fixture/older")
            .rebase(&from, &to)
            .is_none()
    );
}

#[test]
fn rebasing_preserves_bracketed_usb_authorities_and_rejects_same_bus_siblings() {
    let from = Location::uri("mtp://[usb:002,005]/Internal%20storage/old");
    let to = Location::uri("mtp://[usb:002,005]/Internal%20storage/new%20folder");
    for source in [
        "mtp://[usb:002,005]/Internal%20storage/old/nested/a%20b.jpg",
        "mtp://%5Busb:002,005%5D/Internal%20storage/old/nested/a%20b.jpg",
    ] {
        assert_eq!(
            Location::uri(source).rebase(&from, &to),
            Some(Location::uri(
                "mtp://[usb:002,005]/Internal%20storage/new%20folder/nested/a%20b.jpg"
            )),
            "{source}"
        );
    }
    assert_eq!(from.rebase(&from, &to), Some(to.clone()));

    let local = Location::local("/fixture/local");
    assert_eq!(
        Location::local("/fixture/local/nested/a b.jpg").rebase(&local, &to),
        Some(Location::uri(
            "mtp://[usb:002,005]/Internal%20storage/new%20folder/nested/a%20b.jpg"
        ))
    );
    assert_eq!(
        Location::local("/fixture/local/DCIM/IMG_0001.JPG")
            .rebase(&local, &Location::uri("mtp://[usb:002,005]")),
        Some(Location::uri("mtp://[usb:002,005]/DCIM/IMG_0001.JPG"))
    );
    assert_eq!(
        Location::uri("mtp://[usb:002,005]/DCIM/IMG_0001.JPG")
            .rebase(&Location::uri("mtp://[usb:002,005]/"), &local),
        Some(Location::local("/fixture/local/DCIM/IMG_0001.JPG"))
    );

    for unrelated in [
        Location::uri("mtp://[usb:002,006]/Internal%20storage/old/nested/a.jpg"),
        Location::uri("mtp://other/Internal%20storage/old/nested/a.jpg"),
        Location::local("/Internal storage/old/nested/a.jpg"),
    ] {
        assert_eq!(unrelated.rebase(&from, &to), None, "{unrelated:?}");
    }
}

#[test]
fn is_within_matches_native_descendants() {
    let child = Location::local("/home/user/project/src");
    let parent = Location::local("/home/user/project");
    let unrelated = Location::local("/home/other");

    assert!(child.is_within(&parent));
    assert!(!parent.is_within(&child));
    assert!(!child.is_within(&unrelated));
}

#[test]
fn is_within_matches_remote_descendants() {
    let child = Location::uri("sftp://user@host/mnt/share/folder");
    let parent = Location::uri("sftp://user@host/mnt/share");
    let unrelated = Location::uri("sftp://user@host/other");

    assert!(child.is_within(&parent));
    assert!(parent.is_within(&parent));
    assert!(!parent.is_within(&child));
    assert!(!child.is_within(&unrelated));
}

#[test]
fn is_within_never_crosses_native_and_remote_locations() {
    let native = Location::local("/mnt/share/folder");
    let remote = Location::uri("sftp://user@host/mnt/share");

    assert!(!native.is_within(&remote));
    assert!(!remote.is_within(&native));
}

#[test]
fn backend_names_distinguish_native_remote_and_malformed_locations() {
    assert_eq!(
        Location::local("/home/alice/private").backend_name(),
        "native"
    );
    assert_eq!(
        Location::uri("sftp://example.com/private").backend_name(),
        "sftp"
    );
    assert_eq!(Location::uri("not a uri").backend_name(), "uri");
}

#[test]
fn diagnostic_paths_preserve_native_paths_and_redact_remote_secrets() {
    assert_eq!(
        Location::local("/home/alice/private").diagnostic_path(),
        "/home/alice/private"
    );
    assert_eq!(
        Location::uri(
            "sftp://alice:password;key=secret@example.com/home/alice?token=secret#private-fragment"
        )
        .diagnostic_path(),
        "sftp://example.com/home/alice"
    );
    assert_eq!(
        Location::uri("sftp://alice:pw@example.com/caf%E9?token=x#frag").diagnostic_path(),
        "sftp://example.com/caf%E9"
    );
    assert_eq!(
        Location::uri("smb://CORP;alice@fileserver.example/share?token=abc#frag").diagnostic_path(),
        "smb://fileserver.example/share"
    );
    assert_eq!(
        Location::uri("not a uri with alice:password@example.com").diagnostic_path(),
        "<invalid-uri>"
    );
}

#[test]
fn display_paths_hide_remote_credentials_but_preserve_usernames() {
    for uri in [
        "smb://alice:secret@host/share",
        "smb://alice%3Asecret@host/share",
        "smb://alice:sec%72et@host/share",
        "smb://alice;password=secret@host/share",
        "smb://alice%3Bpassword=secret@host/share",
        "smb://alice;password=sec%72et@host/share",
    ] {
        assert_eq!(Location::uri(uri).display_path(), "smb://host/share");
    }
    assert_eq!(
        Location::uri("smb://alice@host/share").display_path(),
        "smb://alice@host/share"
    );
    assert_eq!(
        Location::uri("smb://DOMAIN;alice@corp.local/share").display_path(),
        "smb://DOMAIN;alice@corp.local/share"
    );
    assert_eq!(
        Location::uri("smb://DOMAIN;bob@corp.local/share").display_path(),
        "smb://DOMAIN;bob@corp.local/share"
    );
    for (uri, expected) in [
        (
            "smb://DOMAIN;alice:secret@corp.local/share",
            "smb://corp.local/share",
        ),
        (
            "smb://DOMAIN;alice%3Asecret@corp.local/share",
            "smb://corp.local/share",
        ),
        (
            "smb://DOMAIN;alice;foo=bar@corp.local/share",
            "smb://corp.local/share",
        ),
        (
            "smb://DOMAIN;password=secret@corp.local/share",
            "smb://corp.local/share",
        ),
        ("sftp://alice;auth=secret@host/path", "sftp://host/path"),
        ("dav://user;token=xyz@host/path", "dav://host/path"),
    ] {
        assert_eq!(Location::uri(uri).display_path(), expected, "{uri}");
    }
    for (uri, expected_credentials) in [
        ("smb://DOMAIN;alice@corp.local/share", false),
        ("SMB://DOMAIN;alice@corp.local/share", false),
        ("smb://DOMAIN;bob@corp.local/share", false),
        ("smb://DOMAIN;alice:secret@corp.local/share", true),
        ("smb://DOMAIN;alice%3Asecret@corp.local/share", true),
        ("smb://DOMAIN;alice:@corp.local/share", true),
        ("smb://DOMAIN;alice;foo=bar@corp.local/share", true),
        ("smb://DOMAIN;password=secret@corp.local/share", true),
        ("smb://DOMAIN;@corp.local/share", true),
        ("smb://;alice@corp.local/share", true),
        ("smb://DOMAIN:pw;alice@corp.local/share", true),
        ("sftp://alice;foo=bar@host/dir", true),
        ("sftp://alice;bob@host/dir", true),
        ("dav://user;token=xyz@host/path", true),
    ] {
        let parsed = gio::glib::Uri::parse(uri, GIO_URI_PARSE_FLAGS | gio::glib::UriFlags::NON_DNS)
            .unwrap_or_else(|error| panic!("valid URI {uri}: {error}"));
        assert_eq!(
            uri_contains_credentials(&parsed),
            expected_credentials,
            "{uri} (user={:?}, password={:?}, auth_params={:?})",
            parsed.user(),
            parsed.password(),
            parsed.auth_params(),
        );
    }
    for (uri, displayed) in [
        ("trash:///caf%E9.txt", "trash:///caf%E9.txt"),
        ("smb://host/caf%C3%A9", "smb://host/café"),
        ("smb://alice:secret@host/caf%E9", "smb://host/caf%E9"),
        ("sftp://host/share/a%2Fb", "sftp://host/share/a%2Fb"),
        ("sftp://host/share/a%2fb", "sftp://host/share/a%2Fb"),
    ] {
        assert_eq!(Location::uri(uri).display_path(), displayed, "{uri}");
    }
    assert_eq!(
        Location::uri("smb://alice%ZZ@host/share").display_path(),
        "<invalid-uri>"
    );
}

#[test]
fn display_and_diagnostic_paths_render_decoded_non_ascii_and_non_dns_hosts() {
    let long_device = format!("mtp://Xiaomi_{}_1/DCIM", "X".repeat(70));
    for (uri, displayed) in [
        ("sftp://h%C3%A9/x", "sftp://hé/x"),
        ("sftp://büro.local/dir/file", "sftp://büro.local/dir/file"),
        (
            "sftp://alice:secret@büro.local/caf%C3%A9",
            "sftp://büro.local/café",
        ),
        (
            "sftp://alice@büro.local/caf%C3%A9",
            "sftp://alice@büro.local/café",
        ),
        (
            "sftp://büro.local/share/a%2Fb",
            "sftp://büro.local/share/a%2Fb",
        ),
        (
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe/DCIM",
            "mtp://OnePlus_一加_Ace_5_Pro_9d231cfe/DCIM",
        ),
        ("mtp://München_Phone/DCIM", "mtp://München_Phone/DCIM"),
        ("mtp://Phone%C2%A0X/DCIM", "mtp://Phone\u{a0}X/DCIM"),
        (long_device.as_str(), long_device.as_str()),
    ] {
        let shown = Location::uri(uri).display_path();
        assert_eq!(shown, displayed, "{uri}");
        assert!(
            !shown.contains("xn--"),
            "{uri} should not display punycode: {shown}"
        );
    }
    assert_eq!(
        Location::uri("sftp://alice:secret@büro.local/dir?token=x#frag").diagnostic_path(),
        "sftp://büro.local/dir"
    );
}

#[test]
fn root_has_one_breadcrumb() {
    assert_eq!(
        Location::local("/").breadcrumbs(),
        vec![Location::local("/")]
    );
}

#[test]
fn folder_colors_parse_names_and_resolve_hex() {
    assert_eq!(FolderColor::from_name("red"), Some(FolderColor::Red));
    assert_eq!(FolderColor::from_name("Blue"), Some(FolderColor::Blue));
    assert_eq!(FolderColor::from_name("green"), Some(FolderColor::Green));
    assert_eq!(FolderColor::from_name("grey"), Some(FolderColor::Gray));
    assert_eq!(FolderColor::from_name("unknown"), None);
}

#[test]
fn folder_color_values_parse_and_resolve_hex() {
    assert_eq!(
        FolderColorValue::parse("red"),
        Some(FolderColorValue::Preset(FolderColor::Red))
    );
    assert_eq!(
        FolderColorValue::parse("#34d399"),
        Some(FolderColorValue::Custom("#34d399".to_owned()))
    );
    assert_eq!(
        FolderColorValue::parse("#FFF"),
        Some(FolderColorValue::Custom("#fff".to_owned()))
    );
    assert_eq!(FolderColorValue::parse("not-a-color"), None);
    assert_eq!(FolderColorValue::parse("#invalid"), None);
}

#[test]
fn transfer_targets_keep_the_item_name_under_the_destination() {
    assert_eq!(
        Location::local("/home/user/report.txt")
            .transfer_target(&Location::local("/home/user/archive")),
        Some(Location::local("/home/user/archive/report.txt"))
    );
    assert_eq!(
        Location::uri("smb://host/share/notes/report.txt")
            .transfer_target(&Location::uri("smb://host/share/archive")),
        Some(Location::uri("smb://host/share/archive/report.txt"))
    );
    assert_eq!(
        Location::local("/home/user/a b.txt").transfer_target(&Location::uri("smb://host/share")),
        Some(Location::uri("smb://host/share/a%20b.txt"))
    );
}

#[test]
fn trash_transfer_targets_decode_only_virtual_root_names() {
    use std::os::unix::ffi::OsStrExt;

    let destination = Location::local("/home/user/Documents");
    for (uri, expected) in [
        ("trash:///report.txt", b"report.txt".as_slice()),
        (
            "trash:///%5Cmnt%5CData%5C.Trash-1000%5Cfiles%5CSAMPLED.2",
            b"SAMPLED.2",
        ),
        (
            "trash:///%5Cmnt%5CData%5C.Trash-1000%5Cfiles%5Ca%2520b.txt",
            b"a b.txt",
        ),
        (
            "trash:///%5Cmnt%5CData%5C.Trash-1000%5Cfiles%5Ca%255Cb.txt",
            b"a\\b.txt",
        ),
        (
            "trash:///%5Cmnt%5CData%5C.Trash-1000%5Cfiles%5Ca%2560b%2525.txt",
            b"a`b%.txt",
        ),
        (
            "trash:///%5Cmnt%5CData%5C.Trash-1000%5Cfiles%5Ca%25FF.txt",
            b"a\xff.txt",
        ),
        ("trash:///foo%5Cbar.txt", b"foo\\bar.txt"),
        (
            "trash:///foo%5C.Trash-1000%5Cbar.txt",
            b"foo\\.Trash-1000\\bar.txt",
        ),
        ("trash:///%60%5Cbar.txt", b"\\bar.txt"),
        ("trash:///%60%60bar.txt", b"`bar.txt"),
        ("trash:///folder/%60%60bar.txt", b"``bar.txt"),
        ("trash:///folder/%5Cbar.txt", b"\\bar.txt"),
    ] {
        let source = Location::uri(uri);
        let expected = std::ffi::OsStr::from_bytes(expected);
        assert_eq!(
            source.transfer_target(&destination),
            destination.child(expected),
            "{uri}"
        );
    }
    for leaf in ["", ".", "..", "%252Fescape", "%2500", "%25invalid"] {
        let source = Location::uri(format!("trash:///%5Cmnt%5Cfiles%5C{leaf}"));
        assert_eq!(source.transfer_target(&destination), None, "{leaf}");
    }
}

#[test]
fn children_reject_names_that_would_escape_the_parent() {
    let parent = Location::local("/home/user");

    for name in ["", ".", "..", "nested/child"] {
        assert_eq!(parent.child(std::ffi::OsStr::new(name)), None);
    }
    assert_eq!(
        Location::local("/").transfer_target(&parent),
        None,
        "a root has no name to carry into a destination"
    );
}

#[test]
fn archive_stem_strips_every_registered_extension_case_insensitively() {
    for &(suffix, format) in ArchiveFormat::SUFFIXES {
        let lower = format!("bundle{suffix}");
        let upper = format!("bundle{}", suffix.to_ascii_uppercase());
        let expected_format =
            (cfg!(feature = "rar") || format != ArchiveFormat::Rar).then_some(format);

        assert_eq!(
            ArchiveFormat::from_extension(&lower),
            expected_format,
            "{lower}"
        );
        assert_eq!(
            ArchiveFormat::from_extension(&upper),
            expected_format,
            "{upper}"
        );
        assert_eq!(ArchiveFormat::stem(&lower), "bundle", "{lower}");
        assert_eq!(ArchiveFormat::stem(&upper), "bundle", "{upper}");
        assert_eq!(ArchiveFormat::stem(suffix), suffix, "bare {suffix}");
        let dot_prefixed = format!(".{suffix}");
        assert_eq!(
            ArchiveFormat::stem(&dot_prefixed),
            dot_prefixed,
            "dot-only {dot_prefixed}"
        );
    }

    assert_eq!(ArchiveFormat::stem("café.skill"), "café");
    assert_eq!(ArchiveFormat::stem(".hidden.skill"), ".hidden");
    assert_eq!(ArchiveFormat::stem("archive"), "archive");
}
