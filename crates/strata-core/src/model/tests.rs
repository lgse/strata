// SPDX-License-Identifier: MIT

use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

use super::*;

fn u(s: &str) -> Location {
    Location::uri(s)
}
fn l(s: &str) -> Location {
    Location::local(s)
}

#[test]
fn camera_usb_virtual_recent_and_admin_locations() {
    for uri in ["gphoto2://[usb:001,004]/", "gphoto2://%5Busb:001,004%5D/"] {
        let root = u(uri);
        assert!(root.is_camera_photo_root() && root.display_name() == "Photos");
        assert_eq!(root.uri_value(), Some(uri));
        assert_eq!(root.display_path(), uri);
        let child = root.child(OsStr::new("202409_a")).expect("ok");
        assert!(!child.is_camera_photo_root() && child.display_name() == "202409_a");
        assert!(
            root.contains_camera_photo_location(&child.child(OsStr::new("IMG.JPG")).expect("ok"))
        );
        assert!(!root.contains_camera_photo_location(&u("gphoto2://[usb:001,005]/IMG.JPG")));
    }
    assert!(!u("mtp://[usb:002,005]/").is_camera_photo_root());
    assert!(!l("/camera").is_camera_photo_root());
    let gph = u("gphoto2://[usb:001,004]/DCIM/IMG.JPG?tok=x#frag");
    assert_eq!(
        gph.diagnostic_path(),
        "gphoto2://[usb:001,004]/DCIM/IMG.JPG"
    );
    let mtp = u("mtp://[usb:002,005]/Internal%20storage/DCIM");
    assert_eq!(mtp.breadcrumbs().len(), 3);
    assert_eq!(
        mtp.display_path(),
        "mtp://[usb:002,005]/Internal%20storage/DCIM"
    );
    assert_eq!(
        u("mtp://[usb:002,005]/caf%C3%A9/DCIM").display_path(),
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

    for (uri, name) in [
        ("trash:///", "Trash"),
        ("network:///", "Network"),
        ("recent:///", "Recent"),
    ] {
        let loc = u(uri);
        assert!(loc.native_path().is_none() && loc.parent().is_none());
        assert_eq!(loc.display_name(), name);
        assert_eq!(loc.breadcrumbs(), vec![loc]);
    }
    assert!(u("RECENT:///").is_recent_root());
    assert!(u("recent:///entry").is_recent_location() && !u("recent:///entry").is_recent_root());
    assert!(
        !u("sftp://host/recent").is_recent_location() && !l("/home/recent").is_recent_location()
    );

    for (raw, exp) in [
        (
            &b"/run/Photos RAW/100%"[..],
            "admin:///run/Photos%20RAW/100%25",
        ),
        (b"/srv/caf\xe9", "admin:///srv/caf%E9"),
    ] {
        let admin = Location::local(OsStr::from_bytes(raw))
            .as_administrator()
            .expect("ok");
        assert!(admin.is_administrator() && admin.uri_value() == Some(exp));
    }
    for loc in [l("relative"), u("sftp://host/b"), u("admin:///b")] {
        assert_eq!(loc.as_administrator(), None);
    }
    assert_eq!(u("admin:///").display_name(), "Administrator");
    assert_eq!(
        u("admin:///run/backups").breadcrumbs(),
        ["admin:///", "admin:///run", "admin:///run/backups"].map(u)
    );
}

#[test]
fn native_normalization_within_and_rebasing() {
    assert_eq!(
        l("/home/user/p").breadcrumbs(),
        ["/", "/home", "/home/user", "/home/user/p"].map(l)
    );
    for (inp, exp) in [
        (&b"/a/b/../c"[..], &b"/a/c"[..]),
        (b"/a/b/../../..", b"/"),
        (b"/f/\xff\xfe/../\xfd", b"/f/\xfd"),
    ] {
        assert_eq!(
            lexically_normalized(Path::new(OsStr::from_bytes(inp))).as_os_str(),
            OsStr::from_bytes(exp)
        );
    }

    assert!(l("/a/b/c").is_within(&l("/a/b")) && !l("/a/b").is_within(&l("/a/b/c")));
    let (rc, rp) = (u("sftp://u@h/m/s/f"), u("sftp://u@h/m/s"));
    assert!(rc.is_within(&rp) && rp.is_within(&rp) && !rp.is_within(&rc));
    assert!(!l("/m/s/f").is_within(&rp));

    let (from, to, loc) = (u("sftp://h/s/old"), u("sftp://h/s/new%20f"), l("/f/new"));
    let reb = u("sftp://h/s/old/n/r%20%231.txt")
        .rebase(&from, &to)
        .expect("ok");
    let exp_f = gio::File::for_uri("sftp://h/s/new%20f/n/r%20%231.txt");
    assert!(gio::File::for_uri(reb.uri_value().expect("ok")).equal(&exp_f));
    assert!(u("sftp://h/s/older/x").rebase(&from, &to).is_none());
    let colon = u("sftp://h/s/old/n/a:b");
    assert_eq!(colon.rebase(&from, &loc), Some(l("/f/new/n/a:b")));
    let back = l("/f/new/n/a:b").rebase(&loc, &from).expect("ok");
    assert!(
        gio::File::for_uri(back.uri_value().expect("ok"))
            .equal(&gio::File::for_uri(colon.uri_value().expect("ok")))
    );
    assert_eq!(
        l("/f/old/n").rebase(&l("/f/old"), &l("/f/new")),
        Some(l("/f/new/n"))
    );
    assert!(l("/f/older").rebase(&l("/f/old"), &l("/f/new")).is_none());

    let (uf, ut) = (
        u("mtp://[usb:002,005]/S/old"),
        u("mtp://[usb:002,005]/S/new%20f"),
    );
    let exp_m = Some(u("mtp://[usb:002,005]/S/new%20f/n/a%20b.jpg"));
    for src in [
        "mtp://[usb:002,005]/S/old/n/a%20b.jpg",
        "mtp://%5Busb:002,005%5D/S/old/n/a%20b.jpg",
    ] {
        assert_eq!(u(src).rebase(&uf, &ut), exp_m);
    }
    assert_eq!(
        l("/f/DCIM/1.JPG").rebase(&l("/f"), &u("mtp://[usb:002,005]")),
        Some(u("mtp://[usb:002,005]/DCIM/1.JPG"))
    );
    assert_eq!(
        u("mtp://[usb:002,005]/DCIM/1.JPG").rebase(&u("mtp://[usb:002,005]/"), &l("/f")),
        Some(l("/f/DCIM/1.JPG"))
    );
    assert_eq!(u("mtp://[usb:002,006]/S/old/a.jpg").rebase(&uf, &ut), None);
}

#[test]
fn uri_parents_display_diagnostic_and_credential_redaction() {
    let long_dev = format!("mtp://Xiaomi_{}_1/DCIM", "X".repeat(70));
    for (uri, exp) in [
        ("sftp://h/s/a%2Fb/c", "sftp://h/s/a%2Fb"),
        ("trash:///caf%E9.txt", "trash:///"),
        ("sftp://u:s@büro.local:2222/d/f", "sftp://büro.local:2222/d"),
        ("smb://a%3As@büro.local/s/f", "smb://büro.local/s"),
        ("smb://DOM;a@büro.local/s/sub", "smb://DOM;a@büro.local/s"),
        ("smb://DOM;a:s@corp.local/s/sub", "smb://corp.local/s"),
        ("sftp://a;auth=s@h/d/f", "sftp://h/d"),
        ("sftp://u:s@[::1]:2222/d/f", "sftp://[::1]:2222/d"),
        (
            "sftp://xn--bro-hoa.local@büro.local/d/f",
            "sftp://xn--bro-hoa.local@büro.local/d",
        ),
        (
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0/DCIM/a.jpg",
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0/DCIM",
        ),
    ] {
        assert_eq!(u(uri).parent(), Some(u(exp)), "{uri}");
    }
    assert_eq!(u(&format!("{long_dev}/a.jpg")).parent(), Some(u(&long_dev)));
    assert_eq!(u("mtp://München_Phone/").parent(), None);
    let crumbs = [
        "sftp://büro.local",
        "sftp://büro.local/d",
        "sftp://u:s@büro.local/d/f",
    ]
    .map(u);
    assert_eq!(u("sftp://u:s@büro.local/d/f").breadcrumbs(), crumbs);
    assert_eq!(l("/a").backend_name(), "native");
    assert_eq!(u("sftp://h/a").backend_name(), "sftp");
    assert_eq!(u("bad").backend_name(), "uri");

    for (uri, name) in [
        ("smb://h/%C3%9Cn%C3%AFc%C3%B8d%C3%A9/", "Ünïcødé"),
        ("sftp://h/served?tok=S#f", "served"),
        ("sftp://[::1]:2222/", "::1"),
        ("smb://u@h%C3%B6st:445/", "höst"),
        ("smb://h/caf%FF", "caf\u{fffd}"),
        ("smb://h/bad%zz", "bad%zz"),
    ] {
        assert_eq!(uri_display_name(uri, None), name, "{uri}");
    }

    for (uri, exp) in [
        ("smb://a:s@h/s", "smb://h/s"),
        ("smb://a;password=s@h/s", "smb://h/s"),
        ("smb://DOM;a@c.local/s", "smb://DOM;a@c.local/s"),
        ("smb://DOM;a:s@c.local/s", "smb://c.local/s"),
        ("sftp://a;auth=s@h/p", "sftp://h/p"),
        ("trash:///caf%E9.txt", "trash:///caf%E9.txt"),
        ("sftp://a:s@büro.local/caf%C3%A9", "sftp://büro.local/café"),
        ("sftp://h/s/a%2fb", "sftp://h/s/a%2Fb"),
        (
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0/DCIM",
            "mtp://OnePlus_一加/DCIM",
        ),
        ("smb://a%ZZ@h/s", "<invalid-uri>"),
    ] {
        let shown = u(uri).display_path();
        assert!(shown == exp && !shown.contains("xn--"), "{uri} => {shown}");
    }
    assert_eq!(u(&long_dev).display_path(), long_dev);

    let flags = GIO_URI_PARSE_FLAGS | gio::glib::UriFlags::NON_DNS;
    for (uri, creds) in [
        ("SMB://DOM;a@c.local/s", false),
        ("smb://DOM;a:@c.local/s", true),
        ("smb://;a@c.local/s", true),
        ("smb://DOM:pw;a@c.local/s", true),
        ("sftp://a;b@h/d", true),
    ] {
        let p = gio::glib::Uri::parse(uri, flags).expect("ok");
        assert_eq!(uri_contains_credentials(&p), creds, "{uri}");
    }

    assert_eq!(
        u("sftp://a:pw;k=s@büro.local/caf%E9?t=x#f").diagnostic_path(),
        "sftp://büro.local/caf%E9"
    );
    assert_eq!(
        u("smb://CORP;a@fs.example/s?t=1").diagnostic_path(),
        "smb://fs.example/s"
    );
    assert_eq!(u("not a uri a:pw@h").diagnostic_path(), "<invalid-uri>");
}

#[test]
fn transfer_targets_trash_decoding_colors_and_archive_stems() {
    let dest = l("/home/user/Docs");
    assert_eq!(
        l("/home/a b.txt").transfer_target(&u("smb://h/s")),
        Some(u("smb://h/s/a%20b.txt"))
    );
    assert_eq!(l("/").transfer_target(&dest), None);
    for bad in ["", ".", "..", "nested/child"] {
        assert_eq!(dest.child(OsStr::new(bad)), None);
    }

    let pfx = "trash:///%5Cmnt%5C.Trash-1000%5Cfiles%5C";
    for (uri, exp) in [
        ("trash:///report.txt".into(), b"report.txt".as_slice()),
        (format!("{pfx}a%2520b.txt"), b"a b.txt"),
        (format!("{pfx}a%255Cb.txt"), b"a\\b.txt"),
        (format!("{pfx}a%2560b%2525.txt"), b"a`b%.txt"),
        (format!("{pfx}a%25FF.txt"), b"a\xff.txt"),
        ("trash:///%60%5Cbar.txt".into(), b"\\bar.txt"),
        ("trash:///folder/%60%60bar.txt".into(), b"``bar.txt"),
    ] {
        assert_eq!(
            u(&uri).transfer_target(&dest),
            dest.child(OsStr::from_bytes(exp)),
            "{uri}"
        );
    }
    for bad in ["", "..", "%252Fescape", "%2500", "%25invalid"] {
        assert_eq!(u(&format!("{pfx}{bad}")).transfer_target(&dest), None);
    }

    assert_eq!(FolderColor::from_name("Blue"), Some(FolderColor::Blue));
    assert_eq!(FolderColor::from_name("grey"), Some(FolderColor::Gray));
    assert_eq!(
        FolderColorValue::parse("#FFF"),
        Some(FolderColorValue::Custom("#fff".into()))
    );
    assert_eq!(FolderColorValue::parse("#zzz"), None);

    for &(suffix, fmt) in ArchiveFormat::SUFFIXES {
        let lo = format!("bundle{suffix}");
        let up = format!("bundle{}", suffix.to_ascii_uppercase());
        let exp = (cfg!(feature = "rar") || fmt != ArchiveFormat::Rar).then_some(fmt);
        assert_eq!(ArchiveFormat::from_extension(&lo), exp);
        assert_eq!(ArchiveFormat::from_extension(&up), exp);
        assert_eq!(ArchiveFormat::stem(&lo), "bundle");
        assert_eq!(ArchiveFormat::stem(suffix), suffix);
    }
    assert_eq!(ArchiveFormat::stem("café.skill"), "café");
    assert_eq!(ArchiveFormat::stem(".hidden.skill"), ".hidden");
    assert_eq!(
        ArchiveFormat::from_extension("zen.linux-x86_64.tar.xz"),
        Some(ArchiveFormat::TarXz)
    );
    assert_eq!(
        ArchiveFormat::stem("zen.linux-x86_64.tar.xz"),
        "zen.linux-x86_64"
    );
    assert_eq!(ArchiveFormat::stem("notes.txt.xz"), "notes.txt");
    assert_eq!(ArchiveFormat::stem("notes.txt.zst"), "notes.txt");
}

#[test]
fn location_is_within_handles_uri_trailing_slashes_and_share_boundaries() {
    for (child, root, expected) in [
        ("sftp://host/docs", "sftp://host/", true),
        ("sftp://host/docs", "sftp://host", true),
        ("sftp://host/", "sftp://host", true),
        ("sftp://host/docs/sub", "sftp://host/docs/", true),
        ("sftp://host/docs/sub", "sftp://host/docs", true),
        ("sftp://host2/docs", "sftp://host/", false),
        ("sftp://host2/docs", "sftp://host", false),
        ("sftp://host/docs2", "sftp://host/docs/", false),
        ("sftp://host/docs2", "sftp://host/docs", false),
        ("smb://nas/share/sub", "smb://nas/share/", true),
        ("smb://nas/share/sub", "smb://nas/share", true),
        ("smb://nas/share", "smb://nas/share/", true),
        ("smb://nas/share2/sub", "smb://nas/share/", false),
        ("smb://nas/share2/sub", "smb://nas/share", false),
        ("afp://nas/vol/sub", "afp://nas/vol/", true),
        ("afp://nas/vol2/sub", "afp://nas/vol/", false),
        ("network:///server", "network:///", true),
        ("file:///tmp/a", "file:///", true),
    ] {
        assert_eq!(
            u(child).is_within(&u(root)),
            expected,
            "{child} within {root}"
        );
    }
}
