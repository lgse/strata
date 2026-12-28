// SPDX-License-Identifier: MIT

use std::{
    io::{Cursor, Seek, SeekFrom},
    sync::atomic::AtomicUsize,
};

use super::{
    super::{ArchiveSource, compress_7z, compress_tar, compress_zip, open_archive_source},
    *,
};

#[derive(Debug, PartialEq, Eq)]
enum CompressedEntry {
    Directory,
    File(Vec<u8>),
    Symlink(PathBuf),
}

fn read_entries(
    path: &Path,
    format: ArchiveFormat,
) -> Result<BTreeMap<PathBuf, CompressedEntry>, Box<dyn Error>> {
    let file = fs::File::open(path)?;
    let mut entries = BTreeMap::new();
    match format {
        ArchiveFormat::Zip => {
            let mut arch = zip::ZipArchive::new(file)?;
            for i in 0..arch.len() {
                let mut e = arch.by_index(i)?;
                let mut b = Vec::new();
                e.read_to_end(&mut b)?;
                let val = if e.is_dir() {
                    CompressedEntry::Directory
                } else if e.is_symlink() {
                    CompressedEntry::Symlink(PathBuf::from(OsString::from_vec(b)))
                } else {
                    CompressedEntry::File(b)
                };
                assert!(
                    entries
                        .insert(PathBuf::from(&*e.name().expect("name")), val)
                        .is_none()
                );
            }
        }
        ArchiveFormat::Tar => {
            for e in tar::Archive::new(file).entries()? {
                let mut e = e?;
                let kind = e.header().entry_type();
                let val = if kind.is_dir() {
                    CompressedEntry::Directory
                } else if kind.is_symlink() {
                    CompressedEntry::Symlink(e.link_name()?.ok_or("target")?.into_owned())
                } else {
                    let mut b = Vec::new();
                    e.read_to_end(&mut b)?;
                    CompressedEntry::File(b)
                };
                assert!(entries.insert(e.path()?.into_owned(), val).is_none());
            }
        }
        _ => return Err("unsupported".into()),
    }
    Ok(entries)
}

fn assert_7z_methods(
    path: &Path,
    password: Option<&str>,
    name: &str,
    stored: bool,
) -> Result<(), Box<dyn Error>> {
    use sevenz_rust2::{ArchiveReader, EncoderMethod, Password};
    let reader = ArchiveReader::new(
        fs::File::open(path)?,
        password.map(Password::from).unwrap_or_default(),
    )?;
    let arch = reader.archive();
    let idx = arch
        .files
        .iter()
        .position(|e| e.name() == name)
        .ok_or("missing")?;
    let block = arch.stream_map.file_block_index[idx].ok_or("stream")?;
    let ids: Vec<_> = arch.blocks[block]
        .coders
        .iter()
        .map(|c| c.encoder_method_id())
        .collect();
    let codec = if stored {
        EncoderMethod::COPY
    } else {
        EncoderMethod::LZMA2
    }
    .id();
    let expected = if password.is_some() {
        vec![EncoderMethod::AES256_SHA256.id(), codec]
    } else {
        vec![codec]
    };
    assert_eq!(ids, expected, "{name}");
    Ok(())
}

#[test]
fn encoders_stop_mid_member_when_cancelled() -> Result<(), Box<dyn Error>> {
    struct CancelOnOutput<'a>(Cursor<Vec<u8>>, &'a AtomicBool);
    impl Write for CancelOnOutput<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let n = self.0.write(b)?;
            if self.0.position() > 4096 {
                self.1.store(true, Ordering::Relaxed);
            }
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Seek for CancelOnOutput<'_> {
        fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(p)
        }
    }

    let root = tempfile::tempdir()?;
    let mut seed = 0x1234_5678_u32;
    let payload: Vec<u8> = (0..3 * 1024 * 1024)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();
    let src = root.path().join("payload.bin");
    fs::write(&src, &payload)?;
    let mut entries = vec![src];
    for index in 0..40 {
        let path = root.path().join(format!("later-{index}.txt"));
        fs::write(&path, b"later")?;
        entries.push(path);
    }
    for (format, password) in [
        (ArchiveFormat::Zip, None),
        (ArchiveFormat::Zip, Some("pw")),
        (ArchiveFormat::SevenZ, None),
        (ArchiveFormat::SevenZ, Some("pw")),
        (ArchiveFormat::Tar, None),
        (ArchiveFormat::TarGz, None),
    ] {
        let (flag, prog) = (AtomicBool::new(false), Arc::new(AtomicUsize::new(0)));
        let out = CancelOnOutput(Cursor::new(Vec::new()), &flag);
        let res = match format {
            ArchiveFormat::Zip => compress_zip(out, &entries, password, &prog, &flag),
            ArchiveFormat::SevenZ => compress_7z(out, &entries, password, &prog, &flag),
            ArchiveFormat::Tar => compress_tar(out, &entries, None, &prog, &flag),
            ArchiveFormat::TarGz => compress_tar(
                out,
                &entries,
                Some(inspect_archive_sources(&entries, &flag)?.gzip_level()),
                &prog,
                &flag,
            ),
            ArchiveFormat::Rar
            | ArchiveFormat::TarXz
            | ArchiveFormat::TarZst
            | ArchiveFormat::TarBz2
            | ArchiveFormat::Gz
            | ArchiveFormat::Xz
            | ArchiveFormat::Zst
            | ArchiveFormat::Bz2 => unreachable!(),
        };
        assert!(
            flag.load(Ordering::Relaxed)
                && res == Err(ArchiveError::Cancelled)
                && prog.load(Ordering::Relaxed) == 0,
            "{format:?} {password:?}"
        );
    }
    Ok(())
}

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

#[test]
fn compression_symlinks_non_utf8_policies_7z_methods_and_zip_timestamps()
-> Result<(), Box<dyn Error>> {
    // Symlinks (file, broken, self-loop, selected) preserved in ZIP & TAR; non-UTF-8 allowed in TAR, refused in ZIP/7z.
    let root = tempfile::tempdir()?;
    let src = root.path().join("source");
    fs::create_dir_all(src.join("nested"))?;
    fs::write(src.join("file.txt"), b"file")?;
    let mut expected = BTreeMap::from([
        (PathBuf::from("source"), CompressedEntry::Directory),
        (PathBuf::from("source/nested"), CompressedEntry::Directory),
        (
            PathBuf::from("source/file.txt"),
            CompressedEntry::File(b"file".to_vec()),
        ),
    ]);
    for (name, target) in [
        ("file-link", "file.txt"),
        ("broken", "missing.txt"),
        ("dot", "."),
    ] {
        std::os::unix::fs::symlink(target, src.join(name))?;
        expected.insert(
            PathBuf::from("source").join(name),
            CompressedEntry::Symlink(PathBuf::from(target)),
        );
    }
    let sel_link = root.path().join("selected-link");
    std::os::unix::fs::symlink("source/nested", &sel_link)?;
    expected.insert(
        PathBuf::from("selected-link"),
        CompressedEntry::Symlink(PathBuf::from("source/nested")),
    );
    let entries = [src, sel_link];
    assert_eq!(
        inspect_archive_sources(&entries, &never_cancelled())?.files,
        5
    );
    for fmt in [ArchiveFormat::Zip, ArchiveFormat::Tar] {
        let arch = root.path().join("arch");
        assert_eq!(write_compression_fixture(&arch, &entries, fmt, None)?, 5);
        assert_eq!(read_entries(&arch, fmt)?, expected, "{fmt:?}");
    }

    let raw_target = PathBuf::from(OsString::from_vec(b"target-\xff".to_vec()));
    let raw_link = root.path().join("link");
    std::os::unix::fs::symlink(&raw_target, &raw_link)?;
    let tar_arch = root.path().join("rawlink.tar");
    write_compression_fixture(
        &tar_arch,
        std::slice::from_ref(&raw_link),
        ArchiveFormat::Tar,
        None,
    )?;
    assert_eq!(
        read_entries(&tar_arch, ArchiveFormat::Tar)?[Path::new("link")],
        CompressedEntry::Symlink(raw_target)
    );
    assert!(
        write_compression_fixture(
            &root.path().join("raw.zip"),
            &[raw_link],
            ArchiveFormat::Zip,
            None
        )
        .expect_err("zip")
        .contains("non-UTF-8 link target")
    );

    let raw_name = root
        .path()
        .join(OsString::from_vec(b"name-\xff.txt".to_vec()));
    fs::write(&raw_name, b"c")?;
    for fmt in [ArchiveFormat::Zip, ArchiveFormat::SevenZ] {
        assert!(
            write_compression_fixture(
                &root.path().join("rn"),
                std::slice::from_ref(&raw_name),
                fmt,
                None
            )
            .expect_err("utf8")
            .contains("non-UTF-8 name")
        );
    }
    write_compression_fixture(
        &root.path().join("rn.tar"),
        &[raw_name],
        ArchiveFormat::Tar,
        None,
    )?;

    // Compression policies (ZIP & 7z plain/encrypted COPY vs deflate/LZMA2, gzip level policy).
    let payload = vec![b'x'; 64 * 1024];
    let cases = [
        ("movie.MP4", true),
        ("nested.tar.gz", true),
        ("raw.tar", false),
        ("unknown", false),
    ];
    let pol_entries: Vec<_> = cases
        .iter()
        .map(|(n, _)| {
            let p = root.path().join(n);
            fs::write(&p, &payload).expect("w");
            p
        })
        .collect();
    for (fmt, pw) in [
        (ArchiveFormat::Zip, None),
        (ArchiveFormat::SevenZ, None),
        (ArchiveFormat::SevenZ, Some("pw")),
    ] {
        let arch = root.path().join("pol");
        write_compression_fixture(&arch, &pol_entries, fmt, pw)?;
        if fmt == ArchiveFormat::SevenZ && pw.is_some() {
            assert!(
                sevenz_rust2::ArchiveReader::new(fs::File::open(&arch)?, "wrong".into()).is_err()
            );
        }
        for (name, stored) in cases {
            if fmt == ArchiveFormat::SevenZ {
                assert_7z_methods(&arch, pw, name, stored)?;
            } else {
                let mut r = zip::ZipArchive::new(fs::File::open(&arch)?)?;
                let e = r.by_name(name)?;
                assert_eq!(
                    e.compression() == zip::CompressionMethod::Stored,
                    stored,
                    "{name}"
                );
                assert!(if stored {
                    e.compressed_size() == e.size()
                } else {
                    e.compressed_size() < e.size() / 4
                });
            }
        }
    }

    let gdir = root.path().join("gz");
    fs::create_dir(&gdir)?;
    fs::write(gdir.join("movie.mp4"), &payload)?;
    for mixed in [false, true] {
        if mixed {
            fs::write(gdir.join("notes.txt"), &payload)?;
        }
        let (tar_p, gz_p) = (root.path().join("o.tar"), root.path().join("o.tar.gz"));
        write_compression_fixture(
            &tar_p,
            std::slice::from_ref(&gdir),
            ArchiveFormat::Tar,
            None,
        )?;
        write_compression_fixture(
            &gz_p,
            std::slice::from_ref(&gdir),
            ArchiveFormat::TarGz,
            None,
        )?;
        let (tb, gb) = (fs::read(&tar_p)?, fs::read(&gz_p)?);
        let mut dec = flate2::bufread::GzDecoder::new(gb.as_slice());
        let mut decoded = Vec::new();
        dec.read_to_end(&mut decoded)?;
        assert!(decoded == tb && dec.into_inner().is_empty() && (gb.len() < tb.len() / 4) == mixed);
    }

    // ZIP DOS & UT timestamp clamping (epoch 0, > u32::MAX, > 2107).
    let files = [
        (root.path().join("epoch.txt"), 0),
        (root.path().join("over-i32.txt"), i64::from(u32::MAX) + 10),
        (root.path().join("over-dos.txt"), 4_360_000_000),
    ];
    for (p, t) in &files {
        fs::write(p, b"t")?;
        set_times_without_following(p, *t)?;
    }
    let clamped = root.path().join("clamped.zip");
    write_compression_fixture(&clamped, &files.map(|(p, _)| p), ArchiveFormat::Zip, None)?;
    let mut z = zip::ZipArchive::new(fs::File::open(&clamped)?)?;
    let ut = |e: &zip::read::ZipFile<'_, fs::File>| {
        e.extra_data_fields().find_map(|f| match f {
            zip::ExtraField::ExtendedTimestamp(s) => s.mod_time().map(i64::from),
            _ => None,
        })
    };
    let parts = |t: zip::DateTime| {
        (
            t.year(),
            t.month(),
            t.day(),
            t.hour(),
            t.minute(),
            t.second(),
        )
    };
    let e = z.by_name("epoch.txt")?;
    assert!(
        e.last_modified().map(parts) == Some(parts(zip::DateTime::DEFAULT)) && ut(&e) == Some(0)
    );
    drop(e);
    let e = z.by_name("over-i32.txt")?;
    assert!(e.last_modified().is_some() && ut(&e).is_none());
    drop(e);
    let e = z.by_name("over-dos.txt")?;
    assert!(e.last_modified().map(parts) == Some((2107, 12, 31, 23, 59, 58)) && ut(&e).is_none());
    Ok(())
}

#[test]
fn open_archive_source_clears_nonblock_on_regular_files_and_rejects_fifos_without_blocking()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let regular = root.path().join("regular.txt");
    fs::write(&regular, b"hello")?;
    let parent = fs::File::open(root.path())?;

    let source = open_archive_source(&parent, std::ffi::OsStr::new("regular.txt"))?;
    let ArchiveSource::File(mut file) = source else {
        panic!("expected regular file source");
    };
    let flags = rustix::fs::fcntl_getfl(&file)?;
    assert!(
        !flags.contains(rustix::fs::OFlags::NONBLOCK),
        "regular archive source must not leave O_NONBLOCK set: {flags:?}"
    );
    let mut contents = Vec::new();
    file.read_to_end(&mut contents)?;
    assert_eq!(contents, b"hello");

    rustix::fs::mkfifoat(
        &parent,
        "direct.fifo",
        rustix::fs::Mode::from_bits_truncate(0o600),
    )?;
    let direct_err = open_archive_source(&parent, std::ffi::OsStr::new("direct.fifo"))
        .err()
        .expect("direct FIFO must be rejected");
    assert_eq!(
        direct_err,
        "Compression supports only regular files, folders, and symbolic links"
    );

    let swapped = root.path().join("swapped.txt");
    fs::write(&swapped, b"before")?;
    let swap_path = swapped.clone();
    let _quirks = FsQuirks::install(
        root.path(),
        Quirks {
            before: vec![(
                Op::OpenAt,
                "swapped.txt",
                0,
                Box::new(move || {
                    fs::remove_file(&swap_path).expect("remove regular file");
                    rustix::fs::mkfifoat(
                        rustix::fs::CWD,
                        &swap_path,
                        rustix::fs::Mode::from_bits_truncate(0o600),
                    )
                    .expect("create replacement fifo");
                }),
            )],
            ..Quirks::default()
        },
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let dir_path = root.path().to_path_buf();
    let worker = std::thread::spawn(move || {
        let dir = fs::File::open(&dir_path).expect("open parent");
        let _ = tx.send(open_archive_source(&dir, std::ffi::OsStr::new("swapped.txt")).map(|_| ()));
    });
    let raced = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("open_archive_source blocked on swapped-in FIFO");
    worker.join().expect("worker join");
    assert_eq!(
        raced.expect_err("swapped-in FIFO must be rejected"),
        "The file type changed during compression"
    );
    Ok(())
}
