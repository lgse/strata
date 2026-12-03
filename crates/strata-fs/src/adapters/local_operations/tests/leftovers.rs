// SPDX-License-Identifier: MIT

use std::os::unix::fs::MetadataExt;

use rustix::io::Errno;

use super::super::fs_ops::{Entry, fs};
use super::super::leftovers::{review, sweep_probes};
use super::fs_quirks::{Op, Support, Trash};
use super::*;
use crate::{
    adapters::mount_lanes::Progress,
    model::hidden_names::{Leftover, classify},
    services::{
        Holder, KeptCause, KeptItem, LeftoverInside, RecoverRequest, RenameCause, RenamedItem,
        TransferReport,
    },
};

fn originals_in(dir: &Path) -> Result<(String, Vec<String>), Box<dyn Error>> {
    let found: Vec<_> = names(dir)?
        .into_iter()
        .filter(|n| classify(OsStr::new(n)) == Some(Leftover::Originals))
        .collect();
    let [orig] = found.as_slice() else {
        return Err(format!("expected one originals dir: {:?}", names(dir)?).into());
    };
    Ok((orig.clone(), names(&dir.join(orig))?))
}

fn recover(container: &Path) -> (Vec<OperationEvent>, TransferReport) {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let _op = LocalOperationProvider.recover(
        RecoverRequest {
            id: OperationRequestId(1590),
            container: Location::local(container),
        },
        Rc::new(move |e| em.borrow_mut().push(e)),
    );
    wait_for_restore(&ev);
    let ev = ev.take();
    let mut rep = TransferReport::default();
    for e in &ev {
        if let OperationEvent::ItemsReported { report, .. } = e {
            rep.extend(report.clone());
        }
    }
    (ev, rep)
}

#[test]
fn unplug_leaves_recoverable_leftovers_and_never_loses_originals() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (s, d) = (root.path().join("s"), root.path().join("d"));
    fs::write(&s, b"copied")?;
    fs::create_dir(&d)?;
    let t = d.join("copy");
    let _sq = FsQuirks::install(root.path(), Quirks::ext4());
    let sc = FsQuirks::install(
        &d,
        Quirks {
            tmpfile: Support::Rejected(Errno::OPNOTSUPP),
            short_io: Some(2),
            unplugged_after: Some((Op::Write, ".strata-copy-*", 1)),
            ..Quirks::ext4()
        },
    );
    let copy = || {
        glib::MainContext::default().block_on(copy_new_recursively(
            gio::File::for_path(&s),
            gio::File::for_path(&t),
            gio::Cancellable::new(),
        ))
    };
    assert!(copy().is_err());
    let [stage] = names(&d)?.try_into().map_err(|_| "only stage")?;
    assert!(
        classify(OsStr::new(&stage)) == Some(Leftover::IncompleteCopy)
            && fs::read(d.join(&stage))? == b"copi"
    );
    sc.replug();
    copy()?;
    assert_eq!(fs::read(&t)?, b"copied");

    for (base, op) in [(Quirks::nfs3(), Op::Rename), (Quirks::ext4(), Op::Exchange)] {
        let r = tempfile::tempdir()?;
        let (s, t) = (r.path().join("s"), r.path().join("t"));
        fs::write(&s, b"new")?;
        fs::write(&t, b"old")?;
        let sc = FsQuirks::install(
            r.path(),
            Quirks {
                trash: Trash::Unsupported,
                unplugged_after: Some((op, "t", 0)),
                ..base
            },
        );
        let f = replace_local(
            gio::File::for_path(&s),
            gio::File::for_path(&t),
            false,
            gio::Cancellable::new(),
            None,
        );
        assert!(glib::MainContext::default().block_on(f).is_err());
        sc.replug();
        let (orig, inside) = originals_in(r.path())?;
        assert!(inside == ["t"] && fs::read(r.path().join(&orig).join("t"))? == b"old");
        if op == Op::Exchange {
            assert_eq!(fs::read(&t)?, b"new");
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RestoreTarget {
    Free,
    Taken,
    TakenMeanwhile,
    LostReply,
    SameFile,
    FolderTaken,
    ReadOnlyNtfs3,
    EmptyReadOnlyNtfs3,
}

fn restore_quirks(target: RestoreTarget, racing: PathBuf) -> Quirks {
    let read_only = matches!(
        target,
        RestoreTarget::ReadOnlyNtfs3 | RestoreTarget::EmptyReadOnlyNtfs3
    );
    Quirks {
        before: match target {
            RestoreTarget::TakenMeanwhile => vec![(
                Op::Rename,
                "song.flac",
                0,
                Box::new(move || fs::write(&racing, b"racer").expect("the racer's item"))
                    as super::fs_quirks::Racer,
            )],
            _ => Vec::new(),
        },
        lost_reply: match target {
            RestoreTarget::LostReply => vec![(Op::Rename, "song.flac", Errno::IO)],
            _ => Vec::new(),
        },
        fail: match target {
            RestoreTarget::ReadOnlyNtfs3 => vec![
                (Op::Rename, "song.flac", 0, Errno::ROFS),
                (Op::Unlink, ".strata-originals-*", 0, Errno::ROFS),
            ],
            RestoreTarget::EmptyReadOnlyNtfs3 => {
                vec![(Op::Unlink, ".strata-originals-*", 0, Errno::ROFS)]
            }
            _ => Vec::new(),
        },
        ..if read_only {
            Quirks::ntfs3()
        } else {
            Quirks::ext4()
        }
    }
}

fn assert_read_only_restore(
    target: RestoreTarget,
    container: &Path,
    name: &str,
    events: &[OperationEvent],
    report: &TransferReport,
) -> Result<(), Box<dyn Error>> {
    let row = format!("{target:?}");
    let Some(OperationEvent::RestoreCompletedWithErrors { message, .. }) = events.last() else {
        return Err(format!("{row}: expected restore error: {events:?}").into());
    };
    let check = crate::i18n::tr(
        "The drive is read-only. It may need to be checked for errors after it was unplugged without being ejected.",
    );
    assert!(message.contains(&check), "{row}: {message}");
    let container_name = container.file_name().ok_or("a name")?.to_string_lossy();
    assert_eq!(
        message.contains(container_name.as_ref()),
        target == RestoreTarget::EmptyReadOnlyNtfs3,
        "{row}: {message}"
    );
    assert!(report.kept.is_empty(), "{row}: {report:?}");
    let inside: &[&str] = if target == RestoreTarget::EmptyReadOnlyNtfs3 {
        &[]
    } else {
        &[name]
    };
    assert_eq!(names(container)?, inside, "{row}");
    Ok(())
}

fn assert_restore_target(target: RestoreTarget) -> Result<(), Box<dyn Error>> {
    let row = format!("{target:?}");
    let root = tempfile::tempdir()?;
    let container = root.path().join(HiddenName::Originals.fresh());
    fs::create_dir(&container)?;
    let (name, numbered) = if target == RestoreTarget::FolderTaken {
        fs::create_dir(container.join("album"))?;
        fs::write(container.join("album/song.flac"), b"old")?;
        fs::create_dir(root.path().join("album"))?;
        ("album", "album (1)")
    } else {
        if target != RestoreTarget::EmptyReadOnlyNtfs3 {
            fs::write(container.join("song.flac"), b"old")?;
        }
        ("song.flac", "song (1).flac")
    };
    match target {
        RestoreTarget::Taken => fs::write(root.path().join(name), b"new")?,
        RestoreTarget::SameFile => fs::hard_link(container.join(name), root.path().join(name))?,
        _ => {}
    }
    let _scope = FsQuirks::install(root.path(), restore_quirks(target, root.path().join(name)));
    let (events, report) = recover(&container);
    let (restored_as, untouched) = match target {
        RestoreTarget::Taken => (Some(numbered), Some(&b"new"[..])),
        RestoreTarget::TakenMeanwhile => (Some(numbered), Some(&b"racer"[..])),
        RestoreTarget::FolderTaken => (Some(numbered), None),
        RestoreTarget::ReadOnlyNtfs3 | RestoreTarget::EmptyReadOnlyNtfs3 => (None, None),
        RestoreTarget::Free | RestoreTarget::LostReply | RestoreTarget::SameFile => {
            (Some(name), None)
        }
    };
    let Some(restored_as) = restored_as else {
        return assert_read_only_restore(target, &container, name, &events, &report);
    };
    let restored = root.path().join(restored_as);
    assert!(
        matches!(
            events.last(),
            Some(OperationEvent::Restored { locations, restored: placed, .. })
                if locations == &[Location::local(&container)]
                    && placed == &[Location::local(&restored)]
        ),
        "{row}: {events:?}"
    );
    let content = if target == RestoreTarget::FolderTaken {
        restored.join("song.flac")
    } else {
        restored.clone()
    };
    assert_eq!(fs::read(&content)?, b"old", "{row}");
    if let Some(untouched) = untouched {
        assert_eq!(fs::read(root.path().join(name))?, untouched, "{row}");
    }
    let mut expected = vec![name.to_owned()];
    if restored_as != name {
        expected.push(restored_as.to_owned());
        assert_eq!(
            report.renamed,
            [RenamedItem {
                requested: Location::local(root.path().join(name)),
                saved_as: Location::local(&restored),
                cause: RenameCause::Taken,
            }],
            "{row}"
        );
    } else {
        assert!(report.is_empty(), "{row}: {report:?}");
    }
    expected.sort();
    assert_eq!(names(root.path())?, expected, "{row}");
    if target == RestoreTarget::SameFile {
        assert_eq!(fs::metadata(&restored)?.nlink(), 1, "{row}");
    }
    Ok(())
}

#[test]
fn restoring_originals_never_replaces_an_item() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    for target in [
        RestoreTarget::Free,
        RestoreTarget::Taken,
        RestoreTarget::TakenMeanwhile,
        RestoreTarget::LostReply,
        RestoreTarget::SameFile,
        RestoreTarget::FolderTaken,
        RestoreTarget::ReadOnlyNtfs3,
        RestoreTarget::EmptyReadOnlyNtfs3,
    ] {
        assert_restore_target(target)?;
    }
    Ok(())
}

#[test]
fn restoring_a_merge_folder_puts_each_original_in_its_folder() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let container = root.path().join(HiddenName::Merge.fresh());
    for (path, content) in [
        ("a.txt", "old a"),
        ("sub/b.txt", "old b"),
        ("sub/deeper/c.txt", "old c"),
        ("gone/d.txt", "old d"),
    ] {
        let original = container.join(path);
        fs::create_dir_all(original.parent().ok_or("a parent")?)?;
        fs::write(original, content)?;
    }
    fs::write(root.path().join("a.txt"), b"merged a")?;
    fs::create_dir_all(root.path().join("sub/deeper"))?;
    let _scope = FsQuirks::install(root.path(), Quirks::ext4());

    let (events, report) = recover(&container);

    let Some(OperationEvent::Restored {
        locations,
        restored: placed,
        ..
    }) = events.last()
    else {
        return Err(format!("the restore completes: {events:?}").into());
    };
    assert_eq!(locations, &[Location::local(&container)]);
    let mut placed: Vec<_> = placed.iter().filter_map(Location::native_path).collect();
    placed.sort();
    let expected = ["a (1).txt", "gone/d.txt", "sub/b.txt", "sub/deeper/c.txt"]
        .map(|path| root.path().join(path));
    assert_eq!(placed, expected);
    for (path, content) in [
        ("a.txt", "merged a"),
        ("a (1).txt", "old a"),
        ("sub/b.txt", "old b"),
        ("sub/deeper/c.txt", "old c"),
        ("gone/d.txt", "old d"),
    ] {
        assert_eq!(
            fs::read_to_string(root.path().join(path))?,
            content,
            "{path}"
        );
    }
    assert_eq!(
        report.renamed,
        [RenamedItem {
            requested: Location::local(root.path().join("a.txt")),
            saved_as: Location::local(root.path().join("a (1).txt")),
            cause: RenameCause::Taken,
        }]
    );
    assert_eq!(names(root.path())?, ["a (1).txt", "a.txt", "gone", "sub"]);
    Ok(())
}

fn moves_touching(scope: &FsQuirks, names: &[String]) -> Vec<super::fs_quirks::Call> {
    let named = |name: &OsString| names.iter().any(|left| OsStr::new(left) == name);
    scope
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, Op::Rename | Op::Unlink | Op::Link))
        .filter(|call| call.names.iter().any(named))
        .collect()
}

#[test]
fn a_container_holding_only_another_program_s_leftover_is_never_restored()
-> Result<(), Box<dyn Error>> {
    use HiddenName::{Merge, Originals};
    let _serial = serial()?;
    let program = || Holder::Program("Text Editor".to_owned());
    let rows: [(&str, Preset, HiddenName, &str); 5] = [
        ("nfs3", Quirks::nfs3, Originals, "song.flac"),
        ("sshfs", Quirks::sshfs, Originals, "song.flac"),
        ("nfs3", Quirks::nfs3, Originals, "album/song.flac"),
        ("cifs-posix", Quirks::cifs_posix, Originals, "song.flac"),
        ("sshfs", Quirks::sshfs, Merge, "sub/song.flac"),
    ];
    for (mount, preset, kind, held) in rows {
        let row = format!("{mount}, {kind:?}, {held}");
        let holder = (mount == "cifs-posix").then(program);
        let _clock = ClockGuard::set(SystemTime::now());
        let root = tempfile::tempdir()?;
        let container = root.path().join(kind.fresh());
        let original = container.join(held);
        let folder = original.parent().ok_or("a parent")?;
        fs::create_dir_all(folder)?;
        fs::write(&original, b"old")?;
        let scope = FsQuirks::install(
            root.path(),
            Quirks {
                holder: holder.clone(),
                ..preset()
            },
        );
        let _hold = super::fs_quirks::hold(&original);
        let dir = open_local_parent_directory(folder)?;
        fs().unlink(
            Entry::new(&dir, OsStr::new("song.flac")),
            rustix::fs::AtFlags::empty(),
        )
        .map_err(|error| format!("{row}: {error}"))?;
        let inside = names(&container)?;
        let leftover = names(folder)?;
        scope.clear_calls();

        let (events, report) = recover(&container);

        assert!(
            matches!(
                events.last(),
                Some(OperationEvent::Restored { locations, restored, .. })
                    if locations.is_empty() && restored.is_empty()
            ),
            "{row}: {events:?}"
        );
        assert_eq!(
            report.kept,
            [KeptItem {
                location: Location::local(folder),
                cause: KeptCause::StillOpen(holder),
            }],
            "{row}"
        );
        assert_eq!(names(&container)?, inside, "{row}");
        let file_name = container.file_name().ok_or("a name")?.to_string_lossy();
        assert_eq!(names(root.path())?, [file_name.as_ref()], "{row}");
        let touched = moves_touching(&scope, &leftover);
        assert!(touched.is_empty(), "{row}: {touched:?}");
    }
    Ok(())
}

#[test]
fn recover_probe_sweep_and_leftover_review() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let r = tempfile::tempdir()?;
    let cont = r.path().join(HiddenName::Merge.fresh());
    fs::create_dir(&cont)?;
    fs::write(cont.join("s.flac"), b"old")?;
    fs::write(r.path().join("s.flac"), b"merged")?;
    let _s = FsQuirks::install(r.path(), Quirks::ext4());
    let (ev, rep) = recover(&cont);
    let rp = r.path().join("s (1).flac");
    assert!(
        matches!(ev.last(), Some(OperationEvent::Restored { restored, .. }) if restored == &[Location::local(&rp)])
    );
    assert_eq!(fs::read(&rp)?, b"old");
    assert_eq!(fs::read(r.path().join("s.flac"))?, b"merged");
    assert_eq!(rep.renamed[0].cause, RenameCause::Taken);

    let r = tempfile::tempdir()?;
    let hour = Duration::from_secs(3600);
    let probes = [
        (HiddenName::Probe.fresh(), &b""[..], 2 * hour, false, true),
        (HiddenName::Probe.fresh(), b"", Duration::ZERO, false, false),
        (HiddenName::Probe.fresh(), b"data", 2 * hour, false, false),
        (HiddenName::Probe.fresh(), b"", 2 * hour, true, false),
    ];
    let mut q = Quirks::ext4();
    for (n, data, age, rofs, _) in &probes {
        let p = r.path().join(n);
        fs::write(&p, data)?;
        fs::File::open(&p)?.set_modified(SystemTime::now() - *age)?;
        if *rofs {
            q.fail.push((
                Op::Unlink,
                Box::leak(n.to_string_lossy().into_owned().into_boxed_str()),
                0,
                Errno::ROFS,
            ));
        }
    }
    let sc = FsQuirks::install(r.path(), q);
    let listed: Vec<_> = probes.iter().map(|(n, ..)| n.clone()).collect();
    sweep_probes(fs(), r.path(), &listed, &Progress::unlaned());
    for (n, _, _, _, goes) in &probes {
        assert_eq!(r.path().join(n).exists(), !goes);
    }
    sc.clear_calls();
    sweep_probes(fs(), r.path(), &listed, &Progress::unlaned());
    assert!(sc.calls().is_empty());

    let _clk = ClockGuard::set(SystemTime::now());
    let r = tempfile::tempdir()?;
    let [unr, orig, held, stage, gone] = [
        HiddenName::Originals,
        HiddenName::Originals,
        HiddenName::Originals,
        HiddenName::Copy,
        HiddenName::Replaced,
    ]
    .map(|k| r.path().join(k.fresh()));
    for d in [&unr, &orig, &held] {
        fs::create_dir(d)?;
        fs::write(d.join("s"), b"o")?;
    }
    fs::write(&stage, b"p")?;
    let holder = Some(Holder::Program("Text Editor".into()));
    let sc = FsQuirks::install(
        r.path(),
        Quirks {
            holder: holder.clone(),
            fail: vec![(Op::Names, ".", 0, Errno::IO)],
            ..Quirks::nfs3()
        },
    );
    let _h = super::fs_quirks::hold(&held.join("s"));
    let fd = open_local_parent_directory(&held)?;
    fs().unlink(
        Entry::new(&fd, OsStr::new("s")),
        rustix::fs::AtFlags::empty(),
    )?;
    sc.clear_calls();
    let listed: Vec<_> = [&unr, &orig, &held, &stage, &gone]
        .iter()
        .map(|p| p.file_name().expect("ok").to_os_string())
        .collect();
    let rev = review(fs(), r.path(), &listed, &Progress::unlaned());
    assert!(matches!(&rev[0].inside, LeftoverInside::Unreadable(_)));
    assert!(
        matches!(&rev[1].inside, LeftoverInside::Items { names, more: 0 } if names == &[OsString::from("s")])
    );
    assert!(matches!(&rev[2].inside, LeftoverInside::StillOpen(m) if m.contains("Text Editor")));
    assert!(
        matches!(&rev[3].inside, LeftoverInside::Item)
            && matches!(&rev[4].inside, LeftoverInside::Gone)
            && rev[4].modified.is_none()
    );
    assert!(
        sc.calls()
            .iter()
            .all(|c| !matches!(c.op, Op::Rename | Op::Unlink | Op::Link | Op::Mkdir))
    );
    let (ev, rep) = recover(&held);
    assert!(
        matches!(ev.last(), Some(OperationEvent::Restored { restored, .. }) if restored.is_empty())
    );
    assert_eq!(
        rep.kept,
        [KeptItem {
            location: Location::local(&held),
            cause: KeptCause::StillOpen(holder)
        }]
    );
    Ok(())
}
