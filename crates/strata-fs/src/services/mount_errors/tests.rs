// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::{
    mount_error_is_authentication_failure, mount_error_is_cancelled, mount_failure_message,
    mount_result_is_ok, trust_question_result,
};

#[test]
fn remote_permission_denials_are_treated_as_authentication_failures() {
    let smb = Location::uri("smb://server/share");
    let sftp = Location::uri("sftp://server/home");
    let local = Location::local("/tmp");

    let denied = glib::Error::new(gio::IOErrorEnum::PermissionDenied, "Permission denied");
    let auth_text = glib::Error::new(gio::IOErrorEnum::Failed, "Authentication failed");
    assert!(mount_error_is_authentication_failure(&smb, &denied));
    assert!(mount_error_is_authentication_failure(&sftp, &auth_text));
    assert!(!mount_error_is_authentication_failure(&local, &denied));
}

#[test]
fn refused_polkit_prompt_neither_asks_for_credentials_nor_reports_an_error() {
    let admin = Location::uri("admin:///root");
    let denied = glib::Error::new(gio::IOErrorEnum::PermissionDenied, "Not authorized");
    assert!(!mount_error_is_authentication_failure(&admin, &denied));
    assert_eq!(mount_failure_message(&admin, &denied), None);
}

#[test]
fn cancelling_mount_or_declining_trust_produces_no_error_message() {
    let smb = Location::uri("smb://server/share");
    for code in [gio::IOErrorEnum::Cancelled, gio::IOErrorEnum::FailedHandled] {
        let error = glib::Error::new(code, "Cancelled");
        assert!(mount_error_is_cancelled(&error));
        assert_eq!(mount_failure_message(&smb, &error), None);
    }

    let backend_failure = Err(glib::Error::new(
        gio::IOErrorEnum::Failed,
        "Login cancelled",
    ));
    let declined = trust_question_result(backend_failure, true)
        .expect_err("declined trust converts to cancelled");
    assert!(mount_error_is_cancelled(&declined));
    assert_eq!(
        mount_failure_message(&Location::uri("sftp://server/home"), &declined),
        None
    );

    assert!(mount_result_is_ok(&Ok(())));
    assert!(mount_result_is_ok(&Err(glib::Error::new(
        gio::IOErrorEnum::AlreadyMounted,
        "Already mounted",
    ))));
}

#[test]
fn host_key_rejection_reports_verification_guidance_without_reopening_credentials() {
    let sftp = Location::uri("sftp://server/home");
    let error = glib::Error::new(
        gio::IOErrorEnum::PermissionDenied,
        "Host key verification failed.",
    );
    assert!(!mount_error_is_authentication_failure(&sftp, &error));
    let message = mount_failure_message(&sftp, &error).expect("host key guidance");
    assert!(message.contains("host key"), "{message}");
}

#[test]
fn transport_and_backend_errors_produce_localized_guidance() {
    let smb = Location::uri("smb://server/share");
    let cases = [
        (
            glib::Error::new(gio::IOErrorEnum::NotSupported, "Operation not supported"),
            "gvfs-smb",
        ),
        (
            glib::Error::new(gio::IOErrorEnum::HostNotFound, "Name or service not known"),
            "couldn’t be found",
        ),
        (
            glib::Error::new(gio::IOErrorEnum::ConnectionRefused, "Connection refused"),
            "refused the connection",
        ),
        (
            glib::Error::new(gio::IOErrorEnum::TimedOut, "Timed out"),
            "timed out",
        ),
        (
            glib::Error::new(gio::IOErrorEnum::HostUnreachable, "No route to host"),
            "unreachable",
        ),
        (
            glib::Error::new(gio::IOErrorEnum::Failed, "Connection failed"),
            "server is running",
        ),
        (
            glib::Error::new(
                gio::IOErrorEnum::Failed,
                "Failed to mount Windows share: Connection refused",
            ),
            "refused the connection",
        ),
        (
            glib::Error::new(
                gio::IOErrorEnum::Failed,
                "Failed to retrieve share list from server: No route to host",
            ),
            "unreachable",
        ),
    ];
    for (error, expected) in cases {
        let message = mount_failure_message(&smb, &error).expect("failure message");
        assert!(
            message.contains(expected),
            "expected {expected:?} in {message:?} for {error}"
        );
    }
}
