// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn undo_move_and_fixed_names_keep_fix_aliases_native_and_gio() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let undo_proj = |id, mode, disk: &Path, moved: &Path| {
        undo_move(UndoMoveRequest {
            names: mode,
            ..undo_request(id, vec![fail_if_exists(record(&disk.join("p"), moved))])
        })
    };

    // Keep vs Fix modes on ntfs3, exfat-fuse (malformed UTF-8), and learned fuse.strictfs mount rule.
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

    // Native & GIO fixed-name + case-alias restore: restores nested/reserved/aliases, skips gone, reports Taken/TooLong/Invalid/NameNotRestored.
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
