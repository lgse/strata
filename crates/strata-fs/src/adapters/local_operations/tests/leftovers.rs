// SPDX-License-Identifier: MIT

use rustix::io::Errno;

use super::super::fs_ops::{Entry, fs};
use super::super::leftovers::{review, sweep_probes};
use super::fs_quirks::{Op, Support, Trash};
use super::*;
use crate::{
    adapters::mount_lanes::Progress,
    model::hidden_names::{Leftover, classify},
    services::{
        Holder, KeptCause, KeptItem, LeftoverInside, RecoverRequest, RenameCause, TransferReport,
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
    // Unplug mid-copy leaves incomplete stage; replug allows retry.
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

    // Unplug after setting aside or after exchange keeps original in .strata-originals-*.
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

#[test]
fn recover_probe_sweep_and_leftover_review() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Recover handles free, taken (Merge container), lost-reply, hard-linked same-file, and read-only NTFS.
    for case in ["free", "merge-taken", "lost", "same", "ro"] {
        let r = tempfile::tempdir()?;
        let cont = r.path().join(if case == "merge-taken" {
            HiddenName::Merge.fresh()
        } else {
            HiddenName::Originals.fresh()
        });
        fs::create_dir(&cont)?;
        fs::write(cont.join("s.flac"), b"old")?;
        if case == "merge-taken" {
            fs::write(r.path().join("s.flac"), b"merged")?;
        }
        if case == "same" {
            fs::hard_link(cont.join("s.flac"), r.path().join("s.flac"))?;
        }
        let mut q = if case == "ro" {
            Quirks::ntfs3()
        } else {
            Quirks::ext4()
        };
        if case == "lost" {
            q.lost_reply.push((Op::Rename, "s.flac", Errno::IO));
        }
        if case == "ro" {
            q.fail.push((Op::Rename, "s.flac", 0, Errno::ROFS));
            q.fail
                .push((Op::Unlink, ".strata-originals-*", 0, Errno::ROFS));
        }
        let _s = FsQuirks::install(r.path(), q);
        let (ev, rep) = recover(&cont);
        if case == "ro" {
            assert!(
                matches!(ev.last(), Some(OperationEvent::RestoreCompletedWithErrors { message, .. }) if message.contains("read-only"))
            );
            continue;
        }
        let rp = r.path().join(if case == "merge-taken" {
            "s (1).flac"
        } else {
            "s.flac"
        });
        assert!(
            matches!(ev.last(), Some(OperationEvent::Restored { restored, .. }) if restored == &[Location::local(&rp)])
        );
        assert!(fs::read(&rp)? == b"old");
        if case == "merge-taken" {
            assert!(rep.renamed[0].cause == RenameCause::Taken);
        } else {
            assert!(rep.renamed.is_empty());
        }
        if case == "same" {
            assert_eq!(
                std::os::unix::fs::MetadataExt::nlink(&fs::metadata(&rp)?),
                1
            );
        }
    }

    // Probe sweep deletes only old empty writable probes and remembers processed names.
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

    // Review categorizes leftovers read-only, and recover leaves StillOpen containers untouched.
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
