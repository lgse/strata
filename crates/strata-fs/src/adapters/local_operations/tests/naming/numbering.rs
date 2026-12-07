// SPDX-License-Identifier: MIT

use super::super::super::{
    names::{Key, PlanEntry, Planned, fix::units, plan_names},
    paste_targets, transfer_source_name,
};
use super::*;
use crate::adapters::volume::NameLimit;

#[test]
fn copy_suffix_parsing_and_numbered_name_limits() {
    for (inp, stem, n) in [
        ("name", "name", None),
        ("name (1)", "name", Some(1u64)),
        ("name (0)", "name (0)", None),
        (
            "name (18446744073709551615)",
            "name (18446744073709551615)",
            None,
        ),
        (".gitignore (1)", ".gitignore", Some(1)),
    ] {
        assert_eq!(parse_copy_suffix(OsStr::new(inp)), (OsStr::new(stem), n));
    }
    let lim = NameLimit::default();
    assert_eq!(
        numbered_name(OsStr::new("a.tar"), 1, OsStr::new(".gz"), lim, false),
        "a.tar (1).gz"
    );
    assert_eq!(
        numbered_name(OsStr::new(".gitignore"), 1, OsStr::new(""), lim, false),
        ".gitignore (1)"
    );
    let wrapped: Vec<_> = numbered_names(OsStr::new("a (18446744073709551614).txt"), false, lim)
        .take(2)
        .collect();
    assert_eq!(wrapped, ["a (18446744073709551615).txt", "a (1).txt"]);

    let (bytes, units, smb, em) = (
        NameProfile::posix(Some(255)).limit,
        NameProfile::windows(Reserved::Bare, NameEncoding::Utf8).limit,
        NameProfile::smb(Some(255)).limit,
        "\u{1f600}",
    );
    for (name, dir, lim, want) in [
        (
            format!("{}.txt", "a".repeat(251)),
            false,
            bytes,
            format!("{} (1).txt", "a".repeat(247)),
        ),
        (
            format!("{}.v2", "d".repeat(250)),
            true,
            bytes,
            format!("{}. (1)", "d".repeat(250)),
        ),
        (
            em.repeat(126),
            false,
            units,
            format!("{} (1)", em.repeat(125)),
        ),
        (
            "a".repeat(212),
            true,
            smb,
            format!("{} (1)", "a".repeat(209)),
        ),
    ] {
        assert_eq!(
            numbered_names(OsStr::new(&name), dir, lim).next(),
            Some(OsString::from(want))
        );
    }
}

#[test]
fn plan_names_and_paste_targets_number_collisions_and_resolve_trash_uris() {
    use super::super::super::placement::{NUMBERED_NAME_ATTEMPTS, PlaceError};
    let pe = |name: &'static OsStr, fixing| PlanEntry {
        name,
        is_directory: false,
        fixing,
        repeatable: false,
    };
    let f =
        |n: &'static str, p: &'static str| (n, true, p, (n != p).then_some(RenameCause::Invalid));
    let a = |n: &'static str, p: &'static str| (n, true, p, Some(RenameCause::Alias));
    let u = |n: &'static str| (n, false, n, None);
    let ntfs = NameProfile::windows(Reserved::Bare, NameEncoding::Utf8);
    let rows = [
        (
            fat(),
            Key::Folded,
            vec![
                f("a?b", "a_b (3)"),
                f("a_b (1)", "a_b (1)"),
                f("a:b", "a_b (2)"),
                f("a_b", "a_b"),
            ],
        ),
        (fat(), Key::Exact, vec![f("A:b", "A_b"), f("a_b", "a_b")]),
        (fat(), Key::Folded, vec![u("x:y"), f("x?y", "x_y")]),
        (
            fat(),
            Key::Folded,
            vec![a("a_b", "a_b (2)"), f("a:b", "a_b (1)"), f("A_b", "A_b")],
        ),
        (
            ntfs,
            Key::Folded,
            vec![f("A.txt", "A.txt"), f("a.txt", "a.txt")],
        ),
    ];
    for (prof, key, mut row) in rows {
        for rev in [false, true] {
            if rev {
                row.reverse();
            }
            let entries: Vec<_> = row
                .iter()
                .map(|&(n, fix, ..)| PlanEntry {
                    name: OsStr::new(n),
                    is_directory: false,
                    fixing: fix,
                    repeatable: false,
                })
                .collect();
            let want: Vec<_> = row
                .iter()
                .map(|&(.., p, c)| Planned {
                    target: p.into(),
                    cause: c,
                })
                .collect();
            assert_eq!(plan_names(&entries, &prof, key), Ok(want));
        }
    }

    let taken: Vec<OsString> = std::iter::once("a_b".into())
        .chain((1..=NUMBERED_NAME_ATTEMPTS).map(|n| format!("a_b ({n})").into()))
        .collect();
    let entries: Vec<_> = taken
        .iter()
        .map(|name| PlanEntry {
            name,
            is_directory: false,
            fixing: false,
            repeatable: false,
        })
        .chain([pe(OsStr::new("a:b"), true)])
        .collect();
    assert_eq!(
        plan_names(&entries, &fat(), Key::Exact),
        Err(PlaceError::Exists)
    );

    use gio::FileType::{Directory, Regular};
    let sources = [
        "/one/a:b",
        "/two/a_b",
        "/one/v1.2:",
        "/two/v1.2:",
        "/one/x",
        "/two/X",
        "/three/x",
    ]
    .map(|s| transfer_source_name(&gio::File::for_path(s)));
    let kinds = [
        Some(Regular),
        Some(Regular),
        Some(Regular),
        Some(Directory),
        Some(Regular),
        Some(Regular),
        Some(Regular),
    ];
    let (inv, al, tk) = (
        Some(RenameCause::Invalid),
        Some(RenameCause::Alias),
        Some(RenameCause::Taken),
    );
    for (fat_fam, want) in [
        (
            false,
            [
                ("a:b", None),
                ("a_b", None),
                ("v1.2:", None),
                ("v1.2: (1)", tk),
                ("x (1)", al),
                ("X", None),
                ("x (2)", tk),
            ],
        ),
        (
            true,
            [
                ("a_b (1)", inv),
                ("a_b", None),
                ("v1.2_", inv),
                ("v1.2_ (1)", inv),
                ("x (1)", al),
                ("X", None),
                ("x (2)", tk),
            ],
        ),
    ] {
        let got = paste_targets(
            &sources,
            &fat(),
            (&[fat_fam; 7], &[true; 7], &[false; 7]),
            &kinds,
        )
        .expect("ok");
        assert_eq!(
            got,
            want.map(|(n, c)| Some(Planned {
                target: n.into(),
                cause: c
            }))
        );
    }
    for (uri, want) in [
        (
            "trash:///%5Cmnt%5CData%5C.Trash-1000%5Cfiles%5CSAMPLED.2",
            "SAMPLED.2",
        ),
        ("trash:///foo%5Cbar.txt", "foo\\bar.txt"),
    ] {
        let got = paste_targets(
            &[transfer_source_name(&gio::File::for_uri(uri))],
            &NameProfile::posix(Some(255)),
            (&[false], &[true], &[false]),
            &[None],
        )
        .expect("ok");
        assert_eq!(
            got[0].as_ref().map(|p| p.target.as_os_str()),
            Some(OsStr::new(want))
        );
    }
}

#[test]
fn numbered_names_fit_within_tiny_limits() {
    let byte_lim = |b| NameLimit {
        bytes: Some(b),
        ..NameLimit::default()
    };
    let unit_lim = |u| NameLimit {
        units: Some(u),
        ..NameLimit::default()
    };
    assert_eq!(
        numbered_name(OsStr::new("abc"), 1, OsStr::new(".c"), byte_lim(6), false),
        "ab (1)"
    );
    assert_eq!(
        numbered_name(OsStr::new("abc"), 1, OsStr::new(".c"), byte_lim(3), false),
        "(1)"
    );
    let limits = [
        byte_lim(1),
        byte_lim(2),
        byte_lim(3),
        byte_lim(4),
        byte_lim(6),
        unit_lim(1),
        unit_lim(3),
        NameLimit {
            bytes: Some(6),
            units: Some(4),
            folder_bytes: Some(3),
        },
    ];
    let cases = [
        ("abc", 1u64, ".c"),
        ("a", 1, ".c"),
        ("abc", 100, ".c"),
        ("a.tar", 1, ".gz"),
        ("CON", 1, ".txt"),
        ("NUL", 1, ".txt"),
        ("LPT1.tar", 1, ".gz"),
        ("\u{1f600}", 1, ".c"),
        ("\u{1f600}", 1, ""),
        (".a", 1, ""),
        ("..a", 1, ""),
        ("a", u64::MAX, ".txt"),
    ];
    for lim in limits {
        for dir in [false, true] {
            let max_bytes = lim
                .folder_bytes
                .filter(|_| dir)
                .into_iter()
                .chain(lim.bytes)
                .min()
                .map(usize::from);
            let max_units = lim.units.map(usize::from);
            for (stem, number, ext) in cases {
                let ext = if dir { "" } else { ext };
                let out = numbered_name(OsStr::new(stem), number, OsStr::new(ext), lim, dir);
                let bytes = out.as_encoded_bytes();
                assert!(!bytes.is_empty() && bytes != b"." && bytes != b"..");
                assert!(
                    max_bytes.is_none_or(|b| bytes.len() <= b)
                        && max_units.is_none_or(|u| units(bytes) <= u),
                    "{out:?} ({} B, {} U) exceeds ({max_bytes:?} B, {max_units:?} U)",
                    bytes.len(),
                    units(bytes)
                );
                assert!(out.to_str().is_some(), "non-UTF-8 output {out:?}");
            }
        }
    }
}
