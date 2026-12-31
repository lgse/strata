// SPDX-License-Identifier: MIT

use std::{error::Error, fs, io, io::Read, path::Path, sync::atomic::Ordering};

use super::{
    super::{
        ARCHIVE_TOO_LARGE_MESSAGE, ArchiveError, ArchiveMembers, ArchiveOutcome,
        MAX_ARCHIVE_ENTRIES, MemberContent, MemberMetadata, Picked,
    },
    Harness, Node, TestReader, assert_tree, file, unread,
};

#[test]
fn capacity_refusals_preflight_and_quota_accounting() -> Result<(), Box<dyn Error>> {
    let check_refusal = |space: Option<Option<u64>>,
                         name: &str,
                         payload: Option<&[u8]>,
                         declared: Option<u64>,
                         fragment: &str|
     -> Result<(), Box<dyn Error>> {
        let mut h = Harness::new()?;
        let mut s = match space {
            None => h.open()?,
            Some(avail) => h.open_with_bytes(avail)?,
        };
        let mut unread_r = unread("must not read");
        let mut bytes: &[u8];
        let reader: &mut dyn Read = match payload {
            Some(p) => {
                bytes = p;
                &mut bytes
            }
            None => &mut unread_r,
        };
        let res = s.extract_member(
            name,
            MemberContent::File(reader, declared),
            MemberMetadata::NONE,
        );
        let msg = s.finish_failed(res);
        assert!(
            msg.contains(fragment) && !msg.contains("remain in"),
            "{msg}"
        );
        assert_eq!(s.progress.load(Ordering::Relaxed), 0);
        assert_tree(s.destination, [])?;
        Ok(())
    };
    check_refusal(
        Some(Some(1024)),
        "overflow.txt",
        Some(b"abcdefgh"),
        Some(4),
        "declared 4 bytes but produced more",
    )?;
    check_refusal(
        None,
        "short.txt",
        Some(b"four"),
        Some(8),
        "declared 8 bytes but produced 4 bytes",
    )?;
    check_refusal(
        Some(Some(4)),
        "huge.txt",
        None,
        Some(8),
        "declared 8 B, but only 4 B is free",
    )?;
    check_refusal(
        Some(Some(4)),
        "payload.txt",
        Some(b"12345678"),
        None,
        "Not enough free space at the destination to extract “payload.txt” (4 B available)",
    )?;

    // Claimed-total preflight, second-member remaining-space preflight, and unreported-space bypass.
    let mut h = Harness::new()?;
    let mut s = h.open_with_bytes(Some(10))?;
    let res = s.preflight_claimed_size(100);
    let msg = s.finish_failed(res);
    assert!(
        msg.contains(
            "Archive declared size (100 B) exceeds the free space at the destination (10 B)"
        ) && !msg.contains("remain in")
    );

    let members = ArchiveMembers {
        files: [
            ("first.txt".into(), [0].into()),
            ("second.txt".into(), [0].into()),
        ]
        .into(),
        ..Default::default()
    };
    let mut h = Harness::new()?;
    let mut s = h.open_with_bytes(Some(10))?;
    s.picked = Some(Picked::new(&members)?);
    s.preflight_claimed_size(100)?;
    s.extract_file("first.txt", b"12345678")?;
    let mut r = unread("must not read");
    let res = s.extract_member(
        "second.txt",
        MemberContent::File(&mut r, Some(4)),
        MemberMetadata::NONE,
    );
    let msg = s.finish_failed(res);
    assert!(
        msg.contains("declared 4 B, but only 2 B is free") && msg.ends_with("remain in “archive”.")
    );
    assert_tree(s.destination, [("archive/first.txt", file(b"12345678"))])?;

    let mut h = Harness::new()?;
    let mut s = h.open_with_bytes(None)?;
    s.preflight_claimed_size(u128::MAX)?;
    s.extract_file("declared.txt", b"12345678")?;
    s.extract_member(
        "undeclared.txt",
        MemberContent::File(&mut &b"12345678"[..], None),
        MemberMetadata::NONE,
    )?;
    assert_eq!(
        s.finish_completed(Ok(()), Vec::new)?.as_deref(),
        Some("archive")
    );
    Ok(())
}

#[test]
fn cancellation_mid_copy_cleanup_and_pending_sanitization() -> Result<(), Box<dyn Error>> {
    // Duplicate-member cancellation reports renamed destinations; pre-cancelled member is never read.
    let mut h = Harness::new()?;
    fs::create_dir(h.destination.join("folder"))?;
    let mut s = h.open()?;
    s.extract_file("folder/same.txt", b"one")?;
    s.extract_file("folder/same.txt", b"two")?;
    s.cancelled.store(true, Ordering::Relaxed);
    let res = s.check_cancelled();
    let ArchiveOutcome::Cancelled {
        completed,
        failed,
        not_attempted,
    } = s.finish(res, Vec::new)?
    else {
        panic!("cancel")
    };
    assert!(
        completed == s.locations(&["archive/folder/same.txt", "archive/folder/same (2).txt"])
            && failed.is_empty()
            && not_attempted.is_empty()
    );

    let mut h = Harness::new()?;
    h.cancelled.store(true, Ordering::Relaxed);
    let mut s = h.open()?;
    let mut r = unread("must not read");
    let res = s.extract_member(
        "folder/member",
        MemberContent::File(&mut r, None),
        MemberMetadata::NONE,
    );
    assert_eq!(res, Err(ArchiveError::Cancelled));
    let ArchiveOutcome::Cancelled {
        completed,
        failed,
        not_attempted,
    } = s.finish(res, || vec!["known.txt".into()])?
    else {
        panic!("cancel")
    };
    assert!(
        completed.is_empty()
            && failed.is_empty()
            && not_attempted == s.locations(&["folder/member", "known.txt"])
    );
    assert_tree(s.destination, [])?;

    // Mid-copy cancellation removes partial file & preserves completed/existing files.
    let mut h = Harness::new()?;
    fs::write(h.destination.join("partial.txt"), b"original")?;
    let mut s = h.open()?;
    s.extract_file("done.txt", b"done")?;
    let cancelled = s.cancelled;
    let mut r = TestReader(|buf: &mut [u8]| {
        buf[..7].copy_from_slice(b"partial");
        cancelled.store(true, Ordering::Relaxed);
        Ok(7)
    });
    let res = s.extract_member(
        "partial.txt",
        MemberContent::File(&mut r, None),
        MemberMetadata::NONE,
    );
    let ArchiveOutcome::Cancelled {
        completed,
        failed,
        not_attempted,
    } = s.finish(res, || vec!["later.txt".into()])?
    else {
        panic!("cancel")
    };
    assert!(
        completed == s.locations(&["archive/done.txt"])
            && failed.is_empty()
            && not_attempted == s.locations(&["archive/partial.txt", "archive/later.txt"])
    );
    assert_tree(
        s.destination,
        [
            ("archive/done.txt", file(b"done")),
            ("partial.txt", file(b"original")),
        ],
    )?;

    // Read failure removes partial without cancellation.
    let mut h = Harness::new()?;
    let mut s = h.open()?;
    s.extract_file("done.txt", b"done")?;
    let mut first = true;
    let mut r = TestReader(|buf: &mut [u8]| {
        if !first {
            return Err(io::Error::other("broken stream"));
        }
        first = false;
        buf[..7].copy_from_slice(b"partial");
        Ok(7)
    });
    let res = s.extract_member(
        "partial.txt",
        MemberContent::File(&mut r, None),
        MemberMetadata::NONE,
    );
    assert_eq!(
        s.finish_failed(res),
        "broken stream. Extracted entries remain in “archive”."
    );
    assert_tree(s.destination, [("archive/done.txt", file(b"done"))])?;

    // Pending names are sanitized under archive folder without following destination symlinks.
    let mut h = Harness::new()?;
    fs::create_dir(h.destination.join("folder"))?;
    std::os::unix::fs::symlink("missing", h.destination.join("redirect"))?;
    let mut s = h.open()?;
    s.extract_file("folder/first.txt", b"done")?;
    s.cancelled.store(true, Ordering::Relaxed);
    let mut ur = unread("must not read");
    let res = s.extract_member(
        "folder/next.txt",
        MemberContent::File(&mut ur, None),
        MemberMetadata::NONE,
    );
    let ArchiveOutcome::Cancelled { not_attempted, .. } = s.finish(res, || {
        [
            r"folder\nested\later.txt",
            "redirect/child",
            "../outside",
            "/outside",
            "C:drive",
            "",
            ".",
        ]
        .map(str::to_owned)
        .to_vec()
    })?
    else {
        panic!("cancel");
    };
    assert_eq!(
        not_attempted,
        s.locations(&[
            "archive/folder/next.txt",
            "archive/folder/nested/later.txt",
            "archive/redirect/child",
            "archive/outside"
        ])
    );
    assert_tree(
        s.destination,
        [
            ("archive/folder/first.txt", file(b"done")),
            ("folder", Node::Dir),
            ("redirect", Node::Link(Path::new("missing").to_path_buf())),
        ],
    )?;
    Ok(())
}

#[test]
fn member_cap_counts_extracted_members_only() -> Result<(), Box<dyn Error>> {
    let mut h = Harness::new()?;
    let mut s = h.open()?;
    s.member_count = MAX_ARCHIVE_ENTRIES - 1;
    for _ in 0..4 {
        s.skip_member();
    }
    s.extract_file("one.txt", b"one")?;
    let res = s.extract_member("dir", MemberContent::Directory, MemberMetadata::NONE);
    let msg = s.finish_failed(res);
    assert!(msg.contains(ARCHIVE_TOO_LARGE_MESSAGE), "{msg}");
    assert_eq!(s.progress.load(Ordering::Relaxed), 5);
    assert_tree(s.destination, [("archive/one.txt", file(b"one"))])?;
    Ok(())
}
