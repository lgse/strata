// SPDX-License-Identifier: MIT

use super::{
    super::pipeline::{Limits, TEST_LIMITS},
    *,
};

type NamedContents = Vec<(String, Vec<u8>)>;

/// Room for one or two small members at a time; the others are streamed.
const SCARCE: Limits = Limits {
    workers: 2,
    memory: 6 << 20,
};

fn compress_within(
    limits: Option<Limits>,
    path: &Path,
    entries: &[PathBuf],
    (format, password): (ArchiveFormat, Option<&str>),
) -> Result<usize, String> {
    // The limits last as long as the thread they are set in.
    std::thread::scope(|scope| {
        let compressing = scope.spawn(|| {
            TEST_LIMITS.set(limits);
            write_compression_fixture(path, entries, format, password)
        });
        compressing
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// The members in archive order, read with `password` if they are encrypted.
fn ordered_members(
    path: &Path,
    format: ArchiveFormat,
    password: Option<&str>,
) -> Result<NamedContents, Box<dyn Error>> {
    let file = fs::File::open(path)?;
    let mut members = Vec::new();
    if format == ArchiveFormat::Zip {
        let mut archive = zip::ZipArchive::new(file)?;
        for index in 0..archive.len() {
            let mut member = match password {
                Some(password) => archive.by_index_decrypt(index, password.as_bytes())?,
                None => archive.by_index(index)?,
            };
            let mut bytes = Vec::new();
            member.read_to_end(&mut bytes)?;
            members.push((member.name()?.into_owned(), bytes));
        }
    } else {
        let password = password.map(Into::into).unwrap_or_default();
        let mut archive = sevenz_rust2::ArchiveReader::new(file, password)?;
        let names: Vec<_> = archive
            .archive()
            .files
            .iter()
            .map(|entry| entry.name().to_owned())
            .collect();
        for name in names {
            let bytes = archive.read_file(&name)?;
            members.push((name, bytes));
        }
    }
    Ok(members)
}

#[test]
fn members_of_very_different_sizes_keep_their_order_and_contents() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let mut entries = Vec::new();
    let mut expected = Vec::new();
    // The stored 5 MiB member is too large to be held in memory.
    let large = [("0.txt", 2 << 20), ("7.jpg", 5 << 20), ("8.rs", 300_000)];
    let small = (1..60).map(|index| (format!("{index}.log"), index * 7 % 50));
    let sizes = large
        .iter()
        .map(|(name, size)| ((*name).to_owned(), *size))
        .chain(small)
        .chain([("last.txt".to_owned(), 1 << 20)]);
    for (seed, (name, size)) in sizes.enumerate() {
        let contents: Vec<u8> = (0..size).map(|at| ((at / 5) * (seed + 3)) as u8).collect();
        let path = root.path().join(&name);
        fs::write(&path, &contents)?;
        entries.push(path);
        expected.push((name, contents));
    }
    // Reports no size, so it outgrows the memory that is reserved for it.
    entries.push(PathBuf::from("/proc/version"));
    expected.push(("version".into(), fs::read("/proc/version")?));

    for (rotational, limits) in [(false, None), (true, None), (false, Some(SCARCE))] {
        let _quirks = FsQuirks::install(
            root.path(),
            Quirks {
                rotational: Some(rotational),
                ..Quirks::default()
            },
        );
        for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ] {
            for password in [None, Some("pw")] {
                let case = format!("{format:?} {password:?} rotational: {rotational}, {limits:?}");
                let archive = root.path().join("archive");
                let finished = compress_within(limits, &archive, &entries, (format, password))?;
                assert_eq!(finished, entries.len(), "{case}");
                let members = ordered_members(&archive, format, password)?;
                assert!(members == expected, "{case}");
            }
        }
    }
    Ok(())
}

#[test]
fn members_keep_their_mode_and_time_however_they_are_encoded() -> Result<(), Box<dyn Error>> {
    const MODIFIED: i64 = 1_600_000_000;
    let root = tempfile::tempdir()?;
    let mut entries = Vec::new();
    // The larger one is streamed when memory is scarce.
    for (name, size, mode) in [("small.txt", 10, 0o640), ("large.txt", 3 << 20, 0o755)] {
        let path = root.path().join(name);
        fs::write(&path, vec![b'x'; size])?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        set_times_without_following(&path, MODIFIED)?;
        entries.push(path);
    }
    let archive = root.path().join("archive");
    for limits in [None, Some(SCARCE)] {
        for password in [None, Some("pw")] {
            compress_within(limits, &archive, &entries, (ArchiveFormat::Zip, password))?;
            let mut zip = zip::ZipArchive::new(fs::File::open(&archive)?)?;
            let mut found = Vec::new();
            for index in 0..zip.len() {
                let member = zip.by_index_raw(index)?;
                let time = member.extra_data_fields().find_map(|field| match field {
                    zip::ExtraField::ExtendedTimestamp(time) => time.mod_time().map(i64::from),
                    _ => None,
                });
                found.push((member.unix_mode().map(|mode| mode & 0o777), time));
            }
            let expected = [0o640, 0o755].map(|mode| (Some(mode), Some(MODIFIED)));
            assert_eq!(found, expected, "ZIP {password:?} {limits:?}");

            compress_within(
                limits,
                &archive,
                &entries,
                (ArchiveFormat::SevenZ, password),
            )?;
            let password = password.map(Into::into).unwrap_or_default();
            let sevenz = sevenz_rust2::ArchiveReader::new(fs::File::open(&archive)?, password)?;
            let modified = Duration::from_secs(MODIFIED.unsigned_abs());
            let modified = sevenz_rust2::NtTime::try_from(std::time::UNIX_EPOCH + modified)
                .expect("a time that 7z can hold");
            let found: Vec<_> = sevenz
                .archive()
                .files
                .iter()
                .map(|entry| {
                    let mode = (entry.windows_attributes >> 16) & 0o777;
                    (mode, entry.last_modified_date)
                })
                .collect();
            assert_eq!(found, [(0o640, modified), (0o755, modified)], "{limits:?}");
        }
    }
    Ok(())
}

#[test]
fn every_7z_member_and_the_header_are_encrypted_with_a_salt_of_their_own()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let entries = ["a.txt", "b.txt"].map(|name| root.path().join(name));
    for path in &entries {
        fs::write(path, vec![b'x'; 3 << 20])?;
    }
    let path = root.path().join("archive");
    for limits in [None, Some(SCARCE)] {
        let encrypted = (ArchiveFormat::SevenZ, Some("pw"));
        compress_within(limits, &path, &entries, encrypted)?;
        let bytes = fs::read(&path)?;
        let archive = sevenz_rust2::ArchiveReader::new(fs::File::open(&path)?, "pw".into())?;
        let blocks = archive.archive().blocks.iter();
        let salts: Vec<_> = blocks
            .map(|block| block.coders[0].properties().to_vec())
            .collect();
        assert!(salts.len() == 2 && salts[0].len() == 34 && salts[0] != salts[1]);
        // The members' own are inside the encrypted header, so plain bytes show the header's.
        for salt in &salts {
            let shared = bytes.windows(salt.len()).any(|window| window == salt);
            assert!(!shared, "{limits:?}");
        }
    }
    Ok(())
}

#[test]
fn the_first_unreadable_member_is_the_one_reported() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let path = |name: &str| root.path().join(name);
    fs::write(path("large.txt"), vec![b'x'; 2 << 20])?;
    fs::write(path("small.txt"), b"small")?;
    // Opens as a regular file, and its first page cannot be read.
    let unreadable = PathBuf::from(format!("/proc/{}/mem", std::process::id()));
    let read_error = crate::services::io_error_message(&Errno::IO.into());
    for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ] {
        for password in [None, Some("pw")] {
            let compress = |entries: &[PathBuf]| {
                write_compression_fixture(&path("archive"), entries, format, password)
                    .expect_err("a member is unreadable")
            };
            let missing = compress(&[path("large.txt"), path("missing.txt"), path("small.txt")]);
            assert!(
                missing.starts_with("Could not compress “missing.txt”: "),
                "{format:?}: {missing}"
            );
            let unread = compress(&[path("large.txt"), unreadable.clone(), path("missing.txt")]);
            assert_eq!(unread, read_error, "{format:?} {password:?}");
        }
    }
    Ok(())
}
