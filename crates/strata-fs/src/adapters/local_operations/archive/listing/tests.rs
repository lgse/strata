// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    io::{Read, Seek, SeekFrom},
    path::Path,
    rc::Rc,
    sync::atomic::AtomicBool,
};

use super::{
    ARCHIVE_TOO_LARGE_MESSAGE, ARCHIVE_UNSUPPORTED_MESSAGE, ArchiveListingStatus, BudgetReader,
    INVALID_ARCHIVE, MAX_ARCHIVE_ENTRIES, MAX_TAR_COMPRESSED_BYTES, collect_tar_seekable,
    decode_archive_listing, ensure_entry_budget, list_archive_entries_direct, list_tar,
};
use crate::{
    adapters::local_operations::archive::fixtures::{
        always_cancelled, compress_bytes, never_cancelled, patch_zip_entry_count, write_7z,
        write_7z_stored, write_compression_fixture, write_tar, write_tar_entries, write_zip_stored,
    },
    sandbox::archive_listing::encode_archive_result,
    services::ArchiveFormat,
};

fn list_err(path: &Path, fmt: ArchiveFormat) -> String {
    list_archive_entries_direct(path, fmt, None, &never_cancelled())
        .err()
        .expect("error")
}

fn write_gnu_tar(path: &Path, entries: &[(tar::EntryType, &str, &[u8])]) {
    let mut b = tar::Builder::new(std::fs::File::create(path).expect("tar"));
    for &(ty, name, data) in entries {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(ty);
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        b.append_data(&mut h, name, data).expect("append");
    }
    b.finish().expect("finish");
}

fn list_entries(path: &Path, fmt: ArchiveFormat) -> Vec<(String, bool, u64)> {
    list_archive_entries_direct(path, fmt, None, &never_cancelled())
        .expect("listing")
        .entries
        .into_iter()
        .map(|e| (e.name, e.directory, e.size))
        .collect()
}

#[test]
fn format_listings_seeking_passwords_and_wire_contract() {
    let dir = tempfile::tempdir().expect("dir");

    // ZIP (unicode + cancel), TAR (PAX skip + GNU long name + cancel), TAR.GZ, 7z, and truncation.
    let zip = dir.path().join("sample.zip");
    write_zip_stored(
        &zip,
        &[("src/lib.rs", b"fn main(){}"), ("héllo/文件.txt", b"x")],
    )
    .expect("zip");
    assert_eq!(
        list_entries(&zip, ArchiveFormat::Zip),
        [
            ("src/lib.rs".into(), false, 11),
            ("héllo/文件.txt".into(), false, 1)
        ]
    );
    assert!(
        list_archive_entries_direct(&zip, ArchiveFormat::Zip, None, &always_cancelled()).is_err()
    );

    let tar = dir.path().join("ext.tar");
    let long_name = "d/".repeat(60) + "file.txt";
    write_gnu_tar(
        &tar,
        &[
            (tar::EntryType::XGlobalHeader, "pax_global_header", b""),
            (tar::EntryType::Regular, &long_name, b"data"),
        ],
    );
    assert_eq!(
        list_entries(&tar, ArchiveFormat::Tar),
        [(long_name, false, 4)]
    );
    assert!(
        list_archive_entries_direct(&tar, ArchiveFormat::Tar, None, &always_cancelled()).is_err()
    );

    let tgz = dir.path().join("sample.tar.gz");
    write_tar(
        &tgz,
        "hello.txt",
        b"hi",
        crate::model::ArchiveCompression::Gzip,
    )
    .expect("tgz");
    assert_eq!(
        list_entries(&tgz, ArchiveFormat::TarGz),
        [("hello.txt".into(), false, 2)]
    );
    for (name, compression, format) in [
        (
            "sample.tar.xz",
            crate::model::ArchiveCompression::Xz,
            ArchiveFormat::TarXz,
        ),
        (
            "sample.tar.zst",
            crate::model::ArchiveCompression::Zstd,
            ArchiveFormat::TarZst,
        ),
        (
            "sample.tar.bz2",
            crate::model::ArchiveCompression::Bzip2,
            ArchiveFormat::TarBz2,
        ),
    ] {
        let compressed = dir.path().join(name);
        write_tar(&compressed, "hello.txt", b"hi", compression).expect("compressed tar");
        assert_eq!(
            list_entries(&compressed, format),
            [("hello.txt".into(), false, 2)],
            "{format:?}"
        );
    }

    let plain = dir.path().join("concat-source.tar");
    write_tar(
        &plain,
        "joined.txt",
        b"joined",
        crate::model::ArchiveCompression::None,
    )
    .expect("plain");
    let tar_bytes = std::fs::read(&plain).expect("read tar");
    let split = tar_bytes.len() / 2;
    for (name, compression, format) in [
        (
            "concat.tar.xz",
            crate::model::ArchiveCompression::Xz,
            ArchiveFormat::TarXz,
        ),
        (
            "concat.tar.zst",
            crate::model::ArchiveCompression::Zstd,
            ArchiveFormat::TarZst,
        ),
        (
            "concat.tar.bz2",
            crate::model::ArchiveCompression::Bzip2,
            ArchiveFormat::TarBz2,
        ),
    ] {
        let mut bytes = compress_bytes(&tar_bytes[..split], compression).expect("first");
        bytes.extend(compress_bytes(&tar_bytes[split..], compression).expect("second"));
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("concat");
        assert_eq!(
            list_entries(&path, format),
            [("joined.txt".into(), false, 6)],
            "{format:?}"
        );
    }

    let sz = dir.path().join("sample.7z");
    write_7z(&sz, "folder/child.txt", b"x").expect("7z");
    assert!(list_entries(&sz, ArchiveFormat::SevenZ).contains(&(
        "folder/child.txt".into(),
        false,
        1
    )));

    for (p, fmt) in [
        (&zip, ArchiveFormat::Zip),
        (&sz, ArchiveFormat::SevenZ),
        (&tgz, ArchiveFormat::TarGz),
    ] {
        let bytes = std::fs::read(p).expect("r");
        std::fs::write(p, &bytes[..bytes.len() / 2]).expect("w");
        assert_eq!(list_err(p, fmt), INVALID_ARCHIVE, "{fmt:?}");
    }

    // Large plain TAR seeks past member payloads rather than reading them.
    let payload: Vec<u8> = (0..(4 * 1024 * 1024)).map(|i| (i % 251) as u8).collect();
    let big_tar = dir.path().join("big.tar");
    write_tar_entries(
        &big_tar,
        &[
            (tar::EntryType::Regular, "big.bin", &payload),
            (tar::EntryType::Regular, "small.txt", b"hi"),
        ],
        crate::model::ArchiveCompression::None,
    )
    .expect("big");
    struct Counted<R>(R, Rc<Cell<u64>>, Rc<Cell<u64>>);
    impl<R: Read> Read for Counted<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(buf)?;
            self.1.set(self.1.get() + n as u64);
            Ok(n)
        }
    }
    impl<R: Seek> Seek for Counted<R> {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            let p = self.0.seek(pos)?;
            self.2.set(self.2.get() + 1);
            Ok(p)
        }
    }
    let (bytes, seeks) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let listing = collect_tar_seekable(
        Counted(
            std::fs::File::open(&big_tar).expect("o"),
            bytes.clone(),
            seeks.clone(),
        ),
        &never_cancelled(),
    )
    .expect("seek");
    assert!(
        seeks.get() >= 1
            && bytes.get() * 16 < std::fs::metadata(&big_tar).expect("m").len()
            && listing.entries.len() == 2
    );

    // Password status on encrypted ZIP & 7z + wire tolerance.
    let src = dir.path().join("folder");
    std::fs::create_dir_all(&src).expect("src");
    std::fs::write(src.join("item.txt"), b"contents").expect("item");
    for (name, fmt) in [
        ("s.zip", ArchiveFormat::Zip),
        ("s.7z", ArchiveFormat::SevenZ),
    ] {
        let p = dir.path().join(name);
        write_compression_fixture(&p, std::slice::from_ref(&src), fmt, Some("s3cret"))
            .expect("enc");
        for (pw, exp) in [
            (None, ArchiveListingStatus::NeedsPassword),
            (Some("s3cret"), ArchiveListingStatus::Open),
            (Some("wrong"), ArchiveListingStatus::WrongPassword),
        ] {
            assert_eq!(
                list_archive_entries_direct(&p, fmt, pw, &never_cancelled())
                    .expect("l")
                    .status,
                exp
            );
        }
    }

    assert_eq!(
        decode_archive_listing(&encode_archive_result(&Err(INVALID_ARCHIVE.into())))
            .err()
            .expect("err"),
        INVALID_ARCHIVE
    );
    let tol = decode_archive_listing(br#"{"status":"open","entries":[{"name":"a.txt","directory":false,"size":1,"future":true}],"message":null,"future":1}"#).expect("ok");
    assert_eq!(tol.entries.len(), 1);
}

#[test]
fn entry_size_decompression_caps_and_error_classification() {
    assert!(ensure_entry_budget(MAX_ARCHIVE_ENTRIES - 1).is_ok());
    assert_eq!(
        ensure_entry_budget(MAX_ARCHIVE_ENTRIES),
        Err(ARCHIVE_TOO_LARGE_MESSAGE.into())
    );

    // BudgetReader exact cap, overflow, and cancellation.
    let (ok, cancel) = (AtomicBool::new(false), AtomicBool::new(true));
    let mut out = Vec::new();
    BudgetReader {
        inner: &b"hello"[..],
        remaining: 5,
        cancelled: &ok,
    }
    .read_to_end(&mut out)
    .expect("exact");
    assert_eq!(out, b"hello");
    out.clear();
    let err = BudgetReader {
        inner: &b"hello world"[..],
        remaining: 5,
        cancelled: &ok,
    }
    .read_to_end(&mut out)
    .expect_err("over");
    assert!(err.to_string() == ARCHIVE_TOO_LARGE_MESSAGE && out == b"hello");
    assert_eq!(
        BudgetReader {
            inner: &b"hi"[..],
            remaining: 10,
            cancelled: &cancel
        }
        .read(&mut [0u8; 4])
        .expect_err("c")
        .to_string(),
        "Preview cancelled"
    );

    // Over-cap entry counts, inflated ZIP count, deep tar, and compressed/decompressed tar.gz caps.
    let dir = tempfile::tempdir().expect("dir");
    let names: Vec<String> = (0..=MAX_ARCHIVE_ENTRIES)
        .map(|i| format!("f{i:05}.txt"))
        .collect();
    let pairs: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), b"".as_slice())).collect();
    let tpairs: Vec<_> = names
        .iter()
        .map(|n| (tar::EntryType::Regular, n.as_str(), b"".as_slice()))
        .collect();
    for fmt in [
        ArchiveFormat::Zip,
        ArchiveFormat::SevenZ,
        ArchiveFormat::TarGz,
    ] {
        let p = dir.path().join(format!("over.{fmt:?}"));
        match fmt {
            ArchiveFormat::Zip => write_zip_stored(&p, &pairs).expect("z"),
            ArchiveFormat::SevenZ => write_7z_stored(&p, &pairs).expect("7"),
            ArchiveFormat::TarGz => {
                write_tar_entries(&p, &tpairs, crate::model::ArchiveCompression::Gzip).expect("g")
            }
            _ => unreachable!(),
        }
        assert_eq!(list_err(&p, fmt), ARCHIVE_TOO_LARGE_MESSAGE, "{fmt:?}");
    }

    let inf = dir.path().join("inf.zip");
    write_zip_stored(&inf, &[("real.txt", b"x")]).expect("zip");
    patch_zip_entry_count(&inf, u16::MAX).expect("patch");
    assert!(
        list_archive_entries_direct(&inf, ArchiveFormat::Zip, None, &never_cancelled()).is_err()
    );

    let deep = dir.path().join("deep.tar");
    write_gnu_tar(
        &deep,
        &[(
            tar::EntryType::Regular,
            &("ab/".repeat(5000) + "file.txt"),
            b"hi",
        )],
    );
    assert_eq!(
        list_err(&deep, ArchiveFormat::Tar),
        ARCHIVE_TOO_LARGE_MESSAGE
    );

    let over_gz = dir.path().join("over.tar.gz");
    std::fs::File::create(&over_gz)
        .expect("f")
        .set_len(MAX_TAR_COMPRESSED_BYTES + 1)
        .expect("len");
    assert_eq!(
        list_err(&over_gz, ArchiveFormat::TarGz),
        ARCHIVE_TOO_LARGE_MESSAGE
    );

    let over_xz = dir.path().join("over.tar.xz");
    let file = std::fs::File::create(&over_xz).expect("create sparse xz");
    file.set_len(MAX_TAR_COMPRESSED_BYTES + 1)
        .expect("sparse len");
    assert_eq!(
        list_err(&over_xz, ArchiveFormat::TarXz),
        ARCHIVE_TOO_LARGE_MESSAGE
    );

    // Over a small budget: inflating one byte past MAX_TAR_DECOMPRESSED_BYTES takes seconds.
    let budget = 1024 * 1024;
    let bomb = dir.path().join("bomb.tar.gz");
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        std::fs::File::create(&bomb).expect("f"),
        flate2::Compression::default(),
    ));
    let mut h = tar::Header::new_gnu();
    h.set_size(budget + 1);
    h.set_entry_type(tar::EntryType::Regular);
    h.set_mode(0o644);
    b.append_data(&mut h, "big.bin", std::io::repeat(0).take(budget + 1))
        .expect("app");
    b.into_inner().expect("in").finish().expect("fin");
    let gzip = crate::model::ArchiveCompression::Gzip;
    assert_eq!(
        list_tar(&bomb, gzip, budget, &never_cancelled()).err(),
        Some(ARCHIVE_TOO_LARGE_MESSAGE.into())
    );
    assert_eq!(
        list_archive_entries_direct(&bomb, ArchiveFormat::TarGz, None, &never_cancelled())
            .map(|listing| listing.entries.len()),
        Ok(1)
    );

    // Junk, RAR unsupported, and duplicate ZIP entries.
    let junk = dir.path().join("junk");
    std::fs::write(&junk, b"this is definitely not an archive file....").expect("junk");
    for (fmt, exp) in [
        (ArchiveFormat::Zip, INVALID_ARCHIVE),
        (ArchiveFormat::SevenZ, INVALID_ARCHIVE),
        (ArchiveFormat::Rar, ARCHIVE_UNSUPPORTED_MESSAGE),
    ] {
        assert_eq!(list_err(&junk, fmt), exp, "{fmt:?}");
    }
    let dup = dir.path().join("dup.zip");
    write_zip_stored(&dup, &[("first.txt", b"1"), ("other.txt", b"2")]).expect("dup");
    let mut bytes = std::fs::read(&dup).expect("r");
    for off in bytes
        .windows(9)
        .enumerate()
        .filter_map(|(i, v)| (v == b"other.txt").then_some(i))
        .collect::<Vec<_>>()
    {
        bytes[off..off + 9].copy_from_slice(b"first.txt");
    }
    std::fs::write(&dup, bytes).expect("w");
    assert_eq!(
        list_err(&dup, ArchiveFormat::Zip),
        ARCHIVE_UNSUPPORTED_MESSAGE
    );
}
