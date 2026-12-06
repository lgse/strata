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

/// Delegates every real-FS `PlacementFs`/`AsideFs` operation to `OpsFs(fs())`,
/// with an optional `stat` hook to simulate mount-specific server metadata quirks
/// (synthetic inode collisions on `Renewed` mounts or stale un-synced caches)
/// while all real mutations happen on disk inside `tempfile::tempdir()`.
struct StatHookFs<'a, S> {
    inner: super::super::placement::OpsFs<'a>,
    stat_hook: S,
}

impl<'a, S> super::super::placement::PlacementFs for StatHookFs<'a, S>
where
    S: Fn(
        super::super::placement::PlaceEntry<'_, std::os::fd::BorrowedFd<'_>>,
        bool,
        &super::super::placement::OpsFs<'a>,
    ) -> Result<super::super::fs_ops::EntryStat, Errno>,
{
    type Dir<'d> = std::os::fd::BorrowedFd<'d>;
    type OwnedDir = OwnedFd;
    type CreatedFile = OwnedFd;
    type Pin = OwnedFd;
    type MountId = crate::adapters::volume::MountKey;

    fn borrow_dir(owned: &OwnedFd) -> std::os::fd::BorrowedFd<'_> {
        owned.as_fd()
    }
    fn rename(
        &self,
        from: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
        to: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
        flags: rustix::fs::RenameFlags,
    ) -> Result<(), Errno> {
        self.inner.rename(from, to, flags)
    }
    fn link(
        &self,
        from: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
        to: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
    ) -> Result<(), Errno> {
        self.inner.link(from, to)
    }
    fn unlink(
        &self,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
        flags: rustix::fs::AtFlags,
    ) -> Result<(), Errno> {
        self.inner.unlink(at, flags)
    }
    fn mkdir(
        &self,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
        mode: rustix::fs::Mode,
    ) -> Result<(), Errno> {
        self.inner.mkdir(at, mode)
    }
    fn symlink(
        &self,
        target: &OsStr,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
    ) -> Result<(), Errno> {
        self.inner.symlink(target, at)
    }
    fn readlink(
        &self,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
    ) -> Result<OsString, Errno> {
        self.inner.readlink(at)
    }
    fn stat(
        &self,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
        force_sync: bool,
    ) -> Result<super::super::fs_ops::EntryStat, Errno> {
        (self.stat_hook)(at, force_sync, &self.inner)
    }
    fn stat_dir(&self, dir: Self::Dir<'_>) -> Result<super::super::fs_ops::EntryStat, Errno> {
        self.inner.stat_dir(dir)
    }
    fn stat_file(&self, file: &OwnedFd) -> Result<super::super::fs_ops::EntryStat, Errno> {
        self.inner.stat_file(file)
    }
    fn pin_entry(
        &self,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
    ) -> Result<OwnedFd, Errno> {
        self.inner.pin_entry(at)
    }
    fn stat_pin(&self, pin: &OwnedFd) -> Result<super::super::fs_ops::EntryStat, Errno> {
        self.inner.stat_pin(pin)
    }
    fn open_parent(&self, dir: Self::Dir<'_>) -> Result<OwnedFd, Errno> {
        self.inner.open_parent(dir)
    }
    fn create_exclusive(
        &self,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
        mode: rustix::fs::Mode,
    ) -> Result<OwnedFd, Errno> {
        self.inner.create_exclusive(at, mode)
    }
    fn dir_is_empty(
        &self,
        dir: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
    ) -> Result<bool, Errno> {
        self.inner.dir_is_empty(dir)
    }
    fn dir_contains_name(&self, dir: Self::Dir<'_>, name: &OsStr) -> Result<bool, Errno> {
        self.inner.dir_contains_name(dir, name)
    }
    fn mount_id(&self, dir: Self::Dir<'_>) -> Self::MountId {
        self.inner.mount_id(dir)
    }
    fn mount_capabilities(&self, key: Self::MountId) -> crate::adapters::volume::MountCapabilities {
        self.inner.mount_capabilities(key)
    }
    fn known_mount(
        &self,
        dir: Self::Dir<'_>,
        key: Self::MountId,
    ) -> crate::adapters::volume::MountCapabilities {
        self.inner.known_mount(dir, key)
    }
    fn identity_at(&self, dir: Self::Dir<'_>) -> crate::services::IdentityTraits {
        self.inner.identity_at(dir)
    }
    fn learn_mount_capability(
        &self,
        key: Self::MountId,
        learn: &mut dyn FnMut(&mut crate::adapters::volume::MountCapabilities),
    ) {
        self.inner.learn_mount_capability(key, learn);
    }
}

impl<'a, S> super::super::placement::AsideFs for StatHookFs<'a, S>
where
    S: Fn(
        super::super::placement::PlaceEntry<'_, std::os::fd::BorrowedFd<'_>>,
        bool,
        &super::super::placement::OpsFs<'a>,
    ) -> Result<super::super::fs_ops::EntryStat, Errno>,
{
    fn open_beneath(
        &self,
        dir: Self::Dir<'_>,
        name: &OsStr,
    ) -> Result<OwnedFd, super::super::placement::PlaceError> {
        self.inner.open_beneath(dir, name)
    }
    fn open_dir(
        &self,
        at: super::super::placement::PlaceEntry<'_, Self::Dir<'_>>,
    ) -> Result<OwnedFd, Errno> {
        self.inner.open_dir(at)
    }
    fn chmod_dir(&self, dir: Self::Dir<'_>, mode: u32) -> Result<(), Errno> {
        self.inner.chmod_dir(dir, mode)
    }
    fn remove_originals_dir(
        &self,
        dir: Self::Dir<'_>,
        name: &OsStr,
        held: Self::Dir<'_>,
    ) -> Result<(), super::super::leftovers::Refused> {
        self.inner.remove_originals_dir(dir, name, held)
    }
    fn exchange_fs_allowed(&self, dir: Self::Dir<'_>) -> bool {
        self.inner.exchange_fs_allowed(dir)
    }
    fn visit_dir_names(
        &self,
        dir: Self::Dir<'_>,
        visit: &mut dyn FnMut(&OsStr) -> std::ops::ControlFlow<()>,
    ) -> Result<(), Errno> {
        self.inner.visit_dir_names(dir, visit)
    }
}

#[test]
fn deferred_close_wait_checks_cancel_before_sleep_and_handles_backwards_clock()
-> Result<(), Box<dyn Error>> {
    use super::super::deferred_close::{Pause, Wait, WaitCancelled, retry_folder_rename};
    use super::super::leftovers::Deadline;

    let _serial = serial()?;
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let _clock = ClockGuard::set(t0);

    // Already cancelled with remaining budget must return Cancelled without sleeping.
    let mut wait = Wait::since(t0, Duration::from_secs(1));
    assert_eq!(wait.pause(&|| true), Pause::Cancelled);
    assert_eq!(
        super::super::copy_engine::clock_for_test(),
        t0,
        "already-cancelled Wait::pause must not sleep"
    );

    // Already cancelled with zero budget must still return Cancelled, not Spent.
    let mut zero_wait = Wait::since(t0, Duration::ZERO);
    assert_eq!(zero_wait.pause(&|| true), Pause::Cancelled);

    // retry_folder_rename on a real directory must not sleep when already cancelled.
    let root = tempfile::tempdir()?;
    let dir = root.path().join("folder");
    fs::create_dir(&dir)?;
    let _scope = FsQuirks::install(root.path(), Quirks::cifs());
    let parent = open_local_parent_directory(root.path())?;
    let mut attempts = 0usize;
    let res = retry_folder_rename(
        fs(),
        Entry::new(&parent, OsStr::new("folder")),
        &Deadline::default(),
        &|| true,
        |err: &Errno| *err == Errno::ACCESS,
        || {
            attempts += 1;
            Err::<(), Errno>(Errno::ACCESS)
        },
    );
    assert_eq!(res, Err(WaitCancelled));
    assert_eq!(attempts, 1);
    assert_eq!(
        super::super::copy_engine::clock_for_test(),
        t0,
        "already-cancelled retry_folder_rename must not sleep"
    );

    // Backwards wall-clock jump (NTP step) must not abort Wait::pause prematurely.
    let mut bw_wait = Wait::since(t0, Duration::from_millis(100));
    let jumped = t0 - Duration::from_secs(5);
    super::super::copy_engine::set_clock_for_test(Some(jumped));
    let mut retries = 0usize;
    while bw_wait.pause(&|| false) == Pause::Retry {
        retries += 1;
        assert!(retries < 16, "backwards-clock wait must still terminate");
    }
    assert!(
        retries >= 3,
        "backwards-clock Wait::pause aborted prematurely after {retries} retries"
    );
    assert_eq!(
        super::super::copy_engine::clock_for_test()
            .duration_since(jumped)
            .expect("advanced"),
        Duration::from_millis(100),
        "backwards-clock Wait::pause must sleep the full budget"
    );
    Ok(())
}

#[test]
fn remove_folder_honors_stop_on_immediate_unlisted_retry() -> Result<(), Box<dyn Error>> {
    use super::super::leftovers::{Deadline, Refused, remove_folder};
    use std::sync::atomic::Ordering;

    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let folder = root.path().join("dir");
    fs::create_dir(&folder)?;
    let stopped = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stopped);
    let _scope = FsQuirks::install(
        root.path(),
        Quirks {
            fail: vec![(Op::Unlink, "dir", 0, Errno::NOTEMPTY)],
            before: vec![(
                Op::Names,
                "dir",
                0,
                Box::new(move || stop_flag.store(true, Ordering::SeqCst)),
            )],
            ..Quirks::cifs_posix()
        },
    );
    let parent = open_local_parent_directory(root.path())?;
    let result = remove_folder(
        fs(),
        Entry::new(&parent, OsStr::new("dir")),
        &Deadline::default(),
        &|| stopped.load(Ordering::SeqCst),
        &|| true,
    );
    assert!(
        matches!(result, Err(Refused::Stopped(_))),
        "expected Stopped on immediate at_once retry, got {result:?}"
    );
    assert!(
        folder.exists(),
        "cancelled remove_folder must not delete the directory on at_once retry"
    );
    Ok(())
}

#[test]
fn recovery_same_inode_guards_renewed_inodes() -> Result<(), Box<dyn Error>> {
    use super::super::leftovers::{PutOutcome, PutSource, put_item_with};
    use super::super::placement::{OpsFs, PlaceEntry, PlacementFs};

    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let container = root.path().join(HiddenName::Originals.fresh());
    fs::create_dir(&container)?;
    let (orig, dest) = (container.join("song.flac"), root.path().join("song.flac"));
    fs::write(&orig, b"old")?;
    fs::write(&dest, b"new")?;
    fs::hard_link(&orig, root.path().join("other1"))?;
    fs::hard_link(&dest, root.path().join("other2"))?;
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::File::open(&orig)?.set_modified(stamp)?;
    fs::File::open(&dest)?.set_modified(stamp)?;

    let _scope = FsQuirks::install(
        root.path(),
        Quirks {
            ctime_is_mtime: true,
            ..Quirks::ntfs_3g()
        },
    );
    let root_fd = open_local_parent_directory(root.path())?;
    let orig_fd = open_local_parent_directory(&container)?;
    let song = OsStr::new("song.flac");
    let src_stat = OpsFs(fs()).stat(PlaceEntry::new(orig_fd.as_fd(), song), false)?;
    let root_raw = root_fd.as_fd();
    // The occupied name reports the leftover's number, as two files can where numbers
    // are made up.
    let hook_fs = StatHookFs {
        inner: OpsFs(fs()),
        stat_hook: move |at: PlaceEntry<'_, std::os::fd::BorrowedFd<'_>>,
                         force_sync: bool,
                         inner: &OpsFs<'_>| {
            let mut stat = inner.stat(at, force_sync)?;
            if std::os::fd::AsRawFd::as_raw_fd(&at.dir)
                == std::os::fd::AsRawFd::as_raw_fd(&root_raw)
                && at.name == song
            {
                stat.identity.inode = src_stat.identity.inode;
            }
            Ok(stat)
        },
    };
    let outcome = put_item_with(
        &hook_fs,
        PutSource {
            entry: PlaceEntry::new(orig_fd.as_fd(), song),
            stat: &src_stat,
        },
        PlaceEntry::new(root_fd.as_fd(), song),
        [OsStr::new("song (1).flac")],
    );
    assert_eq!(
        outcome,
        PutOutcome::Renamed(OsStr::new("song (1).flac")),
        "distinct file on Renewed mount must be numbered, not unlinked as same_inode"
    );
    assert_eq!(fs::read(root.path().join("song (1).flac"))?, b"old");
    assert_eq!(fs::read(&dest)?, b"new");
    Ok(())
}

#[test]
fn recovery_same_inode_revalidates_stale_cache() -> Result<(), Box<dyn Error>> {
    use super::super::leftovers::{PutOutcome, PutSource, put_item_with};
    use super::super::placement::{OpsFs, PlaceEntry, PlacementFs};

    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let container = root.path().join(HiddenName::Originals.fresh());
    fs::create_dir(&container)?;
    let (orig, dest) = (container.join("song.flac"), root.path().join("song.flac"));
    fs::write(&orig, b"old")?;
    fs::hard_link(&orig, &dest)?;
    let _scope = FsQuirks::install(root.path(), Quirks::nfs3());
    let root_fd = open_local_parent_directory(root.path())?;
    let orig_fd = open_local_parent_directory(&container)?;
    let song = OsStr::new("song.flac");
    let cached_dest = OpsFs(fs()).stat(PlaceEntry::new(root_fd.as_fd(), song), true)?;
    let src_stat = OpsFs(fs()).stat(PlaceEntry::new(orig_fd.as_fd(), song), true)?;
    let unlinked_dest = Cell::new(false);
    let dest_path = dest.clone();
    let root_raw = root_fd.as_fd();
    let hook_fs = StatHookFs {
        inner: OpsFs(fs()),
        stat_hook: move |at: PlaceEntry<'_, std::os::fd::BorrowedFd<'_>>,
                         force_sync: bool,
                         inner: &OpsFs<'_>| {
            if std::os::fd::AsRawFd::as_raw_fd(&at.dir)
                == std::os::fd::AsRawFd::as_raw_fd(&root_raw)
                && at.name == song
            {
                if !unlinked_dest.replace(true) {
                    let _ = fs::remove_file(&dest_path);
                }
                if !force_sync {
                    return Ok(cached_dest);
                }
            }
            inner.stat(at, force_sync)
        },
    };
    let outcome = put_item_with(
        &hook_fs,
        PutSource {
            entry: PlaceEntry::new(orig_fd.as_fd(), song),
            stat: &src_stat,
        },
        PlaceEntry::new(root_fd.as_fd(), song),
        [OsStr::new("song (1).flac")],
    );
    assert_eq!(
        outcome,
        PutOutcome::Renamed(OsStr::new("song (1).flac")),
        "stale cache must not cause same_inode to unlink the last remaining copy"
    );
    assert_eq!(fs::read(root.path().join("song (1).flac"))?, b"old");
    Ok(())
}

fn pump_cancel_on_gate(
    gate: &(std::sync::Mutex<(bool, bool)>, std::sync::Condvar),
    events: &Rc<RefCell<Vec<OperationEvent>>>,
    mut handle: Option<crate::services::LoadHandle>,
) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let mut state = gate.0.lock().expect("lock");
        if state.0 && !state.1 {
            drop(handle.take());
            state.1 = true;
            gate.1.notify_all();
        }
        drop(state);
        ctx.iteration(false);
        let done = events.borrow().iter().any(|e| {
            matches!(
                e,
                OperationEvent::Restored { .. }
                    | OperationEvent::RestoreCompletedWithErrors { .. }
                    | OperationEvent::Cancelled { .. }
                    | OperationEvent::Failed { .. }
            )
        });
        if done {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn recovery_cancelled_before_container_removal_reports_cancelled() -> Result<(), Box<dyn Error>> {
    use std::sync::{Condvar, Mutex};

    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let container = root.path().join(HiddenName::Originals.fresh());
    fs::create_dir(&container)?;
    fs::write(container.join("song.flac"), b"old")?;

    let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let worker_gate = Arc::clone(&gate);
    let _scope = FsQuirks::install(
        root.path(),
        Quirks {
            after: vec![(
                Op::Rename,
                "song.flac",
                0,
                Box::new(move || {
                    let mut state = worker_gate.0.lock().expect("lock");
                    state.0 = true;
                    worker_gate.1.notify_all();
                    while !state.1 {
                        state = worker_gate.1.wait(state).expect("wait");
                    }
                }),
            )],
            ..Quirks::ext4()
        },
    );

    let events = Rc::new(RefCell::new(Vec::new()));
    let em = events.clone();
    let handle = LocalOperationProvider.recover(
        RecoverRequest {
            id: OperationRequestId(1591),
            container: Location::local(&container),
        },
        Rc::new(move |e| em.borrow_mut().push(e)),
    );
    pump_cancel_on_gate(&gate, &events, Some(handle));

    let ev = events.take();
    assert!(
        matches!(
            ev.last(),
            Some(OperationEvent::Cancelled { result, .. })
                if result.completed == [Location::local(root.path().join("song.flac"))]
                    && result.not_attempted == [Location::local(&container)]
        ),
        "expected Cancelled event when stopped before removing container, got: {ev:?}"
    );
    assert!(container.exists());
    assert_eq!(fs::read(root.path().join("song.flac"))?, b"old");
    Ok(())
}

#[test]
fn sweep_probes_rechecks_young_probes_after_aging() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = Duration::from_secs(3600);
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let _clock = ClockGuard::set(t0);

    let root = tempfile::tempdir()?;
    let name = HiddenName::Probe.fresh();
    let probe = root.path().join(&name);
    fs::write(&probe, b"")?;
    fs::File::open(&probe)?.set_modified(t0)?;
    let scope = FsQuirks::install(root.path(), Quirks::ext4());
    let listed = std::slice::from_ref(&name);

    sweep_probes(fs(), root.path(), listed, &Progress::unlaned());
    assert!(probe.exists(), "young probe must not be deleted");

    scope.clear_calls();
    super::super::copy_engine::set_clock_for_test(Some(t0 + Duration::from_secs(1800)));
    sweep_probes(fs(), root.path(), listed, &Progress::unlaned());
    assert!(
        scope.calls().is_empty(),
        "still-young probe should not re-stat"
    );
    assert!(probe.exists());

    super::super::copy_engine::set_clock_for_test(Some(t0 + 2 * hour));
    sweep_probes(fs(), root.path(), listed, &Progress::unlaned());
    assert!(
        !probe.exists(),
        "probe aged past 1h was permanently suppressed in SWEPT"
    );
    Ok(())
}

#[test]
fn sweep_probes_revalidates_before_unlink() -> Result<(), Box<dyn Error>> {
    use super::super::leftovers::{ProbeSlot, sweep_probe_with};
    use super::super::placement::{OpsFs, PlaceEntry, PlacementFs};

    let _serial = serial()?;
    let hour = Duration::from_secs(3600);
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let _clock = ClockGuard::set(t0);

    let root = tempfile::tempdir()?;
    let name = HiddenName::Probe.fresh();
    let probe = root.path().join(&name);
    fs::write(&probe, b"")?;
    fs::File::open(&probe)?.set_modified(t0 - 2 * hour)?;
    let _scope = FsQuirks::install(root.path(), Quirks::nfs3());
    let root_fd = open_local_parent_directory(root.path())?;
    let stale_cached = OpsFs(fs()).stat(PlaceEntry::new(root_fd.as_fd(), &name), true)?;
    fs::write(&probe, b"important")?;

    let hook_fs = StatHookFs {
        inner: OpsFs(fs()),
        stat_hook: move |at: PlaceEntry<'_, std::os::fd::BorrowedFd<'_>>,
                         force_sync: bool,
                         inner: &OpsFs<'_>| {
            if !force_sync {
                return Ok(stale_cached);
            }
            inner.stat(at, force_sync)
        },
    };
    let mut slot = ProbeSlot::default();
    sweep_probe_with(
        &hook_fs,
        PlaceEntry::new(root_fd.as_fd(), &name),
        t0,
        &mut slot,
        |_| {},
    );
    assert!(
        probe.exists(),
        "sweep_probes unlinked non-empty file via stale stat"
    );
    assert_eq!(fs::read(&probe)?, b"important");
    Ok(())
}

#[test]
fn sweep_probes_restores_slot_after_transient_open_failure() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let hour = Duration::from_secs(3600);
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let _clock = ClockGuard::set(t0);

    let root = tempfile::tempdir()?;
    let sub = root.path().join("sub");
    let away = root.path().join("away");
    fs::create_dir(&sub)?;
    let fresh_name = HiddenName::Probe.fresh();
    let aged_name = HiddenName::Probe.fresh();
    let fresh_probe = sub.join(&fresh_name);
    let aged_probe = sub.join(&aged_name);
    fs::write(&fresh_probe, b"")?;
    fs::File::open(&fresh_probe)?.set_modified(t0 - 2 * hour)?;
    fs::write(&aged_probe, b"")?;
    fs::File::open(&aged_probe)?.set_modified(t0)?;

    let _scope = FsQuirks::install(root.path(), Quirks::ext4());
    // Sweep `aged_name` while young so its slot transitions to `YoungUntil(t0 + 1h)`.
    sweep_probes(
        fs(),
        &sub,
        std::slice::from_ref(&aged_name),
        &Progress::unlaned(),
    );
    assert!(aged_probe.exists());

    // Advance past 1h and make `open_local_parent_directory(&sub)` fail transiently.
    super::super::copy_engine::set_clock_for_test(Some(t0 + 2 * hour));
    fs::rename(&sub, &away)?;
    let both = [fresh_name, aged_name];
    sweep_probes(fs(), &sub, &both, &Progress::unlaned());
    fs::rename(&away, &sub)?;
    assert!(fresh_probe.exists() && aged_probe.exists());

    // Subsequent sweep must not leave either entry wedged in InFlight.
    sweep_probes(fs(), &sub, &both, &Progress::unlaned());
    assert!(
        !fresh_probe.exists(),
        "fresh probe wedged in InFlight after open failure"
    );
    assert!(
        !aged_probe.exists(),
        "aged probe wedged in InFlight after open failure"
    );
    Ok(())
}
