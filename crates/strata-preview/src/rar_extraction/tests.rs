// SPDX-License-Identifier: MIT

use super::*;
use std::io::Cursor;

const META: WireMetadata = WireMetadata {
    mode: Some(0o100_644),
    modified: Some(WireTime::FileTime(130_830_000_680_000_000)),
};

fn raw(kind: u32, text: &[u8], size: u64, mode: u32, time: (u32, u64)) -> Vec<u8> {
    [
        &kind.to_le_bytes()[..],
        &(text.len() as u32).to_le_bytes(),
        &size.to_le_bytes(),
        &mode.to_le_bytes(),
        &time.0.to_le_bytes(),
        &time.1.to_le_bytes(),
        text,
    ]
    .concat()
}

#[test]
fn records_file_bodies_failures_and_malformed_frames() {
    let dos = WireMetadata {
        mode: None,
        modified: Some(WireTime::DosLocal(0x4707_8AA4)),
    };
    let mut buf = Vec::new();
    write_magic(&mut buf).expect("m");
    write_directory(&mut buf, "photos", META).expect("d0");
    write_directory(&mut buf, "plain", WireMetadata::default()).expect("d1");
    write_directory(&mut buf, "dos", dos).expect("d2");
    write_file_header(&mut buf, "report.txt", 4, META).expect("f");
    write_chunk(&mut buf, b"data").expect("c");
    write_file_ok(&mut buf).expect("ok");
    write_end(&mut buf).expect("end");

    let mut r = Cursor::new(buf);
    read_magic(&mut r).expect("m");
    for exp in [
        Record::Directory("photos".into(), META),
        Record::Directory("plain".into(), WireMetadata::default()),
        Record::Directory("dos".into(), dos),
        Record::File("report.txt".into(), 4, META),
    ] {
        assert_eq!(read_record(&mut r).expect("rec"), exp);
    }
    let mut body = Vec::new();
    FileBody::new(&mut r, 4).read_to_end(&mut body).expect("b");
    assert_eq!(body, b"data");
    assert_eq!(read_record(&mut r).expect("e"), Record::End);

    for kind in [
        FailureKind::Other,
        FailureKind::PasswordRequired,
        FailureKind::IncorrectPassword,
    ] {
        let f = Failure::new(kind, "failed");
        let (mut eb, mut tb) = (Vec::new(), Vec::new());
        write_error(&mut eb, &f).expect("e");
        assert_eq!(
            read_record(&mut Cursor::new(eb)).expect("e"),
            Record::Error(f.clone())
        );
        write_file_failed(&mut tb, &f).expect("t");
        let mut out = Vec::new();
        let err = FileBody::new(&mut Cursor::new(tb), 18)
            .read_to_end(&mut out)
            .expect_err("err");
        assert!(err.to_string() == "failed" && Failure::from_io(err) == f && out.is_empty());
    }

    let mut trunc = Vec::new();
    write_chunk(&mut trunc, b"abc").expect("c");
    write_file_ok(&mut trunc).expect("ok");
    let mut out = Vec::new();
    assert!(
        FileBody::new(&mut Cursor::new(trunc), 5)
            .read_to_end(&mut out)
            .is_err()
    );
    assert_eq!(out, b"abc");

    for stale in [b"NOTRARXX", b"STRRAR01", b"STRRAR02"] {
        assert!(read_magic(&mut Cursor::new(stale)).is_err());
    }
    for (st, msg) in [(0u32, b"x".as_slice()), (4, b"")] {
        let b = [
            &st.to_le_bytes()[..],
            &(msg.len() as u32).to_le_bytes(),
            msg,
        ]
        .concat();
        assert!(read_file_trailer(&mut Cursor::new(b)).is_err());
    }
    assert!(read_record(&mut Cursor::new(raw(2, b"", 0, NO_MODE, (0, 0)))).is_ok());

    let mut big = raw(0, b"", 0, NO_MODE, (0, 0));
    big[4..8].copy_from_slice(&(16 * 1024 * 1024u32).to_le_bytes());
    for bad in [
        big,
        raw(2, b"x", 0, NO_MODE, (0, 0)),
        raw(2, b"", 1, NO_MODE, (0, 0)),
        raw(2, b"", 0, 0o644, (0, 0)),
        raw(3, b"f", 0, NO_MODE, (1, 1)),
        raw(4, b"f", 1, NO_MODE, (0, 0)),
        raw(5, b"f", 0, 0o644, (0, 0)),
        raw(0, b"d", 0, NO_MODE, (0, 1)),
        raw(0, b"d", 0, NO_MODE, (2, u64::from(u32::MAX) + 1)),
        raw(0, b"d", 0, NO_MODE, (3, 0)),
        raw(6, b"", 0, NO_MODE, (0, 0)),
        raw(9, b"", 0, NO_MODE, (0, 0)),
        raw(0, &[0xff], 0, NO_MODE, (0, 0)),
    ] {
        assert!(read_record(&mut Cursor::new(bad)).is_err());
    }
}
