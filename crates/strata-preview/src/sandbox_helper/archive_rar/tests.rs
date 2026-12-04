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

fn flip_byte(source: &[u8], index: usize) -> Vec<u8> {
    let mut bytes = source.to_vec();
    bytes[index] ^= 0xff;
    bytes
}

#[test]
fn truncated_and_corrupt_rar_headers_fail_while_valid_empty_and_sfx_succeed() {
    let invalid = Failure::from(INVALID_ARCHIVE);

    // Zero-member truncated or header-corrupt RAR5 and RAR4 inputs must fail before any Record::End.
    let head_main_bad_crc = flip_byte(RAR_UNICODE, 8);
    let head_file_bad_crc = flip_byte(RAR_UNICODE, 23);
    let head_crypt_bad_crc = flip_byte(RAR_ENC_HDR, 8);
    let zero_member_damaged: &[(&str, &[u8], Option<&str>)] = &[
        ("rar5-sig-only", &RAR_UNICODE[..8], None),
        ("rar5-mid-main", &RAR_UNICODE[..12], None),
        ("rar5-near-main-end", &RAR_UNICODE[..20], None),
        ("rar5-after-main", &RAR_UNICODE[..23], None),
        ("rar5-mid-file-header", &RAR_UNICODE[..40], None),
        ("rar5-late-file-header", &RAR_UNICODE[..60], None),
        ("rar5-mid-payload", &RAR_UNICODE[..75], None),
        (
            "rar5-corrupt-garbage",
            b"Rar!\x1a\x07\x01\x00corruptgarbage",
            None,
        ),
        ("rar5-bad-main-crc", &head_main_bad_crc, None),
        ("rar5-bad-file-crc", &head_file_bad_crc, None),
        ("rar4-sig-only", b"Rar!\x1a\x07\x00", None),
        ("rar4-mid-main", &RAR_VERSION[..10], None),
        ("rar4-after-main", &RAR_VERSION[..20], None),
        ("rar4-mid-file-header", &RAR_VERSION[..35], None),
        ("rar5-enc-after-crypt", &RAR_ENC_HDR[..46], None),
        ("rar5-enc-mid-iv", &RAR_ENC_HDR[..54], None),
        ("rar5-enc-no-ciphertext", &RAR_ENC_HDR[..62], None),
        (
            "rar5-enc-no-ciphertext-pw",
            &RAR_ENC_HDR[..62],
            Some("password"),
        ),
        ("rar5-enc-short-tail", &RAR_ENC_HDR[..78], Some("password")),
        ("rar5-enc-bad-crypt-crc", &head_crypt_bad_crc, None),
    ];
    for &(label, bytes, pw) in zero_member_damaged {
        let (res, mut r) = stream_rar(bytes, pw);
        assert_eq!(res.expect_err(label), INVALID_ARCHIVE, "{label}");
        wire::read_magic(&mut r).expect("magic");
        assert_eq!(
            wire::read_record(&mut r).expect("record"),
            Record::Error(invalid.clone()),
            "{label}"
        );
    }

    // Corrupt compressed payload fails in the member trailer without emitting Record::End.
    let bad_payload = flip_byte(RAR_UNICODE, 75);
    let (res, mut r) = stream_rar(&bad_payload, None);
    res.expect("trailer carries member failure");
    let (rd, _) = read_first_file(&mut r, "te…―st✌", 17);
    assert_eq!(Failure::from_io(rd.expect_err("corrupt payload")), invalid);

    // Damage after member 1 (missing/truncated/corrupt ENDARC or truncated member 2 header)
    // fails after streaming member 1, never emitting Record::End.
    let endarc_bad_crc = flip_byte(RAR_UNICODE, 88);
    let mut second_member_truncated = Vec::with_capacity(108);
    second_member_truncated.extend_from_slice(&RAR_UNICODE[..88]);
    second_member_truncated.extend_from_slice(&RAR_UNICODE[23..43]);
    let post_member_damaged: &[(&str, &[u8], &str, u64)] = &[
        ("rar5-missing-endarc", &RAR_UNICODE[..88], "te…―st✌", 17),
        ("rar5-truncated-endarc", &RAR_UNICODE[..92], "te…―st✌", 17),
        ("rar5-bad-endarc-crc", &endarc_bad_crc, "te…―st✌", 17),
        (
            "rar5-member2-truncated-header",
            &second_member_truncated,
            "te…―st✌",
            17,
        ),
        ("rar4-truncated-endarc", &RAR_VERSION[..83], "VERSION", 11),
    ];
    for &(label, bytes, name, sz) in post_member_damaged {
        let (res, mut r) = stream_rar(bytes, None);
        assert_eq!(res.expect_err(label), INVALID_ARCHIVE, "{label}");
        let (rd, body) = read_first_file(&mut r, name, sz);
        rd.expect(label);
        assert_eq!(body.len() as u64, sz, "{label}");
        assert_eq!(
            wire::read_record(&mut r).expect("error record"),
            Record::Error(invalid.clone()),
            "{label}"
        );
    }

    // Valid empty RAR5 and RAR4 archives succeed cleanly with Record::End and zero members.
    let mut empty_rar5 = Vec::with_capacity(31);
    empty_rar5.extend_from_slice(&RAR_UNICODE[..23]);
    empty_rar5.extend_from_slice(&RAR_UNICODE[88..96]);
    let mut empty_rar4 = Vec::with_capacity(27);
    empty_rar4.extend_from_slice(&RAR_VERSION[..20]);
    empty_rar4.extend_from_slice(&RAR_VERSION[80..87]);
    for (label, bytes) in [("empty-rar5", empty_rar5), ("empty-rar4", empty_rar4)] {
        let (res, mut r) = stream_rar(&bytes, None);
        res.expect(label);
        wire::read_magic(&mut r).expect("magic");
        assert_eq!(
            wire::read_record(&mut r).expect("end"),
            Record::End,
            "{label}"
        );
    }

    // Trailing padding after HEAD_ENDARC and SFX-prefixed RAR5 archives remain valid.
    let mut padded = RAR_UNICODE.to_vec();
    padded.extend_from_slice(&[0u8; 16]);
    let mut sfx = vec![0x90u8; 64];
    sfx.extend_from_slice(RAR_UNICODE);
    for (label, bytes) in [("padded-rar5", padded), ("sfx-rar5", sfx)] {
        let (res, mut r) = stream_rar(&bytes, None);
        res.expect(label);
        let (rd, body) = read_first_file(&mut r, "te…―st✌", 17);
        rd.expect(label);
        assert_eq!(body.len(), 17, "{label}");
        assert_eq!(
            wire::read_record(&mut r).expect("end"),
            Record::End,
            "{label}"
        );
    }
}
