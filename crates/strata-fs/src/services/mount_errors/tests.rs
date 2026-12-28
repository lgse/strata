// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::{
    mount_error_is_authentication_failure, mount_error_is_cancelled, mount_failure_message,
    mount_result_is_ok, share_disconnect_failure_message, trust_question_result,
    unsupported_message,
};

#[test]
fn mount_errors_classify_auth_cancel_host_key_and_localized_guidance() {
    use gio::IOErrorEnum as E;
    let smb = Location::uri("smb://server/share");
    let sftp = Location::uri("sftp://server/home");
    let admin = Location::uri("admin:///root");
    let local = Location::local("/tmp");

    let denied = glib::Error::new(E::PermissionDenied, "Permission denied");
    let auth_text = glib::Error::new(E::Failed, "Authentication failed");
    assert!(mount_error_is_authentication_failure(&smb, &denied));
    assert!(mount_error_is_authentication_failure(&sftp, &auth_text));
    assert!(!mount_error_is_authentication_failure(&local, &denied));
    assert!(!mount_error_is_authentication_failure(&admin, &denied));
    assert_eq!(mount_failure_message(&admin, &denied), None);

    for code in [E::Cancelled, E::FailedHandled] {
        let err = glib::Error::new(code, "Cancelled");
        assert!(mount_error_is_cancelled(&err) && mount_failure_message(&smb, &err).is_none());
    }
    let declined = trust_question_result(Err(glib::Error::new(E::Failed, "Login cancelled")), true)
        .expect_err("err");
    assert!(
        mount_error_is_cancelled(&declined) && mount_failure_message(&sftp, &declined).is_none()
    );
    assert!(mount_result_is_ok(&Ok(())));
    assert!(mount_result_is_ok(&Err(glib::Error::new(
        E::AlreadyMounted,
        "Already mounted"
    ))));

    let host_key = glib::Error::new(E::PermissionDenied, "Host key verification failed.");
    assert!(!mount_error_is_authentication_failure(&sftp, &host_key));
    assert!(
        mount_failure_message(&sftp, &host_key)
            .expect("ok")
            .contains("host key")
    );

    for (code, raw, expected) in [
        (E::NotSupported, "Operation not supported", "gvfs-smb"),
        (
            E::HostNotFound,
            "Name or service not known",
            "couldn’t be found",
        ),
        (
            E::ConnectionRefused,
            "Connection refused",
            "refused the connection",
        ),
        (E::TimedOut, "Timed out", "timed out"),
        (E::HostUnreachable, "No route to host", "unreachable"),
        (E::Failed, "Connection failed", "server is running"),
        (
            E::Failed,
            "Failed to mount Windows share: Connection refused",
            "refused the connection",
        ),
        (
            E::Failed,
            "Failed to retrieve share list from server: No route to host",
            "unreachable",
        ),
    ] {
        let msg = mount_failure_message(&smb, &glib::Error::new(code, raw)).expect("ok");
        assert!(msg.contains(expected), "{expected:?} not in {msg:?}");
    }

    let davs = Location::uri("davs://alice@dav.example/share");
    for error in [
        glib::Error::new(
            gio::TlsError::BadCertificate,
            "Unacceptable TLS certificate",
        ),
        glib::Error::new(E::Failed, "HTTP Error: Unacceptable TLS certificate"),
        glib::Error::new(E::PermissionDenied, "Certificate verification failed"),
        glib::Error::new(gio::TlsError::NotTls, "Not TLS"),
        glib::Error::new(E::Failed, "TLS handshake failed"),
        glib::Error::new(gio::TlsError::CertificateRequired, "Certificate required"),
    ] {
        assert!(
            !mount_error_is_authentication_failure(&davs, &error),
            "{error}"
        );
        let msg = mount_failure_message(&davs, &error).expect("never silent");
        assert!(
            ["certificate", "secure connection"]
                .iter()
                .any(|reason| msg.contains(reason))
                && !msg.contains("dav.example"),
            "{msg:?}"
        );
    }

    // An address that mentions TLS or certificates is not a TLS failure.
    for (uri, code, raw, signs_in, expected) in [
        (
            "smb://nas/certificates",
            E::PermissionDenied,
            "Failed to mount certificates: Permission denied",
            true,
            None,
        ),
        (
            "davs://certificates.example/share",
            E::PermissionDenied,
            "certificates.example: Permission denied",
            true,
            None,
        ),
        (
            "ftps://tls.example/pub",
            E::HostNotFound,
            "Error resolving “tls.example”: Name or service not known",
            false,
            Some("couldn’t be found"),
        ),
        (
            "ftps://tls.example/pub",
            E::Failed,
            "Could not connect to tls.example: Connection refused",
            false,
            Some("refused the connection"),
        ),
    ] {
        let (location, error) = (Location::uri(uri), glib::Error::new(code, raw));
        assert_eq!(
            mount_error_is_authentication_failure(&location, &error),
            signs_in,
            "{raw}"
        );
        if let Some(expected) = expected {
            let msg = mount_failure_message(&location, &error).expect("never silent");
            assert!(msg.contains(expected), "{expected:?} not in {msg:?}");
        }
    }

    // The WebDAV backend passes on the resolver's own error domain.
    let unresolved = glib::Error::new(gio::ResolverError::NotFound, "Name or service not known");
    let msg = mount_failure_message(&davs, &unresolved).expect("never silent");
    assert!(msg.contains("couldn’t be found"), "{msg:?}");

    for (uri, has_backend, expected) in [
        ("ftps://host/pub", true, "secure connection"),
        ("ftps://host/pub", false, "isn't installed"),
    ] {
        let msg = unsupported_message(&Location::uri(uri), uri, has_backend);
        assert!(msg.contains(expected), "{expected:?} not in {msg:?}");
    }
}

#[test]
fn a_failed_disconnect_is_worded_by_strata_and_never_quotes_the_backend() {
    use gio::IOErrorEnum as E;
    for (code, raw, expected) in [
        (E::Busy, "File system is busy", "in use"),
        (E::Failed, "umount: target is busy", "in use"),
        (E::TimedOut, "timeout", "timed out"),
        (E::PermissionDenied, "no", "Permission denied"),
        (
            E::Failed,
            "sftp://alice@nas.test/ went wrong",
            crate::services::UNEXPECTED_SYSTEM_ERROR,
        ),
    ] {
        let message = share_disconnect_failure_message(&glib::Error::new(code, raw));
        assert!(message.contains(expected), "{raw}: {message}");
        assert!(!message.contains("nas.test"), "{message}");
    }
}
