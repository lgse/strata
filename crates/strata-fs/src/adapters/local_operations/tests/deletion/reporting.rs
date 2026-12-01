// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn deletion_error_summaries_and_messages_cover_all_failure_kinds() {
    use gio::IOErrorEnum as Io;
    let errs: Vec<_> = (1..=10).map(|i| format!("item-{i}: denied")).collect();
    let s = deletion_error_summary(&errs, true);
    assert!(s.starts_with("10 items could not be deleted") && s.contains("• item-8: denied"));
    assert!(!s.contains("• item-9: denied") && s.ends_with("… and 2 more items"));
    assert!(
        deletion_error_summary(&errs[..1], false).starts_with("1 item could not be moved to Trash")
    );
    assert!(
        operation_error_summary(&errs[..1], FailedAction::Restore)
            .starts_with("1 item could not be restored")
    );

    let e = |k, m| TrashError::from(glib::Error::new(k, m));
    for (err, retry, want) in [
        (
            e(Io::NotSupported, "x"),
            true,
            "f: This location doesn't support Trash.",
        ),
        (
            TrashError::permanent(glib::Error::new(Io::NotSupported, "raw")),
            false,
            "f: raw",
        ),
        (
            e(Io::PermissionDenied, "/tmp/secret: denied"),
            false,
            "f: Permission denied",
        ),
    ] {
        assert_eq!(
            (
                err.is_unsupported(),
                deletion_error_message("f", &err).as_str()
            ),
            (retry, want)
        );
    }
}

#[test]
fn deletion_blockers_fuse_trash_and_cancel_accounting() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Single-root blocker (with partial deletion notice), multi-root blocker, nested cleanup, and GIO blocked path.
    let fix = tempfile::tempdir()?;
    let (del, nested) = (fix.path().join("del"), fix.path().join("del/nested"));
    fs::create_dir_all(&nested)?;
    fs::write(nested.join("rm.txt"), b"x")?;
    let roots = ["first", "second"].map(|n| fix.path().join(n));
    for (r, k) in roots.iter().zip(["kept-a", "kept-b"]) {
        fs::create_dir_all(r.join(k))?;
    }
    let cleanup = fix.path().join("moved");
    fs::create_dir_all(cleanup.join("nested"))?;
    fs::write(cleanup.join("nested/blocked.txt"), b"keep")?;
    let _q = FsQuirks::install(
        fix.path(),
        Quirks {
            fail: ["nested", "kept-a", "kept-b", "blocked.txt"]
                .map(|n| (Op::Unlink, n, 0, rustix::io::Errno::ACCESS))
                .into(),
            ..Quirks::ext4()
        },
    );
    let ev = delete_and_wait(vec![directory_entry(&del)], true);
    let Some(OperationEvent::CompletedWithErrors {
        message,
        blocker,
        deleted_locations,
        ..
    }) = ev.last()
    else {
        panic!("{ev:?}");
    };
    assert!(
        message.contains("del/nested: Permission denied")
            && message.contains("Some entries were already deleted.")
    );
    assert!(deleted_locations.is_empty() && nested.is_dir() && !nested.join("rm.txt").exists());
    assert_eq!(
        *blocker,
        Some(crate::services::DeleteBlocker {
            root: del,
            child: "nested".into(),
            one_of_several: false
        })
    );

    let ev = delete_and_wait(roots.iter().map(|r| directory_entry(r)).collect(), true);
    assert!(
        matches!(ev.last(), Some(OperationEvent::CompletedWithErrors { blocker: Some(b), .. }) if b.root == roots[0] && b.child == Path::new("kept-a") && b.one_of_several)
    );
    assert!(
        perm_del(cleanup, None)
            .expect_err("err")
            .message()
            .contains("blocked.txt")
    );
    if !rustix::process::geteuid().is_root() {
        let fix = tempfile::tempdir()?;
        let (r, n) = (fix.path().join("d"), fix.path().join("d/n"));
        fs::create_dir_all(&n)?;
        fs::write(n.join("b"), b"k")?;
        fs::set_permissions(&n, fs::Permissions::from_mode(0o500))?;
        let e = glib::MainContext::default()
            .block_on(super::super::super::deletion::permanently_delete_counted(
                gio::File::for_path(&r),
                true,
                gio::Cancellable::new(),
                Deadline::default(),
            ))
            .expect_err("err");
        fs::set_permissions(&n, fs::Permissions::from_mode(0o700))?;
        assert!(
            e.child == Some("n/b".into()) && e.error.matches(gio::IOErrorEnum::PermissionDenied)
        );
    }

    // Refused trash is retryable & remembered only on FUSE.
    use crate::adapters::trash_support::{
        tests::{RefusingMount, leftover_trash},
        unsupported_reason_in,
    };
    for (fs_type, unsup) in [("fuse.sshfs", true), ("ext4", false)] {
        let root = tempfile::tempdir()?;
        let doomed = root.path().join("doomed.txt");
        fs::write(&doomed, b"d")?;
        let env = Rc::new(RefusingMount::at(root.path(), 7301, fs_type));
        let ev = Rc::new(RefCell::new(Vec::new()));
        let em = ev.clone();
        glib::MainContext::default().block_on(run_deletion_in(
            env.clone(),
            OperationRequestId(73),
            vec![DeletionTarget::from_entry(&file_entry(&doomed))],
            false,
            Rc::new(move |e| em.borrow_mut().push(e)),
            gio::Cancellable::new(),
        ));
        let ev = ev.borrow();
        let Some(OperationEvent::CompletedWithErrors {
            retryable_locations,
            has_non_retryable_failures,
            ..
        }) = ev.last()
        else {
            panic!("{ev:?}");
        };
        assert_eq!(
            (
                !retryable_locations.is_empty(),
                *has_non_retryable_failures,
                unsupported_reason_in(&env.mounts, &doomed).is_some(),
                leftover_trash(root.path()).exists()
            ),
            (unsup, !unsup, unsup, !unsup)
        );
    }

    // Cancelled delete counts only untouched items as not_attempted.
    let root = tempfile::tempdir()?;
    let [denied, cut, rest] = ["denied", "cut", "rest"].map(|n| root.path().join(n));
    fs::create_dir(&cut)?;
    for p in [&denied, &cut.join("in"), &rest] {
        fs::write(p, b"kept")?;
    }
    let cancel = gio::Cancellable::new();
    let c2 = cancel.clone();
    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            fail: vec![(Op::Stat, "denied", 0, rustix::io::Errno::ACCESS)],
            after: vec![(Op::Stat, "in", 0, Box::new(move || c2.cancel()))],
            ..Quirks::default()
        },
    );
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let targets = [
        file_entry(&denied),
        directory_entry(&cut),
        file_entry(&rest),
    ]
    .iter()
    .map(DeletionTarget::from_entry)
    .collect();
    glib::MainContext::default().block_on(super::super::super::run_deletion(
        OperationRequestId(1),
        targets,
        true,
        Rc::new(move |e| em.borrow_mut().push(e)),
        cancel,
    ));
    let ev = ev.borrow();
    let Some(OperationEvent::Cancelled { result, .. }) = ev.last() else {
        panic!("{ev:?}");
    };
    assert!(
        result.completed.is_empty() && denied.exists() && rest.exists() && !cut.join("in").exists()
    );
    assert_eq!(
        (&result.failed, &result.not_attempted),
        (
            &vec![Location::local(&denied), Location::local(&cut)],
            &vec![Location::local(&rest)],
        )
    );
    Ok(())
}
