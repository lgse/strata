// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn compression_provider_names_conflicts_links_and_failure_safety() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (dest, src) = (root.path().join("dest"), root.path().join("source.txt"));
    fs::create_dir(&dest)?;
    fs::write(&src, b"source")?;

    // Escaping & reserved archive names fail cleanly; valid ext4 name succeeds.
    assert!(matches!(
        run_compression(zip_request(
            &src,
            &dest,
            "../outside",
            TransferConflict::ReplaceExisting
        ))
        .as_slice(),
        [OperationEvent::Failed { .. }]
    ));
    assert!(
        !root.path().join("outside.zip").exists() && stages(&dest, COMPRESSION_STAGE)?.is_empty()
    );

    let reserved = rust_i18n::t!(
        "“%{name}” is a reserved name in this location",
        name = "nul"
    )
    .into_owned();
    for (quirks, name, refusal) in [
        (Quirks::vfat as Preset, "nul", Some(reserved.as_str())),
        (Quirks::ext4, "a:b", None),
    ] {
        let d = tempfile::tempdir()?;
        let _s = FsQuirks::install(d.path(), quirks());
        let ev = run_compression(zip_request(
            &src,
            d.path(),
            name,
            TransferConflict::FailIfExists,
        ));
        match refusal {
            Some(msg) => assert!(
                matches!(ev.last(), Some(OperationEvent::Failed { message, .. }) if message == msg)
                    && entry_names(d.path())?.is_empty()
            ),
            None => assert!(
                matches!(ev.last(), Some(OperationEvent::Compressed { .. }))
                    && entry_names(d.path())? == [format!("{name}.zip")]
            ),
        }
    }

    // Conflict modes (FailIfExists, KeepBoth, ReplaceExisting) & missing-source preservation.
    let hroot = tempdir_on_home_device()?;
    let (hdest, hsrc) = (hroot.path().join("dest"), hroot.path().join("source.txt"));
    let archive = hdest.join("existing.zip");
    let _trash = HomeTrashGuard::new(&archive);
    fs::create_dir(&hdest)?;
    fs::write(&hsrc, b"replacement")?;
    fs::write(&archive, b"original")?;

    for (s, conflict) in [
        (&hsrc, TransferConflict::FailIfExists),
        (
            &hroot.path().join("missing.txt"),
            TransferConflict::ReplaceExisting,
        ),
    ] {
        assert!(
            run_compression(zip_request(s, &hdest, "existing", conflict))
                .iter()
                .any(|e| matches!(e, OperationEvent::Failed { .. }))
        );
        assert_eq!(fs::read(&archive)?, b"original");
    }
    let kept = run_compression(zip_request(
        &hsrc,
        &hdest,
        "existing",
        TransferConflict::KeepBoth,
    ));
    assert!(kept.iter().any(|e| matches!(e, OperationEvent::Compressed { archive_name, original: None, .. } if archive_name == "existing (1).zip")));
    let replaced = run_compression(zip_request(
        &hsrc,
        &hdest,
        "existing",
        TransferConflict::ReplaceExisting,
    ));
    assert!(replaced.iter().any(|e| matches!(
        e,
        OperationEvent::Compressed {
            original: Some(_),
            ..
        }
    )));
    assert!(stages(&hdest, COMPRESSION_STAGE)?.is_empty());

    // 7z rejects symlinks (direct or nested) without clobbering existing archive.
    let sdir = root.path().join("with-link");
    fs::create_dir(&sdir)?;
    let link = sdir.join("link");
    std::os::unix::fs::symlink("missing", &link)?;
    for entry in [&sdir, &link] {
        let td = tempfile::tempdir()?;
        let arch = td.path().join("archive.7z");
        fs::write(&arch, b"orig")?;
        let req = CompressRequest {
            format: ArchiveFormat::SevenZ,
            ..zip_request(
                entry,
                td.path(),
                "archive",
                TransferConflict::ReplaceExisting,
            )
        };
        let ev = run_compression(req);
        assert!(ev.iter().any(|e| matches!(e, OperationEvent::Failed { message, .. } if message.contains("does not support symbolic links"))));
        assert!(fs::read(&arch)? == b"orig" && stages(td.path(), COMPRESSION_STAGE)?.is_empty());
    }

    // Buffered copy cancel & EFBIG, plus unremovable original kept-item reporting.
    let mut dst = Vec::new();
    assert_eq!(
        copy_with_big_buf(&b"payload"[..], &mut dst, &AtomicBool::new(true)),
        Err(ArchiveError::Cancelled)
    );
    struct FullDisk;
    impl std::io::Write for FullDisk {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from_raw_os_error(libc::EFBIG))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(
        copy_with_big_buf(&b"payload"[..], &mut FullDisk, &AtomicBool::new(false)),
        Err(ArchiveError::Failed(
            "The file is too large for this file system".into()
        ))
    );

    if !base_places_files_by_linking(root.path())? {
        let r = tempfile::tempdir()?;
        let (ud, us) = (r.path().join("dest"), r.path().join("source.txt"));
        fs::create_dir(&ud)?;
        fs::write(&us, b"replacement")?;
        fs::write(ud.join("existing.zip"), b"original")?;
        let _s = FsQuirks::install(
            &ud,
            Quirks {
                trash: Trash::Unsupported,
                fail: vec![(Op::Unlink, "existing.zip", 0, Errno::ACCESS)],
                ..Quirks::ext4()
            },
        );
        let events = run_compression(CompressRequest {
            id: OperationRequestId(4),
            ..zip_request(&us, &ud, "existing", TransferConflict::ReplaceExisting)
        });
        assert!(
            matches!(events.last(), Some(OperationEvent::Compressed { archive_name, original: Some(ReplacedOriginal::Deleted), .. }) if archive_name == "existing.zip")
        );
        let names = entry_names(&ud)?;
        let [originals, published] = names.as_slice() else {
            panic!("{names:?}")
        };
        let kept_path = ud.join(originals).join("existing.zip");
        assert!(
            originals.starts_with(".strata-originals-")
                && published == "existing.zip"
                && fs::read(&kept_path)? == b"original"
        );
        let kept: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                OperationEvent::ItemsReported { request_id, report }
                    if *request_id == OperationRequestId(4) =>
                {
                    Some(report.kept.clone())
                }
                _ => None,
            })
            .flatten()
            .collect();
        assert!(
            matches!(kept.as_slice(), [KeptItem { location, cause: KeptCause::OriginalNotRemoved(err) }] if location == &Location::local(&kept_path) && !err.contains(".strata-"))
        );
    }
    Ok(())
}
