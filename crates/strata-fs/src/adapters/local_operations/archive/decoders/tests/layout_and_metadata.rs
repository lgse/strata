// SPDX-License-Identifier: MIT

use super::*;

fn fmem<'a>(name: &'a str, contents: &'a [u8]) -> FixtureMember<'a> {
    FixtureMember::File {
        name,
        contents,
        mode: None,
        modified: None,
    }
}

fn fmod<'a>(name: &'a str, contents: &'a [u8], mode: u32) -> FixtureMember<'a> {
    FixtureMember::File {
        name,
        contents,
        mode: Some(mode),
        modified: Some(STORED_TIME),
    }
}

#[test]
fn decoders_nesting_root_markers_traversal_links_modes_and_timestamps() -> Result<(), Box<dyn Error>>
{
    let root = tempfile::tempdir()?;
    const CORE: [ArchiveFormat; 3] = [
        ArchiveFormat::Zip,
        ArchiveFormat::SevenZ,
        ArchiveFormat::Tar,
    ];

    // Nesting, conflict suffixing, empty dirs/files, and progress across ZIP, encrypted 7z, and TAR.GZ.
    for (format, password) in [
        (ArchiveFormat::Zip, None),
        (ArchiveFormat::SevenZ, Some("pw")),
        (ArchiveFormat::TarGz, None),
    ] {
        let src = root.path().join(format!("src-{format:?}"));
        fs::create_dir_all(src.join("nested"))?;
        fs::create_dir(src.join("empty"))?;
        fs::write(src.join("item.txt"), b"contents")?;
        fs::write(src.join("nested/zero.txt"), b"")?;
        let archive = root.path().join(format!("nest-{format:?}"));
        write_compression_fixture(&archive, &[src], format, password)?;
        let dest = tempfile::tempdir()?;
        fs::create_dir_all(dest.path().join(format!("src-{format:?}")))?;
        let dec = Decoder::with_password(format, password);
        assert_eq!(
            dec.extract(&archive, dest.path())?,
            Some(format!("src-{format:?} (2)"))
        );
        assert_eq!(dec.progress(), 5);
        assert!(
            dest.path()
                .join(format!("src-{format:?} (2)/empty"))
                .is_dir()
        );
        assert_eq!(
            fs::read(dest.path().join(format!("src-{format:?} (2)/item.txt")))?,
            b"contents"
        );
    }

    // Root dir skipping, PAX headers, and empty/root-file rejections.
    let a = root.path().join("r.tar");
    write_tar_entries(
        &a,
        &[
            (
                tar::EntryType::XGlobalHeader,
                "pax_global_header",
                b"52 comment=abc\n",
            ),
            (tar::EntryType::Directory, "./", b""),
            (tar::EntryType::Directory, "./folder/", b""),
            (tar::EntryType::Regular, "./folder/item.txt", b"ok"),
        ],
        crate::model::ArchiveCompression::None,
    )?;
    let d = tempfile::tempdir()?;
    let dec = Decoder::new(ArchiveFormat::Tar).named("archive");
    assert!(
        dec.extract(&a, d.path())? == Some("folder".into())
            && dec.progress() == 2
            && !d.path().join("pax_global_header").exists()
    );

    let z = root.path().join("r.zip");
    write_zip(&z, &[("./", b""), ("./hello.txt", b"hi")])?;
    assert_eq!(
        Decoder::new(ArchiveFormat::Zip).extract(&z, tempfile::tempdir()?.path())?,
        Some("hello.txt".into())
    );
    write_zip(&z, &[("../", b"p")])?;
    let Err(ArchiveError::Failed(m)) =
        Decoder::new(ArchiveFormat::Zip).run(&z, tempfile::tempdir()?.path())
    else {
        panic!("bad")
    };
    assert!(m.contains("Refusing empty archive path"));

    // Path traversal sanitized, destination symlinks never followed, symlink escape refused, and links preserved.
    for format in CORE {
        let a = root.path().join("trav");
        write_files(
            &a,
            format,
            &[("../escaped.txt", b"escaped"), ("after.txt", b"after")],
        )?;
        let d = tempfile::tempdir_in(root.path())?;
        assert_eq!(
            Decoder::new(format)
                .named("archive")
                .extract(&a, d.path())?,
            Some("archive".into())
        );
        assert_contents(
            d.path(),
            &[
                ("archive/escaped.txt", b"escaped"),
                ("archive/after.txt", b"after"),
            ],
        )?;
        assert!(!root.path().join("escaped.txt").exists());

        let case = tempfile::tempdir()?;
        let (dest, ext) = (case.path().join("d"), case.path().join("ext"));
        fs::create_dir(&dest)?;
        fs::create_dir(&ext)?;
        std::os::unix::fs::symlink(case.path().join("missing"), dest.join("dangling"))?;
        std::os::unix::fs::symlink(&ext, dest.join("redirect"))?;
        for (name, published, written) in [
            ("dangling", "dangling (2)", "dangling (2)"),
            ("redirect/marker", "redirect (2)", "redirect (2)/marker"),
        ] {
            let a = case.path().join("a");
            write_files(&a, format, &[(name, b"escaped")])?;
            assert_eq!(
                Decoder::new(format).extract(&a, &dest)?,
                Some(published.into())
            );
            assert_contents(&dest, &[(written, b"escaped")])?;
            assert!(!case.path().join("missing").exists() && !ext.join("marker").exists());
        }

        let target = ext.to_str().ok_or("utf8")?;
        let esc = case.path().join(format!("escape.{}", format.extension()));
        write_members(
            &esc,
            format,
            &[
                FixtureMember::Symlink {
                    name: "lnk",
                    target: target.as_bytes(),
                },
                fmem("lnk/escape.txt", b"escaped"),
            ],
        )?;
        let d = tempfile::tempdir()?;
        let Err(ArchiveError::Failed(msg)) = Decoder::new(format).run(&esc, d.path()) else {
            panic!("{format:?}")
        };
        assert!(
            msg.starts_with("Refusing to extract through the symbolic link “lnk”.")
                && !ext.join("escape.txt").exists()
        );
        assert_symlink(&d.path().join("escape/lnk"), target)?;

        let links = case.path().join(format!("links.{}", format.extension()));
        let mut members = vec![
            fmem("data.txt", b"payload"),
            FixtureMember::Symlink {
                name: "lnk",
                target: b"data.txt",
            },
            FixtureMember::Symlink {
                name: "abs",
                target: b"/etc/hostname",
            },
        ];
        if format != ArchiveFormat::Zip {
            members.push(FixtureMember::Symlink {
                name: "lnk",
                target: b"abs",
            });
        }
        if format == ArchiveFormat::Tar {
            members.push(FixtureMember::HardLink {
                name: "hard",
                target: "data.txt",
            });
        }
        write_members(&links, format, &members)?;
        let d = tempfile::tempdir()?;
        assert_eq!(
            Decoder::new(format).extract(&links, d.path())?.as_deref(),
            Some("links")
        );
        let out = d.path().join("links");
        assert_symlink(&out.join("lnk"), "data.txt")?;
        assert_symlink(&out.join("abs"), "/etc/hostname")?;
        if format != ArchiveFormat::Zip {
            assert_symlink(&out.join("lnk (2)"), "abs")?;
        }
        if format == ArchiveFormat::Tar {
            assert_hard_link(&out.join("hard"), &out.join("data.txt"))?;
        }
    }

    // Unsupported TAR members (FIFO, dangling hard link).
    for (name, ty) in [("pipe", Some(tar::EntryType::Fifo)), ("dangling", None)] {
        let a = root.path().join("special.tar");
        match ty {
            Some(t) => write_tar_entries(
                &a,
                &[(tar::EntryType::Regular, "ok.txt", b"ok"), (t, name, b"")],
                crate::model::ArchiveCompression::None,
            )?,
            None => write_members(
                &a,
                ArchiveFormat::Tar,
                &[
                    fmem("ok.txt", b"ok"),
                    FixtureMember::HardLink {
                        name,
                        target: "missing.txt",
                    },
                ],
            )?,
        }
        let d = tempfile::tempdir()?;
        let Err(ArchiveError::Failed(msg)) = Decoder::new(ArchiveFormat::Tar).run(&a, d.path())
        else {
            panic!("{name}")
        };
        assert!(
            msg.contains(name)
                && msg.contains("remain in “special”")
                && fs::symlink_metadata(d.path().join("special").join(name)).is_err()
        );
    }

    // Stored modes/mtimes (setuid strip & read-only dir) & ZIP UT over DOS.
    let mode_members = [
        fmod("bin/run.sh", b"#!/bin/sh\n", 0o755),
        fmod("suid", b"s", 0o4755),
        FixtureMember::Directory {
            name: "ro",
            mode: Some(0o555),
            modified: Some(STORED_TIME),
        },
        fmod("ro/child.txt", b"c", 0o644),
    ];
    for format in CORE {
        let a = root.path().join(format!("modes.{}", format.extension()));
        write_members(&a, format, &mode_members)?;
        let d = tempfile::tempdir()?;
        Decoder::new(format).extract(&a, d.path())?;
        let out = d.path().join("modes");
        for (n, m) in [
            ("bin/run.sh", 0o755),
            ("suid", 0o4755),
            ("ro/child.txt", 0o644),
            ("ro", 0o555),
        ] {
            assert_mode_and_time(&out.join(n), m, i64::try_from(STORED_TIME)?)?;
        }
        fs::set_permissions(out.join("ro"), fs::Permissions::from_mode(0o755))?;
    }

    let dos_zip = root.path().join("dos-attrs.zip");
    write_zip(&dos_zip, &[("note.txt", b"dos")])?;
    patch_zip_external_attributes(&dos_zip, 0x20)?;
    let dos_dest = tempfile::tempdir()?;
    Decoder::new(ArchiveFormat::Zip).extract(&dos_zip, dos_dest.path())?;
    assert_eq!(
        fs::metadata(dos_dest.path().join("note.txt"))?
            .permissions()
            .mode()
            & 0o777,
        expected_mode(0o666)
    );

    let times = root.path().join("times.zip");
    let dos = zip::DateTime::from_date_and_time(2000, 1, 1, 0, 0, 0)?;
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(dos);
    let (mut ext, mut neg) = (opts.into_full_options(), opts.into_full_options());
    ext.add_extra_field(0x5455, zip_extended_timestamp(STORED_TIME)?, false)?;
    neg.add_extra_field(0x5455, [1, 0xff, 0xff, 0xff, 0xff], false)?;
    let mut zw = zip::ZipWriter::new(fs::File::create(&times)?);
    zw.start_file("extended.txt", ext)?;
    zw.write_all(b"e")?;
    zw.start_file("dos.txt", opts)?;
    zw.write_all(b"d")?;
    zw.start_file("negative.txt", neg)?;
    zw.write_all(b"n")?;
    zw.finish()?;
    let d = tempfile::tempdir()?;
    Decoder::new(ArchiveFormat::Zip).extract(&times, d.path())?;
    assert_eq!(
        fs::metadata(d.path().join("times/extended.txt"))?.mtime(),
        i64::try_from(STORED_TIME)?
    );
    let dos_local = glib::DateTime::from_local(2000, 1, 1, 0, 0, 0.0)?.to_unix();
    for n in ["dos.txt", "negative.txt"] {
        assert_eq!(
            fs::metadata(d.path().join("times").join(n))?.mtime(),
            dos_local
        );
    }
    Ok(())
}
