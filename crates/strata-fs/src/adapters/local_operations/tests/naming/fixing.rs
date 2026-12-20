// SPDX-License-Identifier: MIT

use std::os::unix::ffi::OsStrExt;

use super::super::super::names::fix::{refusal, units};
use super::*;
use crate::adapters::volume::{NameLimit, Strip};

#[test]
fn cut_names_device_names_and_smb_private_use_mappings() {
    let bytes = NameProfile::posix(Some(255));
    let units = NameProfile::windows(Reserved::Bare, NameEncoding::Utf8);
    let full = NameProfile::windows(Reserved::Full, NameEncoding::Utf8);
    let flag = "\u{1f1eb}\u{1f1f7}";
    for (name, p, dir, want) in [
        (
            format!("abx{}.txt", "\u{301}".repeat(600)),
            units,
            false,
            format!("abx{}.txt", "\u{301}".repeat(248)),
        ),
        (flag.repeat(40), bytes, false, flag.repeat(31)),
        (
            format!(
                "{}\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}.txt",
                "a".repeat(240)
            ),
            bytes,
            false,
            format!("{}.txt", "a".repeat(240)),
        ),
        (
            format!(
                "{}\u{dc1}\u{dca}\u{200d}\u{dbb}\u{dd3}.txt",
                "a".repeat(242)
            ),
            bytes,
            false,
            format!("{}.txt", "a".repeat(242)),
        ),
        (
            format!("{}\u{e01}\u{e33}.txt", "a".repeat(248)),
            bytes,
            false,
            format!("{}.txt", "a".repeat(248)),
        ),
        (
            format!("{}.tar.gz", "a".repeat(300)),
            bytes,
            false,
            format!("{}.tar.gz", "a".repeat(248)),
        ),
        (
            format!("{}.txt", "a".repeat(300)),
            bytes,
            true,
            "a".repeat(255),
        ),
        (
            format!("CON{}x", " ".repeat(300)),
            units,
            false,
            "CON_".into(),
        ),
    ] {
        let (cut, cause) = fixed(OsStr::new(&name), &p, dir);
        assert!(
            cut.as_os_str() == OsStr::new(&want)
                && cause == Some(RenameCause::TooLong)
                && fixed(&cut, &p, dir).0 == cut
        );
    }

    let fx = |s: &str, p: &NameProfile| fix_name(OsStr::new(s), p, false).name.into_owned();
    for dev in ["CON", "NUL", "COM1", "COM\u{b9}"] {
        let (dot, mark) = (format!("{dev}.txt"), format!("{dev}_.txt"));
        assert_eq!(fx(dev, &units), OsStr::new(&format!("{dev}_")));
        assert_eq!(
            fx(&dot, &units),
            OsStr::new(if dev == "NUL" { &mark } else { &dot })
        );
        assert_eq!(fx(&dot, &full), OsStr::new(&mark));
    }
    assert_eq!(fix_name(OsStr::new("COM10"), &full, false).cause, None);

    for (mapped, rep, kept) in [
        (PrivateUse::Sfm, '\u{f022}', '\u{f026}'),
        (PrivateUse::Sfu, '\u{f03a}', '\u{f022}'),
    ] {
        let p = NameProfile {
            mapped: Some(mapped),
            ..NameProfile::smb(Some(255))
        };
        assert_eq!(fx(&format!("x{rep}y"), &p), OsStr::new("x_y"));
        let s = format!("x{kept}y");
        assert_eq!(fx(&s, &p), OsStr::new(&s));
    }
}

#[test]
fn fixing_a_fixed_name_changes_nothing() {
    let starts: [&[u8]; 4] = [b"a", b" ", b"CON", b"\xff"];
    let runs: [&[u8]; 7] = [
        b"a",
        b" ",
        b".",
        b":",
        b"\x01",
        "\u{4e2d}".as_bytes(),
        "\u{1f600}".as_bytes(),
    ];
    let ends: [&[u8]; 3] = [b"", b".txt", b" ."];
    let profiles = [
        NameProfile::posix(Some(64)),
        NameProfile::windows(Reserved::Bare, NameEncoding::Utf8),
        NameProfile::windows(Reserved::Full, NameEncoding::Utf8Bmp),
        NameProfile::windows(Reserved::Bare, NameEncoding::Ascii),
        sfm_smb(),
        gvfs_profile("mtp"),
    ];
    let mut st: u32 = 0x9e37_79b9;
    let mut below = |n: usize| {
        st ^= st << 13;
        st ^= st >> 17;
        st ^= st << 5;
        st as usize % n
    };
    for _ in 0..160 {
        let mut raw = starts[below(starts.len())].to_vec();
        for _ in 0..=below(3) {
            let r = runs[below(runs.len())];
            for _ in 0..=below(80) {
                raw.extend_from_slice(r);
            }
        }
        raw.extend_from_slice(ends[below(ends.len())]);
        let (name, dir) = (OsString::from_vec(raw), below(2) == 0);
        for p in &profiles {
            let out = fix_name(&name, p, dir).name.into_owned();
            assert_eq!(fix_name(&out, p, dir).name, out);
            let lim = p
                .limit
                .folder_bytes
                .filter(|_| dir)
                .into_iter()
                .chain(p.limit.bytes)
                .min();
            assert!(
                lim.is_none_or(|b| out.len() <= usize::from(b))
                    && !out.as_encoded_bytes().starts_with(b".")
            );
            if p.encoding != NameEncoding::AnyBytes {
                let s = out.to_str().expect("ok");
                assert!(
                    p.limit
                        .units
                        .is_none_or(|u| s.encode_utf16().count() <= usize::from(u))
                );
                assert!(p.encoding != NameEncoding::Ascii || s.is_ascii());
                assert!(p.encoding != NameEncoding::Utf8Bmp || s.chars().all(|c| c <= '\u{ffff}'));
            }
            if let Some(t) = name.to_str() {
                assert_eq!(refusal(t, p, dir).is_none(), out == name);
            }
            if let Some(s) = out.to_str() {
                assert_eq!(refusal(s, p, dir), None);
            }
        }
    }
}

fn assert_fixed_within_limit(name: &OsStr, p: &NameProfile, dir: bool) {
    let max_bytes = p
        .limit
        .folder_bytes
        .filter(|_| dir)
        .into_iter()
        .chain(p.limit.bytes)
        .min()
        .map(usize::from);
    let max_units = p.limit.units.map(usize::from);
    let out = fix_name(name, p, dir).name.into_owned();
    let bytes = out.as_encoded_bytes();
    assert!(
        !bytes.is_empty() && bytes != b"." && bytes != b"..",
        "invalid fallback {out:?} for {name:?} ({p:?}, dir={dir})"
    );
    assert!(
        max_bytes.is_none_or(|b| bytes.len() <= b) && max_units.is_none_or(|u| units(bytes) <= u),
        "{out:?} ({} B, {} U) exceeds ({max_bytes:?} B, {max_units:?} U) for {name:?}",
        bytes.len(),
        units(bytes)
    );
    if let Some(text) = out.to_str() {
        assert_eq!(refusal(text, p, dir), None, "{out:?} refused for {name:?}");
    }
    if let Some(raw) = name.to_str() {
        assert_eq!(refusal(raw, p, dir).is_none(), out == name);
    }
    let again = fix_name(&out, p, dir);
    assert_eq!((again.name.as_ref(), again.cause), (out.as_os_str(), None));
}

#[test]
fn tiny_limits_never_overflow_or_leak_reserved_names() {
    let byte_lim = |b| NameLimit {
        bytes: Some(b),
        ..NameLimit::default()
    };
    let unit_lim = |u| NameLimit {
        units: Some(u),
        ..NameLimit::default()
    };
    let win_full = |limit| NameProfile {
        limit,
        ..NameProfile::windows(Reserved::Full, NameEncoding::Utf8)
    };
    assert_eq!(
        fixed(OsStr::new("CON"), &win_full(byte_lim(3)), false).0,
        "CO_"
    );
    assert_eq!(
        fixed(OsStr::new("CON.ab"), &win_full(byte_lim(6)), false).0,
        "CO_.ab"
    );
    assert_eq!(
        fixed(OsStr::new("COM\u{b9}"), &win_full(unit_lim(4)), false).0,
        "COM_"
    );

    let limits = [
        byte_lim(1),
        byte_lim(2),
        byte_lim(3),
        byte_lim(4),
        byte_lim(5),
        byte_lim(6),
        byte_lim(7),
        byte_lim(14),
        unit_lim(1),
        unit_lim(3),
        unit_lim(4),
        NameLimit {
            bytes: Some(5),
            units: Some(4),
            folder_bytes: Some(3),
        },
    ];
    let names: &[&[u8]] = &[
        b"CON",
        b"PRN",
        b"AUX",
        b"NUL",
        b"con",
        b"CON.txt",
        b"NUL.txt",
        b"CON.ab",
        b"CONx.aa",
        b"CON ",
        b" CON",
        b"CON  .a",
        b"COM1",
        b"COM9",
        "COM\u{b9}".as_bytes(),
        "COM\u{b9}.a".as_bytes(),
        b"LPT1",
        b"LPT1.tar.gz",
        b"CONIN$",
        b"CONOUT$",
        b"CONOUT$x.abcdef",
        "CON\u{301}x".as_bytes(),
        "CON_\u{301}".as_bytes(),
        "\u{1f600}".as_bytes(),
        "\u{1f600}.c".as_bytes(),
        "\u{1f600}abc".as_bytes(),
        "\u{4e2d}.txt".as_bytes(),
        "\u{1f1eb}\u{1f1f7}".as_bytes(),
        "a\u{301}b".as_bytes(),
        b".a",
        b".abc",
        b"..a",
        b"..abc",
        ".\u{1f600}".as_bytes(),
        "..\u{1f600}".as_bytes(),
        b"...",
        b"   ",
        b"CON\xff",
        b"CON.\xff",
        b"\xff\xff\xff\xff",
    ];
    for limit in limits {
        let profiles = [
            NameProfile {
                limit,
                ..NameProfile::posix(None)
            },
            NameProfile {
                limit,
                ..NameProfile::windows(Reserved::Bare, NameEncoding::Utf8)
            },
            win_full(limit),
            NameProfile {
                strip: Strip::Ends,
                ..win_full(limit)
            },
            NameProfile {
                encoding: NameEncoding::AnyBytes,
                ..win_full(limit)
            },
        ];
        for p in &profiles {
            for dir in [false, true] {
                for raw in names {
                    assert_fixed_within_limit(OsStr::from_bytes(raw), p, dir);
                }
            }
        }
    }
}
