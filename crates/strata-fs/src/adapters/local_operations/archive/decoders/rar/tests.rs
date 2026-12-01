// SPDX-License-Identifier: MIT

use super::*;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn stream_error_and_member_body_preserve_failure_kind() {
    let yes = AtomicBool::new(true);
    let no = AtomicBool::new(false);
    let req = "A password is required to extract this archive.";
    let bad = "The password may be incorrect.";
    let inv = "This file is not a valid archive or is damaged.";

    assert_eq!(
        stream_error(Failure::from("unrelated"), None, &yes),
        ArchiveError::Cancelled
    );
    assert_eq!(
        stream_error(
            Failure::from("Operation cancelled"),
            Some(ArchiveError::PasswordRequired("m".into())),
            &yes
        ),
        ArchiveError::Cancelled
    );
    for (failure, member_err, expected) in [
        (Failure::from(inv), None, ArchiveError::Failed(inv.into())),
        (
            Failure::new(FailureKind::PasswordRequired, req),
            None,
            ArchiveError::PasswordRequired(req.into()),
        ),
        (
            Failure::new(FailureKind::IncorrectPassword, bad),
            None,
            ArchiveError::IncorrectPassword(bad.into()),
        ),
        (
            Failure::from(bad),
            Some(ArchiveError::IncorrectPassword(bad.into())),
            ArchiveError::IncorrectPassword(bad.into()),
        ),
    ] {
        assert_eq!(
            stream_error(failure.clone(), member_err, &no),
            expected,
            "{failure:?}"
        );
    }

    let required = Failure::new(FailureKind::PasswordRequired, req);
    let mut stream = Vec::new();
    crate::rar_extraction::write_file_failed(&mut stream, &required).expect("fixture");
    let mut reader = std::io::Cursor::new(stream);
    let mut body = crate::rar_extraction::FileBody::new(&mut reader, 4);
    let err = MemberBody(&mut body)
        .read(&mut [0; 4])
        .expect_err("failed trailer");
    assert_eq!(
        crate::adapters::local_operations::archive::archive_read_failed(err),
        ArchiveError::PasswordRequired(required.message)
    );
}

#[test]
fn wire_metadata_maps_to_member_metadata() {
    let at = |s| Some(UNIX_EPOCH + Duration::from_secs(s));
    let dos_local = glib::DateTime::from_local(2015, 8, 7, 17, 21, 8.0)
        .expect("valid")
        .to_unix();
    for (mode, modified, expected) in [
        (None, None, None),
        (
            Some(0o100_644),
            Some(WireTime::FileTime(130_834_416_680_000_000)),
            at(1_438_968_068),
        ),
        (
            None,
            Some(WireTime::DosLocal(0x4707_8AA4)),
            at(dos_local.try_into().expect("after 1970")),
        ),
        (None, Some(WireTime::FileTime(1)), None),
    ] {
        assert_eq!(
            member_metadata(WireMetadata { mode, modified }, false),
            MemberMetadata {
                mode,
                modified: expected
            }
        );
    }
    for (mode, dir, applied) in [
        (0o040_755, true, true),
        (0o040_755, false, false),
        (0o100_644, true, false),
        (0o120_777, false, false),
    ] {
        assert_eq!(
            member_metadata(
                WireMetadata {
                    mode: Some(mode),
                    modified: None
                },
                dir
            )
            .mode,
            applied.then_some(mode),
            "{mode:o}"
        );
    }
}
