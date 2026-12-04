// SPDX-License-Identifier: MIT

use super::{
    super::{MAYBE_BAD_PASSWORD, PASSWORD_REQUIRED},
    *,
};
use crate::services::INCORRECT_ARCHIVE_PASSWORD;

const ZIPCRYPTO_PW: &[u8] = b"zipsecret";

fn find_zipcrypto(path: &Path, header_reject: bool) -> Result<String, Box<dyn Error>> {
    for c in 0..4096u32 {
        let pw = if header_reject {
            format!("wrong-{c}")
        } else {
            c.to_string()
        };
        let mut z = zip::ZipArchive::new(fs::File::open(path)?)?;
        match z.by_index_with_options(
            0,
            zip::read::ZipReadOptions::new().password(Some(pw.as_bytes())),
        ) {
            Err(zip::result::ZipError::InvalidPassword) if header_reject => return Ok(pw),
            Err(zip::result::ZipError::InvalidPassword) => continue,
            Err(e) => return Err(e.into()),
            Ok(mut e) if !header_reject => {
                if e.read_to_end(&mut Vec::new()).is_err() {
                    return Ok(pw);
                }
            }
            Ok(_) => {}
        }
    }
    Err("no ZipCrypto candidate".into())
}

#[test]
fn encrypted_zip_sevenz_zipcrypto_and_partly_encrypted_outcomes() -> Result<(), Box<dyn Error>> {
    // AES ZIP & header-encrypted 7z.
    for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ] {
        let root = tempfile::tempdir()?;
        let src = root.path().join("file.txt");
        fs::write(&src, b"contents")?;
        let a = root.path().join("archive");
        write_compression_fixture(&a, &[src], format, Some("pw"))?;
        for (pw, is_req) in [(None, true), (Some("wrong"), false)] {
            let d = tempfile::tempdir()?;
            assert_eq!(
                matches!(
                    Decoder::with_password(format, pw)
                        .run(&a, d.path())
                        .expect_err("password error"),
                    ArchiveError::PasswordRequired(_)
                ),
                is_req
            );
            assert_empty(d.path())?;
        }
        let d = tempfile::tempdir()?;
        Decoder::with_password(format, Some("pw")).extract(&a, d.path())?;
        assert_eq!(fs::read(d.path().join("file.txt"))?, b"contents");
    }

    // ZipCrypto stored & deflated CRC collisions retryable, header-reject IncorrectPassword, missing PasswordRequired.
    use zip::unstable::write::FileOptionsExt;
    let deflated = b"hello from zipcrypto\n".repeat(64);
    for (method, body) in [
        (
            zip::CompressionMethod::Stored,
            b"hello from zipcrypto".as_slice(),
        ),
        (zip::CompressionMethod::Deflated, deflated.as_slice()),
    ] {
        let root = tempfile::tempdir()?;
        let a = root.path().join("pw.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&a)?);
        w.start_file(
            "some.txt",
            zip::write::SimpleFileOptions::default()
                .compression_method(method)
                .with_deprecated_encryption(ZIPCRYPTO_PW)?,
        )?;
        w.write_all(body)?;
        w.finish()?;
        let col = find_zipcrypto(&a, false)?;
        let d = tempfile::tempdir()?;
        assert_eq!(
            Decoder::with_password(ArchiveFormat::Zip, Some(&col))
                .run(&a, d.path())
                .expect_err("collision"),
            ArchiveError::IncorrectPassword(MAYBE_BAD_PASSWORD.into())
        );
        if method == zip::CompressionMethod::Stored {
            let rej = find_zipcrypto(&a, true)?;
            assert_eq!(
                Decoder::with_password(ArchiveFormat::Zip, Some(&rej))
                    .run(&a, d.path())
                    .expect_err("rejected"),
                ArchiveError::IncorrectPassword(INCORRECT_ARCHIVE_PASSWORD.into())
            );
            assert_eq!(
                Decoder::with_password(ArchiveFormat::Zip, None)
                    .run(&a, d.path())
                    .expect_err("missing"),
                ArchiveError::PasswordRequired(PASSWORD_REQUIRED.into())
            );
        }
        assert_empty(d.path())?;
        Decoder::with_password(ArchiveFormat::Zip, Some("zipsecret")).extract(&a, d.path())?;
        assert_eq!(fs::read(d.path().join("some.txt"))?, body);
    }

    // Content-encrypted 7z fixture (-mhe=off).
    let archive = include_bytes!("../fixtures/content-encrypted.7z");
    let (bad_d, ok_d) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let err = extract_7z_from_reader(
        Cursor::new(archive),
        bad_d.path(),
        "archive",
        "wrong".into(),
        &Arc::new(AtomicUsize::new(0)),
        &never_cancelled(),
        &mut TransferReport::default(),
    )
    .expect_err("wrong 7z password");
    assert!(
        err == ArchiveError::IncorrectPassword(MAYBE_BAD_PASSWORD.into())
            && bad_d.path().read_dir()?.next().is_none()
    );
    completed_extract(extract_7z_from_reader(
        Cursor::new(archive),
        ok_d.path(),
        "archive",
        "secret".into(),
        &Arc::new(AtomicUsize::new(0)),
        &never_cancelled(),
        &mut TransferReport::default(),
    )?)?;
    assert_eq!(
        fs::read(ok_d.path().join("document.txt"))?,
        b"private contents"
    );

    // Partly encrypted ZIP: password failure discards plain members so retry keeps name; damage in plain member stays Failed.
    let root = tempfile::tempdir()?;
    let a = root.path().join("mixed.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&a)?);
    w.start_file("README", zip::write::SimpleFileOptions::default())?;
    w.write_all(b"plain")?;
    w.start_file(
        "secret.txt",
        zip::write::SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "pw"),
    )?;
    w.write_all(b"secret")?;
    w.finish()?;
    for (attempt, expected) in [
        (None, PASSWORD_REQUIRED),
        (Some("wrong"), INCORRECT_ARCHIVE_PASSWORD),
    ] {
        let d = tempfile::tempdir()?;
        assert!(
            Decoder::with_password(ArchiveFormat::Zip, attempt)
                .run(&a, d.path())
                .expect_err("mixed zip password")
                .to_string()
                .contains(expected)
        );
        assert_empty(d.path())?;
        assert_eq!(
            Decoder::with_password(ArchiveFormat::Zip, Some("pw"))
                .extract(&a, d.path())?
                .as_deref(),
            Some("mixed")
        );
        assert_contents(
            d.path(),
            &[("mixed/README", b"plain"), ("mixed/secret.txt", b"secret")],
        )?;
    }

    let a2 = root.path().join("damaged.zip");
    let plain = b"plain member contents";
    let mut w = zip::ZipWriter::new(fs::File::create(&a2)?);
    w.start_file(
        "secret.txt",
        zip::write::SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "pw"),
    )?;
    w.write_all(b"secret")?;
    w.start_file(
        "README",
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )?;
    w.write_all(plain)?;
    w.finish()?;
    corrupt_stored_payload(&a2, plain, 0xff)?;
    let d = tempfile::tempdir()?;
    assert_failed_keeping(
        &Decoder::with_password(ArchiveFormat::Zip, Some("pw")).run(&a2, d.path()),
        "damaged",
        "",
    );
    assert!(
        fs::read(d.path().join("damaged/secret.txt"))? == b"secret"
            && !d.path().join("damaged/README").exists()
    );
    Ok(())
}
