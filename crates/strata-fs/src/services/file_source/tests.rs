// SPDX-License-Identifier: MIT

use super::{
    LocationValidationError, UriCredentials, backend_unavailable_message, gio_device_error_message,
    sanitize_uri_credentials, validate_uri_credentials,
};

#[test]
fn untyped_gio_failures_use_localized_catalog_text_instead_of_backend_details() {
    crate::test_support::isolated_test(
        "services::file_source::tests::untyped_gio_failures_use_localized_catalog_text_instead_of_backend_details",
        || {
            rust_i18n::set_locale("fr");
            let raw = "Failed to open sftp://alice:secret@host/private?token=hidden";
            for kind in [gio::IOErrorEnum::Failed, gio::IOErrorEnum::InvalidArgument] {
                let error = glib::Error::new(kind, raw);
                assert_eq!(
                    super::gio_backend_error_message(&error),
                    crate::i18n::tr(super::UNEXPECTED_SYSTEM_ERROR)
                );
                assert_eq!(
                    super::gio_error_message(&error),
                    raw,
                    "application-owned operation errors must retain their detail"
                );
            }
            let denied = glib::Error::new(gio::IOErrorEnum::PermissionDenied, raw);
            assert_eq!(super::gio_error_message(&denied), "Permission refusée");
            assert_eq!(
                super::gio_backend_error_message(&denied),
                "Permission refusée"
            );
            let refused = "Failed to mount Windows share: Permission denied";
            let refused = glib::Error::new(gio::IOErrorEnum::Failed, refused);
            assert_eq!(
                super::gio_backend_error_message(&refused),
                "Permission refusée",
                "untyped SMB credential rejections keep their reason"
            );
            assert_eq!(
                super::gio_error_message(&refused),
                "Failed to mount Windows share: Permission denied"
            );
        },
    );
}

#[test]
fn embedded_uri_credentials_are_rejected() {
    for uri in [
        "smb://user:secret@host/share",
        "smb://user%3Asecret@host/share",
        "smb://user:sec%72et@host/share",
        "smb://user:@host/share",
        "smb://user;password=secret@host/share",
        "smb://user%3Bpassword=secret@host/share",
        "smb://user%3Bpassword%3Dsecret@host/share",
        "smb://user;password=sec%72et@host/share",
        "smb://user;@host/share",
        "smb://;alice@corp.local/share",
        "smb://DOMAIN;alice:secret@corp.local/share",
        "smb://DOMAIN;alice%3Asecret@corp.local/share",
        "smb://DOMAIN;alice:@corp.local/share",
        "smb://DOMAIN;alice;foo=bar@corp.local/share",
        "smb://DOMAIN;password=secret@corp.local/share",
        "smb://DOMAIN:pw;alice@corp.local/share",
        "sftp://alice;auth=secret@host/path",
        "sftp://alice;bob@host/path",
        "dav://user;token=xyz@host/path",
        "sftp://user:secret@host:2222/path",
        "ftp://user:secret@host/public",
    ] {
        assert_eq!(
            validate_uri_credentials(uri),
            Err(LocationValidationError::EmbeddedCredential),
            "{uri:?} should be rejected"
        );
    }
}

#[test]
fn embedded_uri_credentials_are_separated_from_the_sanitized_uri() {
    for (uri, sanitized) in [
        ("smb://user:secret@host/share", "smb://user@host/share"),
        ("smb://user%3Asecret@host/share", "smb://user@host/share"),
        (
            "smb://user;password=secret@host/share",
            "smb://user@host/share",
        ),
        (
            "smb://user%3Bpassword=secret@host/share",
            "smb://user@host/share",
        ),
        (
            "sftp://user%3Asecret@host/caf%E9%20x.txt",
            "sftp://user@host/caf%E9%20x.txt",
        ),
        (
            "smb://user:secret@host/a%2Fb?x=%FF#f",
            "smb://user@host/a%2Fb?x=%FF#f",
        ),
    ] {
        assert_eq!(
            sanitize_uri_credentials(uri),
            Ok((
                sanitized.to_owned(),
                Some(UriCredentials {
                    username: "user".to_owned(),
                    domain: None,
                    password: "secret".to_owned(),
                }),
            )),
            "did not separate {uri:?}"
        );
    }
}

#[test]
fn smb_domain_users_stay_distinct_and_strip_only_embedded_secrets() {
    let alice = "smb://DOMAIN;alice@corp.local/share";
    let bob = "smb://DOMAIN;bob@corp.local/share";
    assert_eq!(
        sanitize_uri_credentials(alice),
        Ok((alice.to_owned(), None))
    );
    assert_eq!(sanitize_uri_credentials(bob), Ok((bob.to_owned(), None)));
    assert_eq!(validate_uri_credentials(alice), Ok(alice.to_owned()));
    assert_eq!(validate_uri_credentials(bob), Ok(bob.to_owned()));
    assert_ne!(
        validate_uri_credentials(alice).expect("alice"),
        validate_uri_credentials(bob).expect("bob")
    );
    assert_eq!(
        sanitize_uri_credentials("smb://DOMAIN;alice@büro.local/my share"),
        Ok(("smb://DOMAIN;alice@büro.local/my%20share".to_owned(), None))
    );

    for (uri, expected_sanitized, expected_password) in [
        (
            "smb://DOMAIN;alice:secret@corp.local/share",
            "smb://DOMAIN;alice@corp.local/share",
            "secret",
        ),
        (
            "smb://DOMAIN;alice%3Asecret@corp.local/share",
            "smb://DOMAIN;alice@corp.local/share",
            "secret",
        ),
        (
            "smb://DOMAIN;alice:pa:ss@corp.local/share",
            "smb://DOMAIN;alice@corp.local/share",
            "pa:ss",
        ),
        (
            "smb://DOMAIN;alice:@corp.local/share",
            "smb://DOMAIN;alice@corp.local/share",
            "",
        ),
        (
            "smb://DOMAIN;alice:secret@büro.local/share",
            "smb://DOMAIN;alice@büro.local/share",
            "secret",
        ),
    ] {
        assert_eq!(
            sanitize_uri_credentials(uri),
            Ok((
                expected_sanitized.to_owned(),
                Some(UriCredentials {
                    username: "alice".to_owned(),
                    domain: Some("DOMAIN".to_owned()),
                    password: expected_password.to_owned(),
                }),
            )),
            "did not sanitize SMB domain credentials in {uri:?}"
        );
    }

    for (uri, expected_sanitized, expected_user, expected_password) in [
        (
            "smb://DOMAIN;password=secret@corp.local/share",
            "smb://DOMAIN@corp.local/share",
            "DOMAIN",
            "secret",
        ),
        (
            "smb://DOMAIN;alice;foo=bar@corp.local/share",
            "smb://DOMAIN@corp.local/share",
            "DOMAIN",
            "",
        ),
        (
            "smb://DOMAIN:pw;alice@corp.local/share",
            "smb://DOMAIN@corp.local/share",
            "DOMAIN",
            "pw",
        ),
        (
            "smb://;alice@corp.local/share",
            "smb://corp.local/share",
            "",
            "",
        ),
        (
            "sftp://alice;auth=secret@host/path",
            "sftp://alice@host/path",
            "alice",
            "",
        ),
        (
            "dav://user;token=xyz@host/path",
            "dav://user@host/path",
            "user",
            "",
        ),
    ] {
        let (sanitized, credentials) =
            sanitize_uri_credentials(uri).unwrap_or_else(|err| panic!("{uri:?}: {err}"));
        assert_eq!(sanitized, expected_sanitized, "{uri:?}");
        assert!(!sanitized.contains("secret"), "{uri:?} leaked secret");
        assert!(!sanitized.contains("token"), "{uri:?} leaked token");
        assert_eq!(
            credentials,
            Some(UriCredentials {
                username: expected_user.to_owned(),
                domain: None,
                password: expected_password.to_owned(),
            }),
            "{uri:?}"
        );
    }
}

#[test]
fn credential_free_uris_are_accepted() {
    for uri in [
        "smb://host/share",
        "smb://user@host/share",
        "sftp://user@host:2222/path",
        "network:///",
        "sftp://host/share/%FF",
    ] {
        assert_eq!(
            validate_uri_credentials(uri),
            Ok(uri.to_owned()),
            "{uri:?} should be safe"
        );
    }
}

#[test]
fn sanitized_uris_keep_gio_percent_encoding() {
    for (uri, sanitized) in [
        ("trash:///caf%E9.txt", "trash:///caf%E9.txt"),
        ("sftp://host/share/a%2Fb", "sftp://host/share/a%2Fb"),
        ("smb://host/caf%C3%A9", "smb://host/caf%C3%A9"),
        ("smb://host/my share", "smb://host/my%20share"),
    ] {
        assert_eq!(
            sanitize_uri_credentials(uri),
            Ok((sanitized.to_owned(), None)),
            "{uri:?}"
        );
    }
}

#[test]
fn non_ascii_hosts_are_preserved_verbatim() {
    let long_mtp = format!("mtp://Xiaomi_{}_1/DCIM/", "X".repeat(70));
    for uri in [
        "mtp://OnePlus_%E4%B8%80%E5%8A%A0_Ace_5_Pro_9d231cfe/",
        "mtp://Phone%C2%A0X/DCIM/",
        long_mtp.as_str(),
        "sftp://büro.local/dir/file",
        "sftp://xn--bro-hoa.local@büro.local/path",
        "sftp://xn--bro-hoa.local@büro.local:2222/xn--bro-hoa.local",
    ] {
        assert_eq!(
            sanitize_uri_credentials(uri),
            Ok((uri.to_owned(), None)),
            "{uri:?}"
        );
    }
    assert_eq!(
        sanitize_uri_credentials("sftp://xn--bro-hoa.local:secret@büro.local:2222/path"),
        Ok((
            "sftp://xn--bro-hoa.local@büro.local:2222/path".to_owned(),
            Some(UriCredentials {
                username: "xn--bro-hoa.local".to_owned(),
                domain: None,
                password: "secret".to_owned(),
            }),
        )),
    );
    assert_eq!(
        sanitize_uri_credentials("sftp://a@b@c/x"),
        Ok(("sftp://a@b%40c/x".to_owned(), None)),
    );
    assert_eq!(
        sanitize_uri_credentials("smb://MY SERVER/share"),
        Ok(("smb://MY%20SERVER/share".to_owned(), None)),
    );
}

#[test]
fn preserving_host_rewrites_only_the_authority_host_span() {
    let input = "sftp://xn--bro-hoa.local@büro.local:2222/xn--bro-hoa.local";
    let dns_parsed = glib::Uri::parse(input, crate::model::GIO_URI_PARSE_FLAGS)
        .expect("DNS-parsed URI with matching punycode username and host");
    assert_eq!(
        dns_parsed.to_str(),
        "sftp://xn--bro-hoa.local@xn--bro-hoa.local:2222/xn--bro-hoa.local"
    );
    assert_eq!(
        super::to_str_preserving_host(input, &dns_parsed),
        input,
        "username and path matching the punycoded host must stay untouched"
    );

    let bracketed_input = "gphoto2://[usb:001,002]/DCIM";
    let placeholder = glib::Uri::parse(
        "gphoto2://strata-bracketed-device/DCIM",
        crate::model::GIO_URI_PARSE_FLAGS,
    )
    .expect("placeholder URI");
    assert_eq!(
        super::to_str_preserving_host(bracketed_input, &placeholder),
        bracketed_input
    );
}

#[test]
fn bracketed_usb_gvfs_device_uris_are_accepted_raw_and_percent_encoded() {
    for (input, expected) in [
        ("gphoto2://[usb:001,004]/", "gphoto2://[usb:001,004]/"),
        (
            "gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG",
            "gphoto2://[usb:001,004]/DCIM/100CANON/IMG_0001.JPG",
        ),
        (
            "gphoto2://%5Busb:001,004%5D/",
            "gphoto2://%5Busb:001,004%5D/",
        ),
        (
            "gphoto2://%5Busb%3A001%2C004%5D/DCIM/IMG_0001.JPG",
            "gphoto2://%5Busb%3A001%2C004%5D/DCIM/IMG_0001.JPG",
        ),
        ("mtp://[usb:002,005]/", "mtp://[usb:002,005]/"),
        (
            "mtp://[usb:002,005]/Internal%20storage/",
            "mtp://[usb:002,005]/Internal%20storage/",
        ),
        (
            "mtp://[usb:002,005]/Internal storage/",
            "mtp://[usb:002,005]/Internal%20storage/",
        ),
        (
            "mtp://%5Busb:002,005%5D/Internal%20storage/",
            "mtp://%5Busb:002,005%5D/Internal%20storage/",
        ),
        (
            "mtp://%5Busb%3A002%2C005%5D/",
            "mtp://%5Busb%3A002%2C005%5D/",
        ),
        ("afc://[usb:001,004]/", "afc://[usb:001,004]/"),
        ("obex://[AA:BB:CC:DD:EE:FF]/", "obex://[AA:BB:CC:DD:EE:FF]/"),
    ] {
        assert_eq!(
            sanitize_uri_credentials(input),
            Ok((expected.to_owned(), None)),
            "{input:?}"
        );
        assert_eq!(
            validate_uri_credentials(input),
            Ok(expected.to_owned()),
            "{input:?}"
        );
    }
}

#[test]
fn invalid_or_credentialed_bracketed_uris_are_rejected_and_ipv6_credentials_scrub() {
    for invalid in [
        "smb://[usb:001,004]/share",
        "smb://%5Busb:001,004%5D/share",
        "gphoto2://user:pass@[usb:001,004]/",
        "gphoto2://[user:pass@usb:001,004]/",
        "gphoto2://[]/",
        "gphoto2://[usb:001,004/",
        "gphoto2://[usb:001,004]extra/",
        "gphoto2://[usb:001,004]/bad%ZZ",
        "mtp://[usb:002%ZZ]/",
    ] {
        assert_eq!(
            sanitize_uri_credentials(invalid),
            Err(LocationValidationError::InvalidUri),
            "{invalid:?} should be rejected"
        );
    }
    assert_eq!(
        sanitize_uri_credentials("sftp://user:secret@[::1]:2222/path"),
        Ok((
            "sftp://user@[::1]:2222/path".to_owned(),
            Some(UriCredentials {
                username: "user".to_owned(),
                domain: None,
                password: "secret".to_owned(),
            }),
        ))
    );
}

#[test]
fn malformed_uris_fail_without_echoing_input() {
    assert_eq!(
        validate_uri_credentials("smb://user%ZZ@host/share"),
        Err(LocationValidationError::InvalidUri)
    );
    assert_eq!(
        LocationValidationError::InvalidUri.to_string(),
        "Enter a valid URI."
    );
}

#[test]
fn backend_unavailable_message_names_the_known_smb_package() {
    let message = backend_unavailable_message("smb://host/share");
    assert!(message.contains("smb://"));
    assert!(message.contains("gvfs-smb"));
}

#[test]
fn backend_unavailable_message_falls_back_for_unknown_schemes() {
    let message = backend_unavailable_message("afp://host/path");
    assert!(message.contains("afp://"));
    assert!(message.contains("distribution"));
}

#[test]
fn backend_unavailable_message_offers_candidate_packages_for_sftp() {
    let message = backend_unavailable_message("sftp://host.example:2222/home/user");
    assert!(message.contains("sftp://"));
    assert!(message.contains("gvfs-backends"));
    assert!(message.contains("distribution"));
    assert!(!message.contains("host.example"));
}

#[test]
fn default_fill_reports_unsupported_synchronously() {
    use super::{
        DirectoryEvent, FileSource, LoadHandle, MetadataOutcome, MetadataRequest, RequestId,
    };
    use crate::model::Location;
    use std::rc::Rc;
    use std::time::Duration;

    struct NoMetadata;
    impl FileSource for NoMetadata {
        fn validate_location(
            &self,
            _location: &Location,
        ) -> Result<(), super::LocationValidationError> {
            Ok(())
        }

        fn enumerate(
            &self,
            _request: super::DirectoryRequest,
            _emit: Rc<dyn Fn(DirectoryEvent)>,
        ) -> LoadHandle {
            LoadHandle::new(|| {})
        }
    }

    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let collected = events.clone();
    let _handle = NoMetadata.fill_metadata(
        MetadataRequest {
            id: RequestId(4),
            entries: Vec::new(),
            full: false,
            include_icon_details: false,
            time_budget: Duration::from_secs(1),
        },
        Rc::new(move |event| collected.borrow_mut().push(event)),
    );
    assert!(matches!(
        events.borrow().as_slice(),
        [DirectoryEvent::MetadataFinished {
            request_id: RequestId(4),
            outcome: MetadataOutcome::Unsupported,
        }]
    ));
}

#[test]
fn busy_device_failures_read_as_in_use() {
    use gio::IOErrorEnum;
    use glib::Error;
    for busy in [
        "Error ejecting /dev/sr0: eject: cannot open /dev/sr0: Device or resource busy",
        "Error mounting /dev/loop0 at /run/media/me/live: /dev/loop0 already mounted or mount point busy",
    ] {
        assert_eq!(
            gio_device_error_message(&Error::new(IOErrorEnum::Failed, busy)),
            "The item is in use"
        );
    }
    let labelled = "Error mounting /dev/sdb1 at /run/media/me/BUSYBOX: wrong fs type";
    assert_eq!(
        gio_device_error_message(&Error::new(IOErrorEnum::Failed, labelled)),
        labelled
    );
}
