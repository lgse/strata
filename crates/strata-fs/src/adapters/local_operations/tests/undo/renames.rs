// SPDX-License-Identifier: MIT

use super::*;

fn expect_renamed(events: &[OperationEvent], path: &Path, orig: u64) {
    assert!(
        matches!(events, [OperationEvent::Renamed { .. }]),
        "{events:?}"
    );
    assert_eq!(inode(path), orig);
}

fn rename_entry(entry: FileEntry, new_name: &str) -> Vec<OperationEvent> {
    settle(|emit| {
        LocalOperationProvider.rename(
            RenameRequest {
                id: OperationRequestId(48),
                entry,
                new_name: new_name.into(),
            },
            emit,
        )
    })
}

#[test]
fn rename_and_undo_preserve_bytes_handle_conflicts_cancel_and_fallbacks()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (od, cd) = (root.path().join("orig"), root.path().join("cur"));
    fs::create_dir(&od)?;
    fs::create_dir(&cd)?;

    // Non-UTF-8 raw bytes preserved across undo rename.
    let raw = OsString::from_vec(b"original-\xff.txt".to_vec());
    let (orig, cur) = (od.join(&raw), cd.join("renamed.txt"));
    fs::write(&cur, b"contents")?;
    assert!(matches!(
        undo_rename(43, &cur, &orig).last(),
        Some(OperationEvent::Renamed { .. })
    ));
    assert!(
        !cur.exists() && fs::read(&orig)? == b"contents" && orig.file_name().expect("ok") == raw
    );

    // Conflict keeps occupant; dropping handle cancels; retry succeeds.
    let (o2, c2) = (od.join("item.txt"), cd.join("r2.txt"));
    fs::write(&o2, b"occupant")?;
    fs::write(&c2, b"renamed")?;
    assert!(
        matches!(
            undo_rename(44, &c2, &o2).last(),
            Some(OperationEvent::Failed { .. })
        ) && fs::read(&o2)? == b"occupant"
    );
    fs::remove_file(&o2)?;
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let req = UndoRenameRequest {
        id: OperationRequestId(45),
        current: Location::local(&c2),
        original: Location::local(&o2),
    };
    drop(LocalOperationProvider.undo_rename(req, Rc::new(move |e| em.borrow_mut().push(e))));
    drive_until_rename_settles(&ev);
    assert!(matches!(ev.borrow().last(), Some(OperationEvent::Cancelled { .. })) && c2.exists());
    assert!(matches!(
        undo_rename(44, &c2, &o2).last(),
        Some(OperationEvent::Renamed { .. })
    ));

    // Fallback rungs (without_rename_flags, ntfs-3g cut name) keep inode across rename & undo.
    let ntfs = || Quirks {
        rename_flags: Support::Rejected(Errno::INVAL),
        ..Quirks::ntfs_3g()
    };
    let cut = "x".repeat(240);
    for (preset, name, folder) in [
        (Quirks::without_rename_flags as Preset, "renamed", false),
        (ntfs, cut.as_str(), true),
    ] {
        let root = tempfile::tempdir()?;
        let _s = FsQuirks::install(root.path(), preset());
        let (src, ren) = (root.path().join("item"), root.path().join(name));
        if folder {
            fs::create_dir(&src)?;
        } else {
            fs::write(&src, b"d")?;
        }
        let orig = inode(&src);
        expect_renamed(&rename(&src, name), &ren, orig);
        expect_renamed(&undo_rename(47, &ren, &src), &src, orig);
        assert_eq!(names(root.path())?, ["item"]);
    }
    Ok(())
}

#[test]
fn typed_name_refusals_raced_renames_and_case_only_renames() -> Result<(), Box<dyn Error>> {
    use super::super::super::{NameKept, restore_name};
    let _serial = serial()?;

    // Native mount refusal (vfat) vs allowed (ext4) and GDummyFile missing backend.
    for (preset, refused) in [(Quirks::vfat as Preset, true), (Quirks::ext4, false)] {
        let root = tempfile::tempdir()?;
        let item = root.path().join("item");
        fs::write(&item, b"d")?;
        let _s = FsQuirks::install(root.path(), preset());
        let ev = rename_entry(file_entry(&item), "a:b");
        if refused {
            assert!(failure(&ev).contains("can’t contain") && names(root.path())? == ["item"]);
        } else {
            assert!(
                matches!(ev.as_slice(), [OperationEvent::Renamed { .. }])
                    && names(root.path())? == ["a:b"]
            );
        }
    }
    let uri = "smb://server/share/item.txt";
    let unsupported = crate::services::backend_unavailable_message(uri);
    let entry = FileEntry {
        location: Location::uri(uri),
        ..file_entry(Path::new("/share/item.txt"))
    };
    let given = glib::MainContext::default().block_on(restore_name(
        &Location::uri(uri),
        &Location::uri("smb://server/share/item:1.txt"),
    ));
    assert_eq!(failure(&rename_entry(entry, "r.txt")), unsupported);
    assert!(
        matches!(&given, Err(NameKept::Failed(e)) if *e == crate::services::error_detail(unsupported.clone()))
    );

    // Raced concurrent creation never clobbers arrival.
    let root = tempfile::tempdir()?;
    let (src, taken) = (root.path().join("item.txt"), root.path().join("new.txt"));
    fs::write(&src, b"mine")?;
    let r = taken.clone();
    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            before: vec![(
                Op::Rename,
                "new.txt",
                0,
                Box::new(move || fs::write(&r, b"theirs").expect("ok")),
            )],
            ..Quirks::default()
        },
    );
    assert_eq!(
        failure(&rename(&src, "new.txt")),
        "\u{201c}new.txt\u{201d} already exists"
    );
    assert!(fs::read(&src)? == b"mine" && fs::read(&taken)? == b"theirs");

    // Case-only rename roundtrips inode, or reports stranded path on double failure.
    let root = tempfile::tempdir()?;
    let (src, ren) = (
        root.path().join("report.txt"),
        root.path().join("Report.txt"),
    );
    fs::write(&src, b"data")?;
    let orig = inode(&src);
    {
        let _s = FsQuirks::install(
            root.path(),
            Quirks {
                case_insensitive: true,
                ..Quirks::default()
            },
        );
        expect_renamed(&rename(&src, "Report.txt"), &ren, orig);
        expect_renamed(&undo_rename(47, &ren, &src), &src, orig);
    }
    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            case_insensitive: true,
            fail: vec![
                (Op::Rename, "Report.txt", 1, Errno::IO),
                (Op::Rename, "report.txt", 1, Errno::IO),
            ],
            ..Quirks::default()
        },
    );
    let msg = failure(&rename(&src, "Report.txt"));
    let [originals] = names(root.path())?.try_into().map_err(|_| "one")?;
    assert!(
        originals.starts_with(".strata-originals-")
            && inode(&root.path().join(&originals).join("report.txt")) == orig
    );
    assert!(msg.contains(&format!("{originals}/report.txt")));
    Ok(())
}
