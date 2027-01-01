// SPDX-License-Identifier: MIT

use super::*;
use crate::model::NameComparison;
use MetadataValue::{Known, Unavailable, Unknown};
use SortKey::*;

fn f(n: &str) -> FileEntry {
    file(&format!("/fixture/{n}"), n)
}
fn d(n: &str) -> FileEntry {
    child("/fixture", n)
}
fn vp(sort_key: SortKey, desc: bool, folders_first: bool) -> ViewPreferences {
    let sort_direction = if desc {
        SortDirection::Descending
    } else {
        SortDirection::Ascending
    };
    ViewPreferences {
        sort_key,
        sort_direction,
        folders_first,
        ..Default::default()
    }
}
fn vp_cmp(sort_key: SortKey, desc: bool, ff: bool, natural: bool, cs: bool) -> ViewPreferences {
    let name_comparison = NameComparison {
        natural,
        case_sensitive: cs,
    };
    ViewPreferences {
        name_comparison,
        ..vp(sort_key, desc, ff)
    }
}
fn s_names(es: &[FileEntry], p: ViewPreferences) -> Vec<String> {
    names(&unshared(super::super::sort_entries(shared(es), p)))
}
fn merged_batches(es: &[FileEntry], prefs: ViewPreferences) -> Vec<FileEntry> {
    let mut merged = vec![];
    for batch in es.chunks(4) {
        let mut rep = merged.clone();
        let (next, ins) = super::super::merge_entries(merged, shared(batch), prefs);
        for x in ins {
            rep.splice(x.position..x.position, x.entries);
        }
        assert_eq!(rep, next);
        merged = next;
    }
    unshared(merged)
}
fn one_by_one(es: &[FileEntry], prefs: ViewPreferences) -> Vec<FileEntry> {
    let (mut out, mut sp) = (vec![], vec![]);
    for e in es {
        super::super::insert_monitored_entry(&mut out, Arc::new(e.clone()), prefs, &mut sp);
    }
    unshared(out)
}

#[test]
fn name_type_extension_time_media_and_unsorted_ordering() {
    let mut s = loaded("/fixture", vec![d("z")]);
    assert!(s.select(0, 0));
    let (_, ins) = s.apply_batch(RequestId(1), vec![d("a")]).expect("ok");
    assert_eq!(ins[0].position, 0);
    assert_eq!(col_names(&s, 0), ["a", "z"]);
    assert_eq!(s.columns[0].selected, Some(1));
    assert!(s.descend(0, loc("/fixture/child"), RequestId(2)));
    s.apply_batch(RequestId(2), children("/fixture/child", &["a", "z"]));
    assert!(s.apply_sort_preferences(1, desc()).is_some());
    assert_eq!(s.columns[0].entries[0].display_name, "a");
    assert_eq!(s.columns[1].entries[0].display_name, "z");

    assert_eq!(compare_display_names("file", "FILE"), Ordering::Greater);
    assert_eq!(
        compare_display_names("Straße", "STRASSE"),
        Ordering::Greater
    );
    for (l, r) in [
        ("File 2", "File 10"),
        ("File 99999999999999999999", "File 100000000000000000000"),
        ("File 02", "File 2"),
        ("Straße 2", "STRASSE 10"),
        ("File 2", "File 2a"),
    ] {
        assert_eq!(compare_display_names(l, r), Ordering::Less);
        assert_eq!(compare_display_names(r, l), Ordering::Greater);
    }
    let nat = [
        "über_10",
        "über_2",
        "Straße_1",
        "STRASSE_2",
        "café",
        "Banana",
        "apple",
    ]
    .map(f);
    let exp_nat = [
        "apple",
        "Banana",
        "café",
        "Straße_1",
        "STRASSE_2",
        "über_2",
        "über_10",
    ];
    assert_eq!(s_names(&nat, ViewPreferences::default()), exp_nat);
    let alpha = vp_cmp(Name, false, true, false, false);
    let cs = vp_cmp(Name, false, true, true, true);
    assert_eq!(
        s_names(&["file2", "file10", "file1"].map(f), alpha),
        ["file1", "file10", "file2"]
    );
    assert_eq!(
        s_names(&["a2", "Z10", "a10", "Z2"].map(f), cs),
        ["Z2", "Z10", "a2", "a10"]
    );

    let mixed = [
        f("z.qqq"),
        f("b.json"),
        d("dir_z"),
        d("dir_a"),
        f("doc.pdf"),
    ];
    assert_eq!(
        s_names(&mixed, vp(Type, false, true)),
        ["dir_a", "dir_z", "b.json", "doc.pdf", "z.qqq"]
    );
    assert_eq!(
        s_names(&mixed, vp(Type, true, false)),
        ["z.qqq", "doc.pdf", "b.json", "dir_a", "dir_z"]
    );

    let exts = [
        "z.rs",
        "file2.md",
        "file10.md",
        "a.tar.gz",
        ".gitignore",
        "readme",
    ]
    .map(f);
    let exp_ext = [
        ".gitignore",
        "readme",
        "a.tar.gz",
        "file2.md",
        "file10.md",
        "z.rs",
    ];
    assert_eq!(s_names(&exts, vp(Extension, false, true)), exp_ext);

    let timed: Vec<_> = [
        ("unk", Unknown),
        ("new", Known(20)),
        ("unavail", Unavailable),
        ("old", Known(10)),
    ]
    .into_iter()
    .map(|(n, v)| FileEntry {
        created_unix_seconds: v.clone(),
        recent_unix_seconds: v,
        ..f(n)
    })
    .collect();
    assert_eq!(
        s_names(&timed, vp(Recency, true, false)),
        ["unavail", "unk", "new", "old"]
    );
    assert_eq!(
        s_names(&timed, vp(Created, false, false)),
        ["old", "new", "unavail", "unk"]
    );
    assert_eq!(
        s_names(&timed, vp(Created, true, false)),
        ["new", "old", "unavail", "unk"]
    );

    let media = [
        d("b-dir"),
        f("a.txt"),
        FileEntry {
            duration_seconds: Known(120),
            ..f("a.mp3")
        },
        FileEntry {
            image_dimensions: Known((2000, 1000)),
            ..f("p.jpg")
        },
        FileEntry {
            duration_seconds: Known(30),
            image_dimensions: Known((1080, 1920)),
            ..f("v.mp4")
        },
    ];
    assert_eq!(
        s_names(&media, vp(Duration, false, false)),
        ["v.mp4", "a.mp3", "a.txt", "b-dir", "p.jpg"]
    );
    assert_eq!(
        s_names(&media, vp(Dimensions, true, false)),
        ["v.mp4", "p.jpg", "a.mp3", "a.txt", "b-dir"]
    );
    assert_eq!(s_names(&media, vp(Duration, false, true))[0], "b-dir");

    let uns = [f("z.txt"), d("z-d"), f("a.txt"), d("a-d")];
    let up = vp(Unsorted, true, true);
    let exp_u = ["z-d", "a-d", "z.txt", "a.txt"];
    assert_eq!(s_names(&uns, up), exp_u);
    assert_eq!(names(&merged_batches(&uns, up)), exp_u);
    assert_eq!(names(&one_by_one(&uns, up)), exp_u);

    let dotted = [
        hidden("/fixture/.a", ".a"),
        f("z.txt"),
        d("dir"),
        FileEntry {
            kind: EntryKind::File,
            ..hidden("/fixture/.b", ".b")
        },
        f("m.txt"),
    ];
    for (key, desc, ff, exp) in [
        (Name, false, true, ["dir", "m.txt", "z.txt", ".a", ".b"]),
        (Name, true, true, ["dir", "z.txt", "m.txt", ".a", ".b"]),
        (Name, true, false, ["z.txt", "m.txt", "dir", ".b", ".a"]),
        (Unsorted, false, true, ["dir", "z.txt", "m.txt", ".a", ".b"]),
        (
            Unsorted,
            false,
            false,
            ["z.txt", "dir", "m.txt", ".a", ".b"],
        ),
    ] {
        let p = ViewPreferences {
            hidden_last: true,
            ..vp(key, desc, ff)
        };
        assert_eq!(s_names(&dotted, p), exp, "{p:?}");
    }
}

#[test]
fn keyed_sort_batch_merge_monitor_and_parallel_sort_match_reference() {
    let raw = [
        "ß.txt",
        "ss.txt",
        "İ.txt",
        "i.txt",
        "中文10.txt",
        "中文2.txt",
        "FILE.txt",
        "file.txt",
        "file02.txt",
        "file2.txt",
        "file000000002.txt",
        "file0000000001.txt",
        "file999999999.txt",
        "file1000000000.txt",
        "file2part10",
        "file2part3",
        "FILE12.txt",
        "abcdefg0010",
        "abcdefg2",
        "café.png",
        "same.txt",
        "same.txt",
    ];
    let es: Vec<FileEntry> = raw
        .into_iter()
        .enumerate()
        .map(|(i, n)| {
            let t = [Known(20), Known(10), Unavailable][i % 3].clone();
            let kind = if i.is_multiple_of(4) {
                EntryKind::Directory
            } else {
                EntryKind::File
            };
            let size = [Unknown, Unavailable, Known(10), Known(10)][i % 4].clone();
            FileEntry {
                kind,
                size,
                is_hidden: i % 5 < 2,
                created_unix_seconds: t.clone(),
                recent_unix_seconds: t.clone(),
                modified_unix_seconds: t,
                ..file(&format!("/fixture/{i}/{n}"), n)
            }
        })
        .collect();

    for key in [
        Name,
        Type,
        Size,
        Modified,
        Extension,
        Created,
        Unsorted,
        Recency,
        DeviceOrder,
    ] {
        for desc in [false, true] {
            for (nat, cs) in [(true, false), (false, false), (true, true), (false, true)] {
                for (ff, hidden_last) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let p = ViewPreferences {
                        hidden_last,
                        ..vp_cmp(key, desc, ff, nat, cs)
                    };
                    let mut exp = es.clone();
                    exp.sort_by(|l, r| compare_entries(l, r, p));
                    assert_eq!(
                        unshared(super::super::sort_entries(shared(&es), p)),
                        exp,
                        "{p:?}"
                    );
                    assert_eq!(merged_batches(&es, p), exp, "{p:?}");
                    assert_eq!(one_by_one(&es, p), exp, "{p:?}");
                }
            }
        }
    }

    // 20,000 entries exercises both parallel sort and parallel merge split.
    let pfxs = [
        "IMG_", "img_", "DSC", "photo", "a", "0", "00", "café_", "ß_", "README",
    ];
    let exts = ["jpg", "JPG", "png", "webp", "txt"];
    let large: Vec<FileEntry> = (0..20_000_usize)
        .map(|i| {
            let p = pfxs[(i * 7 + 3) % pfxs.len()];
            let num = (i * 997) % 1_500;
            let ext = exts[(i * 13) % exts.len()];
            let z = if i % 17 == 0 { "0" } else { "" };
            let n = format!("{p}{z}{num}.{ext}");
            let mut e = file(&format!("/fixture/{i:05}/{n}"), &n);
            if i % 11 == 0 {
                e.kind = EntryKind::Directory;
            }
            e.size = Known(((i * 31) % 500) as u64);
            e
        })
        .collect();
    for p in [vp(Name, false, true), vp_cmp(Size, true, false, true, true)] {
        let mut exp = large.clone();
        exp.sort_by(|l, r| compare_entries(l, r, p));
        let act = super::super::sort_entries(shared(&large), p);
        assert!(act.iter().zip(&exp).all(|(a, b)| a.location == b.location));
    }
}
