// SPDX-License-Identifier: MIT

use std::os::unix::fs::{MetadataExt, symlink};

use super::super::transfer_targets::{
    Collision, LOOKUPS_WITHOUT_LISTING, Occupant, TransferTarget, remote_entries, transfer_targets,
};
use super::copy::{block_on, dirs, fq_at, gf, paste_item, paste_req, qd};
use super::*;
use crate::services::{RenameCause, ShownName, TransferConflict as TC};
use fs_quirks::Op;

fn item_named(source: impl AsRef<Path>, conflict: TransferConflict, shown: &str) -> PasteItem {
    PasteItem {
        source: Location::local(source.as_ref()),
        conflict,
        target_name: Some(ShownName {
            name: OsString::from(shown),
            cause: None,
        }),
    }
}

fn paste_settled(req: PasteRequest) -> Vec<OperationEvent> {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let _op = LocalOperationProvider.paste(req, Rc::new(move |e| em.borrow_mut().push(e)));
    wait_for_operation(&ev, |e| {
        matches!(
            e,
            OperationEvent::Pasted { .. }
                | OperationEvent::Cancelled { .. }
                | OperationEvent::TransferFailed { .. }
                | OperationEvent::Failed { .. }
        )
    });
    ev.take()
}

fn taking(path: &Path) -> fs_quirks::Racer {
    let p = path.to_path_buf();
    Box::new(move || {
        if fs::symlink_metadata(&p).is_err() {
            fs::write(&p, b"taken").expect("ok");
        }
    })
}

#[test]
fn guarded_replace_cannot_redirect_its_own_destination() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (root, src, dst) = dirs()?;
    let _q = fq_at(
        root.path(),
        Quirks {
            trash: fs_quirks::Trash::Unsupported,
            ..Quirks::default()
        },
    );
    let other = root.path().join("other");
    fs::create_dir(&other)?;
    let alias = dst.join("link");
    symlink(".", &alias)?;
    symlink(&other, src.join("link"))?;
    for (folder, data) in [(&src, "new"), (&dst, "old"), (&other, "unrelated")] {
        fs::write(folder.join("x"), data)?;
    }
    let items: Vec<_> = ["link", "x"]
        .map(|name| paste_item(src.join(name), TC::ReplaceExisting))
        .into();
    let locations: Vec<_> = items.iter().map(|item| item.source.clone()).collect();
    let captured = block_on(super::super::probes::sources(
        &locations,
        &gio::Cancellable::new(),
    ));
    let mut request = paste_req(86, &alias, items, true);
    request.expected = Some(Arc::new(
        locations
            .into_iter()
            .zip(
                captured
                    .into_iter()
                    .map(|answer| answer.expect("staged source").expected),
            )
            .collect(),
    ));
    let events = paste_settled(request);
    assert_eq!(fs::read(other.join("x"))?, b"unrelated");
    assert_eq!(fs::read_link(&alias)?, Path::new("."));
    assert_eq!(fs::read_link(src.join("link"))?, other);
    assert_eq!(fs::read(src.join("x"))?, b"new");
    assert_eq!(fs::read(dst.join("x"))?, b"old");
    assert!(events.iter().any(|e| matches!(e, OperationEvent::TransferFailed {completed_locations, ..} if completed_locations.is_empty())));
    Ok(())
}

#[test]
fn conflict_decisions_ordering_mixed_choices_and_confirmed_names() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. FailIfExists runs before ReplaceExisting and aborts without touching replace.txt.
    let (_r, src, dst) = dirs()?;
    for (p, b) in [
        (src.join("replace.txt"), b"new".as_slice()),
        (src.join("late.txt"), b"new"),
        (dst.join("replace.txt"), b"old"),
        (dst.join("late.txt"), b"late"),
    ] {
        fs::write(p, b)?;
    }
    let items = vec![
        paste_item(src.join("replace.txt"), TC::ReplaceExisting),
        paste_item(src.join("late.txt"), TC::FailIfExists),
    ];
    let ev = paste_settled(paste_req(1, &dst, items, true));
    assert!(
        matches!(ev.last(), Some(OperationEvent::TransferFailed { completed_locations, .. }) if completed_locations.is_empty())
    );
    assert!(item_moves(&ev).is_empty() && trashed_items(&ev).is_empty());
    assert!(
        fs::read(dst.join("replace.txt"))? == b"old" && fs::read(dst.join("late.txt"))? == b"late"
    );

    // 2. Mixed FailIfExists / ReplaceExisting / KeepBoth apply independently.
    let (_r, src, dst) = dirs()?;
    for (p, b) in [
        (src.join("new.txt"), b"brand new".as_slice()),
        (src.join("replace.txt"), b"new rep"),
        (dst.join("replace.txt"), b"old rep"),
        (src.join("keep.txt"), b"new keep"),
        (dst.join("keep.txt"), b"old keep"),
    ] {
        fs::write(p, b)?;
    }
    let items = vec![
        paste_item(src.join("new.txt"), TC::FailIfExists),
        paste_item(src.join("replace.txt"), TC::ReplaceExisting),
        paste_item(src.join("keep.txt"), TC::KeepBoth),
    ];
    let ev = paste_settled(paste_req(76, &dst, items, false));
    assert!(matches!(ev.last(), Some(OperationEvent::Pasted { .. })));
    assert!(
        fs::read(dst.join("new.txt"))? == b"brand new"
            && fs::read(dst.join("replace.txt"))? == b"new rep"
    );
    assert!(
        fs::read(dst.join("keep.txt"))? == b"old keep"
            && fs::read(dst.join("keep (1).txt"))? == b"new keep"
    );

    // 3. Replace and Merge act on the confirmed name even beside a sanitized sibling.
    let (rep, mrg) = (TC::ReplaceExisting, TC::Merge);
    for (dq, confirmed, fixed, conflict) in [
        (Quirks::vfat(), "CON", "CON_", rep),
        (Quirks::ntfs3(), "x:y", "x_y", mrg),
    ] {
        let (_r, src, disk) = dirs()?;
        let merging = conflict == mrg;
        let f = |n: &str| {
            if merging {
                format!("{n}/same.txt")
            } else {
                n.into()
            }
        };
        for n in [confirmed, fixed] {
            if merging {
                fs::create_dir_all(disk.join(n))?;
            }
            fs::write(disk.join(f(n)), n)?;
        }
        if merging {
            fs::create_dir(src.join(confirmed))?;
        }
        fs::write(src.join(f(confirmed)), "incoming")?;
        let _d = fq_at(&disk, dq);
        run_paste(paste_req(
            1615,
            &disk,
            vec![paste_item(src.join(confirmed), conflict)],
            false,
        ));
        assert!(
            fs::read(disk.join(f(confirmed)))? == b"incoming"
                && fs::read(disk.join(f(fixed)))? == fixed.as_bytes()
                && names(&disk)?.len() == 2
        );
    }
    Ok(())
}

#[test]
fn keep_both_copy_move_long_names_races_and_entry_kinds() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Copy vs Move KeepBoth + long name truncation within mount limits.
    for moving in [false, true] {
        let (_r, src_dir, dst) = dirs()?;
        let src = src_dir.join("report.txt");
        fs::write(&src, b"incoming")?;
        fs::write(dst.join("report.txt"), b"existing")?;
        let req = paste_req(74, &dst, vec![paste_item(&src, TC::KeepBoth)], moving);
        if moving {
            assert_eq!(
                item_moves(&run_paste(req)),
                [(
                    Location::local(&src),
                    Location::local(dst.join("report (1).txt"))
                )]
            );
        } else {
            let created: Vec<_> = run_paste_collecting_created(req)?
                .into_iter()
                .flatten()
                .collect();
            assert_eq!(created, [Location::local(dst.join("report (1).txt"))]);
        }
        assert!(
            fs::read(dst.join("report.txt"))? == b"existing"
                && fs::read(dst.join("report (1).txt"))? == b"incoming"
                && src.exists() == !moving
        );
    }

    for (dq, name, is_dir, num, moving) in [
        (
            None,
            format!("{}.txt", "a".repeat(251)),
            false,
            format!("{} (1).txt", "a".repeat(247)),
            false,
        ),
        (
            Some(Quirks::cifs()),
            "d".repeat(212),
            true,
            format!("{} (1)", "d".repeat(209)),
            true,
        ),
    ] {
        let (root, sources, dst) = dirs()?;
        let _q = dq.map(|q| fq_at(root.path(), q));
        let src = sources.join(&name);
        let landed = if is_dir {
            fs::create_dir(&src)?;
            fs::create_dir(dst.join(&name))?;
            fs::write(src.join("in.txt"), b"incoming")?;
            dst.join(&num).join("in.txt")
        } else {
            fs::write(&src, b"incoming")?;
            fs::write(dst.join(&name), b"existing")?;
            dst.join(&num)
        };
        run_paste(paste_req(
            78,
            &dst,
            vec![paste_item(&src, TC::KeepBoth)],
            moving,
        ));
        assert!(fs::read(landed)? == b"incoming" && src.exists() == !moving);
    }

    // 2. Racing candidate name renumbering (named stage & folder) + entry kinds & fallback rungs.
    let no_tmp = Quirks {
        tmpfile: fs_quirks::Support::Rejected(rustix::io::Errno::OPNOTSUPP),
        ..Quirks::ext4()
    };
    for (name, first, base) in [
        ("report.txt", "report (1).txt", no_tmp),
        ("docs", "docs (1)", qd()),
    ] {
        let (root, sources, dst) = dirs()?;
        let src = sources.join(name);
        if name == "docs" {
            fs::create_dir(&src)?;
            fs::write(src.join("in.txt"), b"incoming")?;
            fs::create_dir(dst.join(name))?;
        } else {
            fs::write(&src, b"incoming")?;
            fs::write(dst.join(name), b"existing")?;
        }
        let taken = dst.join(first);
        let q = Quirks {
            before: vec![
                (Op::LinkFd, first, 0, taking(&taken)),
                (Op::Rename, first, 0, taking(&taken)),
            ],
            ..base
        };
        let _s = fq_at(root.path(), q);
        let created: Vec<_> = run_paste_collecting_created(paste_req(
            77,
            &dst,
            vec![paste_item(&src, TC::KeepBoth)],
            false,
        ))?
        .into_iter()
        .flatten()
        .collect();
        let second = first.replace("(1)", "(2)");
        assert_eq!(created, [Location::local(dst.join(&second))]);
        assert_eq!(fs::read(&taken)?, b"taken");
        assert_eq!(
            fs::read(if name == "docs" {
                dst.join(&second).join("in.txt")
            } else {
                dst.join(&second)
            })?,
            b"incoming"
        );
    }

    let np = Quirks::without_placement;
    for (name, kind, moving, mut q, taken, racer, expected) in [
        (
            "my.photos",
            1u8,
            true,
            qd(),
            &["my.photos"][..],
            None,
            "my.photos (1)",
        ),
        (
            "link",
            2,
            false,
            qd(),
            &["link", "link (1)"],
            None,
            "link (2)",
        ),
        (
            "a.txt",
            0,
            false,
            np(),
            &["a.txt"],
            Some((Op::Create, "a (1).txt")),
            "a (2).txt",
        ),
    ] {
        let (root, sources, dst) = dirs()?;
        let src = sources.join(name);
        match kind {
            0 => fs::write(&src, b"in")?,
            1 => {
                fs::create_dir(&src)?;
                fs::write(src.join("in.txt"), b"in")?;
            }
            _ => symlink("in", &src)?,
        }
        let mut existing = taken.to_vec();
        for &n in taken {
            fs::write(dst.join(n), b"existing")?;
        }
        if let Some((op, first)) = racer {
            existing.push(first);
            q.before = vec![(op, first, 0, taking(&dst.join(first)))];
        }
        let _sq = (!moving).then(|| fq_at(&sources, qd()));
        let _dq = fq_at(if moving { root.path() } else { &dst }, q);
        run_paste(paste_req(
            79,
            &dst,
            vec![paste_item(&src, TC::KeepBoth)],
            moving,
        ));
        existing.push(expected);
        existing.sort_unstable();
        assert_eq!(names(&dst)?, existing);
        let landed = dst.join(expected);
        match kind {
            0 => assert_eq!(fs::read(landed)?, b"in"),
            1 => assert_eq!(fs::read(landed.join("in.txt"))?, b"in"),
            _ => assert_eq!(fs::read_link(landed)?, Path::new("in")),
        }
    }
    Ok(())
}

#[test]
fn transfer_noops_prompt_targets_and_invalid_shown_name_rejection() -> Result<(), Box<dyn Error>> {
    // 1. Pure path & symlink-alias noop checks.
    let src = gf("/fixture/source");
    for (dest, noop) in [
        ("/fixture", true),
        ("/fixture/source", true),
        ("/fixture/source/nested", true),
        ("/elsewhere", false),
    ] {
        let d = gf(dest);
        assert_eq!(transfer_is_noop(&src, &d, &d.child("source")), noop);
    }
    let root = tempfile::tempdir()?;
    let docs = root.path().join("docs");
    fs::create_dir_all(docs.join("Backup"))?;
    let link = root.path().join("link");
    symlink(&docs, &link)?;
    let (docs_f, link_f) = (gf(&docs), gf(&link));
    let aliased = link_f.child("Backup");
    assert!(
        transfer_is_noop(&docs_f, &aliased, &aliased.child("docs"))
            && !transfer_is_noop(&link_f, &docs_f, &docs_f.child("link"))
    );

    let _serial = serial()?;
    // 2. Cutting in same folder, KeepBoth into self/descendant, and self-paste Replace vs KeepBoth.
    let root = tempfile::tempdir()?;
    let (file, dir) = (root.path().join("doc.txt"), root.path().join("folder"));
    let nested = dir.join("nested");
    fs::write(&file, b"content")?;
    fs::create_dir_all(&nested)?;
    fs::write(dir.join("r.txt"), b"orig")?;
    let ev = run_paste(paste_req(
        14,
        root.path(),
        vec![
            paste_item(&file, TC::FailIfExists),
            paste_item(&dir, TC::FailIfExists),
        ],
        true,
    ));
    assert!(item_moves(&ev).is_empty() && !root.path().join("doc (1).txt").exists());
    for (moving, dest) in [(false, &dir), (true, &nested)] {
        let created = run_paste_collecting_created(paste_req(
            77,
            dest,
            vec![paste_item(&dir, TC::KeepBoth)],
            moving,
        ))?;
        assert!(
            created.into_iter().flatten().next().is_none() && fs::read_dir(&nested)?.count() == 0
        );
    }
    for (conflict, expect_copy) in [(TC::ReplaceExisting, false), (TC::KeepBoth, true)] {
        run_paste(paste_req(
            32,
            root.path(),
            vec![paste_item(&file, conflict)],
            false,
        ));
        assert_eq!(root.path().join("doc (1).txt").exists(), expect_copy);
    }

    // 3. Prompt targets on vfat & ext4, below and above listing threshold.
    let col = |m, r| {
        Some(Collision {
            mergeable: m,
            replaceable: r,
            short_alias: false,
            may_hold_source: false,
        })
    };
    let (file, folder, keep_only) = (col(false, true), col(true, true), col(false, false));
    let holder = Some(Collision {
        may_hold_source: true,
        ..Collision::between(false, true)
    });
    let rows = [
        ("a:b", ("a_b", file), ("a:b", None), false),
        ("Photo.jpg", ("Photo.jpg", file), ("Photo.jpg", None), false),
        ("x:y", ("x_y", folder), ("x:y", None), true),
        ("folder", ("folder", folder), ("folder", folder), true),
        ("same", ("same", folder), ("same", folder), false),
        ("holder", ("holder", holder), ("holder", holder), false),
        ("data", ("data", keep_only), ("data", keep_only), false),
        ("link", ("link", None), ("link", file), false),
        ("new.txt", ("new.txt", None), ("new.txt", None), false),
        ("own.txt", ("own.txt", None), ("own.txt", None), false),
        ("old.txt", ("old.txt", file), ("old.txt", file), false),
    ];
    for (dq, on_vfat, padding) in [
        (Quirks::vfat(), true, 0),
        (Quirks::vfat(), true, LOOKUPS_WITHOUT_LISTING),
        (Quirks::ext4(), false, LOOKUPS_WITHOUT_LISTING),
    ] {
        let pads: Vec<_> = (0..padding).map(|i| format!("pad-{i:02}")).collect();
        let (_r, src, disk) = dirs()?;
        for n in ["x:y", "folder"] {
            fs::create_dir_all(src.join(n))?;
        }
        for n in ["a:b", "Photo.jpg", "data", "new.txt"]
            .into_iter()
            .chain(pads.iter().map(String::as_str))
        {
            fs::write(src.join(n), n)?;
        }
        symlink("a:b", src.join("link"))?;
        for n in [
            "x_y",
            "folder",
            "data",
            "same",
            "inner/same",
            "holder/holder",
        ] {
            fs::create_dir_all(disk.join(n))?;
        }
        for n in ["a_b", "photo.JPG", "link", "own.txt", "old.txt"] {
            fs::write(disk.join(n), n)?;
        }
        let q = fq_at(&disk, dq);
        let sources: Vec<_> = rows
            .iter()
            .map(|(n, ..)| match *n {
                "own.txt" => Location::local(disk.join(n)),
                "same" => Location::local(disk.join("inner").join(n)),
                "holder" => Location::local(disk.join("holder").join(n)),
                "old.txt" => Location::uri(format!(
                    "trash:///%5Cmnt%5CData%5C.Trash-1000%5Cfiles%5C{n}"
                )),
                _ => Location::local(src.join(n)),
            })
            .chain(pads.iter().map(|p| Location::local(src.join(p))))
            .collect();
        let targets = block_on(transfer_targets(
            &Location::local(&disk),
            &sources,
            false,
            &gio::Cancellable::new(),
        ))?;
        let exp: Vec<_> = rows
            .iter()
            .map(|(it, vf, ex, fx)| {
                let (n, collision) = if on_vfat { *vf } else { *ex };
                TransferTarget {
                    name: Some(ShownName {
                        name: OsString::from(n),
                        cause: (n != *it).then_some(RenameCause::Invalid),
                    }),
                    collision,
                    fixes_inside: on_vfat && *fx,
                }
            })
            .chain(pads.iter().map(|p| TransferTarget {
                name: Some(ShownName {
                    name: OsString::from(p),
                    cause: None,
                }),
                collision: None,
                fixes_inside: false,
            }))
            .collect();
        assert!(targets == exp && q.count(Op::Names) == usize::from(padding > 0));
    }

    // 4. Paste honors prompt-shown target_name; path traversal / NUL shown names fail cleanly.
    use RenameCause::{Alias, Invalid};
    let (fail, kb, mrg, rep) = (
        TC::FailIfExists,
        TC::KeepBoth,
        TC::Merge,
        TC::ReplaceExisting,
    );
    for (it, conflict, shown, moving, landed, cause) in [
        ("a:b", rep, "a_b", false, "a_b", Invalid),
        ("a:b", kb, "a_b", true, "a_b (1)", Invalid),
        ("b.jpg", fail, "b (1).jpg", false, "b (1).jpg", Alias),
        ("x:y", mrg, "x_y", false, "x_y", Invalid),
    ] {
        let (_r, src, disk) = dirs()?;
        let merging = conflict == mrg;
        let f = |n: &str| {
            if merging {
                format!("{n}/same.txt")
            } else {
                n.into()
            }
        };
        if merging {
            fs::create_dir(src.join(it))?;
            fs::create_dir(disk.join(shown))?;
        }
        fs::write(src.join(f(it)), "incoming")?;
        fs::write(disk.join(f(&shown.replace(" (1)", ""))), "old")?;
        let _d = fq_at(&disk, Quirks::vfat());
        let ev = run_paste(paste_req(
            1615,
            &disk,
            vec![item_named(src.join(it), conflict, shown)],
            moving,
        ));
        assert!(fs::read(disk.join(f(landed)))? == b"incoming" && src.join(it).exists() == !moving);
        assert_eq!(
            renamed_beneath(&disk, &followed_report(&ev)),
            [(it.into(), landed.into(), cause)]
        );
    }
    for shown in ["../escaped", "sub/x", "a\0b"] {
        let (root, src, disk) = dirs()?;
        fs::create_dir_all(disk.join("sub"))?;
        fs::write(src.join("item"), "incoming")?;
        let ev = paste_settled(paste_req(
            1615,
            &disk,
            vec![item_named(src.join("item"), fail, shown)],
            false,
        ));
        assert!(matches!(ev.last(), Some(OperationEvent::Failed { .. })));
        assert!(
            names(root.path())? == ["destination", "source"]
                && names(&disk)? == ["sub"]
                && names(&disk.join("sub"))?.is_empty()
        );
    }
    Ok(())
}

#[test]
fn transfer_noop_distinguishes_hardlinks_from_same_entry() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let (d1, d2, alias_d1) = (
        root.path().join("d1"),
        root.path().join("d2"),
        root.path().join("alias_d1"),
    );
    fs::create_dir(&d1)?;
    fs::create_dir(&d2)?;
    symlink(&d1, &alias_d1)?;
    fs::write(d1.join("f"), b"shared")?;
    fs::hard_link(d1.join("f"), d2.join("f"))?;
    fs::hard_link(d1.join("f"), d1.join("other"))?;
    fs::write(d1.join("Photo.txt"), b"photo")?;
    fs::hard_link(d1.join("Photo.txt"), d1.join("photo.txt"))?;
    symlink("f", d1.join("sym"))?;
    fs::hard_link(d1.join("sym"), d2.join("sym"))?;

    let (d1_f, d2_f, alias_f) = (gf(&d1), gf(&d2), gf(&alias_d1));
    for (src, dst, tgt, expected) in [
        (d1_f.child("f"), &d2_f, d2_f.child("f"), false),
        (d1_f.child("f"), &d1_f, d1_f.child("other"), false),
        (
            d1_f.child("Photo.txt"),
            &d1_f,
            d1_f.child("photo.txt"),
            false,
        ),
        (d1_f.child("sym"), &d2_f, d2_f.child("sym"), false),
        (d1_f.child("f"), &d1_f, d1_f.child("f"), true),
        (alias_f.child("f"), &d1_f, d1_f.child("f"), true),
        (d1_f.child("f"), &alias_f, alias_f.child("f"), true),
    ] {
        assert_eq!(transfer_is_noop(&src, dst, &tgt), expected);
    }

    let _serial = serial()?;
    for alias_inodes in [false, true] {
        let ci_root = tempfile::tempdir()?;
        let (ci_d1, ci_d2, ci_alias) = (
            ci_root.path().join("d1"),
            ci_root.path().join("d2"),
            ci_root.path().join("alias_d1"),
        );
        fs::create_dir(&ci_d1)?;
        fs::create_dir(&ci_d2)?;
        symlink(&ci_d1, &ci_alias)?;
        fs::write(ci_d1.join("Report.txt"), b"report")?;
        fs::hard_link(ci_d1.join("Report.txt"), ci_d2.join("Report.txt"))?;
        fs::hard_link(ci_d1.join("Report.txt"), ci_d1.join("link.txt"))?;
        fs::write(ci_d1.join("other.txt"), b"other")?;
        let _q = fq_at(
            ci_root.path(),
            Quirks {
                case_insensitive: true,
                alias_inodes,
                ..Quirks::default()
            },
        );
        let (ci_d1_f, ci_d2_f, ci_alias_f) = (gf(&ci_d1), gf(&ci_d2), gf(&ci_alias));
        for (src, dst, tgt, expected) in [
            (
                ci_d1_f.child("Report.txt"),
                &ci_d1_f,
                ci_d1_f.child("report.txt"),
                true,
            ),
            (
                ci_d1_f.child("report.txt"),
                &ci_d1_f,
                ci_d1_f.child("Report.txt"),
                true,
            ),
            (
                ci_d1_f.child("REPORT.TXT"),
                &ci_d1_f,
                ci_d1_f.child("report.txt"),
                true,
            ),
            (
                ci_alias_f.child("Report.txt"),
                &ci_d1_f,
                ci_d1_f.child("report.txt"),
                true,
            ),
            (
                ci_alias_f.child("report.txt"),
                &ci_d1_f,
                ci_d1_f.child("Report.txt"),
                true,
            ),
            (
                ci_d1_f.child("Report.txt"),
                &ci_d2_f,
                ci_d2_f.child("report.txt"),
                false,
            ),
            (
                ci_d1_f.child("Report.txt"),
                &ci_d1_f,
                ci_d1_f.child("link.txt"),
                false,
            ),
            (
                ci_d1_f.child("Report.txt"),
                &ci_d1_f,
                ci_d1_f.child("other.txt"),
                false,
            ),
        ] {
            assert_eq!(transfer_is_noop(&src, dst, &tgt), expected);
        }
    }
    Ok(())
}

#[test]
fn paste_hardlinks_in_separate_directories_is_not_noop() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (_r, d1, d2) = dirs()?;
    fs::write(d1.join("f"), b"shared")?;
    fs::hard_link(d1.join("f"), d2.join("f"))?;
    let ev = paste_settled(paste_req(
        3356,
        &d2,
        vec![paste_item(d1.join("f"), TC::FailIfExists)],
        false,
    ));
    assert!(matches!(
        ev.last(),
        Some(OperationEvent::TransferFailed { .. })
    ));

    let ev = paste_settled(paste_req(
        3357,
        &d2,
        vec![paste_item(d1.join("f"), TC::KeepBoth)],
        false,
    ));
    assert!(matches!(ev.last(), Some(OperationEvent::Pasted { .. })));
    assert_eq!(fs::read(d2.join("f (1)"))?, b"shared");

    let (_r, d1, d2) = dirs()?;
    fs::write(d1.join("f"), b"shared")?;
    fs::hard_link(d1.join("f"), d2.join("f"))?;
    let orig_ino = fs::symlink_metadata(d1.join("f"))?.ino();
    let ev = paste_settled(paste_req(
        3358,
        &d2,
        vec![paste_item(d1.join("f"), TC::ReplaceExisting)],
        false,
    ));
    assert!(matches!(ev.last(), Some(OperationEvent::Pasted { .. })));
    let target_meta = fs::symlink_metadata(d2.join("f"))?;
    assert!(
        fs::symlink_metadata(d1.join("f"))?.ino() == orig_ino
            && target_meta.ino() != orig_ino
            && target_meta.nlink() == 1
            && fs::read(d2.join("f"))? == b"shared"
    );

    let (_r, d1, d2) = dirs()?;
    fs::write(d1.join("f"), b"shared")?;
    fs::hard_link(d1.join("f"), d2.join("f"))?;
    let ev = paste_settled(paste_req(
        3359,
        &d2,
        vec![paste_item(d1.join("f"), TC::ReplaceExisting)],
        true,
    ));
    assert!(matches!(ev.last(), Some(OperationEvent::Pasted { .. })));
    assert!(!d1.join("f").exists() && fs::read(d2.join("f"))? == b"shared");
    Ok(())
}

#[test]
fn a_vfat_short_name_alias_collides_but_never_offers_replace() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (_r, src, disk) = dirs()?;
    fs::write(disk.join("Program Notes.txt"), b"unrelated")?;
    fs::write(disk.join("REAL~1.TXT"), b"its own name")?;
    let replaceable = Some(Collision::between(false, false));
    let rows = [
        ("PROGRA~1.TXT", Some(Collision::short_alias())),
        ("REAL~1.TXT", replaceable),
        ("program notes.txt", replaceable),
    ];
    for (name, _) in rows {
        fs::write(src.join(name), name)?;
    }
    let _q = fq_at(
        &disk,
        Quirks {
            short_names: &[("PROGRA~1.TXT", "Program Notes.txt")],
            ..Quirks::vfat()
        },
    );
    let sources: Vec<_> = rows
        .iter()
        .map(|(name, _)| Location::local(src.join(name)))
        .collect();
    let targets = block_on(transfer_targets(
        &Location::local(&disk),
        &sources,
        false,
        &gio::Cancellable::new(),
    ))?;
    for ((name, expected), target) in rows.iter().zip(&targets) {
        assert_eq!(target.collision, *expected, "{name}");
    }
    // A remote item that is listed under an alias-like name keeps Replace and Merge.
    let remote = block_on(remote_entries(
        &gio::File::for_path(&disk),
        &[Some("REAL~1.TXT".into()), Some("ABSENT~1.TXT".into())],
        &gio::Cancellable::new(),
    ))?;
    let own_name = Occupant {
        folder: false,
        short_alias: false,
    };
    assert_eq!(remote, [Some(own_name), None]);
    Ok(())
}
