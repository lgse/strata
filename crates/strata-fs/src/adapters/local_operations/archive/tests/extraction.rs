// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn provider_extraction_layouts_passwords_vfat_reports_cancel_and_cleanup()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;

    // Multi-root bundling with collisions, single-root re-extraction undo location, and .skill stem.
    let bundle = root.path().join("bundle.zip");
    write_zip_stored(&bundle, &[("a.txt", b"a"), ("dir/b.txt", b"b")])?;
    let td = tempfile::tempdir()?;
    fs::write(td.path().join("a.txt"), b"EXISTING")?;
    fs::write(td.path().join("bundle"), b"taken")?;
    std::os::unix::fs::symlink("missing", td.path().join("bundle (1)"))?;
    expect_extracted_as(
        &run_extraction(extract_request(1, &bundle, td.path())),
        "bundle (2)",
    );
    assert_eq!(fs::read(td.path().join("bundle (2)/a.txt"))?, b"a");
    assert_eq!(fs::read(td.path().join("a.txt"))?, b"EXISTING");

    let dest = root.path().join("dest");
    fs::create_dir(&dest)?;
    let note = root.path().join("note.zip");
    write_zip_stored(&note, &[("readme.txt", b"hi")])?;
    expect_extracted_as(
        &run_extraction(extract_request(2, &note, &dest)),
        "readme.txt",
    );
    let again = run_extraction(extract_request(3, &note, &dest));
    expect_extracted_as(&again, "readme (2).txt");
    assert!(matches!(
        again.last(),
        Some(OperationEvent::Extracted { created, .. })
            if created.as_slice() == [Location::local(dest.join("readme (2).txt"))]
    ));

    let skill = root.path().join("UPPER.SKILL");
    write_zip_stored(&skill, &[("alpha.txt", b"a"), ("beta.txt", b"b")])?;
    expect_extracted_as(&run_extraction(extract_request(4, &skill, &dest)), "UPPER");
    assert_eq!(entry_names(&dest.join("UPPER"))?, ["alpha.txt", "beta.txt"]);

    // Encrypted ZIP & 7z map to PasswordFailure::{Required, Incorrect} leaving destination empty.
    for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ] {
        let r = tempfile::tempdir()?;
        let s = r.path().join("f.txt");
        fs::write(&s, b"c")?;
        let arch = r.path().join(format!("secret.{}", format.extension()));
        super::super::write_compression_fixture(&arch, &[s], format, Some("pw"))?;
        for (pw, expected) in [
            (None, PasswordFailure::Required),
            (Some("wrong"), PasswordFailure::Incorrect),
        ] {
            let td = tempfile::tempdir()?;
            let req = ExtractRequest {
                password: pw.map(str::to_owned),
                ..extract_request(6, &arch, td.path())
            };
            let ev = run_extraction(req);
            assert!(matches!(
                ev.last(),
                Some(OperationEvent::Failed { message, password_failure: Some(k), .. })
                    if *k == expected && !message.contains("remain")
            ));
            assert!(entry_names(td.path())?.is_empty());
        }
    }

    // VFAT extraction emits ItemsReported before Extracted.
    let vroot = tempfile::tempdir()?;
    let varch = vroot.path().join("venv.tar.gz");
    write_members(
        &varch,
        ArchiveFormat::TarGz,
        &[
            FixtureMember::Directory {
                name: "10:00",
                mode: None,
                modified: None,
            },
            FixtureMember::File {
                name: "10:00/a.txt",
                contents: b"a",
                mode: None,
                modified: None,
            },
            FixtureMember::Symlink {
                name: "10:00/lnk",
                target: b"a.txt",
            },
        ],
    )?;
    let stick = vroot.path().join("stick");
    fs::create_dir(&stick)?;
    let _q = FsQuirks::install(&stick, Quirks::vfat());
    let ev = run_extraction(extract_request(7, &varch, &stick));
    let [
        ..,
        OperationEvent::ItemsReported { report, .. },
        OperationEvent::Extracted { .. },
    ] = ev.as_slice()
    else {
        panic!("{ev:?}");
    };
    assert_eq!(
        report.renamed,
        [RenamedItem {
            requested: Location::local(stick.join("10:00")),
            saved_as: Location::local(stick.join("10_00")),
            cause: RenameCause::Invalid,
        }]
    );
    assert_eq!(
        report.skipped,
        [SkippedItem {
            location: Location::local(stick.join("10_00/lnk")),
            kind: SpecialKind::Symlink
        }]
    );

    // Cancelling on ArchiveStarted reports pending outputs without writing files.
    let cdest = root.path().join("cdest");
    fs::create_dir(&cdest)?;
    let zip = root.path().join("content.zip");
    write_zip_stored(&zip, &[("first.bin", b"early"), ("second.txt", b"late")])?;
    let events = Rc::new(RefCell::new(Vec::new()));
    let emitted = events.clone();
    let slot: Rc<RefCell<Option<LoadHandle>>> = Rc::default();
    let cancel_slot = slot.clone();
    slot.replace(Some(LocalOperationProvider.extract(
        extract_request(11, &zip, &cdest),
        Rc::new(move |e| {
            if matches!(e, OperationEvent::ArchiveStarted { .. }) {
                drop(cancel_slot.borrow_mut().take().expect("handle"));
            }
            emitted.borrow_mut().push(e);
        }),
    )));
    while !events.borrow().iter().any(|e| {
        matches!(
            e,
            OperationEvent::Cancelled { .. }
                | OperationEvent::Extracted { .. }
                | OperationEvent::Failed { .. }
        )
    }) {
        glib::MainContext::default().iteration(true);
    }
    let res = events
        .borrow()
        .iter()
        .find_map(|e| match e {
            OperationEvent::Cancelled { result, .. } => Some(result.clone()),
            _ => None,
        })
        .expect("cancelled");
    assert!(
        res.completed.is_empty()
            && res.failed.is_empty()
            && res.affected_locations.contains(&Location::local(&cdest))
    );
    assert_eq!(
        res.not_attempted,
        [
            Location::local(cdest.join("first.bin")),
            Location::local(cdest.join("second.txt"))
        ]
    );
    assert!(cdest.read_dir()?.next().is_none());

    // Unextractable inputs report distinct errors without leaving output.
    const DAMAGED: &str = "This file is not a valid archive or is damaged.";
    let eroot = tempfile::tempdir()?;
    let (edest, unmade) = (
        eroot.path().join("destination"),
        eroot.path().join("unmade"),
    );
    fs::create_dir(&edest)?;
    for (name, expected) in [
        ("fake.zip", DAMAGED),
        ("missing.zip", "No such file"),
        ("unreadable.zip", "Permission denied"),
        ("destination.zip", "Not a folder"),
        ("unknown.iso", "Unsupported archive format"),
        ("folder.zip", "Not an archive: “folder.zip”"),
    ] {
        let arch = eroot.path().join(name);
        if name == "folder.zip" {
            fs::create_dir(&arch)?;
        } else if name == "destination.zip" {
            write_zip_stored(&arch, &[("file.txt", b"c")])?;
        } else if name != "missing.zip" {
            fs::write(&arch, b"not an archive")?;
        }
        if name == "unreadable.zip" {
            fs::set_permissions(&arch, fs::Permissions::from_mode(0o000))?;
        }
        let target = match name {
            "destination.zip" => &arch,
            "folder.zip" => &unmade,
            _ => &edest,
        };
        let ev = run_extraction(extract_request(434, &arch, target));
        assert!(
            matches!(ev.last(), Some(OperationEvent::Failed { message, password_failure: None, .. }) if message.contains(expected)),
            "{name}"
        );
        assert!(edest.read_dir()?.next().is_none() && !unmade.exists());
    }

    // Failure cleanup runs off UI thread (new & caller-created removed; pre-existing kept).
    let croot = tempfile::tempdir()?;
    let fake = croot.path().join("fake.zip");
    fs::write(&fake, b"not an archive")?;
    let leftover = croot.path().join("leftover");
    let steps = Arc::new(std::sync::Mutex::new(Vec::new()));
    let rec = |label: &'static str| {
        let s = steps.clone();
        Box::new(move || {
            s.lock()
                .expect("l")
                .push((label, crate::util::ui_thread::is_current()))
        }) as Box<dyn FnMut() + Send>
    };
    let _sc = FsQuirks::install(
        croot.path(),
        Quirks {
            before: vec![
                (Op::FolderStamp, "fake.zip", 0, rec("check")),
                (Op::Unlink, "leftover", 0, rec("cleanup")),
            ],
            ..Quirks::default()
        },
    );
    assert!(matches!(
        run_extraction(extract_request(908, &fake, &leftover)).last(),
        Some(OperationEvent::Failed { .. })
    ));
    assert!(
        !leftover.exists() && *steps.lock().expect("l") == [("check", false), ("cleanup", false)]
    );

    let (existing, caller_made) = (croot.path().join("existing"), croot.path().join("broken"));
    fs::create_dir(&existing)?;
    fs::write(existing.join("kept.txt"), b"kept")?;
    fs::create_dir(&caller_made)?;
    assert!(matches!(
        run_extraction(extract_request(909, &fake, &existing)).last(),
        Some(OperationEvent::Failed { .. })
    ));
    let made_req = ExtractRequest {
        created_destination: true,
        ..extract_request(910, &fake, &caller_made)
    };
    assert!(matches!(
        run_extraction(made_req).last(),
        Some(OperationEvent::Failed { .. })
    ));
    assert!(existing.join("kept.txt").exists() && !caller_made.exists());
    Ok(())
}
