// SPDX-License-Identifier: MIT

use super::*;

type NamedContents = Vec<(String, Vec<u8>)>;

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

    for rotational in [false, true] {
        let _quirks = FsQuirks::install(
            root.path(),
            Quirks {
                rotational: Some(rotational),
                ..Quirks::default()
            },
        );
        for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ] {
            for password in [None, Some("pw")] {
                let case = format!("{format:?} {password:?} rotational: {rotational}");
                let archive = root.path().join("archive");
                let finished = write_compression_fixture(&archive, &entries, format, password)?;
                assert_eq!(finished, entries.len(), "{case}");
                let members = ordered_members(&archive, format, password)?;
                assert!(members == expected, "{case}");
            }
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
