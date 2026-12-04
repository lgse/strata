// SPDX-License-Identifier: MIT

use std::io;

use super::NetworkError;

#[test]
fn network_errors_map_ureq_unwrap_body_io_and_strip_errno_suffix() {
    for (err, expected) in [
        (
            ureq::Error::Io(io::Error::from_raw_os_error(libc::ECONNREFUSED)),
            "The connection was refused",
        ),
        (
            ureq::Error::Io(io::Error::from_raw_os_error(libc::ENETUNREACH)),
            "The network is unreachable",
        ),
        (
            ureq::Error::Io(io::Error::other(
                "failed to lookup address information: Name or service not known",
            )),
            "Could not find the server",
        ),
        (ureq::Error::HostNotFound, "Could not find the server"),
        (ureq::Error::StatusCode(404), "The server returned HTTP 404"),
    ] {
        assert_eq!(NetworkError::from_ureq(&err).message(), expected);
    }

    assert_eq!(
        NetworkError::from_io(&ureq::Error::ConnectionFailed.into_io()).message(),
        "Could not connect to the server"
    );

    let NetworkError::Detail { text } =
        NetworkError::from_io(&io::Error::from_raw_os_error(libc::EPROTO))
    else {
        panic!("expected Detail");
    };
    assert!(!text.contains("os error"), "{text}");
}
