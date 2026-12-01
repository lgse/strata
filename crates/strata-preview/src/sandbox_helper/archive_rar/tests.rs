// SPDX-License-Identifier: MIT

use super::*;
use crate::rar_extraction::{self as wire, Record};
use std::io::Cursor;

const RAR_VERSION: &[u8] = include_bytes!("../../../../../tests/fixtures/rar/version.rar");
const RAR_ENC: &[u8] = include_bytes!("../../../../../tests/fixtures/rar/encrypted.rar");
const RAR_ENC_HDR: &[u8] =
    include_bytes!("../../../../../tests/fixtures/rar/comment-hpw-password.rar");
const RAR_UNICODE: &[u8] = include_bytes!("../../../../../tests/fixtures/rar/unicode.rar");

fn stream_rar(bytes: &[u8], pw: Option<&str>) -> (Result<(), String>, Cursor<Vec<u8>>) {
    let dir = tempfile::tempdir().expect("dir");
    let p = dir.path().join("a.rar");
    std::fs::write(&p, bytes).expect("w");
    let mut buf = Vec::new();
    (run(&p, pw, &mut buf), Cursor::new(buf))
}

fn read_first_file(
    r: &mut Cursor<Vec<u8>>,
    name: &str,
    sz: u64,
) -> (std::io::Result<usize>, Vec<u8>) {
    wire::read_magic(r).expect("m");
    assert!(
        matches!(wire::read_record(r).expect("rec"), Record::File(n, s, _) if n == name && s == sz)
    );
    let mut body = Vec::new();
    let res = std::io::Read::read_to_end(&mut wire::FileBody::new(r, sz), &mut body);
    (res, body)
}

#[test]
fn native_callbacks_and_streaming_plain_unicode_encrypted_and_corrupt_rar() {
    let err = call(None, None, |s| {
        assert_eq!(callback(UCM_LARGEDICT, s, 2 * 1024 * 1024, 1024 * 1024), -1);
        ERAR_LARGE_DICT
    })
    .expect_err("dict");
    assert_eq!(err, Failure::from(LARGE_DICTIONARY));

    let chunk = [42u8; 65536];
    let mut n = 0;
    let mut sink = |b: &[u8]| {
        n += b.len();
        Ok(())
    };
    call(None, Some(&mut sink), |s| {
        for _ in 0..1024 {
            assert_eq!(
                callback(
                    native::UCM_PROCESSDATA,
                    s,
                    chunk.as_ptr() as native::LPARAM,
                    chunk.len() as native::LPARAM
                ),
                1
            );
        }
        0
    })
    .expect("ok");
    assert_eq!(n, 1024 * 65536);

    let (res, mut r) = stream_rar(RAR_VERSION, None);
    res.expect("ok");
    wire::read_magic(&mut r).expect("m");
    let dos = ((((2015 - 1980) << 9) | (8 << 5) | 7) << 16) | ((17 << 11) | (21 << 5) | 4);
    assert_eq!(
        wire::read_record(&mut r).expect("rec"),
        Record::File(
            "VERSION".into(),
            11,
            wire::WireMetadata {
                mode: Some(0o100_644),
                modified: Some(wire::WireTime::DosLocal(dos))
            }
        )
    );
    let mut body = Vec::new();
    std::io::Read::read_to_end(&mut wire::FileBody::new(&mut r, 11), &mut body).expect("b");
    assert!(body == b"unrar-0.4.0" && wire::read_record(&mut r).expect("e") == Record::End);

    let (res, mut r) = stream_rar(RAR_UNICODE, None);
    res.expect("uni");
    wire::read_magic(&mut r).expect("m");
    let ft = (1_575_909_292 + 11_644_473_600) * 10_000_000 + 8_261_501;
    let mut non_ascii = false;
    loop {
        match wire::read_record(&mut r).expect("rec") {
            Record::File(n, sz, m) => {
                assert_eq!(m.modified, Some(wire::WireTime::FileTime(ft)));
                non_ascii |= !n.is_ascii();
                std::io::copy(&mut wire::FileBody::new(&mut r, sz), &mut std::io::sink())
                    .expect("d");
            }
            Record::Directory(n, _) => non_ascii |= !n.is_ascii(),
            Record::End => break,
            Record::Error(e) => panic!("{e}"),
        }
    }
    assert!(
        non_ascii
            && stream_rar(b"Rar!\x1a\x07\x00corrupt", None)
                .0
                .expect_err("bad")
                == INVALID_ARCHIVE
    );

    let need_pw = Failure::new(FailureKind::PasswordRequired, PASSWORD_REQUIRED);
    let bad_pw = Failure::new(FailureKind::IncorrectPassword, MAYBE_BAD_PASSWORD);
    for (pw, exp) in [
        (None, Err(&need_pw)),
        (Some("wrong-password"), Err(&bad_pw)),
        (Some("unrar"), Ok(b"target\nCargo.lock\n".as_slice())),
    ] {
        let (res, mut r) = stream_rar(RAR_ENC, pw);
        res.expect("ok");
        let (rd, body) = read_first_file(&mut r, ".gitignore", 18);
        match exp {
            Ok(b) => {
                rd.expect("b");
                assert_eq!(body, b);
            }
            Err(f) => {
                assert!(&Failure::from_io(rd.expect_err("e")) == f && body.is_empty());
            }
        }
    }
    for (pw, exp) in [(None, &need_pw), (Some("wrong"), &bad_pw)] {
        let (res, mut r) = stream_rar(RAR_ENC_HDR, pw);
        assert!(res.is_err());
        wire::read_magic(&mut r).expect("m");
        assert_eq!(
            wire::read_record(&mut r).expect("e"),
            Record::Error(exp.clone())
        );
    }
    let (res, mut r) = stream_rar(RAR_ENC_HDR, Some("password"));
    res.expect("ok");
    let (rd, body) = read_first_file(&mut r, ".gitignore", 18);
    rd.expect("b");
    assert_eq!(body, b"target\nCargo.lock\n");
}
