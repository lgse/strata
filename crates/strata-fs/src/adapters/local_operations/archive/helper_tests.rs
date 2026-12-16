// SPDX-License-Identifier: MIT

use std::os::fd::AsRawFd;
use strata_preview::sandbox_helper;

use crate::{
    adapters::{
        ArchiveListingStatus, decode_archive_listing,
        local_operations::archive::fixtures::write_tar_entries, write_compression_fixture,
    },
    sandbox::{
        archive_listing::{INVALID_ARCHIVE, MAX_ARCHIVE_PASSWORD_BYTES},
        stage_secret_anon,
    },
    services::ArchiveFormat,
};

fn run_helper(
    dir: &tempfile::TempDir,
    input: &std::path::Path,
    format: &str,
    extra: Option<&str>,
) -> Result<Vec<u8>, String> {
    let out = dir.path().join("result.archive.json");
    let mut args = vec![
        "archive-list".into(),
        input.to_string_lossy().into_owned(),
        out.to_string_lossy().into_owned(),
        format.into(),
        "software".into(),
    ];
    if let Some(a) = extra {
        args.push(a.into());
    }
    sandbox_helper::install_archive_lister(crate::adapters::list_archive_entries_direct);
    sandbox_helper::run(&args)?;
    Ok(std::fs::read(&out).expect("read"))
}

#[test]
fn archive_list_helper_lists_unlocks_and_rejects_bad_inputs() {
    let dir = tempfile::tempdir().expect("dir");
    let tar = dir.path().join("docs.tar");
    write_tar_entries(
        &tar,
        &[
            (tar::EntryType::Regular, "readme.txt", b"hi"),
            (tar::EntryType::Regular, "src/main.rs", b"fn main(){}"),
        ],
        crate::model::ArchiveCompression::None,
    )
    .expect("tar");
    let plain =
        decode_archive_listing(&run_helper(&dir, &tar, "tar", None).expect("run")).expect("ok");
    assert_eq!(plain.status, ArchiveListingStatus::Open);
    assert_eq!(plain.entries.len(), 2);

    for format in [
        ArchiveFormat::TarXz,
        ArchiveFormat::TarZst,
        ArchiveFormat::TarBz2,
    ] {
        let crate::model::ArchiveLayout::Tar(compression) = format.layout() else {
            unreachable!("{format:?} is a tarball");
        };
        let label = format.extension();
        let compressed = dir.path().join(format!("docs.{label}"));
        write_tar_entries(
            &compressed,
            &[(tar::EntryType::Regular, "compressed.txt", b"hi")],
            compression,
        )
        .expect(label);
        let listing =
            decode_archive_listing(&run_helper(&dir, &compressed, label, None).expect(label))
                .expect(label);
        assert_eq!(listing.status, ArchiveListingStatus::Open, "{label}");
        assert_eq!(listing.entries.len(), 1, "{label}");
    }

    // Encrypted zip: NeedsPassword, byte-exact unicode/metachar password unlocks, bad/empty -> WrongPassword.
    let src = dir.path().join("folder");
    std::fs::create_dir_all(&src).expect("src");
    std::fs::write(src.join("item.txt"), b"contents").expect("item");
    let pw = "päss wörd $HOME `id`!";
    let zip = dir.path().join("secret.zip");
    write_compression_fixture(&zip, &[src], ArchiveFormat::Zip, Some(pw)).expect("zip");

    let locked =
        decode_archive_listing(&run_helper(&dir, &zip, "zip", None).expect("run")).expect("ok");
    assert!(locked.status == ArchiveListingStatus::NeedsPassword && !locked.entries.is_empty());
    let with_secret = |bytes: &[u8]| {
        let fd = stage_secret_anon(bytes).expect("stage");
        decode_archive_listing(
            &run_helper(&dir, &zip, "zip", Some(&fd.as_raw_fd().to_string())).expect("run"),
        )
        .expect("ok")
    };
    assert_eq!(
        with_secret(pw.as_bytes()).status,
        ArchiveListingStatus::Open
    );
    for bad in ["wrong", ""] {
        assert_eq!(
            with_secret(bad.as_bytes()).status,
            ArchiveListingStatus::WrongPassword
        );
    }

    // Corrupt archive reports INVALID_ARCHIVE.
    let junk = dir.path().join("junk.zip");
    std::fs::write(&junk, b"not an archive").expect("junk");
    assert_eq!(
        decode_archive_listing(&run_helper(&dir, &junk, "zip", None).expect("run"))
            .err()
            .expect("corrupt"),
        INVALID_ARCHIVE
    );

    // Rejected formats, passwords, descriptors, and extra args fail without creating output.
    let err_dir = tempfile::tempdir().expect("err_dir");
    let overlong = stage_secret_anon(&vec![b'x'; MAX_ARCHIVE_PASSWORD_BYTES + 1]).expect("stage");
    let non_utf8 = stage_secret_anon(&[0xFF, 0xFE]).expect("stage");
    for (fmt, arg, expected) in [
        ("rar", None, "Unknown archive format for preview."),
        (
            "tar",
            Some(overlong.as_raw_fd().to_string()),
            "Archive password is too long.",
        ),
        (
            "tar",
            Some(non_utf8.as_raw_fd().to_string()),
            "Archive password is not valid text.",
        ),
        (
            "tar",
            Some("not-a-number".into()),
            "Invalid preview helper secret descriptor",
        ),
        (
            "tar",
            Some("-1".into()),
            "Invalid preview helper secret descriptor",
        ),
    ] {
        assert_eq!(
            run_helper(&err_dir, &tar, fmt, arg.as_deref()).expect_err(expected),
            expected
        );
    }
    let bad_fd = run_helper(&err_dir, &tar, "tar", Some(&i32::MAX.to_string())).expect_err("fd");
    assert!(bad_fd.starts_with("Unable to read the preview secret: "));
    assert!(!err_dir.path().join("result.archive.json").exists());
    assert_eq!(
        sandbox_helper::run(
            &[
                "preview-image",
                "/tmp/in",
                "/tmp/out.png",
                "800",
                "software",
                "3"
            ]
            .map(str::to_owned)
        )
        .expect_err("extra"),
        "Invalid preview helper arguments"
    );
}
