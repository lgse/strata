// SPDX-License-Identifier: MIT

use super::super::super::{
    CopyInto, CopyRecord, GioNames, NamedChildren, copy_recursively_with_progress,
    mount_profile::FolderNames,
};
use super::*;
use crate::adapters::volume::{NameEncoding, NameProfile, Reserved};
use crate::services::{
    KeptCause, KeptItem,
    RenameCause::{self, Alias, Invalid, TooLong},
    SkippedItem, SpecialKind, TransferConflict as TC,
};

type Refusal = fn(&OsStr) -> Option<Errno>;
type CopyTree = fn(
    gio::File,
    gio::File,
    gio::Cancellable,
    Rc<TransferProgressTracker>,
) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>>;

fn gio_copy(
    src: gio::File,
    dst: gio::File,
    c: gio::Cancellable,
    p: Rc<TransferProgressTracker>,
) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>> {
    copy_recursively_with_progress(
        src,
        dst,
        CopyInto::New,
        c,
        CopyRecord::Nothing,
        Some(p),
        GioNames::new(fixing(), Default::default()),
    )
}

fn engine_copy(
    src: gio::File,
    dst: gio::File,
    c: gio::Cancellable,
    p: Rc<TransferProgressTracker>,
) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>>>> {
    Box::pin(async move {
        copy_new_recursively_on_filesystem(src, dst, Taken::Fail, c, Some(p), fixing(), None)
            .await
            .map(drop)
    })
}

type RenameList = Vec<(String, String, RenameCause)>;

fn copy_tree(copy: CopyTree, src: &Path, dst: &Path) -> (Result<(), glib::Error>, RenameList) {
    let (progress, events) = recording_progress();
    let res = block_on(copy(gf(src), gf(dst), gio::Cancellable::new(), progress));
    (
        res,
        renamed_beneath(dst, &followed_report(&events.borrow())),
    )
}

fn owned_renames(r: &[(&str, &str, RenameCause)]) -> Vec<(String, String, RenameCause)> {
    r.iter()
        .map(|(a, b, c)| ((*a).into(), (*b).into(), *c))
        .collect()
}

fn refused_names(scope: &FsQuirks, r: Refusal) -> Vec<String> {
    scope
        .calls()
        .iter()
        .flat_map(|c| c.names.clone())
        .filter(|n| r(n).is_some())
        .map(|n| n.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn symlink_skipping_learning_and_malformed_targets() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Links inside a copied folder across mounts & symlink errnos.
    let rej_sym = |base: Quirks, e: Errno| Quirks {
        symlinks: Support::Rejected(e),
        ..base
    };
    for (dq, left_out, asked) in [
        (Quirks::ext4(), Some(false), [2, 2]),
        (Quirks::vfat(), Some(true), [0, 0]),
        (Quirks::cifs(), Some(true), [1, 0]),
        (rej_sym(Quirks::ext4(), Errno::PERM), Some(true), [2, 2]),
        (rej_sym(Quirks::ntfs3(), Errno::INVAL), Some(true), [2, 2]),
        (rej_sym(Quirks::cifs_posix(), Errno::NOSPC), None, [1, 1]),
    ] {
        let (_r, src, disk) = dirs()?;
        fs::create_dir(src.join("sub"))?;
        fs::write(src.join("a.txt"), b"a")?;
        fs::write(src.join("sub/b.txt"), b"b")?;
        symlink("a.txt", src.join("link"))?;
        symlink("../a.txt", src.join("sub/link"))?;
        let scope = fq_at(&disk, dq);
        for (copy, exp_asked) in ["first", "second"].into_iter().zip(asked) {
            let target = disk.join(copy);
            scope.clear_calls();
            let (copied, report) = reporting(
                &src,
                Destination::New(target.clone(), Taken::Fail),
                Options {
                    names: fixing(),
                    ..Options::default()
                },
            );
            assert_eq!(scope.count(Op::Symlink), exp_asked);
            let Some(left_out) = left_out else {
                assert!(copied.is_err() && names(&disk)?.is_empty());
                continue;
            };
            copied?;
            let mut skipped: Vec<_> = report
                .skipped
                .into_iter()
                .map(|i| (i.location, i.kind))
                .collect();
            skipped.sort_by(|a, b| a.0.compare(&b.0));
            if !left_out {
                assert!(
                    fs::read_link(target.join("sub/link"))? == Path::new("../a.txt")
                        && skipped.is_empty()
                );
            } else {
                assert!(
                    names(&target)? == ["a.txt", "sub"]
                        && skipped
                            == ["link", "sub/link"]
                                .map(|l| (Location::local(target.join(l)), SpecialKind::Symlink))
                );
            }
        }
    }

    // 2. Selected links left out while paste continues (copy, move, replace).
    for (dq, moving, replacing, asked) in [
        (Quirks::vfat(), false, false, 0),
        (Quirks::vfat(), true, false, 0),
        (Quirks::cifs(), false, true, 1),
    ] {
        let (_r, src, disk) = dirs()?;
        let links = ["a-link", "b-link"].map(|n| src.join(n));
        let file = src.join("file.txt");
        for l in &links {
            symlink("file.txt", l)?;
        }
        fs::write(&file, b"file")?;
        if replacing {
            fs::write(disk.join("b-link"), b"earlier")?;
        }
        let scope = fq_at(&disk, dq);
        let rep_c = if replacing {
            TC::ReplaceExisting
        } else {
            TC::FailIfExists
        };
        let items = vec![
            paste_item(&links[0], TC::FailIfExists),
            paste_item(&links[1], rep_c),
            paste_item(&file, TC::FailIfExists),
        ];
        let ev = run_paste(paste_req(1590, &disk, items, moving));
        assert!(
            scope.count(Op::Symlink) == asked
                && file.exists() == !moving
                && fs::read(disk.join("file.txt"))? == b"file"
                && fs::symlink_metadata(disk.join("a-link")).is_err()
        );
        if replacing {
            assert_eq!(fs::read(disk.join("b-link"))?, b"earlier");
        }
        let rep = followed_report(&ev);
        if moving {
            assert!(
                rep.kept
                    == links.map(|l| KeptItem {
                        location: Location::local(l),
                        cause: KeptCause::Skipped(SpecialKind::Symlink)
                    })
                    && rep.skipped.is_empty()
            );
        } else {
            assert!(
                rep.skipped
                    == ["a-link", "b-link"].map(|n| SkippedItem {
                        location: Location::local(disk.join(n)),
                        kind: SpecialKind::Symlink
                    })
                    && rep.kept.is_empty()
            );
        }
    }

    // 3. Non-UTF8 symlink targets on cifs_posix vs ext4; symlink-to-vfat FAT32 4GiB check.
    let bad = <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"x\xffy");
    for (dq, held, moving) in [
        (Quirks::cifs_posix(), false, true),
        (Quirks::ext4(), true, false),
    ] {
        let (_r, src, disk) = dirs()?;
        let folder = src.join("folder");
        fs::create_dir(&folder)?;
        let sel = src.join("bad");
        symlink(bad, &sel)?;
        symlink(bad, folder.join("bad"))?;
        symlink("good", folder.join("good"))?;
        let scope = fq_at(&disk, dq);
        let ev = run_paste(paste_req(
            1590,
            &disk,
            vec![
                paste_item(&folder, TC::FailIfExists),
                paste_item(&sel, TC::FailIfExists),
            ],
            moving,
        ));
        assert_eq!(scope.count(Op::Symlink), if held { 3 } else { 1 });
        let rep = followed_report(&ev);
        if held {
            assert!(fs::read_link(disk.join("bad"))? == bad && rep.skipped.is_empty());
        } else {
            assert!(names(&disk.join("folder"))? == ["good"] && rep.kept.len() == 2);
        }
    }

    let (_r, src, disk) = dirs()?;
    let link = src.join("link");
    symlink("file.txt", &link)?;
    for taken in ["link", "link (1)"] {
        fs::write(disk.join(taken), b"earlier")?;
    }
    let _d = fq_at(&disk, Quirks::sshfs());
    let ev = run_paste(paste_req(
        1590,
        &disk,
        vec![paste_item(&link, TC::KeepBoth)],
        false,
    ));
    assert!(
        fs::read(disk.join("link (1)"))? == b"earlier"
            && fs::read_link(disk.join("link (2)"))? == Path::new("file.txt")
            && followed_report(&ev).is_empty()
    );

    let (root, src, stick) = dirs()?;
    let link = root.path().join("link");
    fs::create_dir(src.join("photos?"))?;
    symlink(&stick, &link)?;
    fs::write(src.join("a:b"), b"colon")?;
    fs::write(src.join("photos?/x*y.jpg"), b"star")?;
    fs::File::create(src.join("disk.img"))?.set_len(FAT32_MAX_FILE_SIZE + 1)?;
    let _s = fq_at(&stick, Quirks::vfat());
    paste_into(&link, &[src.join("a:b"), src.join("photos?")]);
    assert_files(
        &stick,
        &[("a_b", "colon"), ("photos_/x_y.jpg", "star")],
        "vfat",
    )?;
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let _op = LocalOperationProvider.paste(
        paste_req(
            1590,
            &link,
            vec![paste_item(src.join("disk.img"), TC::FailIfExists)],
            false,
        ),
        Rc::new(move |e| em.borrow_mut().push(e)),
    );
    drive_until_transfer_settles(&ev);
    let msg = rust_i18n::t!(
        "%{name} is too large for a FAT32 drive (maximum file size: 4 GiB). Use an exFAT or another large-file-capable drive instead.",
        name = "disk.img"
    );
    assert!(
        matches!(ev.borrow().last(), Some(OperationEvent::TransferFailed { message, .. }) if *message == msg)
    );
    Ok(())
}

#[test]
fn mount_name_fixing_fat_family_windows_rules_and_gio_batches() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. On-stick names stay unchanged; copy_recursively_fixing fixes names; GIO NamedChildren batches.
    let (_r, src, stick) = dirs()?;
    fs::create_dir_all(stick.join("earlier"))?;
    fs::write(src.join("a:b"), "colon")?;
    fs::write(stick.join("earlier/CON"), "device")?;
    let _s = fq_at(&stick, Quirks::vfat());
    paste_into(&stick, &[stick.join("earlier/CON")]);
    assert_eq!(fs::read(stick.join("CON"))?, b"device");
    let target = stick.join("fixed");
    block_on(copy_recursively_fixing(
        gf(&src),
        gf(&target),
        false,
        gio::Cancellable::new(),
    ))?;
    assert_eq!(fs::read(target.join("a_b"))?, b"colon");
    drop(_s);

    let (_r, src, _dst) = dirs()?;
    for n in ["a:b", "a_b"] {
        fs::write(src.join(n), n)?;
    }
    for i in 0..100 {
        fs::write(src.join(format!("pad {i:03}")), b"")?;
    }
    let ntfs3 = NameProfile::windows(Reserved::Bare, NameEncoding::Utf8);
    for (rules, whole) in [
        (ntfs3, false),
        (
            NameProfile {
                folds: true,
                ..ntfs3
            },
            true,
        ),
    ] {
        let batches = block_on(async {
            let (s, c) = (gf(&src), gio::Cancellable::new());
            let en = await_cancellable(&s, &c, |s, c, r| {
                s.enumerate_children_async(
                    "standard::name,standard::type",
                    gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                    glib::Priority::DEFAULT,
                    Some(c),
                    move |o| r.resolve(o),
                );
            })
            .await?;
            let mut listed = NamedChildren::new(
                &en,
                FolderNames {
                    rules,
                    fixing: true,
                    links: true,
                },
            );
            let mut out = Vec::new();
            loop {
                let b = listed.next(&c).await?;
                if b.is_empty() {
                    return Ok::<_, glib::Error>(out);
                }
                out.push(b);
            }
        })?;
        let fixed: Vec<_> = batches
            .iter()
            .flatten()
            .filter(|(_, _, p)| p.cause.is_some())
            .map(|(n, _, p)| (n.clone(), p.target.clone(), p.cause))
            .collect();
        assert!(
            fixed == [("a:b".into(), "a_b (1)".into(), Some(Invalid))]
                && (batches.len() == 1) == whole
        );
    }

    // 2. FAT family copies (engine & GIO), case-sensitive name_max, and Windows-rule mounts.
    for copy in [engine_copy as CopyTree, gio_copy] {
        let (_r, src, dst) = dirs()?;
        let target = dst.join("target");
        fs::create_dir(src.join("nested"))?;
        for i in 0..130 {
            fs::write(src.join(format!("pad {i:03}")), b"")?;
        }
        for (n, c) in [
            ("a?.txt", "q"),
            ("a:.txt", "c"),
            ("A*.txt", "s"),
            ("a_.txt", "k"),
            ("README.txt", "u"),
            ("Readme.txt", "m"),
            ("CON", "d"),
            ("nested/id?1:2.png", "i"),
        ] {
            fs::write(src.join(n), c)?;
        }
        for d in ["Photos.2024", "photos.2024"] {
            fs::create_dir(src.join(d))?;
            fs::write(src.join(d).join("photo"), d)?;
        }
        let _d = fq_at(&dst, Quirks::vfat());
        let (res, ren) = copy_tree(copy, &src, &target);
        res?;
        assert_eq!(
            ren,
            owned_renames(&[
                ("A*.txt", "A_ (1).txt", Invalid),
                ("CON", "CON_", Invalid),
                ("Readme.txt", "Readme (1).txt", Alias),
                ("a:.txt", "a_ (2).txt", Invalid),
                ("a?.txt", "a_ (3).txt", Invalid),
                ("nested/id?1:2.png", "nested/id_1_2.png", Invalid),
                ("photos.2024", "photos.2024 (1)", Alias),
            ])
        );
        assert_eq!(names(&target)?.len(), 140);
    }

    let (_r, src, disk) = dirs()?;
    let (long, short, cut) = (
        format!("A{}", "b".repeat(70)),
        format!("a{}", "b".repeat(63)),
        format!("A{}", "b".repeat(63)),
    );
    fs::write(src.join(&long), "l")?;
    fs::write(src.join(&short), "s")?;
    let _d = fq_at(
        &disk,
        Quirks {
            name_max: Some(64),
            ..Quirks::ext4()
        },
    );
    let (res, ren) = copy_tree(engine_copy, &src, &disk.join("target"));
    res?;
    assert!(ren == [(long, cut.clone(), TooLong)]);
    assert_files(
        &disk.join("target"),
        &[(cut.as_str(), "l"), (short.as_str(), "s")],
        "cut",
    )?;

    let (folder, cut) = ("d".repeat(220), "d".repeat(213));
    let (inv, tl) = (Some(Invalid), Some(TooLong));
    for (dq, name, is_dir, saved, cause) in [
        (Quirks::ext4(), "a?b:c.txt", false, "a?b:c.txt", None),
        (Quirks::exfat_fuse(), "a:b", false, "a_b", inv),
        (Quirks::ntfs_3g(), "con.txt", false, "con_.txt", inv),
        (Quirks::cifs(), folder.as_str(), true, cut.as_str(), tl),
        (Quirks::cifs_nocase(), "😀.txt", false, "_.txt", inv),
    ] {
        let (_r, src, disk) = dirs()?;
        let target = disk.join("target");
        if is_dir {
            fs::create_dir(src.join(name))?;
            fs::write(src.join(name).join("in"), name)?;
        } else {
            fs::write(src.join(name), name)?;
        }
        let _d = fq_at(&disk, dq);
        let (res, ren) = copy_tree(engine_copy, &src, &target);
        res?;
        let exp: Vec<_> = cause
            .map(|c| (name.into(), saved.into(), c))
            .into_iter()
            .collect();
        assert!(names(&target)? == [saved] && ren == exp);
    }
    Ok(())
}

#[test]
fn refused_names_stricter_rules_learning_and_diagnostics() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    fn badmsg_colon(n: &OsStr) -> Option<Errno> {
        n.as_encoded_bytes()
            .contains(&b':')
            .then_some(Errno::BADMSG)
    }
    fn noent_colon(n: &OsStr) -> Option<Errno> {
        n.as_encoded_bytes().contains(&b':').then_some(Errno::NOENT)
    }
    fn trailing_dot(n: &OsStr) -> Option<Errno> {
        n.as_encoded_bytes().ends_with(b".").then_some(Errno::INVAL)
    }
    fn colon_or_aux(n: &OsStr) -> Option<Errno> {
        let b = n.as_encoded_bytes();
        (b.contains(&b':') || b.to_ascii_lowercase().starts_with(b"aux.")).then_some(Errno::INVAL)
    }

    // 1. Stricter rules & mount learning: unknown FUSE, ntfs-3g without udev, strict ext4.
    let fuse = Quirks {
        invalid_name: Some(badmsg_colon),
        ..q_mt("fuse.strictfs", "rw,user_id=0,group_id=0")
    };
    let ntfs_no_udev = Quirks {
        device_format: None,
        ..Quirks::ntfs_3g()
    };
    let strict_ext4 = Quirks {
        invalid_name: Some(has_colon),
        ..Quirks::ext4()
    };
    for (q, first, later, s0, s1, r0, r1) in [
        (
            fuse,
            ["a:b", "a_b"],
            ["e:f", "dot."],
            "a_b (1)",
            "dot.",
            &["a:b"][..],
            &[][..],
        ),
        (
            ntfs_no_udev,
            ["aux.c", "aux_.c"],
            ["com1.log", "dot."],
            "aux_ (1).c",
            "dot",
            &["aux.c"],
            &[],
        ),
        (
            strict_ext4,
            ["a:b", "a_b"],
            ["e:f", "dot."],
            "a_b (1)",
            "dot.",
            &["a:b"],
            &["e:f"],
        ),
    ] {
        let (_r, src, disk) = dirs()?;
        fs::create_dir(src.join("one"))?;
        fs::create_dir(src.join("two"))?;
        for n in first {
            fs::write(src.join("one").join(n), n)?;
        }
        for n in later {
            fs::write(src.join("two").join(n), n)?;
        }
        let refuser = q.invalid_name.expect("ok");
        let scope = fq_at(&disk, q);
        let ev = paste_into(&disk, &[src.join("one")]);
        assert!(
            renamed_beneath(&disk, &followed_report(&ev))
                == [(format!("one/{}", first[0]), format!("one/{s0}"), Invalid)]
                && refused_names(&scope, refuser) == r0
        );
        scope.clear_calls();
        paste_into(&disk, &[src.join("two")]);
        assert!(
            refused_names(&scope, refuser) == r1
                && fs::read(disk.join("two").join(s1))? == later[1].as_bytes()
        );
    }

    // 2. Minimal learned rules affect rename validation; tmpfile kept on after refusal; unfixable error wording.
    for (refuses, first, saved, refused, later, later_saved, block_colon) in [
        (
            colon_or_aux as Refusal,
            "aux.c:",
            "aux_.c_",
            &["aux.c:", "aux.c_", "aux_.c:"][..],
            ["b:c", "aux.txt", "x."],
            ["aux_.txt", "b_c", "x."],
            true,
        ),
        (
            trailing_dot,
            "x.",
            "x",
            &["x."],
            ["a:b", "aux.txt", "y."],
            ["a:b", "aux.txt", "y"],
            false,
        ),
    ] {
        let (_r, src, disk) = dirs()?;
        fs::create_dir(src.join("one"))?;
        fs::create_dir(src.join("two"))?;
        fs::write(src.join("one").join(first), first)?;
        for n in later {
            fs::write(src.join("two").join(n), n)?;
        }
        let scope = fq_at(
            &disk,
            Quirks {
                invalid_name: Some(refuses),
                ..q_mt("fuse.strictfs", "rw,user_id=0,group_id=0")
            },
        );
        paste_into(&disk, &[src.join("one")]);
        assert!(
            fs::read(disk.join("one").join(saved))? == first.as_bytes()
                && refused_names(&scope, refuses) == refused
        );
        scope.clear_calls();
        paste_into(&disk, &[src.join("two")]);
        assert!(
            names(&disk.join("two"))? == later_saved && refused_names(&scope, refuses).is_empty()
        );
        let typed = rename(&disk.join("two").join(later_saved[1]), "c:d");
        if block_colon {
            let msg = rust_i18n::t!(
                "Names in this location can’t contain %{characters}",
                characters = crate::i18n::quoted(":")
            );
            assert!(
                matches!(typed.as_slice(), [OperationEvent::Failed { message, .. }] if *message == msg)
            );
        } else {
            assert!(matches!(typed.as_slice(), [OperationEvent::Renamed { .. }]));
        }
    }

    if base_offers(&UNNAMED_FILES)? {
        for (policy, ok_name, staged) in [
            (fixing(), Some("a_b"), false),
            (NamePolicy::default(), None, true),
        ] {
            let (_r, src, disk) = dirs()?;
            fs::write(src.join("a:b"), b"c")?;
            fs::write(src.join("plain"), b"p")?;
            let scope = fq_at(
                &disk,
                Quirks {
                    invalid_name: Some(noent_colon),
                    ..Quirks::ext4()
                },
            );
            let cp = |n: &str| {
                block_on(copy_new_recursively_on_filesystem(
                    gf(src.join(n)),
                    gf(disk.join(n)),
                    Taken::Fail,
                    gio::Cancellable::new(),
                    None,
                    policy.clone(),
                    None,
                ))
            };
            let res = cp("a:b");
            if let Some(saved) = ok_name {
                assert_eq!(res?.path(), Some(disk.join(saved)));
            } else {
                assert!(res.is_err() && names(&disk)?.is_empty());
            }
            assert!(
                scope.count(Op::OpenTmpfile) == 1 && scope.used_name(".strata-copy-*") == staged
            );
            scope.clear_calls();
            cp("plain")?;
            assert_eq!(scope.count(Op::OpenTmpfile), 1);
        }
    }
    let inv = crate::services::INVALID_NAME_REASON;
    for (refusal, nested, reason) in [
        (
            (|n| (n == "refused").then_some(Errno::INVAL)) as Refusal,
            true,
            inv,
        ),
        (
            |n| (n == "refused").then_some(Errno::NAMETOOLONG),
            true,
            "The name is too long",
        ),
        (|n| (n == "refused").then_some(Errno::INVAL), false, inv),
    ] {
        let (_r, src, disk) = dirs()?;
        fs::write(src.join("refused"), b"r")?;
        let _d = fq_at(
            &disk,
            Quirks {
                invalid_name: Some(refusal),
                ..qd()
            },
        );
        let item = if nested {
            src.clone()
        } else {
            src.join("refused")
        };
        let target = disk.join(item.file_name().expect("ok"));
        let err = glib::MainContext::default()
            .block_on(copy_new_recursively_on_filesystem(
                gf(&item),
                gf(&target),
                Taken::Fail,
                gio::Cancellable::new(),
                None,
                fixing(),
                None,
            ))
            .expect_err("err");
        assert_eq!(
            err.message(),
            rust_i18n::t!(
                "Could not copy %{name}: %{error}",
                name = "refused",
                error = crate::services::error_detail(crate::i18n::tr(reason))
            )
        );
    }

    // Parallel bulk copy (>8 files) records saved refused name for undo.
    let (_r, src, disk) = dirs()?;
    let mut bulk = vec![src.join("a:b")];
    bulk.extend((0..8).map(|i| src.join(format!("file {i}"))));
    for p in &bulk {
        fs::write(p, "bulk")?;
    }
    let _d = fq_at(
        &disk,
        Quirks {
            invalid_name: Some(has_colon),
            ..Quirks::ext4()
        },
    );
    let items = bulk
        .iter()
        .map(|s| paste_item(s, TC::FailIfExists))
        .collect();
    let mut created: Vec<_> = run_paste_collecting_created(paste_req(1590, &disk, items, false))?
        .into_iter()
        .flatten()
        .map(|l| l.native_path().expect("ok").to_path_buf())
        .collect();
    created.sort();
    let mut exp: Vec<_> = names(&disk)?.into_iter().map(|n| disk.join(n)).collect();
    exp.sort();
    assert!(exp.contains(&disk.join("a_b")) && created == exp);
    Ok(())
}
