// SPDX-License-Identifier: MIT

use std::os::unix::fs::MetadataExt;

use super::super::transfer_targets::{Collision, TransferTarget, transfer_targets};
use super::copy::{dirs, paste_item, paste_req, q_before, q_mt};
use super::fs_quirks::{Op, renumbered};
use super::*;
use crate::services::{RenameCause, RenamedItem};

fn copy_renaming(src: &Path, target: &Path) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut out: Vec<_> = copy_reporting(src, target, Some(1))?
        .renamed
        .into_iter()
        .map(|r| {
            assert_eq!(r.cause, RenameCause::Alias);
            let rel = |l: &Location| {
                l.native_path()
                    .and_then(|p| p.strip_prefix(target).ok())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            (rel(&r.requested), rel(&r.saved_as))
        })
        .collect();
    out.sort();
    Ok(out)
}

fn casefolded_ext4() -> Quirks {
    Quirks {
        case_insensitive: true,
        ..Quirks::ext4()
    }
}

fn ciopfs() -> Quirks {
    Quirks {
        case_insensitive: true,
        ..q_mt("fuse.ciopfs", "rw")
    }
}

fn write_items(root: &Path, items: &[&str], dir_suffix: &str) -> io::Result<()> {
    for &i in items {
        let p = root.join(i);
        if i.ends_with(dir_suffix) {
            fs::create_dir_all(&p)?;
            fs::write(p.join("inside"), i)?;
        } else {
            if let Some(par) = p.parent() {
                fs::create_dir_all(par)?;
            }
            fs::write(p, i)?;
        }
    }
    Ok(())
}

fn read_item(p: &Path, dir: bool) -> io::Result<String> {
    fs::read_to_string(if dir {
        p.join("inside")
    } else {
        p.to_path_buf()
    })
}

fn held(dir: &Path) -> io::Result<Vec<(String, String)>> {
    names(dir)?
        .into_iter()
        .map(|n| Ok((n.clone(), fs::read_to_string(dir.join(&n))?)))
        .collect()
}

fn pairs(p: &[(&str, &str)]) -> Vec<(String, String)> {
    p.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect()
}

fn paste_of(src: &Path, dst: &Path, items: &[&str], moving: bool) -> PasteRequest {
    let items = items
        .iter()
        .map(|i| paste_item(src.join(i), TransferConflict::FailIfExists))
        .collect();
    paste_req(1530, dst, items, moving)
}

fn paste_settled(req: PasteRequest) -> Vec<OperationEvent> {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let _op = LocalOperationProvider.paste(req, Rc::new(move |e| em.borrow_mut().push(e)));
    drive_until_transfer_settles(&ev);
    ev.take()
}

fn targets_in(
    dir: &Path,
    sources: &[Location],
    moving: bool,
) -> Result<Vec<TransferTarget>, Box<dyn Error>> {
    Ok(glib::MainContext::default().block_on(transfer_targets(
        &Location::local(dir),
        sources,
        moving,
        &gio::Cancellable::new(),
    ))?)
}

fn numbered_once(items: &[&str], cause: RenameCause) -> Vec<(String, String, RenameCause)> {
    items
        .iter()
        .map(|n| (n.to_string(), format!("{n} (1)"), cause))
        .collect()
}

#[test]
fn copied_folder_case_long_and_hardlink_aliases() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Case pairs (folders, files, existing numbered sibling, symlinks) on ciopfs & casefolded ext4.
    for (dq, aliased, saved_as) in [
        (ciopfs(), "makefile", "makefile (2)"),
        (casefolded_ext4(), "Makefile", "Makefile (2)"),
    ] {
        let (_r, src, dst) = dirs()?;
        write_items(
            &src,
            &[
                "Docs/upper.txt",
                "docs/lower.txt",
                "Makefile",
                "makefile",
                "makefile (1)",
            ],
            "\0",
        )?;
        std::os::unix::fs::symlink("upper", src.join("Link"))?;
        std::os::unix::fs::symlink("lower", src.join("link"))?;
        let (_s, _d) = (
            FsQuirks::install(&src, Quirks::default()),
            FsQuirks::install(&dst, dq),
        );
        let target = dst.join("copy");
        let mut exp_ren = pairs(&[
            ("docs", "docs (1)"),
            ("link", "link (1)"),
            (aliased, saved_as),
        ]);
        exp_ren.sort();
        assert_eq!(copy_renaming(&src, &target)?, exp_ren);
        let other = if aliased == "makefile" {
            "Makefile"
        } else {
            "makefile"
        };
        let mut exp = vec![
            "Docs",
            "Link",
            "docs (1)",
            "link (1)",
            "makefile (1)",
            other,
            saved_as,
        ];
        exp.sort_unstable();
        assert_eq!(names(&target)?, exp);
        assert_eq!(fs::read_to_string(target.join(saved_as))?, aliased);
        assert_eq!(fs::read_link(target.join("link (1)"))?, Path::new("lower"));
    }

    // 2. 255-byte long names truncate before numbering; hardlink aliasing sibling preserves link.
    let (upper, lower) = (
        format!("A{}.txt", "a".repeat(250)),
        format!("{}.txt", "a".repeat(251)),
    );
    let saved = format!("{} (1).txt", "a".repeat(247));
    let (_r, src, dst) = dirs()?;
    fs::write(src.join(&upper), "u")?;
    fs::write(src.join(&lower), "l")?;
    let _d = FsQuirks::install(&dst, ciopfs());
    let target = dst.join("copy");
    assert_eq!(copy_renaming(&src, &target)?, [(lower, saved.clone())]);
    assert_eq!(names(&target)?, [upper, saved]);

    let (_r, src, dst) = dirs()?;
    fs::write(src.join("a"), b"linked")?;
    fs::hard_link(src.join("a"), src.join("B"))?;
    fs::write(src.join("b"), b"other")?;
    let (_s, _d) = (
        FsQuirks::install(&src, Quirks::default()),
        FsQuirks::install(&dst, casefolded_ext4()),
    );
    let target = dst.join("copy");
    assert_eq!(copy_renaming(&src, &target)?, pairs(&[("B", "B (1)")]));
    assert_eq!(
        fs::metadata(target.join("B (1)"))?.ino(),
        fs::metadata(target.join("a"))?.ino()
    );
    assert_eq!(fs::read_to_string(target.join("b"))?, "other");
    Ok(())
}

#[test]
fn duplicate_items_meeting_originals_from_two_or_three_folders() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    const MEETS: Option<Collision> = Some(Collision {
        mergeable: false,
        replaceable: true,
    });
    let check_two = |q: Quirks,
                     orig: &str,
                     moving: bool,
                     shown: [(&str, Option<Collision>); 2],
                     listed: &[(&str, &str)]|
     -> Result<(), Box<dyn Error>> {
        let root = tempfile::tempdir()?;
        let (one, two) = (root.path().join("one"), root.path().join("two"));
        fs::create_dir(&one)?;
        fs::create_dir(&two)?;
        fs::write(one.join(orig), "one")?;
        fs::write(two.join("notes.txt"), "two")?;
        let _s = FsQuirks::install(root.path(), q);
        let sources = vec![
            Location::local(one.join(orig)),
            Location::local(two.join("notes.txt")),
        ];
        let targets = targets_in(&one, &sources, moving)?;
        let got: Vec<_> = targets
            .iter()
            .map(|t| (t.name.as_ref().map(|s| s.name.clone()), t.collision))
            .collect();
        assert_eq!(got, shown.map(|(n, c)| (Some(OsString::from(n)), c)));
        let items = sources
            .into_iter()
            .zip(targets)
            .map(|(source, t)| PasteItem {
                source,
                conflict: if t.collision.is_some() {
                    TransferConflict::KeepBoth
                } else {
                    TransferConflict::FailIfExists
                },
                target_name: t.name,
            })
            .collect();
        let ev = run_paste(paste_req(1530, &one, items, moving));
        assert!(held(&one)? == pairs(listed) && names(&two)?.is_empty() == moving);
        let exp: Vec<_> = moving
            .then(|| {
                (
                    "notes.txt".into(),
                    "notes (1).txt".into(),
                    RenameCause::Taken,
                )
            })
            .into_iter()
            .collect();
        assert_eq!(renamed_beneath(&one, &followed_report(&ev)), exp);
        Ok(())
    };
    check_two(
        Quirks::ext4(),
        "notes.txt",
        false,
        [("notes.txt", None), ("notes.txt", MEETS)],
        &[
            ("notes (1).txt", "one"),
            ("notes (2).txt", "two"),
            ("notes.txt", "one"),
        ],
    )?;
    check_two(
        Quirks::vfat(),
        "NOTES.TXT",
        false,
        [("NOTES.TXT", None), ("notes.txt", MEETS)],
        &[
            ("NOTES (1).TXT", "one"),
            ("NOTES.TXT", "one"),
            ("notes (2).txt", "two"),
        ],
    )?;
    check_two(
        Quirks::ext4(),
        "notes.txt",
        true,
        [("notes.txt", None), ("notes (1).txt", None)],
        &[("notes (1).txt", "two"), ("notes.txt", "one")],
    )?;

    // Three folders: KeepBoth, Skip, ReplaceExisting.
    let check_three =
        |choice: Option<TransferConflict>, listed: &[(&str, &str)]| -> Result<(), Box<dyn Error>> {
            let root = tempfile::tempdir()?;
            for f in ["one", "two", "three"] {
                fs::create_dir(root.path().join(f))?;
                fs::write(root.path().join(f).join("notes.txt"), f)?;
            }
            let one = root.path().join("one");
            let sources: Vec<_> = ["one", "two", "three"]
                .map(|f| Location::local(root.path().join(f).join("notes.txt")))
                .into();
            let targets = targets_in(&one, &sources, false)?;
            let mut items: Vec<_> = sources
                .into_iter()
                .zip(targets)
                .filter_map(|(source, t)| {
                    Some(PasteItem {
                        source,
                        conflict: if t.collision.is_some() {
                            choice?
                        } else {
                            TransferConflict::FailIfExists
                        },
                        target_name: t.name,
                    })
                })
                .collect();
            items.sort_by_key(|i| i.conflict != TransferConflict::FailIfExists);
            let ev = paste_settled(paste_req(1530, &one, items, false));
            assert_eq!(held(&one)?, pairs(listed));
            assert_eq!(
                renamed_beneath(&one, &followed_report(&ev)),
                [(
                    "notes.txt".into(),
                    "notes (1).txt".into(),
                    RenameCause::Taken
                )]
            );
            Ok(())
        };
    check_three(
        Some(TransferConflict::KeepBoth),
        &[
            ("notes (1).txt", "three"),
            ("notes (2).txt", "one"),
            ("notes (3).txt", "two"),
            ("notes.txt", "one"),
        ],
    )?;
    check_three(
        Some(TransferConflict::ReplaceExisting),
        &[
            ("notes (1).txt", "three"),
            ("notes (2).txt", "one"),
            ("notes.txt", "two"),
        ],
    )?;
    Ok(())
}

#[test]
fn listing_case_change_and_preexisting_top_level_names() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Listing changes case between entries (move & unstable inodes).
    for (moving, renum) in [(true, false), (false, true)] {
        let (_r, src, dst) = dirs()?;
        let folder = src.join("folder");
        write_items(&folder, &["Makefile", "makefile"], "\0")?;
        let live = dst.clone();
        let dq = q_before(ciopfs(), Op::CreateNode, "makefile", 0, move || {
            let st = names(&live)
                .expect("ok")
                .into_iter()
                .find(|n| n.starts_with(".strata-copy-"))
                .expect("ok");
            let low = live.join(st).join("makefile");
            fs::rename(low.with_file_name("Makefile"), &low).expect("ok");
            if renum {
                renumbered(&low);
            }
        });
        let (_s, _d) = (
            FsQuirks::install(&src, Quirks::default()),
            FsQuirks::install(&dst, dq),
        );
        let ev = run_paste(paste_of(&src, &dst, &["folder"], moving));
        let copied = dst.join("folder");
        let rep: Vec<_> = ev
            .iter()
            .filter_map(|e| match e {
                OperationEvent::ItemsReported { report, .. } => Some(report.renamed.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(
            rep,
            [RenamedItem {
                requested: Location::local(copied.join("makefile")),
                saved_as: Location::local(copied.join("makefile (1)")),
                cause: RenameCause::Alias
            }]
        );
        assert!(
            held(&copied)? == pairs(&[("makefile", "Makefile"), ("makefile (1)", "makefile")])
                && folder.exists() == !moving
        );
    }

    // 2. Existing top-level item (preexisting & racing after save) is never clobbered.
    let mut par_pair: Vec<String> = vec!["Makefile".into(), "makefile".into()];
    par_pair.extend((0..8).map(|i| format!("item {i}")));
    for after in [false, true] {
        let (root, src, dst) = dirs()?;
        for i in &par_pair {
            fs::write(src.join(i), i)?;
        }
        let moved_out = root.path().join("moved out");
        let dq = if !after {
            fs::write(dst.join("MAKEFILE"), b"theirs")?;
            casefolded_ext4()
        } else {
            let (sv, tk, out) = (
                dst.join("Makefile"),
                dst.join("MAKEFILE"),
                moved_out.clone(),
            );
            q_before(casefolded_ext4(), Op::Stat, "makefile", 0, move || {
                fs::rename(&sv, &out).expect("ok");
                fs::write(&tk, b"theirs").expect("ok");
            })
        };
        let (_s, _d) = (
            FsQuirks::install(&src, Quirks::ext4()),
            FsQuirks::install(&dst, dq),
        );
        let refs: Vec<_> = par_pair.iter().map(String::as_str).collect();
        let ev = paste_settled(paste_of(&src, &dst, &refs, false));
        assert!(matches!(
            terminal_transfer(&ev),
            Some(OperationEvent::TransferFailed { .. })
        ));
        assert!(
            fs::read(dst.join("MAKEFILE"))? == b"theirs"
                && names(&dst)?.iter().all(|n| !n.ends_with(" (1)"))
                && moved_out.exists() == after
        );
    }
    Ok(())
}

#[test]
fn top_level_case_aliases_smb_posix_and_identical_names() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let _kernel = KernelGuard::set(Some((6, 13, 0)));
    for (dq, moving) in [(casefolded_ext4(), false), (Quirks::cifs(), true)] {
        let (_r, src, dst) = dirs()?;
        let items = ["Makefile", "makefile", "Docs", "docs"];
        write_items(&src, &items, "ocs")?;
        let s_scope = FsQuirks::install(&src, Quirks::ext4());
        let _d = FsQuirks::install(&dst, dq);
        let ev = run_paste(paste_of(&src, &dst, &items, moving));
        let num = ["docs", "makefile"];
        assert_eq!(
            renamed_beneath(&dst, &followed_report(&ev)),
            numbered_once(&num, RenameCause::Alias)
        );
        for n in num {
            assert_eq!(read_item(&dst.join(format!("{n} (1)")), n == "docs")?, n);
        }
        assert!(
            (
                names(&dst)?.len(),
                names(&src)?.is_empty(),
                s_scope.count(Op::OpenSource)
            ) == (items.len(), moving, items.len())
        );
    }

    // SMB without POSIX extensions avoids looking up later case spellings.
    let later = ["docs", "makefile", "project/notes"];
    for (dq, num) in [(Quirks::cifs(), true), (Quirks::cifs_posix(), false)] {
        let (_r, src, dst) = dirs()?;
        write_items(
            &src,
            &[
                "Docs",
                "docs",
                "Makefile",
                "makefile",
                "project/Notes",
                "project/notes",
            ],
            "ocs",
        )?;
        let scope = FsQuirks::install(&dst, dq);
        let ev = run_paste(paste_of(
            &src,
            &dst,
            &["Docs", "Makefile", "docs", "makefile", "project"],
            false,
        ));
        let exp = if num {
            numbered_once(&later, RenameCause::Alias)
        } else {
            vec![]
        };
        assert_eq!(renamed_beneath(&dst, &followed_report(&ev)), exp);
        for n in later {
            let p = dst.join(if num { format!("{n} (1)") } else { n.into() });
            assert!(
                read_item(&p, n == "docs")? == n
                    && scope.used_name(&Path::new(n).file_name().expect("ok").to_string_lossy())
                        == !num
            );
        }
    }

    // Identical top-level names from different folders (same/diff fs, moving, parallel, prompted).
    for (one_fs, moving, parallel, prompted) in
        [(true, false, false, false), (false, true, true, true)]
    {
        let (root, src, dst) = dirs()?;
        let padding: Vec<_> = (0..8).map(|i| format!("one/pad {i}")).collect();
        let mut items = vec!["one/notes.txt", "two/notes.txt"];
        if parallel {
            items.extend(padding.iter().map(String::as_str));
        } else {
            items.extend(["one/docs", "two/docs"]);
        }
        write_items(&src, &items, "docs")?;
        let _s = FsQuirks::install(
            if one_fs { root.path() } else { dst.as_path() },
            Quirks::ext4(),
        );
        let sources: Vec<_> = items.iter().map(|i| Location::local(src.join(i))).collect();
        let shown = if prompted {
            targets_in(&dst, &sources, moving)?
                .into_iter()
                .map(|t| t.name)
                .collect()
        } else {
            vec![None; sources.len()]
        };
        let req_items = sources
            .into_iter()
            .zip(shown)
            .map(|(source, target_name)| PasteItem {
                source,
                conflict: TransferConflict::FailIfExists,
                target_name,
            })
            .collect();
        let ev = run_paste(paste_req(1530, &dst, req_items, moving));
        let num: &[(&str, &str)] = if parallel {
            &[("notes.txt", "notes (1).txt")]
        } else {
            &[("docs", "docs (1)"), ("notes.txt", "notes (1).txt")]
        };
        let exp: Vec<_> = num
            .iter()
            .map(|(n, s)| (n.to_string(), s.to_string(), RenameCause::Taken))
            .collect();
        assert_eq!(renamed_beneath(&dst, &followed_report(&ev)), exp);
        for &(n, s) in num {
            assert!(
                read_item(&dst.join(n), n == "docs")? == format!("one/{n}")
                    && read_item(&dst.join(s), n == "docs")? == format!("two/{n}")
            );
        }
        assert!(names(&dst)?.len() == items.len() && names(&src.join("one"))?.is_empty() == moving);
    }
    Ok(())
}
