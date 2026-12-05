// SPDX-License-Identifier: MIT

use super::*;

const CLOCK_START: Duration = Duration::from_secs(1_800_000_000);
type Holds = Arc<Mutex<Vec<HoldGuard>>>;

fn open_folder(p: &Path, holds: &Holds) -> io::Result<()> {
    fs::create_dir(p)?;
    fs::write(p.join("open.txt"), b"open")?;
    holds.lock().expect("ok").push(hold(&p.join("open.txt")));
    Ok(())
}

fn waited(t0: SystemTime) -> Duration {
    super::super::super::copy_engine::clock_for_test()
        .duration_since(t0)
        .expect("ok")
}

fn leftovers_only(dir: &Path) -> io::Result<bool> {
    let left = names(dir)?;
    Ok(left.len() <= 1
        && left
            .iter()
            .all(|n| foreign_leftover(OsStr::new(n)).is_some()))
}

fn on_unlink(
    name: &'static str,
    f: impl Fn() + Send + Sync + 'static,
) -> Vec<(Op, &'static str, usize, Racer)> {
    vec![(Op::Unlink, name, 0, Box::new(f))]
}

#[test]
fn open_file_leftovers_wait_and_report_holders_per_mount() -> Result<(), Box<dyn Error>> {
    #[derive(Clone, Copy, Debug)]
    enum Hold {
        Unnamed,
        Prog,
        StrataRead,
        SelfDel,
    }
    #[derive(Clone, Copy, Debug)]
    enum Case {
        Stays(Hold),
        Closes,
        Swapped,
    }
    use {Case::*, Hold::*};

    let _serial = serial()?;
    let (smb, nfs) = (Duration::from_millis(1500), Duration::from_secs(2));
    let rows: [(&str, Preset, Duration, &[Case]); 4] = [
        (
            "nfs3",
            Quirks::nfs3,
            nfs,
            &[Stays(Unnamed), Stays(StrataRead), Closes, Swapped],
        ),
        ("cifs", Quirks::cifs, smb, &[Stays(Unnamed), Stays(Prog)]),
        ("cifs-posix", Quirks::cifs_posix, smb, &[Stays(Unnamed)]),
        ("sshfs", Quirks::sshfs, nfs, &[Stays(SelfDel)]),
    ];
    for (mount, preset, budget, cases) in rows {
        for &c in cases {
            let start = SystemTime::UNIX_EPOCH + CLOCK_START;
            let _clk = ClockGuard::set(start);
            let root = tempfile::tempdir()?;
            let (dir, holds) = (root.path().join("folder"), Holds::default());
            let h = match c {
                Stays(h) => h,
                _ => Unnamed,
            };
            let (hc, dc) = (holds.clone(), dir.clone());
            let after = match c {
                Stays(_) => vec![],
                Closes => on_unlink("folder", move || hc.lock().expect("ok").clear()),
                Swapped => on_unlink("folder", move || {
                    fs::rename(&dc, dc.with_extension("moved")).expect("ok");
                    fs::create_dir(&dc).expect("ok");
                }),
            };
            let holder = matches!(h, Prog).then(|| Holder::Program("Text Editor".into()));
            let sc = FsQuirks::install(
                root.path(),
                Quirks {
                    after,
                    holder,
                    ..preset()
                },
            );
            open_folder(&dir, &holds)?;
            let real = dir.canonicalize()?;
            let open_f = real.join("open.txt");
            let _r = matches!(h, StrataRead)
                .then(|| file_activity::hold([&open_f], || {}))
                .transpose()?;
            let _s = matches!(h, SelfDel).then(|| {
                file_activity::begin(file_activity::OperationScope {
                    roots: vec![real, open_f],
                    folders: vec![],
                })
            });
            let ev = delete_folders(std::slice::from_ref(&dir), true);
            let deleted = matches!(ev.last(), Some(OperationEvent::Deleted { .. }));
            match c {
                Closes => assert!(deleted && !dir.exists() && waited(start) < budget),
                Stays(h) => {
                    let Some(OperationEvent::CompletedWithErrors { message, .. }) = ev.last()
                    else {
                        panic!("{mount}: {ev:?}");
                    };
                    assert!(!deleted && waited(start) == budget && leftovers_only(&dir)?);
                    assert_eq!(sc.count(Op::Holders), usize::from(!matches!(h, StrataRead)));
                    let needle = match (h, mount) {
                        (Prog, _) => "Text Editor",
                        (StrataRead, _) => "in use by Strata",
                        (_, "cifs") => "another computer",
                        (_, "cifs-posix") => "Permission denied",
                        _ => "another program",
                    };
                    assert!(message.contains(needle), "{mount} {h:?}: {message}");
                }
                Swapped => assert!(
                    !deleted
                        && names(&dir)?.is_empty()
                        && leftovers_only(&dir.with_extension("moved"))?
                ),
            }
        }
    }
    Ok(())
}

#[test]
fn open_file_shared_budget_error_precedence_and_sparing() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let t0 = SystemTime::UNIX_EPOCH + CLOCK_START;
    let _clk = ClockGuard::set(t0);
    let root = tempfile::tempdir()?;
    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            fail: vec![(Op::Unlink, "broken", 0, rustix::io::Errno::IO)],
            ..Quirks::nfs3()
        },
    );
    let holds = Holds::default();
    let dirs = [root.path().join("first"), root.path().join("second")];
    for d in &dirs {
        open_folder(d, &holds)?;
    }
    let ev = delete_folders(&dirs, true);
    assert!(
        matches!(ev.last(), Some(OperationEvent::CompletedWithErrors { deleted_locations, .. }) if deleted_locations.is_empty())
    );
    assert!(dirs.iter().all(|d| d.is_dir()) && waited(t0) == Duration::from_secs(2));

    let (open, broken) = (root.path().join("open"), root.path().join("broken"));
    open_folder(&open, &holds)?;
    fs::write(&broken, b"keep")?;
    let err = parallel_delete_local_blocking_with_workers(
        vec![delete_root(&broken)?, delete_root(&open)?],
        Arc::new(AtomicBool::new(false)),
        1,
        &Deadline::default(),
    )
    .expect_err("err")
    .to_string();
    assert!(err.contains("broken") && !err.contains("open") && broken.exists() && open.is_dir());

    for (preset, lookalike) in [(Quirks::nfs3 as Preset, false), (Quirks::ext4, true)] {
        let root = tempfile::tempdir()?;
        let (dir, holds) = (root.path().join("folder"), Holds::default());
        let sc = FsQuirks::install(root.path(), preset());
        if lookalike {
            fs::create_dir(&dir)?;
            fs::write(dir.join(".nfs000000000000005e000000de"), b"ord")?;
        } else {
            open_folder(&dir, &holds)?;
            let p = open_local_parent_directory(&dir)?;
            super::super::super::fs_ops::fs().unlink(
                super::super::super::fs_ops::Entry::new(&p, OsStr::new("open.txt")),
                rustix::fs::AtFlags::empty(),
            )?;
        }
        let hidden = names(&dir)?;
        fs::write(dir.join("ordinary.txt"), b"ord")?;
        sc.clear_calls();
        let ev = delete_folders(std::slice::from_ref(&dir), true);
        let unlinked: Vec<OsString> = sc
            .calls()
            .into_iter()
            .filter(|c| c.op == Op::Unlink)
            .flat_map(|c| c.names)
            .collect();
        assert!(unlinked.contains(&"ordinary.txt".into()));
        if lookalike {
            assert!(!dir.exists());
        } else {
            assert!(
                hidden.iter().all(|n| !unlinked.contains(&n.into()))
                    && matches!(ev.last(), Some(OperationEvent::CompletedWithErrors { .. }))
                    && names(&dir)? == hidden
            );
        }
    }
    Ok(())
}

#[test]
fn smb_folders_are_removed_without_an_open_handle_of_ours() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    fs::create_dir_all(folder.join("inner/deeper"))?;
    for file in ["a.txt", "inner/b.txt", "inner/deeper/c.txt"] {
        fs::write(folder.join(file), file)?;
    }
    let _scope = FsQuirks::install(root.path(), Quirks::cifs());
    let ev = delete_folders(std::slice::from_ref(&folder), true);
    assert!(
        matches!(ev.last(), Some(OperationEvent::Deleted { .. })) && !folder.exists(),
        "{ev:?}"
    );
    Ok(())
}
