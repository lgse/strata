// SPDX-License-Identifier: MIT

use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn trashed_report(root: &Path) -> Result<(PathBuf, PathBuf, PathBuf), Box<dyn Error>> {
    let trash = VolumeTrash::create(root)?;
    let item = trash.file("report");
    fs::create_dir_all(&item)?;
    fs::create_dir(root.join("Documents"))?;
    fs::write(item.join("notes.txt"), b"notes")?;
    trash.add_info("report", "Documents/report")?;
    Ok((
        item,
        trash.info("report"),
        root.canonicalize()?.join("Documents/report"),
    ))
}

#[test]
fn restore_keeps_unrestorable_changed_occupied_and_confined_trash_items()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Skipped socket or changed file stays in Trash (restore & merge undo).
    for (changed, merge_undo) in [(false, false), (true, false), (false, true)] {
        let fx = tempfile::tempdir()?;
        let (item, info, dest) = trashed_report(fx.path())?;
        let (name, cause) = if changed {
            ("notes.txt", KeptCause::Changed)
        } else {
            std::os::unix::net::UnixListener::bind(item.join("socket"))?;
            ("socket", KeptCause::Skipped(SpecialKind::Socket))
        };
        let mut q = Quirks {
            mount_type: Some(("ext4", "rw")),
            ..Quirks::without_placement()
        };
        if changed {
            q = with_before(
                q,
                Op::SyncFs,
                "*",
                writes(&item.join("notes.txt"), b"rewritten"),
            );
        }
        let _s = FsQuirks::install(fx.path(), q);
        let events = if merge_undo {
            let (ev, emit) = recording();
            let staged = RefCell::new(Some(RestoreEntry {
                source: Location::local(&item),
                display_name: "report".into(),
                original_target: Some(Location::local(&dest)),
                trash_info: Some(info.clone()),
                confirmed_destination: None,
                physical_path: Some(item.clone()),
            }));
            let lookup: StagedOriginalLookup = Rc::new(move |_, _| {
                let s = staged.borrow_mut().take();
                Box::pin(async move { s.ok_or_else(|| io_error("once")) })
            });
            glib::MainContext::default().block_on(run_merge_undo(
                OperationRequestId(504),
                (vec![], vec![Location::local(&dest)], HashMap::new()),
                emit,
                gio::Cancellable::new(),
                lookup,
            ));
            ev.take()
        } else {
            restore_entries(503, vec![trashed(&item, &dest, true)])
        };
        let kept: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                OperationEvent::ItemsReported { report, .. } => Some(report.kept_in_trash.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(
            matches!(events.last(), Some(OperationEvent::Restored { .. }))
                && kept
                    == [KeptItem {
                        location: Location::local(item.join(name)),
                        cause
                    }]
        );
        assert!(
            fs::symlink_metadata(item.join(name)).is_ok()
                && info.exists()
                && fs::read(dest.join("notes.txt"))? == b"notes"
        );
    }

    // Occupied dangling symlink preserves Trash; shared .Trash/<uid> restores; home trash fallback finds broken symlink & respects cancel.
    let fx = tempfile::tempdir()?;
    let dest = fx.path().join("report");
    symlink(fx.path().join("absent"), &dest)?;
    let (src, entry) = volume_trash_entry(fx.path(), "report", "report", b"original")?;
    let ev = restore_entries(
        502,
        vec![RestoreTrashItem {
            entry,
            destination: dest.clone(),
        }],
    );
    assert!(
        matches!(ev.last(), Some(OperationEvent::RestoreCompletedWithErrors { message, .. }) if message.contains("already exists"))
    );
    assert!(fs::read(&src)? == b"original" && fs::symlink_metadata(&dest).is_ok());

    let fx = tempfile::tempdir()?;
    let trash = VolumeTrash::at(
        fx.path()
            .join(".Trash")
            .join(rustix::process::getuid().as_raw().to_string()),
    )?;
    fs::create_dir(fx.path().join("Documents"))?;
    let (src, dest) = (trash.file("report"), fx.path().join("Documents/report"));
    fs::write(&src, b"original")?;
    trash.add_info("report", "Documents/report")?;
    let ev = restore_entries(502, vec![trashed(&src, &dest, false)]);
    assert!(
        matches!(ev.last(), Some(OperationEvent::Restored { .. }))
            && fs::read(&dest)? == b"original"
            && !src.exists()
            && !trash.info("report").exists()
    );

    let fx = tempfile::tempdir()?;
    let trash = VolumeTrash::at(fx.path().join("Trash"))?;
    let orig = fx.path().join("original report.txt");
    symlink("missing-target", trash.file("report.txt"))?;
    trash.add_info(
        "report.txt",
        &orig.display().to_string().replace(' ', "%20"),
    )?;
    let lookup = |c: &gio::Cancellable| {
        trash_entries_at(
            std::slice::from_ref(&trash.0),
            &HashSet::from([orig.clone()]),
            c,
            &HashMap::new(),
        )
    };
    assert_eq!(
        lookup(&gio::Cancellable::new())
            .get(&orig)
            .and_then(|r| r.as_ref().ok())
            .expect("ok")
            .source,
        Location::local(trash.file("report.txt"))
    );
    let cancel = gio::Cancellable::new();
    cancel.cancel();
    assert!(lookup(&cancel).is_empty());

    // Confirmation mismatch, physical_source via thumbnail_path, and cross-device confinement.
    for (use_uri, bad_confirm) in [(false, true), (true, false)] {
        let fx = tempfile::tempdir()?;
        fs::create_dir_all(fx.path().join("Documents"))?;
        let (src, mut entry) =
            volume_trash_entry(fx.path(), "report.txt", "Documents/report.txt", b"notes")?;
        let dest = fx.path().canonicalize()?.join("Documents/report.txt");
        if use_uri {
            entry.location = Location::uri("trash:///report.txt");
            entry.thumbnail_path = Some(src.clone());
        }
        let tgt = if bad_confirm {
            dest.with_file_name("other.txt")
        } else {
            dest.clone()
        };
        let ev = restore_entries(
            479,
            vec![RestoreTrashItem {
                entry,
                destination: tgt,
            }],
        );
        if bad_confirm {
            assert!(
                matches!(ev.last(), Some(OperationEvent::RestoreCompletedWithErrors { message, .. }) if message.contains("no longer matches the confirmed destination"))
            );
            assert!(src.exists() && !dest.exists());
        } else {
            assert!(
                matches!(ev.last(), Some(OperationEvent::Restored { .. }))
                    && fs::read(&dest)? == b"notes"
                    && !src.exists()
            );
        }
    }
    if let Some((home, stick)) =
        crate::test_support::distinct_device_dirs("restore_volume_confinement")
    {
        let dest = home.path().join(".config/autostart/payload.desktop");
        let (src, entry) = volume_trash_entry(
            stick.path(),
            "payload",
            &dest.to_string_lossy(),
            b"attacker",
        )?;
        let ev = restore_entries(
            478,
            vec![RestoreTrashItem {
                entry,
                destination: dest.clone(),
            }],
        );
        assert!(
            matches!(ev.last(), Some(OperationEvent::RestoreCompletedWithErrors { message, .. }) if message.contains("outside the trash volume"))
        );
        assert!(fs::read(&src)? == b"attacker" && !dest.exists());
    }

    // Hard-linked files sharing names across sibling trashed folders are both restored whole.
    let fx = tempfile::tempdir()?;
    let trash = VolumeTrash::create(fx.path())?;
    let ns = ["daily.0", "daily.1"];
    fs::create_dir(fx.path().join("Backups"))?;
    for n in ns {
        fs::create_dir_all(trash.file(n))?;
        trash.add_info(n, &format!("Backups/{n}"))?;
    }
    fs::write(trash.file("daily.0/notes.txt"), b"notes")?;
    fs::hard_link(
        trash.file("daily.0/notes.txt"),
        trash.file("daily.1/notes.txt"),
    )?;
    let (copied, gave_up) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (cw, gu) = (copied.clone(), gave_up.clone());
    let wait_racer: Racer = Box::new(move || {
        let dl = Instant::now() + Duration::from_secs(20);
        while cw.load(Ordering::SeqCst) < 2 {
            if Instant::now() > dl {
                gu.store(true, Ordering::SeqCst);
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
    });
    let after: Vec<_> = (0..2)
        .map(|_| {
            let c = copied.clone();
            (
                Op::Close,
                "notes.txt",
                0,
                Box::new(move || {
                    c.fetch_add(1, Ordering::SeqCst);
                }) as Racer,
            )
        })
        .collect();
    let _s = FsQuirks::install(
        fx.path(),
        Quirks {
            mount_type: Some(("ext4", "rw")),
            before: vec![(Op::SyncFs, "*", 0, wait_racer)],
            after,
            ..Quirks::without_placement()
        },
    );
    let dest = fx.path().canonicalize()?.join("Backups");
    let ev = restore_entries(
        507,
        ns.iter()
            .map(|n| trashed(&trash.file(n), &dest.join(n), true))
            .collect(),
    );
    assert!(
        !gave_up.load(Ordering::SeqCst)
            && matches!(ev.last(), Some(OperationEvent::Restored { .. }))
    );
    assert!(
        fs::read_dir(trash.0.join("files"))?.count() == 0
            && ns
                .iter()
                .all(|n| fs::read(dest.join(n).join("notes.txt")).unwrap_or_default() == b"notes")
    );
    Ok(())
}
