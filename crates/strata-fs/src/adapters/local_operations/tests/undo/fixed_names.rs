// SPDX-License-Identifier: MIT

use super::*;
use crate::adapters::local_operations::copy_engine::{Destination, Options, copy_local};

#[test]
fn undo_move_and_fixed_names_keep_fix_aliases_native_and_gio() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let undo_proj = |id, mode, disk: &Path, moved: &Path| {
        undo_move(UndoMoveRequest {
            names: mode,
            ..undo_request(id, vec![fail_if_exists(record(&disk.join("p"), moved))])
        })
    };

    fn refuses_ab(n: &OsStr) -> Option<Errno> {
        (n == "a:b").then_some(Errno::INVAL)
    }
    let strict = || Quirks {
        mount_type: Some(("fuse.strictfs", "rw,user_id=0,group_id=0")),
        invalid_name: Some(refuses_ab),
        ..Quirks::default()
    };
    let mal = OsString::from_vec(b"x\xc0\xafy".to_vec());
    for (preset, mode, learn, ns, expected) in [
        (
            Quirks::ntfs3 as Preset,
            NameMode::Keep,
            false,
            vec!["a:b".into(), "CON".into()],
            &["CON", "a:b"][..],
        ),
        (
            Quirks::ntfs3,
            NameMode::Fix,
            false,
            vec!["a:b".into(), "CON".into()],
            &["CON_", "a_b"],
        ),
        (
            Quirks::exfat_fuse,
            NameMode::Keep,
            false,
            vec![mal, "CON".into()],
            &["CON", "x__y"],
        ),
        (strict, NameMode::Keep, true, vec!["c:d".into()], &["c:d"]),
        (strict, NameMode::Fix, true, vec!["c:d".into()], &["c_d"]),
    ] {
        let root = tempfile::tempdir()?;
        if ns
            .iter()
            .any(|n| skips_malformed_name_on_fuse(root.path(), n))
        {
            continue;
        }
        let (disk, moved) = (root.path().join("d"), root.path().join("m/p"));
        fs::create_dir(&disk)?;
        fs::create_dir_all(&moved)?;
        for n in &ns {
            fs::write(moved.join(n), b"c")?;
        }
        let _d = FsQuirks::install(&disk, preset());
        if learn {
            let s = root.path().join("s");
            fs::create_dir(&s)?;
            fs::write(s.join("a:b"), b"r")?;
            paste1(&disk, &s.join("a:b"), TransferConflict::FailIfExists, false);
        }
        assert_pasted(&undo_proj(1530, mode, &disk, &moved), "mode");
        assert!(names(&disk.join("p"))? == expected && !moved.exists());
    }

    fn refuses(n: &OsStr) -> Option<Errno> {
        n.as_encoded_bytes()
            .starts_with(b"refused:")
            .then_some(Errno::INVAL)
    }
    for through_gio in [false, true] {
        let r = tempfile::tempdir()?;
        let (origin, usb) = (r.path().join("o"), r.path().join("u"));
        let proj = origin.join("p");
        fs::create_dir_all(proj.join("x:y"))?;
        fs::create_dir(&usb)?;
        for n in [
            "Makefile",
            "makefile",
            "x:y/a:b",
            "CON",
            "taken:1",
            "refused:2",
            "failed:3",
            "gone:4",
            "long",
            "bytes",
        ] {
            fs::write(proj.join(n), n)?;
        }
        let tp = proj.join("taken:1");
        let _o = (!through_gio).then(|| {
            FsQuirks::install(
                &origin,
                Quirks {
                    invalid_name: Some(refuses),
                    fail: vec![(Op::Rename, "failed:3", 0, Errno::ACCESS)],
                    before: vec![(
                        Op::Rename,
                        "taken:1",
                        0,
                        Box::new(move || fs::write(&tp, b"taken").expect("ok")),
                    )],
                    ..Quirks::default()
                },
            )
        });
        let _u = FsQuirks::install(&usb, Quirks::vfat());
        let moved = paste1(&usb, &proj, TransferConflict::FailIfExists, true);
        let m = usb.join("p");
        let cur = Location::local(&m);
        let mut rec = MoveRecord {
            original: if through_gio {
                Location::uri(gio::File::for_path(&proj).uri())
            } else {
                Location::local(&proj)
            },
            renamed: followed_report(&moved)
                .renamed
                .into_iter()
                .filter(|i| i.saved_as != cur && i.saved_as.is_within(&cur))
                .collect(),
            current: cur,
            replaced: None,
        };
        fs::remove_file(m.join("gone_4"))?;
        rec.renamed.push(RenamedItem {
            requested: Location::local(m.join("l".repeat(300))),
            saved_as: Location::local(m.join("long")),
            cause: RenameCause::TooLong,
        });
        if through_gio {
            rec.renamed.push(RenamedItem {
                requested: Location::local(m.join(OsString::from_vec(b"b\xffytes".to_vec()))),
                saved_as: Location::local(m.join("bytes")),
                cause: RenameCause::Invalid,
            });
        }
        let ev = undo_move(undo_request(1591, vec![fail_if_exists(rec)]));
        assert_pasted(&ev, "fixed");
        let rep = followed_report(&ev);
        assert!(
            fs::read(proj.join("x:y/a:b"))? == b"x:y/a:b"
                && fs::read(proj.join("makefile"))? == b"makefile"
        );
        assert!(proj.join("CON").exists() && !proj.join("gone_4").exists());
        if through_gio {
            assert!(
                rep.kept.is_empty()
                    && rep.renamed.iter().any(|i| i.cause == RenameCause::Invalid)
                    && rep.renamed.iter().any(|i| i.cause == RenameCause::TooLong)
            );
        } else {
            assert!(
                rep.kept.len() == 1
                    && matches!(rep.kept[0].cause, KeptCause::NameNotRestored { .. })
            );
            assert_eq!(renamed_beneath(&proj, &rep).len(), 3);
        }
    }
    Ok(())
}

fn strict_colon_quirks() -> Quirks {
    fn refuses_colon(name: &OsStr) -> Option<Errno> {
        name.as_encoded_bytes()
            .contains(&b':')
            .then_some(Errno::INVAL)
    }
    Quirks {
        mount_type: Some(("fuse.strictfs", "rw,user_id=0,group_id=0")),
        invalid_name: Some(refuses_colon),
        ..Quirks::default()
    }
}

#[test]
fn keep_mode_refuses_renaming_children_in_folder_copy() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (is_dir, child, fixed) in [(false, "a:b", "a_b"), (true, "sub:dir", "sub_dir")] {
        for mode in [NameMode::Keep, NameMode::Fix] {
            let root = tempfile::tempdir()?;
            let (src, disk) = (root.path().join("s/p"), root.path().join("d"));
            fs::create_dir_all(&src)?;
            fs::create_dir(&disk)?;
            if is_dir {
                fs::create_dir(src.join(child))?;
                fs::write(src.join(child).join("leaf"), b"leaf")?;
            } else {
                fs::write(src.join(child), b"data")?;
            }
            let _d = FsQuirks::install(&disk, strict_colon_quirks());
            let target = disk.join("p");
            let res = glib::MainContext::default().block_on(copy_new_recursively_on_filesystem(
                gio::File::for_path(&src),
                gio::File::for_path(&target),
                Taken::Fail,
                gio::Cancellable::new(),
                None,
                NamePolicy::new(mode),
                None,
            ));
            if mode == NameMode::Keep {
                let err = res.expect_err("Keep mode must refuse renaming child");
                assert!(err.matches(gio::IOErrorEnum::InvalidFilename), "{err}");
                assert!(names(&disk)?.is_empty());
            } else {
                res?;
                assert_eq!(names(&target)?, [fixed]);
            }
        }
    }
    Ok(())
}

#[test]
fn keep_mode_refuses_renaming_children_in_merge_and_undo() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for mode in [NameMode::Keep, NameMode::Fix] {
        let root = tempfile::tempdir()?;
        let (src, disk) = (root.path().join("s/p"), root.path().join("d"));
        let dst = disk.join("p");
        fs::create_dir_all(&src)?;
        fs::create_dir_all(&dst)?;
        fs::write(src.join("a:b"), b"data")?;
        let _d = FsQuirks::install(&disk, strict_colon_quirks());
        let res = glib::MainContext::default().block_on(copy_local(
            src,
            Destination::Merge(dst.clone(), None),
            Options {
                names: NamePolicy::new(mode),
                ..Options::default()
            },
            None,
            &gio::Cancellable::new(),
        ));
        if mode == NameMode::Keep {
            let err = res
                .map(drop)
                .expect_err("Keep mode merge must refuse renaming child");
            assert!(err.matches(gio::IOErrorEnum::InvalidFilename), "{err}");
            assert!(names(&dst)?.is_empty());
        } else {
            res?;
            assert_eq!(names(&dst)?, ["a_b"]);
        }
    }

    for mode in [NameMode::Keep, NameMode::Fix] {
        let root = tempfile::tempdir()?;
        let (disk, moved) = (root.path().join("d"), root.path().join("m/p"));
        fs::create_dir(&disk)?;
        fs::create_dir_all(&moved)?;
        fs::write(moved.join("a:b"), b"data")?;
        let _d = FsQuirks::install(&disk, strict_colon_quirks());
        let ev = undo_move(UndoMoveRequest {
            names: mode,
            ..undo_request(1531, vec![fail_if_exists(record(&disk.join("p"), &moved))])
        });
        if mode == NameMode::Keep {
            assert!(
                matches!(ev.last(), Some(OperationEvent::TransferFailed { .. })),
                "expected TransferFailed under Keep: {ev:?}"
            );
            assert!(names(&disk)?.is_empty());
            assert_eq!(fs::read(moved.join("a:b"))?, b"data");
        } else {
            assert_pasted(&ev, "fix undo");
            assert_eq!(names(&disk.join("p"))?, ["a_b"]);
            assert!(!moved.exists());
        }
    }
    Ok(())
}

#[test]
fn restore_native_names_reports_stranded_saved_as_and_unwrapped_error() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (origin, moved) = (root.path().join("o"), root.path().join("m/p"));
    let proj = origin.join("p");
    fs::create_dir(&origin)?;
    fs::create_dir_all(&moved)?;
    let source = moved.join("report.txt");
    fs::write(&source, b"data")?;
    let orig_inode = inode(&source);

    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            case_insensitive: true,
            fail: vec![
                (Op::Rename, "Report.txt", 1, Errno::IO),
                (Op::Rename, "report.txt", 1, Errno::IO),
            ],
            ..Quirks::default()
        },
    );
    let rec = MoveRecord {
        original: Location::local(&proj),
        current: Location::local(&moved),
        renamed: vec![RenamedItem {
            requested: Location::local(moved.join("Report.txt")),
            saved_as: Location::local(moved.join("report.txt")),
            cause: RenameCause::Alias,
        }],
        replaced: None,
    };
    let ev = undo_move(undo_request(1592, vec![fail_if_exists(rec)]));
    assert_pasted(&ev, "stranded restore");

    let [originals] = names(&proj)?.try_into().map_err(|_| "one stranded dir")?;
    assert!(originals.starts_with(".strata-originals-"), "{originals}");
    let stranded_path = proj.join(&originals).join("report.txt");
    assert_eq!(inode(&stranded_path), orig_inode);
    assert_eq!(fs::read(&stranded_path)?, b"data");

    let rep = followed_report(&ev);
    assert_eq!(rep.kept.len(), 1, "{rep:?}");
    assert_eq!(
        rep.kept[0].location,
        Location::local(proj.join("Report.txt"))
    );
    let KeptCause::NameNotRestored { saved_as, error } = &rep.kept[0].cause else {
        panic!("expected NameNotRestored, got {:?}", rep.kept[0].cause);
    };
    assert_eq!(saved_as, &Location::local(&stranded_path));
    assert_eq!(
        error,
        &crate::services::error_detail(crate::i18n::tr("A device input/output error occurred"))
    );
    assert!(
        !error.contains(&originals),
        "error should not double-wrap: {error}"
    );
    Ok(())
}
