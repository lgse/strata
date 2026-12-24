// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::{PlaintextEndpoint, plaintext_endpoint_to_confirm};

#[test]
fn plaintext_endpoints_cover_ftp_and_dav_only_without_credentials() {
    for (uri, expected) in [
        ("ftp://files.test/pub", Some("ftp://files.test")),
        ("FTP://Files.Test:21/pub", Some("ftp://files.test")),
        (
            "ftp://alice:secret@files.test:2121/",
            Some("ftp://files.test:2121"),
        ),
        (
            "dav://alice@dav.test/remote.php?token=x",
            Some("dav://dav.test"),
        ),
        ("dav://dav.test:8080#frag", Some("dav://dav.test:8080")),
        ("dav://[::1]/share", Some("dav://[::1]")),
        ("dav://[::1]:8080/share", Some("dav://[::1]:8080")),
        ("ftp:///pub", None),
        ("ftps://files.test/pub", None),
        ("davs://dav.test/share", None),
        ("sftp://files.test/home", None),
        ("smb://files.test/share", None),
    ] {
        let endpoint = PlaintextEndpoint::of(&Location::uri(uri));
        assert_eq!(
            endpoint.as_ref().map(PlaintextEndpoint::as_str),
            expected,
            "{uri}"
        );
    }
    assert_eq!(PlaintextEndpoint::of(&Location::local("/tmp")), None);
}

#[test]
fn acknowledging_one_plaintext_endpoint_never_covers_another_or_tls() {
    let ftp = Location::uri("ftp://alice@ack.test/pub");
    let endpoint = plaintext_endpoint_to_confirm(&ftp).expect("asks first");
    endpoint.acknowledge();
    for (uri, asks) in [
        ("ftp://bob@ACK.test:21/other", false),
        ("ftp://ack.test:2121/", true),
        ("dav://ack.test/", true),
        ("ftp://other.ack.test/", true),
        ("ftps://ack.test/", false),
        ("davs://ack.test/", false),
    ] {
        assert_eq!(
            plaintext_endpoint_to_confirm(&Location::uri(uri)).is_some(),
            asks,
            "{uri}"
        );
    }
    assert!(PlaintextEndpoint::of(&Location::uri("ftps://ack.test/")).is_none());
}
