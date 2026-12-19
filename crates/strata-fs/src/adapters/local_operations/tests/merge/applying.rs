// SPDX-License-Identifier: MIT

use super::super::replacement::guarded_progress;
use super::*;
use crate::services::RenameCause;

fn no_plan(_: MergePlan) {}

fn replace_after_gio_unlink(
    src: &Path,
    arrival: &Path,
    files: &[&str],
    link: Option<&str>,
) -> PathBuf {
    use crate::adapters::local_operations::{
        deletion::delete_gio_move_source,
        owed::{Deletion, Owed},
    };

    let saved = src.with_file_name("saved");
    let progress = guarded_progress(src);
    let cancel = gio::Cancellable::new();
    let mut cleanup = std::pin::pin!(async {
        if let Some(link) = link {
            let mut owed = Owed::default();
            owed.owe(Deletion::Source(gf(src), vec![gf(src.join(link))]));
            owed.settle(Some(&progress), &cancel).await
        } else {
            // Exercise the URI-only path on a local fixture without native pinning.
            delete_gio_move_source(&gf(src), &[], Some(&progress), &cancel).await
        }
    });
    block_on(std::future::poll_fn(|cx| {
        // Replace the root after GIO unlinks the first file, before cleanup resumes.
        if !saved.exists() && files.iter().any(|name| !src.join(name).exists()) {
            fs::rename(src, &saved).expect("save original");
            fs::rename(arrival, src).expect("replace source");
        }
        cleanup.as_mut().poll(cx)
    }))
    .expect_err("source changed between deletions");
    saved
}

#[test]
fn guarded_gio_move_cleanup_handles_a_file_without_listing_it() -> Result<(), Box<dyn Error>> {
    use crate::adapters::local_operations::deletion::delete_gio_move_source;

    let _serial = serial()?;
    for substitute in [false, true] {
        let (root, file, _) = dirs()?;
        fs::write(&file, b"selected")?;
        let progress = guarded_progress(&file);
        if substitute {
            fs::rename(&file, root.path().join("saved"))?;
            fs::write(&file, b"arrival")?;
        }
        let outcome = block_on(delete_gio_move_source(
            &gf(&file),
            &[],
            Some(&progress),
            &gio::Cancellable::new(),
        ));
        if substitute {
            assert!(outcome.is_err());
            assert_eq!(fs::read(&file)?, b"arrival");
        } else {
            outcome?;
            assert!(!file.exists());
        }
    }
    Ok(())
}

#[test]
fn gio_move_cleanup_rechecks_the_root_between_child_deletions() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for link in [None, Some("link"), Some("nested/link")] {
        let (_root, src, arrival) = dirs()?;
        let files = ["nested/a", "nested/b"];
        write_files(&src, &files.map(|name| (name, "original")))?;
        write_files(&arrival, &files.map(|name| (name, "arrival")))?;
        if let Some(link) = link {
            std::os::unix::fs::symlink("a", src.join(link))?;
        }
        let saved = replace_after_gio_unlink(&src, &arrival, &files, link);
        if let Some(link) = link {
            assert!(saved.join(link).is_symlink());
        }
        let remaining = files
            .iter()
            .filter(|name| saved.join(name).exists())
            .count();
        assert_eq!(remaining, 1);
        assert_files(&src, &files.map(|name| (name, "arrival")), "replacement")?;
    }
    Ok(())
}

#[test]
fn gio_move_cleanup_preserves_an_empty_replacement_after_the_last_child()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (_root, src, arrival) = dirs()?;
    write_files(&src, &[("item", "original")])?;
    fs::create_dir(&arrival)?;
    let saved = replace_after_gio_unlink(&src, &arrival, &["item"], None);
    assert!(saved.is_dir() && src.is_dir());
    Ok(())
}

#[test]
fn guarded_merge_rechecks_the_source_after_flushing_before_gio_cleanup()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for (skip_link, replace) in [(false, false), (true, false), (false, true), (true, true)] {
        let (root, src, dst) = dirs()?;
        write_files(&src, &[("item", "original")])?;
        write_files(&dst, &[("existing", "keep")])?;
        if skip_link {
            std::os::unix::fs::symlink("item", src.join("link"))?;
        }
        let (source, saved) = (src.clone(), root.path().join("saved"));
        let _scope = fq_at(
            root.path(),
            q_before(qd(), Op::SyncFs, "*", 0, move || {
                if replace {
                    fs::rename(&source, &saved).expect("save source");
                    write_files(&source, &[("item", "arrival")]).expect("replace source");
                }
            }),
        );
        let mut hooks = super::super::super::progress_merge_hooks(
            Some(guarded_progress(&src)),
            NamePolicy::default(),
            None,
            &no_plan,
        );
        // Model the result of a URI-only copy: no native manifest, only skipped links.
        hooks.copy_into_target = Rc::new(move |source, target, _, _| {
            Box::pin(async move {
                source.child("item").copy(
                    &target.child("item"),
                    gio::FileCopyFlags::NONE,
                    gio::Cancellable::NONE,
                    None,
                )?;
                Ok(MergeCopied {
                    left: skip_link
                        .then(|| source.child("link"))
                        .into_iter()
                        .collect(),
                    ..MergeCopied::default()
                })
            })
        });
        let result = block_on(merge_local_with(
            gf(&src),
            gf(&dst),
            true,
            gio::Cancellable::new(),
            None,
            hooks,
        ));
        assert_files(&dst, &[("existing", "keep"), ("item", "original")], "merge")?;
        if replace {
            result.expect_err("source changed during flush");
            assert_eq!(fs::read(src.join("item"))?, b"arrival");
            assert_eq!(fs::read(root.path().join("saved/item"))?, b"original");
        } else {
            result?;
            assert_eq!(src.exists(), skip_link);
            assert_eq!(src.join("link").is_symlink(), skip_link);
            assert!(!src.join("item").exists());
        }
    }
    Ok(())
}

#[test]
fn guarded_merge_rechecks_after_classification_before_staging() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (root, src, dst) = dirs()?;
    write_files(&src, &[("same", "new")])?;
    write_files(&dst, &[("same", "old")])?;
    let (source, saved) = (src.clone(), root.path().join("saved"));
    let _scope = fq_at(
        root.path(),
        q_before(qd(), Op::ListChunks, "source", 0, move || {
            fs::rename(&source, &saved).expect("save source");
            write_files(&source, &[("same", "arrival")]).expect("new source");
        }),
    );
    let (stage, calls) = rename_stage(root.path().join("staging"));
    let mut hooks = super::super::super::progress_merge_hooks(
        Some(guarded_progress(&src)),
        NamePolicy::default(),
        None,
        &no_plan,
    );
    hooks.stage_overwrite = stage;
    merge_hooked(gf(&src), &dst, hooks).expect_err("source changed during classification");
    assert!(calls.borrow().is_empty());
    assert_eq!(fs::read(dst.join("same"))?, b"old");
    assert_eq!(fs::read(src.join("same"))?, b"arrival");
    Ok(())
}

#[test]
fn guarded_merge_checks_the_opened_directory_even_if_the_name_is_restored()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (root, src, dst) = dirs()?;
    let (saved, arrival) = (root.path().join("saved"), root.path().join("arrival"));
    write_files(&src, &[("item", "new")])?;
    write_files(&arrival, &[("item", "other")])?;
    fs::create_dir(&dst)?;
    let (s, original, other) = (src.clone(), saved.clone(), arrival.clone());
    let q = q_before(qd(), Op::OpenDir, "source", 0, move || {
        fs::rename(&s, &original).expect("save source");
        fs::rename(&other, &s).expect("substitute source");
    });
    let (s, other) = (src.clone(), arrival.clone());
    let _scope = fq_at(
        root.path(),
        q_after(q, Op::OpenDir, "source", 0, move || {
            fs::rename(&s, &other).expect("remove substitute");
            fs::rename(&saved, &s).expect("restore source");
        }),
    );
    let hooks = super::super::super::progress_merge_hooks(
        Some(guarded_progress(&src)),
        NamePolicy::default(),
        None,
        &no_plan,
    );
    block_on(merge_local_with(
        gf(&src),
        gf(&dst),
        true,
        gio::Cancellable::new(),
        None,
        hooks,
    ))
    .expect_err("opened a different directory");
    assert!(names(&dst)?.is_empty());
    assert_eq!(fs::read(src.join("item"))?, b"new");
    assert_eq!(fs::read(arrival.join("item"))?, b"other");
    Ok(())
}

fn engine_copy(names: NamePolicy) -> CopyStep {
    super::super::super::merge_copy(None, names)
}

fn gio_merge_copy(names: NamePolicy) -> CopyStep {
    super::super::super::gio_merge_copy(names)
}

fn merge_fixing(
    src: &Path,
    dst: &Path,
    copy: CopyStep,
    stage: StageOverwrite,
    on_merged: &dyn Fn(MergePlan),
) -> Result<(), glib::Error> {
    merge_hooked(gf(src), dst, hooks(fixing(), copy, stage, on_merged))
}

fn visible_names(dir: &Path) -> io::Result<Vec<String>> {
    Ok(names(dir)?
        .into_iter()
        .filter(|n| !n.starts_with(".strata-"))
        .collect())
}

#[test]
fn merging_unites_recurses_moves_rejects_files_and_handles_staging_failures()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Top-level & nested merge unite contents, list off UI thread, and record overwrite plans.
    let (root, src, dst) = dirs()?;
    write_files(
        &src,
        &[
            ("in.txt", "new"),
            ("sh.txt", "win"),
            ("nested/in.txt", "n"),
            ("nested/sh.txt", "win2"),
        ],
    )?;
    write_files(
        &dst,
        &[
            ("st.txt", "keep"),
            ("sh.txt", "old"),
            ("nested/st.txt", "keep2"),
            ("nested/sh.txt", "old2"),
        ],
    )?;
    let listed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let q = ["source", "nested"].into_iter().fold(qd(), |q, name| {
        let l = listed.clone();
        q_before(q, Op::ListChunks, name, 0, move || {
            l.lock().expect("ok").push((name, thread::current().id()))
        })
    });
    let _s = fq_at(root.path(), q);
    let (stage, staged) = rename_stage(root.path().join("staging"));
    let (plans, on_merged) = recorded_plans();
    merge_staged(&src, &dst, stage, &on_merged)?;
    assert_files(
        &dst,
        &[
            ("in.txt", "new"),
            ("sh.txt", "win"),
            ("st.txt", "keep"),
            ("nested/in.txt", "n"),
            ("nested/sh.txt", "win2"),
            ("nested/st.txt", "keep2"),
        ],
        "merge",
    )?;
    let ui = thread::current().id();
    let l = listed.lock().expect("ok");
    assert!(
        src.exists()
            && l.iter().map(|(f, _)| *f).eq(["source", "nested"])
            && l.iter().all(|(_, t)| *t != ui)
    );
    let mut st: Vec<_> = staged.borrow().iter().cloned().collect();
    st.sort_by_key(Location::display_name);
    assert_eq!(
        st,
        [loc(dst.join("nested/sh.txt")), loc(dst.join("sh.txt"))]
    );
    assert_eq!(
        placed_paths(&plans.borrow()[1].placed),
        [dst.join("nested/sh.txt"), dst.join("sh.txt")]
    );

    // 2. New subdirectory reported as single created entry; staging failure aborts and reports only what was staged.
    let (root, src, dst) = dirs()?;
    write_files(&src, &[("sub/deep/in.txt", "new")])?;
    fs::create_dir(&dst)?;
    let _s = fq_at(root.path(), without_trash(qd()));
    let (plans, on_merged) = recorded_plans();
    merge_into(&src, &dst, &on_merged)?;
    let p = plans.borrow();
    assert!(
        p[0].created == [loc(dst.join("sub"))] && placed_paths(&p[1].placed) == [dst.join("sub")]
    );

    for (code, msg) in [
        (
            gio::IOErrorEnum::Failed,
            "Could not move b.txt to Trash before merging: injected staging failure",
        ),
        (
            gio::IOErrorEnum::ReadOnly,
            "Could not move b.txt to Trash before merging: The file system is read-only",
        ),
    ] {
        let (root, src, dst) = dirs()?;
        let staging = root.path().join("staging");
        write_files(&src, &[("a.txt", "new a"), ("b.txt", "new b")])?;
        write_files(&dst, &[("a.txt", "old a"), ("b.txt", "old b")])?;
        fs::create_dir(&staging)?;
        let st_dir = staging.clone();
        let stage: StageOverwrite = Rc::new(move |loc, _| {
            let st_dir = st_dir.clone();
            Box::pin(async move {
                if loc.display_name() == "b.txt" {
                    return Err(glib::Error::new(code, "injected staging failure").into());
                }
                fs::rename(loc.native_path().expect("ok"), st_dir.join("staged"))
                    .map_err(io_error)?;
                Ok(None)
            })
        });
        let (plans, on_merged) = recorded_plans();
        let err = merge_staged(&src, &dst, stage, &on_merged).expect_err("err");
        let did = staging.join("staged").exists();
        assert!(
            err.message() == msg
                && fs::read(dst.join("b.txt"))? == b"old b"
                && !dst.join("a.txt").exists() == did
                && plans.borrow()[0].overwritten.len() == usize::from(did)
        );
    }

    // 3. Merge move removes emptied source; merged paste has no created_location; invalid targets & cancelled copy preserve existing.
    let (_r, src, dst) = dirs()?;
    write_files(&src, &[("in.txt", "new")])?;
    write_files(&dst, &[("stays.txt", "keep")])?;
    block_on(merge_local(
        gf(&src),
        gf(&dst),
        true,
        gio::Cancellable::new(),
        &no_plan,
    ))?;
    assert!(!src.exists() && fs::read(dst.join("in.txt"))? == b"new");

    let (_r, sources, dst) = dirs()?;
    write_files(&sources.join("folder"), &[("in.txt", "new")])?;
    write_files(&dst.join("folder"), &[("stays.txt", "keep")])?;
    let created = run_paste_collecting_created(paste_req(
        81,
        &dst,
        vec![paste_item(sources.join("folder"), TC::Merge)],
        false,
    ))?;
    assert!(created.into_iter().flatten().next().is_none());
    assert_files(
        &dst.join("folder"),
        &[("in.txt", "new"), ("stays.txt", "keep")],
        "paste",
    )?;

    let root = tempfile::tempdir()?;
    write_files(
        root.path(),
        &[
            ("sf.txt", "new"),
            ("tf.txt", "old"),
            ("sd/in.txt", "new"),
            ("td/stays.txt", "keep"),
        ],
    )?;
    assert!(
        merge_into(
            &root.path().join("sf.txt"),
            &root.path().join("tf.txt"),
            &no_plan
        )
        .is_err()
    );
    assert!(
        merge_into(
            &root.path().join("sd"),
            &root.path().join("tf.txt"),
            &no_plan
        )
        .is_err()
    );
    let cancel_copy: CopyStep = Rc::new(|_, t, _, _| {
        Box::pin(async move {
            fs::write(t.path().expect("ok").join("partial.txt"), b"p").map_err(io_error)?;
            Err(glib::Error::new(gio::IOErrorEnum::Cancelled, "cancel"))
        })
    });
    assert!(
        merge_hooked(
            gf(root.path().join("sd")),
            &root.path().join("td"),
            hooks(
                NamePolicy::default(),
                cancel_copy,
                Rc::new(trash_stage_overwrite),
                &no_plan
            )
        )
        .is_err()
    );
    assert_files(
        root.path(),
        &[
            ("sf.txt", "new"),
            ("tf.txt", "old"),
            ("td/stays.txt", "keep"),
        ],
        "rejected",
    )?;
    Ok(())
}

#[cfg(feature = "test-support")]
#[test]
fn non_native_resource_merge_claims_no_provenance_and_keeps_unproven_copies_on_undo()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    register_test_resources();
    let root = tempfile::tempdir()?;
    let target = root.path().join("brand");
    let over = target.join("strata-logo-white.svg");
    write_files(
        &target,
        &[("strata-logo-white.svg", "old"), ("stays.txt", "keep")],
    )?;
    let (stage, _) = rename_stage(root.path().join("staging"));
    let (plans, on_merged) = recorded_plans();
    let src = gio::File::for_uri("resource:///io/github/lgse/Strata/brand");
    assert!(!src.is_native());
    merge_hooked(
        src,
        &target,
        hooks(NamePolicy::default(), real_copy(), stage, &on_merged),
    )?;
    let (_, staged, placed) = undo_parts(plans.take());
    assert!(fs::read(&over)? != b"old" && staged == [loc(&over)] && placed.is_empty());

    let scalable = root.path().join("scalable");
    write_files(&scalable, &[("stays.txt", "keep")])?;
    let _s = fq_at(root.path(), without_trash(qd()));
    let (plans, on_merged) = recorded_plans();
    merge_file_into(
        gio::File::for_uri("resource:///io/github/lgse/Strata/icons/scalable"),
        &scalable,
        &on_merged,
    )?;
    let parts = undo_parts(plans.take());
    let edited = fs::read_dir(scalable.join("apps"))?
        .next()
        .ok_or("icon")??
        .path();
    fs::write(&edited, b"edited")?;
    let ev = run_undo(parts, no_staged());
    let mut kept = kept_items(&ev);
    kept.sort_by_key(Location::display_name);
    assert!(
        fs::read(&edited)? == b"edited" && names(&scalable)? == ["actions", "apps", "stays.txt"]
    );
    assert_eq!(
        kept,
        [loc(scalable.join("actions")), loc(scalable.join("apps"))]
    );
    Ok(())
}

#[test]
fn merge_name_fixing_nested_mounts_symlinks_and_cut_names() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Symlink replacement skipped on vfat, applied on ext4.
    for (dq, links) in [(Quirks::vfat(), false), (Quirks::ext4(), true)] {
        let (root, src, dst) = dirs()?;
        write_files(&src, &[("a.txt", "a")])?;
        std::os::unix::fs::symlink("a.txt", src.join("link"))?;
        write_files(&dst, &[("link", "earlier")])?;
        let _t = fq_at(&dst, dq);
        let (stage, staged) = rename_stage(root.path().join("staging"));
        merge_fixing(&src, &dst, engine_copy(fixing()), stage, &no_plan)?;
        assert_eq!(staged.borrow().len(), usize::from(links));
        if links {
            assert_eq!(fs::read_link(dst.join("link"))?, Path::new("a.txt"));
        } else {
            assert_eq!(fs::read(dst.join("link"))?, b"earlier");
        }
    }

    // 2. FAT merge across engine & GIO; nested-mount target/source, off-FAT, and cut names.
    for (row, mk_copy) in [
        ("engine", (|| engine_copy(fixing())) as fn() -> CopyStep),
        ("GIO", || gio_merge_copy(fixing())),
    ] {
        let (root, src, dst) = dirs()?;
        write_files(
            &src.join("nested?"),
            &[
                ("a?.txt", "q"),
                ("a:.txt", "col"),
                ("b:.txt", "bc"),
                ("b_.txt", "bk"),
                ("C.txt", "uc"),
                ("c.txt", "lc"),
            ],
        )?;
        write_files(
            &dst.join("nested_"),
            &[("a_.txt", "oa"), ("b_.txt", "ob"), ("b_ (1).txt", "ob1")],
        )?;
        let _m = fq_pair(&src, qd(), &dst, Quirks::vfat());
        let (stage, staged) = rename_stage(root.path().join("staging"));
        let (plans, on_merged) = recorded_plans();
        merge_fixing(&src, &dst, mk_copy(), stage, &on_merged)?;
        let nested = dst.join("nested_");
        assert_files(
            &nested,
            &[
                ("a_.txt", "col"),
                ("a_ (1).txt", "q"),
                ("b_.txt", "bk"),
                ("b_ (1).txt", "bc"),
                ("C.txt", "uc"),
                ("c (1).txt", "lc"),
            ],
            row,
        )?;
        let p = plans.borrow();
        assert_eq!(
            p[0].created.iter().cloned().collect::<HashSet<_>>(),
            locations_in(&nested, &["a_ (1).txt", "C.txt", "c (1).txt"])
        );
        assert!(
            p[0].overwritten == *staged.borrow() && p.len() == if row == "engine" { 2 } else { 1 }
        );
    }

    for own_device in [true, false] {
        let (root, src, stick) = dirs()?;
        let disk = stick.join("disk");
        write_files(&src, &[("x:y", "top"), ("disk/a:b", "col")])?;
        write_files(&disk, &[("a_b", "orig")])?;
        let _m = fq_pair(
            &stick,
            Quirks::vfat(),
            &disk,
            Quirks {
                own_device,
                ..Quirks::ext4()
            },
        );
        let (stage, staged) = rename_stage(root.path().join("staging"));
        merge_fixing(&src, &stick, engine_copy(fixing()), stage, &no_plan)?;
        assert!(
            fs::read(stick.join("x_y"))? == b"top"
                && staged.borrow().len() == usize::from(!own_device)
        );
        assert_eq!(
            names(&disk)?,
            if own_device {
                vec!["a:b", "a_b"]
            } else {
                vec!["a_b"]
            }
        );
    }

    let (root, src, disk) = dirs()?;
    fs::create_dir(&src)?;
    fs::create_dir(&disk)?;
    fs::write(src.join(format!("A{}", "b".repeat(70))), "long")?;
    fs::write(src.join(format!("a{}", "b".repeat(63))), "short")?;
    let _d = fq_at(
        &disk,
        Quirks {
            name_max: Some(64),
            ..Quirks::ext4()
        },
    );
    let (stage, _) = rename_stage(root.path().join("staging"));
    let (plans, on_merged) = recorded_plans();
    merge_fixing(&src, &disk, engine_copy(fixing()), stage, &on_merged)?;
    let made: HashSet<_> = names(&disk)?
        .into_iter()
        .map(|n| loc(disk.join(n)))
        .collect();
    assert!(
        made.len() == 2
            && plans.borrow()[0]
                .created
                .iter()
                .cloned()
                .collect::<HashSet<_>>()
                == made
    );
    Ok(())
}

#[test]
fn merge_races_invisibility_hard_links_and_read_only_folders() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // 1. Hard links kept only within one merge stage; replaced staged copy is refused.
    let (_r, src, dst) = dirs()?;
    fs::create_dir_all(src.join("new"))?;
    fs::create_dir_all(src.join("sub"))?;
    fs::create_dir_all(dst.join("sub"))?;
    fs::write(src.join("a"), b"linked")?;
    for n in ["a2", "new/c", "sub/b"] {
        fs::hard_link(src.join("a"), src.join(n))?;
    }
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (s2, d2) = (seen.clone(), dst.clone());
    let scope = fq_at(
        &dst,
        q_before(qd(), Op::Link, "*", 0, move || {
            s2.lock()
                .expect("ok")
                .extend(visible_names(&d2).expect("ok"));
        }),
    );
    learn_mount_capability(scope.key(), |c| c.hard_links = Some(true));
    merge_into(&src, &dst, &no_plan)?;
    let meta = |n| fs::metadata(dst.join(n)).map(|m| (m.ino(), m.nlink()));
    let (a, b) = (meta("a")?, meta("sub/b")?);
    assert!(
        *seen.lock().expect("ok") == ["sub"]
            && meta("a2")? == a
            && meta("new/c")? == a
            && a.1 == 3
            && b.1 == 1
            && b.0 != a.0
    );

    let (_r, src, dst) = dirs()?;
    fs::create_dir(&src)?;
    fs::create_dir(&dst)?;
    fs::write(src.join("a"), b"linked")?;
    fs::hard_link(src.join("a"), src.join("a2"))?;
    let live = dst.clone();
    let scope = fq_at(
        &dst,
        q_before(qd(), Op::Link, "*", 0, move || {
            if let Some(st) = names(&live)
                .expect("ok")
                .into_iter()
                .find(|n| n.starts_with(".strata-copy-"))
            {
                for n in ["a", "a2"] {
                    let p = live.join(&st).join(n);
                    if p.exists() {
                        let o = live.join("other");
                        fs::write(&o, b"other").expect("ok");
                        fs::rename(&o, &p).expect("ok");
                    }
                }
            }
        }),
    );
    learn_mount_capability(scope.key(), |c| c.hard_links = Some(true));
    assert!(merge_into(&src, &dst, &no_plan).is_err() && names(&dst)?.is_empty());

    // 2. Racing entry during merge is numbered; stopped merge reports only placed; unconfirmed rename keeps stage.
    let (_r, src, dst) = dirs()?;
    write_files(
        &src,
        &[
            ("notes.txt", "in"),
            ("photos/Makefile", "M"),
            ("photos/makefile", "m"),
        ],
    )?;
    fs::create_dir(&dst)?;
    let live = dst.clone();
    let _s = fq_at(
        &dst,
        q_before(Quirks::vfat(), Op::Rename, "photos", 0, move || {
            fs::write(live.join("photos"), b"racer").expect("ok")
        }),
    );
    let (merged, report) = merge_reporting(&src, &dst, None);
    merged?;
    assert!(fs::read(dst.join("photos"))? == b"racer" && dst.join("photos (1)").exists());
    assert_eq!(
        renamed_beneath(&dst, &report),
        [
            ("photos".into(), "photos (1)".into(), RenameCause::Taken),
            (
                "photos (1)/makefile".into(),
                "photos (1)/makefile (1)".into(),
                RenameCause::Alias
            )
        ]
    );

    let (_r, src, dst) = dirs()?;
    write_files(
        &src,
        &[("a.txt", "in"), ("z/Makefile", "M"), ("z/makefile", "m")],
    )?;
    fs::create_dir(&dst)?;
    let live = dst.clone();
    let q = q_fail(
        q_before(Quirks::vfat(), Op::Rename, "a.txt", 0, move || {
            fs::write(live.join("a.txt"), b"racer").expect("ok")
        }),
        Op::Rename,
        "z",
        0,
        Errno::IO,
    );
    let _s = fq_at(&dst, q);
    let (merged, report) = merge_reporting(&src, &dst, None);
    assert!(
        merged.is_err()
            && names(&dst)? == ["a (1).txt", "a.txt"]
            && renamed_beneath(&dst, &report)
                == [("a.txt".into(), "a (1).txt".into(), RenameCause::Taken)]
    );

    let (_r, src, dst) = dirs()?;
    write_files(&src, &[("leaf", "in")])?;
    fs::create_dir(&dst)?;
    let live = dst.clone();
    let base = Quirks {
        lost_reply: vec![(Op::Rename, "leaf", Errno::IO)],
        ..qd()
    };
    let _s = fq_at(
        &dst,
        q_after(base, Op::Rename, "leaf", 0, move || {
            let st = names(&live)
                .expect("ok")
                .into_iter()
                .find(|n| n.starts_with(".strata-copy-"))
                .expect("ok");
            fs::rename(live.join("leaf"), live.join(st).join("moved")).expect("ok");
        }),
    );
    assert!(merge_into(&src, &dst, &no_plan).is_err());
    let left = names(&dst)?;
    assert!(left.len() == 1 && fs::read(dst.join(&left[0]).join("moved"))? == b"in");

    // 3. Item saved/edited over placed name right after placing survives undo; invisibility; symlink swap refused.
    for (base, placed_op, desc, in_place) in [
        (qd(), Op::Rename, None, false),
        (Quirks::without_rename_flags(), Op::Unlink, None, false),
        (qd(), Op::Rename, Some("original"), true),
    ] {
        let (root, src, dst) = dirs()?;
        fs::create_dir(&dst)?;
        write_files(
            &src,
            &[(
                if desc.is_some() {
                    "a.txt/original"
                } else {
                    "a.txt"
                },
                "incoming",
            )],
        )?;
        let body: &[u8] = if in_place {
            b"modified"
        } else {
            b"saved by another"
        };
        let saved = root.path().join("saved.txt");
        fs::write(&saved, body)?;
        let over = desc.map_or_else(|| dst.join("a.txt"), |c| dst.join("a.txt").join(c));
        let over2 = over.clone();
        let _s = fq_at(
            &dst,
            without_trash(q_after(base, placed_op, "a.txt", 0, move || {
                if !in_place {
                    fs::rename(&saved, &over2).expect("ok");
                } else {
                    fs::write(&over2, body).expect("ok");
                    fs::File::open(&over2)
                        .expect("ok")
                        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1))
                        .expect("ok");
                }
            })),
        );
        let (plans, on_merged) = recorded_plans();
        merge_into(&src, &dst, &on_merged)?;
        let ev = run_undo(undo_parts(plans.take()), no_staged());
        assert!(restored(&ev).is_none_or(|v| v.is_empty()) && fs::read(&over)? == body);
    }

    for base in [qd(), Quirks::without_placement()] {
        let (_r, sources, dst) = dirs()?;
        let (src, target) = (sources.join("folder"), dst.join("folder"));
        fs::create_dir_all(src.join("new"))?;
        fs::create_dir_all(&target)?;
        fs::write(src.join("incoming.bin"), vec![0x5a; 128 * 1024])?;
        fs::write(target.join("stays.txt"), b"keep")?;
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (s2, t2) = (seen.clone(), target.clone());
        let _m = fq_pair(
            &sources,
            qd(),
            &dst,
            q_before(base, Op::Write, "*", 0, move || {
                s2.lock()
                    .expect("ok")
                    .extend(visible_names(&t2).expect("ok"))
            }),
        );
        merge_into(&src, &target, &no_plan)?;
        assert!(
            *seen.lock().expect("ok") == ["stays.txt"]
                && names(&target)? == ["incoming.bin", "new", "stays.txt"]
        );
    }

    let (_r, src, target) = dirs()?;
    fs::create_dir_all(src.join("new"))?;
    for n in ["Makefile", "makefile"] {
        fs::write(src.join("new").join(n), n)?;
    }
    write_files(&target, &[("new", "taken")])?;
    let scope = fq_at(
        &target,
        Quirks {
            mount_type: Some(("ext4", "rw")),
            case_insensitive: true,
            ..Quirks::without_folder_placement()
        },
    );
    learn_in_place(&scope);
    let (merged, rep) = merge_reporting(&src, &target, Some(1));
    merged?;
    assert!(
        names(&target)? == ["new", "new (1)"]
            && !scope.used_name(".strata-*")
            && renamed_beneath(&target, &rep)
                == [
                    ("new".into(), "new (1)".into(), RenameCause::Taken),
                    (
                        "new (1)/Makefile".into(),
                        "new (1)/Makefile (1)".into(),
                        RenameCause::Alias
                    ),
                ]
    );

    let (root, src, dst) = dirs()?;
    let out = root.path().join("outside");
    write_files(&src, &[("sub/new.txt", "new")])?;
    write_files(&dst, &[("sub/old.txt", "old")])?;
    fs::create_dir(&out)?;
    let (live, o2) = (dst.clone(), out.clone());
    let _s = fq_at(
        &dst,
        q_before(qd(), Op::OpenDir, "sub", 0, move || {
            fs::rename(live.join("sub"), live.join("moved")).expect("ok");
            std::os::unix::fs::symlink(&o2, live.join("sub")).expect("ok");
        }),
    );
    assert!(
        merge_into(&src, &dst, &no_plan).is_err()
            && names(&out)?.is_empty()
            && names(&dst.join("moved"))? == ["old.txt"]
    );

    // 4. Read-only incoming folder placement & no-trash undo restores modes (Whole/Refilled).
    for refilled in [false, true] {
        let (root, src, dst) = dirs()?;
        write_files(&src, &[("incoming/inner/file.txt", "new")])?;
        write_files(&dst, &[("stays.txt", "keep")])?;
        for d in ["incoming/inner", "incoming"] {
            set_mode(&src.join(d), 0o555)?;
        }
        let _m = fq_at(root.path(), without_trash(qd()));
        let (plans, on_merged) = recorded_plans();
        let merged = merge_into(&src, &dst, &on_merged);
        let (inc, inner) = (dst.join("incoming"), dst.join("incoming/inner"));
        let placed_mode = fs::metadata(&inc)?.mode() & 0o7777;
        let mut q = without_trash(qd());
        if refilled {
            let refill = inner.join("theirs.txt");
            q = q_before(q, Op::Unlink, "file.txt", 0, move || {
                drop(fs::write(&refill, b"theirs"))
            });
        }
        let _u = fq_at(root.path(), q);
        let ev = run_undo(undo_parts(plans.take()), no_staged());
        let mode_of = |p: &Path| fs::metadata(p).ok().map(|m| m.mode() & 0o7777);
        let (modes, left) = (
            [mode_of(&inc), mode_of(&inner)],
            [names(&inc).ok(), names(&inner).ok()],
        );
        for d in [src.join("incoming"), src.join("incoming/inner"), inc, inner] {
            if d.is_dir() {
                set_mode(&d, 0o755)?;
            }
        }
        merged?;
        assert!(placed_mode == 0o555 && names(&dst)?.contains(&"stays.txt".into()));
        if !refilled {
            assert!(modes == [None, None] && left == [None, None] && restored(&ev).is_some());
        } else {
            assert_eq!(
                (modes, left),
                (
                    [Some(0o555), Some(0o555)],
                    [Some(vec!["inner".into()]), Some(vec!["theirs.txt".into()])]
                )
            );
        }
    }
    Ok(())
}
