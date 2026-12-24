// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc, time::Duration};

use super::*;
use crate::model::Location;

#[test]
fn untyped_gio_failures_use_localized_catalog_text() {
    crate::test_support::isolated_test(
        "services::file_source::tests::untyped_gio_failures_use_localized_catalog_text",
        || {
            rust_i18n::set_locale("fr");
            let raw = "Failed to open sftp://alice:secret@host/private?token=hidden";
            for kind in [gio::IOErrorEnum::Failed, gio::IOErrorEnum::InvalidArgument] {
                let err = glib::Error::new(kind, raw);
                assert_eq!(
                    gio_backend_error_message(&err),
                    crate::i18n::tr(UNEXPECTED_SYSTEM_ERROR)
                );
                assert_eq!(gio_error_message(&err), raw);
            }
            let denied = glib::Error::new(gio::IOErrorEnum::PermissionDenied, raw);
            assert_eq!(gio_error_message(&denied), "Permission refusée");
            assert_eq!(gio_backend_error_message(&denied), "Permission refusée");
            let smb_raw = "Failed to mount Windows share: Permission denied";
            let smb = glib::Error::new(gio::IOErrorEnum::Failed, smb_raw);
            assert_eq!(gio_backend_error_message(&smb), "Permission refusée");
            assert_eq!(gio_error_message(&smb), smb_raw);
        },
    );
}

#[test]
fn uri_credentials_usb_hosts_error_messages_and_default_fill() {
    for uri in [
        "smb://u:s@h/s",
        "smb://u%3As@h/s",
        "smb://u:@h/s",
        "smb://u;password=s@h/s",
        "smb://;a@c.local/s",
        "smb://D;a:s@c.local/s",
        "smb://D;a;k=v@c.local/s",
        "smb://D:pw;a@c.local/s",
        "sftp://a;auth=s@h/p",
    ] {
        assert_eq!(
            validate_uri_credentials(uri),
            Err(LocationValidationError::EmbeddedCredential),
            "{uri}"
        );
    }
    for ok in [
        "smb://h/s",
        "sftp://u@h:2222/p",
        "sftp://h/s/%FF",
        "smb://D;a@c.local/s",
    ] {
        assert_eq!(validate_uri_credentials(ok), Ok(ok.into()));
    }
    assert_eq!(
        validate_uri_credentials("smb://u%ZZ@h/s"),
        Err(LocationValidationError::InvalidUri)
    );

    let san = |uri: &str, out: &str, u: &str, d: Option<&str>, p: &str| {
        let cred = UriCredentials {
            username: u.into(),
            domain: d.map(Into::into),
            password: p.into(),
        };
        assert_eq!(
            sanitize_uri_credentials(uri),
            Ok((out.into(), Some(cred))),
            "{uri}"
        );
    };
    for (inp, out) in [
        ("smb://u:s@h/s", "smb://u@h/s"),
        ("smb://u%3As@h/s", "smb://u@h/s"),
        ("smb://u;password=s@h/s", "smb://u@h/s"),
        ("sftp://u%3As@h/caf%E9%20x.txt", "sftp://u@h/caf%E9%20x.txt"),
        ("sftp://u:s@[::1]:2222/p", "sftp://u@[::1]:2222/p"),
    ] {
        san(inp, out, "u", None, "s");
    }
    for (inp, out, pw) in [
        ("smb://D;a:p:w@c.local/s", "smb://D;a@c.local/s", "p:w"),
        ("smb://D;a:@c.local/s", "smb://D;a@c.local/s", ""),
        ("smb://D;a:s@büro.local/s", "smb://D;a@büro.local/s", "s"),
    ] {
        san(inp, out, "a", Some("D"), pw);
    }
    for (inp, out, u, pw) in [
        (
            "smb://D;password=s@c.local/s",
            "smb://D@c.local/s",
            "D",
            "s",
        ),
        ("smb://D:pw;a@c.local/s", "smb://D@c.local/s", "D", "pw"),
        ("smb://;a@c.local/s", "smb://c.local/s", "", ""),
        ("sftp://a;auth=s@h/p", "sftp://a@h/p", "a", ""),
        (
            "sftp://xn--bro-hoa.local:s@büro.local:2222/p",
            "sftp://xn--bro-hoa.local@büro.local:2222/p",
            "xn--bro-hoa.local",
            "s",
        ),
    ] {
        san(inp, out, u, None, pw);
    }

    let long_mtp = format!("mtp://Xiaomi_{}_1/DCIM/", "X".repeat(70));
    for (inp, exp) in [
        ("trash:///caf%E9.txt", "trash:///caf%E9.txt"),
        ("sftp://h/s/a%2Fb", "sftp://h/s/a%2Fb"),
        (
            "smb://D;a@büro.local/my share",
            "smb://D;a@büro.local/my%20share",
        ),
        (
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0/",
            "mtp://OnePlus_%E4%B8%80%E5%8A%A0/",
        ),
        ("sftp://a@b@c/x", "sftp://a@b%40c/x"),
        ("smb://MY SERVER/s", "smb://MY%20SERVER/s"),
        (
            "gphoto2://[usb:001,004]/DCIM/1.JPG",
            "gphoto2://[usb:001,004]/DCIM/1.JPG",
        ),
        (
            "mtp://[usb:002,005]/Internal storage/",
            "mtp://[usb:002,005]/Internal%20storage/",
        ),
        ("obex://[AA:BB:CC:DD:EE:FF]/", "obex://[AA:BB:CC:DD:EE:FF]/"),
    ] {
        assert_eq!(
            sanitize_uri_credentials(inp),
            Ok((exp.into(), None)),
            "{inp}"
        );
    }
    assert_eq!(sanitize_uri_credentials(&long_mtp), Ok((long_mtp, None)));

    for bad in [
        "smb://[usb:001,004]/s",
        "gphoto2://u:p@[usb:001,004]/",
        "gphoto2://[]/",
        "gphoto2://[usb:001,004/",
        "gphoto2://[usb:001,004]extra/",
        "gphoto2://[usb:001,004]/bad%ZZ",
    ] {
        assert_eq!(
            sanitize_uri_credentials(bad),
            Err(LocationValidationError::InvalidUri),
            "{bad}"
        );
    }

    let flags = crate::model::GIO_URI_PARSE_FLAGS;
    let puny = "sftp://xn--bro-hoa.local@büro.local:2222/xn--bro-hoa.local";
    let dns = glib::Uri::parse(puny, flags).expect("ok");
    assert_eq!(to_str_preserving_host(puny, &dns), puny);
    let ph = glib::Uri::parse("gphoto2://strata-bracketed-device/DCIM", flags).expect("ok");
    assert_eq!(
        to_str_preserving_host("gphoto2://[usb:001,002]/DCIM", &ph),
        "gphoto2://[usb:001,002]/DCIM"
    );

    assert!(backend_unavailable_message("smb://h/s").contains("gvfs-smb"));
    assert!(backend_unavailable_message("afp://h/p").contains("distribution"));
    let sftp_msg = backend_unavailable_message("sftp://host.example:2222/home");
    assert!(sftp_msg.contains("gvfs-backends") && !sftp_msg.contains("host.example"));
    let dav_msg = backend_unavailable_message("davs://alice@dav.example/share");
    assert!(dav_msg.contains("gvfs-dnssd") && !dav_msg.contains("dav.example"));
    let busy = glib::Error::new(gio::IOErrorEnum::Failed, "eject: Device or resource busy");
    assert_eq!(gio_device_error_message(&busy), "The item is in use");
    let label = "Error mounting /dev/sdb1 at /run/media/me/BUSYBOX: wrong fs type";
    assert_eq!(
        gio_device_error_message(&glib::Error::new(gio::IOErrorEnum::Failed, label)),
        label
    );

    struct NoMeta;
    impl FileSource for NoMeta {
        fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
            Ok(())
        }
        fn enumerate(&self, _: DirectoryRequest, _: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
            LoadHandle::new(|| {})
        }
    }
    let evs = Rc::new(RefCell::new(Vec::new()));
    let s = evs.clone();
    let mreq = MetadataRequest {
        id: RequestId(4),
        entries: vec![],
        full: false,
        include_icon_details: false,
        time_budget: Duration::from_secs(1),
    };
    let _h = NoMeta.fill_metadata(mreq, Rc::new(move |e| s.borrow_mut().push(e)));
    assert!(matches!(
        evs.borrow().as_slice(),
        [DirectoryEvent::MetadataFinished {
            request_id: RequestId(4),
            outcome: MetadataOutcome::Unsupported
        }]
    ));
}

#[test]
fn sanitize_diagnostic_target_redacts_uri_secrets_and_preserves_native_paths() {
    for (input, expected) in [
        (
            "smb://alice:s3cret@[usb:001,002]/My Share?tok=1#frag",
            "smb://[usb:001,002]/My Share",
        ),
        (
            "smb://user@corp:pw@[usb:001,002]/dir/My Folder?a=b#c",
            "smb://[usb:001,002]/dir/My Folder",
        ),
        ("mtp://u:p@[usb:001,002]/", "mtp://[usb:001,002]/"),
        (
            "smb://alice:s3cret@[usb:001,002]?tok=1#frag",
            "smb://[usb:001,002]",
        ),
        (
            "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00?tok=1#frag",
            "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00",
        ),
        (
            "smb://alice:s3cret@host\r\n/My\0 Share?tok=1#frag",
            "smb://host/My Share",
        ),
        (
            " smb://alice:s3cret@[usb:001,002]/My Share?tok=1#frag",
            " smb://[usb:001,002]/My Share",
        ),
        (
            "bad_scheme://alice:s3cret@host/path?tok=1#frag",
            "bad_scheme://host/path",
        ),
        ("://alice:s3cret@host/path?tok=1#frag", "://host/path"),
        ("123://alice:s3cret@host/path?tok=1#frag", "123://host/path"),
        ("/tmp/dir@host/what?file#1", "/tmp/dir@host/what?file#1"),
        ("/tmp/a://user:pass@host?q#f", "/tmp/a://user:pass@host?q#f"),
        ("./a://user:pass@host?q#f", "./a://user:pass@host?q#f"),
        (
            "/tmp/my folder\r\n/sub\0name?q#f",
            "/tmp/my folder/subname?q#f",
        ),
        ("./relative:dir/item?q#f", "./relative:dir/item?q#f"),
    ] {
        assert_eq!(sanitize_diagnostic_target(input), expected, "{input:?}");
    }
}
