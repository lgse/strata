// SPDX-License-Identifier: MIT

use super::{
    super::{
        MAYBE_BAD_PASSWORD, PASSWORD_REQUIRED, UNSUPPORTED_ARCHIVE, archive_read_error,
        sevenz_decode_error, zip_error,
    },
    *,
};
use crate::services::INCORRECT_ARCHIVE_PASSWORD;
use sevenz_rust2::Error as SevenZError;
use zip::result::ZipError;

struct CancelAfter<'a>(fs::File, &'a AtomicUsize, &'a AtomicBool, usize);
impl Read for CancelAfter<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.load(Ordering::Relaxed) >= self.3 {
            self.2.store(true, Ordering::Relaxed);
        }
        self.0.read(buf)
    }
}
impl Seek for CancelAfter<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}

fn gzip(contents: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(contents)?;
    encoder.finish()
}

#[test]
fn gzip_trailer_check_is_cancellable() -> Result<(), Box<dyn Error>> {
    let valid = gzip(&[b'x'; 4096])?;
    let mut corrupt = valid.clone();
    let crc = corrupt.len() - 8;
    corrupt[crc] ^= 0xff;
    for (label, stream, cancelled, expected) in [
        ("valid", &valid, never_cancelled(), Ok(())),
        (
            "cancelled",
            &valid,
            always_cancelled(),
            Err(ArchiveError::Cancelled),
        ),
        (
            "corrupt",
            &corrupt,
            never_cancelled(),
            Err(ArchiveError::Failed(INVALID_ARCHIVE.to_owned())),
        ),
    ] {
        let members = super::super::GzipMembers::new(Cursor::new(stream));
        assert_eq!(
            super::super::verify_gzip_trailer(members, &cancelled),
            expected,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn cancellation_pending_lists_sanitization_and_sevenz_mid_copy() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let archive = root.path().join("content");
    for (format, pending) in [
        (ArchiveFormat::Zip, &["first.bin", "second.txt"][..]),
        (ArchiveFormat::SevenZ, &["first.bin", "second.txt"][..]),
        (ArchiveFormat::Tar, &["first.bin"][..]),
    ] {
        write_files(
            &archive,
            format,
            &[("first.bin", b"early"), ("second.txt", b"late")],
        )?;
        let dest = tempfile::tempdir()?;
        let out = Decoder::new(format)
            .named("archive")
            .cancelled()
            .run(&archive, dest.path())?;
        assert_eq!(not_attempted_of(out, ""), locations(dest.path(), pending));
        assert_empty(dest.path())?;
    }
    for format in [ArchiveFormat::Zip, ArchiveFormat::Tar] {
        write_files(&archive, format, &[("../outside", b"c")])?;
        let dest = tempfile::tempdir()?;
        let out = Decoder::new(format)
            .named("archive")
            .cancelled()
            .run(&archive, dest.path())?;
        assert_eq!(
            not_attempted_of(out, ""),
            locations(dest.path(), &["outside"])
        );
        assert_empty(dest.path())?;
    }

    // 7z streamless/duplicate pending tracking & mid-copy rename tracking.
    let a = root.path().join("mixed.7z");
    let mut w = sevenz_rust2::ArchiveWriter::create(&a)?;
    w.set_content_methods(vec![sevenz_rust2::EncoderConfiguration::new(
        sevenz_rust2::EncoderMethod::COPY,
    )]);
    for e in [
        sevenz_rust2::ArchiveEntry::new_directory("folder"),
        sevenz_rust2::ArchiveEntry::new_file("folder/same.txt"),
    ] {
        w.push_archive_entry::<Cursor<&[u8]>>(e, None)?;
    }
    push_7z_files(
        &mut w,
        &[
            ("folder/same.txt", b"one"),
            ("folder/same.txt", b"two"),
            ("folder/later.txt", b"later"),
        ],
        true,
    )?;
    for e in [
        sevenz_rust2::ArchiveEntry::new_directory("folder/empty"),
        sevenz_rust2::ArchiveEntry::new_file("folder/zero.txt"),
    ] {
        w.push_archive_entry::<Cursor<&[u8]>>(e, None)?;
    }
    w.finish()?;

    let d0 = tempfile::tempdir()?;
    let out0 = Decoder::new(ArchiveFormat::SevenZ)
        .named("archive")
        .cancelled()
        .run(&a, d0.path())?;
    assert_eq!(
        not_attempted_of(out0, ""),
        locations(
            d0.path(),
            &[
                "folder",
                "folder/same.txt",
                "folder/same.txt",
                "folder/same.txt",
                "folder/later.txt",
                "folder/empty",
                "folder/zero.txt"
            ]
        )
    );

    let dest = tempfile::tempdir()?;
    fs::create_dir(dest.path().join("folder"))?;
    fs::write(dest.path().join("folder/keep.txt"), b"original")?;
    let (progress, cancelled) = (Arc::new(AtomicUsize::new(0)), AtomicBool::new(false));
    let ArchiveOutcome::Cancelled {
        completed,
        failed,
        not_attempted,
    } = extract_7z_from_reader(
        CancelAfter(fs::File::open(&a)?, &progress, &cancelled, 1),
        dest.path(),
        "mixed.7z",
        sevenz_rust2::Password::empty(),
        &progress,
        &cancelled,
        &mut TransferReport::default(),
    )?
    else {
        panic!("cancel");
    };
    assert!(completed == locations(dest.path(), &["mixed/folder/same.txt"]) && failed.is_empty());
    assert_eq!(
        not_attempted,
        locations(
            dest.path(),
            &[
                "mixed/folder/same (2).txt",
                "mixed/folder",
                "mixed/folder/same.txt",
                "mixed/folder/later.txt",
                "mixed/folder/empty",
                "mixed/folder/zero.txt"
            ]
        )
    );
    assert_contents(dest.path(), &[("mixed/folder/same.txt", b"one")])?;
    assert!(!dest.path().join("mixed/folder/same (2).txt").exists());
    Ok(())
}

#[test]
fn damaged_lying_gzip_trailer_and_error_translation_cases() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let (garbage, src) = (root.path().join("garbage"), root.path().join("file.txt"));
    fs::write(&garbage, b"not an archive")?;
    fs::write(&src, b"harmless contents")?;
    for format in [
        ArchiveFormat::Zip,
        ArchiveFormat::SevenZ,
        ArchiveFormat::TarGz,
    ] {
        let dest = tempfile::tempdir()?;
        assert!(matches!(
            Decoder::new(format).run(&garbage, dest.path()),
            Err(ArchiveError::Failed(_))
        ));
        let trunc = root.path().join(format!("t.{format:?}"));
        write_compression_fixture(&trunc, std::slice::from_ref(&src), format, None)?;
        fs::OpenOptions::new()
            .write(true)
            .open(&trunc)?
            .set_len(12)?;
        assert_eq!(
            Decoder::new(format)
                .run(&trunc, dest.path())
                .expect_err("truncated")
                .to_string(),
            INVALID_ARCHIVE
        );
        assert_empty(dest.path())?;
    }

    // ZIP lying sizes (bomb & shortfall) & corrupt stored payload in ZIP & 7z.
    let dest = tempfile::tempdir()?;
    let bomb = root.path().join("bomb.zip");
    write_zip(&bomb, &[("zeros.bin", &vec![0u8; 8 << 20])])?;
    patch_zip_uncompressed_size(&bomb, 16)?;
    assert!(
        extract_zip(&bomb, dest.path())
            .expect_err("bomb")
            .contains("declared 16 bytes but produced more")
    );
    let short = root.path().join("short.zip");
    write_zip(&short, &[("note.txt", b"hello")])?;
    patch_zip_uncompressed_size(&short, 1000)?;
    assert!(
        extract_zip(&short, dest.path())
            .expect_err("short")
            .contains("declared 1,000 bytes but produced 5 bytes")
    );
    assert_empty(dest.path())?;

    for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ] {
        let a = root.path().join(format!("c.{format:?}"));
        let entries = [
            ("done.txt", b"done".as_slice()),
            ("broken.txt", b"payload".as_slice()),
        ];
        if format == ArchiveFormat::Zip {
            write_zip_stored(&a, &entries)?;
        } else {
            write_7z_stored(&a, &entries)?;
        }
        corrupt_stored_payload(&a, b"payload", 1)?;
        let d = tempfile::tempdir()?;
        fs::write(d.path().join("broken.txt"), b"original")?;
        assert_failed_keeping(
            &Decoder::new(format).named("archive.zip").run(&a, d.path()),
            "archive",
            "",
        );
        assert_contents(
            d.path(),
            &[("archive/done.txt", b"done"), ("broken.txt", b"original")],
        )?;
        assert!(!d.path().join("archive/broken.txt").exists());
    }

    // Gzip trailer CRC, truncated trailer, multi-member, and trailing junk vs zero-padding.
    let two = [
        (tar::EntryType::Regular, "a.txt", b"a".as_slice()),
        (tar::EntryType::Regular, "b.txt", b"b".as_slice()),
    ];
    let run_tgz = |p: &Path, d: &Path| {
        Decoder::new(ArchiveFormat::TarGz)
            .named("content.tar.gz")
            .run(p, d)
    };
    let bad = root.path().join("bad.tar.gz");
    write_tar_entries(&bad, &two, crate::model::ArchiveCompression::Gzip)?;
    corrupt_gzip_trailer(&bad, 8)?;
    let d = tempfile::tempdir()?;
    assert_failed_keeping(&run_tgz(&bad, d.path()), "content", "");
    assert_contents(
        d.path(),
        &[("content/a.txt", b"a"), ("content/b.txt", b"b")],
    )?;

    let cut = root.path().join("cut.tar.gz");
    write_tar_entries(&cut, &two[..1], crate::model::ArchiveCompression::Gzip)?;
    let len = fs::metadata(&cut)?.len();
    fs::OpenOptions::new()
        .write(true)
        .open(&cut)?
        .set_len(len - 3)?;
    assert_failed_keeping(&run_tgz(&cut, tempfile::tempdir()?.path()), "content", "");

    for corrupt_second in [false, true] {
        let a = root.path().join(format!("m-{corrupt_second}.tar.gz"));
        write_tar_entries(&a, &two, crate::model::ArchiveCompression::None)?;
        split_into_gzip_members(&a, 1024)?;
        if corrupt_second {
            corrupt_gzip_trailer(&a, 8)?;
        }
        let res = run_tgz(&a, tempfile::tempdir()?.path());
        if corrupt_second {
            assert_failed_keeping(&res, "content", "");
        } else {
            assert_eq!(completed_extract(res?)?.as_deref(), Some("content"));
        }
    }
    for (padding, ok) in [(vec![0, 0, b'x'], false), (vec![0; 10_240], true)] {
        let a = root.path().join(format!("p-{ok}.tar.gz"));
        write_tar_entries(&a, &two, crate::model::ArchiveCompression::Gzip)?;
        let mut bytes = fs::read(&a)?;
        bytes.extend_from_slice(&padding);
        fs::write(&a, bytes)?;
        let res = run_tgz(&a, tempfile::tempdir()?.path());
        if ok {
            assert!(matches!(res, Ok(ArchiveOutcome::Completed(Some(n))) if n == "content"));
        } else {
            assert_failed_keeping(&res, "content", "");
        }
    }

    // Error translation tables.
    let fail = |s: &str| ArchiveError::Failed(s.into());
    let wrong = |s: &str| ArchiveError::IncorrectPassword(s.into());
    let req = || ArchiveError::PasswordRequired(PASSWORD_REQUIRED.into());
    assert_eq!(
        zip_error(ZipError::UnsupportedArchive("enc")),
        fail(UNSUPPORTED_ARCHIVE)
    );
    assert_eq!(zip_error(ZipError::FileNotFound), fail(INVALID_ARCHIVE));
    assert_eq!(
        zip_error(ZipError::InvalidPassword),
        wrong(INCORRECT_ARCHIVE_PASSWORD)
    );
    assert_eq!(
        zip_error(ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED)),
        req()
    );
    assert_eq!(sevenz_decode_error(SevenZError::PasswordRequired), req());
    assert_eq!(
        sevenz_decode_error(SevenZError::MaybeBadPassword(
            io::ErrorKind::InvalidData.into()
        )),
        wrong(MAYBE_BAD_PASSWORD)
    );
    assert_eq!(
        sevenz_decode_error(SevenZError::UnsupportedVersion { major: 9, minor: 0 }),
        fail(UNSUPPORTED_ARCHIVE)
    );
    let read_err = |e, pw| super::super::super::archive_read_failed(archive_read_error(e, pw));
    assert_eq!(
        read_err(io::ErrorKind::InvalidData.into(), false),
        fail(INVALID_ARCHIVE)
    );
    assert_eq!(
        read_err(io::ErrorKind::InvalidData.into(), true),
        wrong(MAYBE_BAD_PASSWORD)
    );
    assert_eq!(
        read_err(
            io::Error::other(SevenZError::ChecksumVerificationFailed),
            false
        ),
        fail(INVALID_ARCHIVE)
    );
    assert_eq!(
        archive_read_error(io::Error::new(io::ErrorKind::PermissionDenied, "d"), false).kind(),
        io::ErrorKind::PermissionDenied
    );
    Ok(())
}

#[test]
fn junk_after_compressed_tar_and_xz_payload_damage_report_a_damaged_archive()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    // Junk after the compressed stream lies past TAR's end marker; only the tail check reads it.
    for (format, name) in [
        (ArchiveFormat::TarXz, "content.tar.xz"),
        (ArchiveFormat::TarZst, "content.tar.zst"),
        (ArchiveFormat::TarBz2, "content.tar.bz2"),
    ] {
        let a = root.path().join(format!("junk-{name}"));
        write_files(&a, format, &[("a.txt", b"a"), ("b.txt", b"b")])?;
        let mut bytes = fs::read(&a)?;
        bytes.extend_from_slice(b"junk");
        fs::write(&a, bytes)?;
        let res = Decoder::new(format)
            .named(name)
            .run(&a, tempfile::tempdir()?.path());
        assert_failed_keeping(&res, "content", name);
    }

    // The xz decoder words payload damage itself; none of that text may reach the user.
    let filler: Vec<u8> = (0..64 * 1024_u32)
        .map(|i| b'a' + (i.wrapping_mul(2_654_435_761) >> 28) as u8)
        .collect();
    let intact = root.path().join("intact.tar.xz");
    write_files(&intact, ArchiveFormat::TarXz, &[("filler.txt", &filler)])?;
    let intact = fs::read(&intact)?;
    for eighth in 1..8 {
        let mut bytes = intact.clone();
        bytes[intact.len() * eighth / 8] ^= 1;
        let a = root.path().join(format!("flip-{eighth}.tar.xz"));
        fs::write(&a, bytes)?;
        let res = Decoder::new(ArchiveFormat::TarXz).run(&a, tempfile::tempdir()?.path());
        assert!(
            matches!(&res, Err(ArchiveError::Failed(m)) if m.starts_with(INVALID_ARCHIVE)),
            "byte {eighth}/8: {res:?}"
        );
    }
    Ok(())
}

struct FailsOnceAt {
    data: Vec<u8>,
    position: usize,
    fail_at: usize,
    failed: bool,
}

impl Read for FailsOnceAt {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let available = io::BufRead::fill_buf(self)?;
        let count = available.len().min(buffer.len());
        buffer[..count].copy_from_slice(&available[..count]);
        io::BufRead::consume(self, count);
        Ok(count)
    }
}

impl io::BufRead for FailsOnceAt {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.position == self.fail_at && !self.failed {
            self.failed = true;
            return Err(io::ErrorKind::Interrupted.into());
        }
        let end = if self.position < self.fail_at {
            self.fail_at
        } else {
            self.data.len()
        };
        Ok(&self.data[self.position..end])
    }

    fn consume(&mut self, amount: usize) {
        self.position += amount;
    }
}

#[test]
fn a_failed_read_between_gzip_members_does_not_end_the_stream() -> Result<(), Box<dyn Error>> {
    let gzip = |contents: &[u8]| -> io::Result<Vec<u8>> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(contents)?;
        encoder.finish()
    };
    let first = gzip(b"first member, ")?;
    let mut data = first.clone();
    data.extend(gzip(b"second member")?);
    let mut members = super::super::GzipMembers::new(FailsOnceAt {
        data,
        position: 0,
        fail_at: first.len(),
        failed: false,
    });

    let mut decoded = Vec::new();
    let mut interruptions = 0;
    let mut buffer = [0; 64];
    loop {
        match members.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => decoded.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => interruptions += 1,
            Err(error) => return Err(error.into()),
        }
    }

    assert_eq!(interruptions, 1);
    assert_eq!(decoded, b"first member, second member");
    assert_eq!(members.verify_padding(&never_cancelled()), Ok(()));
    Ok(())
}
