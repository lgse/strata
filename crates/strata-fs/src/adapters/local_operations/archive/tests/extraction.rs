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

#[test]
fn single_compressed_files_extract_conflict_corrupt_and_cancel() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;

    for (suffix, compression) in [
        ("gz", crate::model::ArchiveCompression::Gzip),
        ("xz", crate::model::ArchiveCompression::Xz),
        ("zst", crate::model::ArchiveCompression::Zstd),
        ("bz2", crate::model::ArchiveCompression::Bzip2),
    ] {
        let case = tempfile::tempdir()?;
        let archive = case.path().join(format!("notes.txt.{suffix}"));
        fs::write(&archive, compress_bytes(b"decompressed", compression)?)?;
        let dest = case.path().join("out");
        fs::create_dir(&dest)?;
        let events = run_extraction(extract_request(30, &archive, &dest));
        expect_extracted_as(&events, "notes.txt");
        assert_eq!(fs::read(dest.join("notes.txt"))?, b"decompressed");
    }

    let conflict_case = tempfile::tempdir()?;
    let archive = conflict_case.path().join("notes.txt.xz");
    fs::write(
        &archive,
        compress_bytes(b"new", crate::model::ArchiveCompression::Xz)?,
    )?;
    let dest = conflict_case.path().join("out");
    fs::create_dir(&dest)?;
    fs::write(dest.join("notes.txt"), b"existing")?;
    let events = run_extraction(extract_request(31, &archive, &dest));
    expect_extracted_as(&events, "notes (2).txt");
    assert_eq!(fs::read(dest.join("notes.txt"))?, b"existing");
    assert_eq!(fs::read(dest.join("notes (2).txt"))?, b"new");

    for (index, (suffix, compression)) in [
        ("xz", crate::model::ArchiveCompression::Xz),
        ("zst", crate::model::ArchiveCompression::Zstd),
        ("bz2", crate::model::ArchiveCompression::Bzip2),
    ]
    .into_iter()
    .enumerate()
    {
        let corrupt_case = tempfile::tempdir()?;
        let corrupt = corrupt_case.path().join(format!("broken.txt.{suffix}"));
        let mut bytes = compress_bytes(b"partial payload", compression)?;
        bytes[0] ^= 0xff;
        fs::write(&corrupt, bytes)?;
        let corrupt_dest = corrupt_case.path().join("out");
        fs::create_dir(&corrupt_dest)?;
        let events = run_extraction(extract_request(32 + index as u64, &corrupt, &corrupt_dest));
        assert!(
            matches!(
                events.last(),
                Some(OperationEvent::Failed { message, .. })
                    if message.contains("not a valid archive or is damaged")
            ),
            "{suffix}: {events:?}"
        );
        assert!(entry_names(&corrupt_dest)?.is_empty());
    }

    let cancel_case = tempfile::tempdir()?;
    let cancel_archive = cancel_case.path().join("cancel.txt.gz");
    fs::write(
        &cancel_archive,
        compress_bytes(b"cancelled", crate::model::ArchiveCompression::Gzip)?,
    )?;
    let cancel_dest = cancel_case.path().join("out");
    fs::create_dir(&cancel_dest)?;
    let events = Rc::new(RefCell::new(Vec::new()));
    let emitted = events.clone();
    let slot: Rc<RefCell<Option<LoadHandle>>> = Rc::default();
    let cancel_slot = slot.clone();
    slot.replace(Some(LocalOperationProvider.extract(
        extract_request(33, &cancel_archive, &cancel_dest),
        Rc::new(move |event| {
            if matches!(event, OperationEvent::ArchiveStarted { .. }) {
                drop(cancel_slot.borrow_mut().take().expect("handle"));
            }
            emitted.borrow_mut().push(event);
        }),
    )));
    while !events.borrow().iter().any(|event| {
        matches!(
            event,
            OperationEvent::Cancelled { .. }
                | OperationEvent::Extracted { .. }
                | OperationEvent::Failed { .. }
        )
    }) {
        glib::MainContext::default().iteration(true);
    }
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, OperationEvent::Cancelled { .. })),
        "{events:?}"
    );
    assert!(entry_names(&cancel_dest)?.is_empty());
    Ok(())
}

#[test]
fn compressed_tar_variants_extract_including_concatenated_streams() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (extension, format) in [
        ("tar.xz", ArchiveFormat::TarXz),
        ("tar.zst", ArchiveFormat::TarZst),
        ("tar.bz2", ArchiveFormat::TarBz2),
    ] {
        let case = tempfile::tempdir()?;
        let archive = case.path().join(format!("sample.{extension}"));
        write_members(
            &archive,
            format,
            &[FixtureMember::File {
                name: "member.txt",
                contents: b"compressed tar",
                mode: None,
                modified: None,
            }],
        )?;
        let dest = case.path().join("out");
        fs::create_dir(&dest)?;
        expect_extracted_as(
            &run_extraction(extract_request(40, &archive, &dest)),
            "member.txt",
        );
        assert_eq!(fs::read(dest.join("member.txt"))?, b"compressed tar");
    }

    for (extension, compression) in [
        ("tar.xz", crate::model::ArchiveCompression::Xz),
        ("tar.zst", crate::model::ArchiveCompression::Zstd),
        ("tar.bz2", crate::model::ArchiveCompression::Bzip2),
    ] {
        let case = tempfile::tempdir()?;
        let plain = case.path().join("plain.tar");
        write_members(
            &plain,
            ArchiveFormat::Tar,
            &[FixtureMember::File {
                name: "joined.txt",
                contents: b"joined streams",
                mode: None,
                modified: None,
            }],
        )?;
        let tar = fs::read(&plain)?;
        let split = tar.len() / 2;
        let mut concatenated = compress_bytes(&tar[..split], compression)?;
        concatenated.extend(compress_bytes(&tar[split..], compression)?);
        let archive = case.path().join(format!("concatenated.{extension}"));
        fs::write(&archive, concatenated)?;
        let dest = case.path().join("out");
        fs::create_dir(&dest)?;
        expect_extracted_as(
            &run_extraction(extract_request(41, &archive, &dest)),
            "joined.txt",
        );
        assert_eq!(fs::read(dest.join("joined.txt"))?, b"joined streams");
    }
    Ok(())
}

#[test]
fn picking_a_repeated_file_does_not_extract_its_namesakes() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let tar = root.path().join("duplicate.tar");
    let files: [(&str, &[u8]); 4] = [
        ("item", b"first"),
        ("item/child", b"nested"),
        ("item", b"second"),
        ("other/../item", b"alias"),
    ];
    let files = files.map(|(name, data)| (tar::EntryType::Regular, name, data));
    write_tar_entries(&tar, &files, crate::model::ArchiveCompression::None)?;
    let dest = tempfile::tempdir()?;
    let events = run_extraction(ExtractRequest {
        members: Some(ArchiveMembers {
            files: [("item".into(), [1].into())].into(),
            ..Default::default()
        }),
        ..extract_request(30, &tar, dest.path())
    });
    assert_eq!(entry_names(dest.path())?, ["item"], "{events:?}");
    assert_eq!(fs::read(dest.path().join("item"))?, b"second");
    Ok(())
}

#[test]
fn sevenz_ultra_dictionaries_extract() -> Result<(), Box<dyn Error>> {
    // `printf hello | 7z a -mx=9 -sihello.txt ultra.7z`: a 256 MiB LZMA2 dictionary.
    const ULTRA: &[u8] =
        b"\x37\x7a\xbc\xaf\x27\x1c\x00\x04\xb9\xbe\x80\x82\x09\x00\x00\x00\x00\x00\x00\x00\
        \x5a\x00\x00\x00\x00\x00\x00\x00\x17\x18\x56\x0f\x01\x00\x04\x68\x65\x6c\x6c\x6f\
        \x00\x01\x04\x06\x00\x01\x09\x09\x00\x07\x0b\x01\x00\x01\x21\x21\x01\x20\x0c\x05\
        \x00\x08\x0a\x01\x86\xa6\x10\x36\x00\x00\x05\x01\x19\x0c\x00\x00\x00\x00\x00\x00\
        \x00\x00\x00\x00\x00\x00\x11\x15\x00\x68\x00\x65\x00\x6c\x00\x6c\x00\x6f\x00\x2e\
        \x00\x74\x00\x78\x00\x74\x00\x00\x00\x14\x0a\x01\x00\xe5\xda\x69\xee\xc6\x98\xdd\
        \x01\x15\x06\x01\x00\x20\x80\x80\x11\x00\x00";
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let archive = root.path().join("ultra.7z");
    fs::write(&archive, ULTRA)?;
    let dest = tempfile::tempdir()?;
    expect_extracted_as(
        &run_extraction(extract_request(1, &archive, dest.path())),
        "hello.txt",
    );
    assert_eq!(fs::read(dest.path().join("hello.txt"))?, b"hello");
    Ok(())
}

#[test]
fn picked_members_land_directly_relative_to_their_folder() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let files: [(&str, &[u8]); 5] = [
        ("top.txt", b"t"),
        ("docs/a.txt", b"a"),
        ("docs/sub/b.txt", b"b"),
        ("docs/subway.txt", b"w"),
        ("./dot/c.txt", b"c"),
    ];
    let (zip, tar, sz) = (
        root.path().join("p.zip"),
        root.path().join("p.tar.gz"),
        root.path().join("p.7z"),
    );
    write_zip_stored(&zip, &files)?;
    let tar_files = files.map(|(name, bytes)| (tar::EntryType::Regular, name, bytes));
    write_tar_entries(&tar, &tar_files, crate::model::ArchiveCompression::Gzip)?;
    write_7z_entries(&sz, &files)?;
    // (folder, picked names, top-level names landed, files landed)
    type Pick<'a> = (
        &'a str,
        &'a [&'a str],
        &'a [&'a str],
        &'a [(&'a str, &'a [u8])],
    );
    let picks: [Pick<'_>; 5] = [
        // `tar -C dir .` roots every member in a `.` folder, which names no folder on disk.
        (".", &["dot/"], &["dot"], &[("dot/c.txt", b"c")]),
        ("", &["./"], &["dot"], &[("dot/c.txt", b"c")]),
        (
            "docs",
            &["a.txt", "sub/"],
            &["a.txt", "sub"],
            &[("a.txt", b"a"), ("sub/b.txt", b"b")],
        ),
        ("", &["top.txt"], &["top.txt"], &[("top.txt", b"t")]),
        // A pick that climbs out of its folder takes nothing.
        ("docs", &["../top.txt"], &[], &[]),
    ];
    for archive in [&zip, &tar, &sz] {
        for (folder, names, top, landed) in picks {
            let dest = tempfile::tempdir()?;
            let members = ArchiveMembers {
                folder: folder.into(),
                folders: names
                    .iter()
                    .filter_map(|n| n.strip_suffix('/').map(str::to_owned))
                    .collect(),
                files: names
                    .iter()
                    .filter(|n| !n.ends_with('/'))
                    .map(|n| ((*n).to_owned(), [0].into()))
                    .collect(),
            };
            let events = run_extraction(ExtractRequest {
                members: Some(members),
                ..extract_request(30, archive, dest.path())
            });
            let case = format!("{archive:?} {folder}/{names:?}: {events:?}");
            assert!(
                matches!(events.last(), Some(OperationEvent::Extracted { .. })),
                "{case}"
            );
            assert_eq!(entry_names(dest.path())?, top, "{case}");
            for (path, bytes) in landed {
                assert_eq!(fs::read(dest.path().join(path))?, *bytes, "{case}");
            }
        }
    }
    Ok(())
}

#[test]
fn picked_hard_link_is_left_out_without_its_target() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let tar = root.path().join("links.tar");
    write_members(
        &tar,
        ArchiveFormat::Tar,
        &[
            FixtureMember::File {
                name: "data/target.txt",
                contents: b"shared",
                mode: None,
                modified: None,
            },
            FixtureMember::HardLink {
                name: "data/link.txt",
                target: "data/target.txt",
            },
        ],
    )?;
    let picks: [(&[&str], &[&str]); 2] = [
        (&["link.txt"], &[]),
        (&["link.txt", "target.txt"], &["link.txt", "target.txt"]),
    ];
    for (picked, landed) in picks {
        let dest = tempfile::tempdir()?;
        let events = run_extraction(ExtractRequest {
            members: Some(ArchiveMembers {
                folder: "data".into(),
                files: picked
                    .iter()
                    .map(|name| ((*name).to_owned(), [0].into()))
                    .collect(),
                ..Default::default()
            }),
            ..extract_request(31, &tar, dest.path())
        });
        let case = format!("{picked:?}: {events:?}");
        assert!(
            matches!(events.last(), Some(OperationEvent::Extracted { .. })),
            "{case}"
        );
        assert_eq!(entry_names(dest.path())?, landed, "{case}");
        let skipped = events.iter().any(|event| {
            matches!(event, OperationEvent::ItemsReported { report, .. }
            if report.skipped.iter().any(|item| {
                item.location == Location::local(dest.path().join("link.txt"))
            }))
        });
        assert_eq!(skipped, landed.is_empty(), "{case}");
        for name in landed {
            assert_eq!(fs::read(dest.path().join(name))?, b"shared", "{case}");
        }
    }
    Ok(())
}
