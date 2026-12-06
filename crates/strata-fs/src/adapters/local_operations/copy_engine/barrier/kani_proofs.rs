// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `copy_engine::barrier` using Kani/CBMC.

use rustix::io::Errno;

use super::{BarrierSync, OpenBarrierFs, OpenFdError, Plan, open_barrier_fd_with};
use crate::adapters::{
    local_operations::copy_engine::stage,
    volume::{Family, FuseFormat, MountKey},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReachOp {
    SyncDir,
    SyncFs,
}

fn any_family() -> Family {
    match kani::any::<u8>() {
        0 => Family::Ext,
        1 => Family::Xfs,
        2 => Family::Btrfs,
        3 => Family::F2fs,
        4 => Family::Tmpfs,
        5 => Family::Bcachefs,
        6 => Family::Zfs,
        7 => Family::Overlay,
        8 => Family::Fat,
        9 => Family::Ntfs3,
        10 => Family::Nfs,
        11 => Family::Nfs4,
        12 => Family::Smb,
        13 => Family::Fuse,
        14 => Family::Other,
        _ => {
            kani::assume(false);
            unreachable!()
        }
    }
}

fn any_fuse_format() -> Option<FuseFormat> {
    match kani::any::<u8>() {
        0 => None,
        1 => Some(FuseFormat::Ntfs),
        2 => Some(FuseFormat::Exfat),
        _ => {
            kani::assume(false);
            unreachable!()
        }
    }
}

fn any_kernel() -> (u32, u32, u32) {
    let major: u32 = kani::any();
    let minor: u32 = kani::any();
    let patch: u32 = kani::any();
    kani::assume(major <= 7);
    kani::assume(minor <= 15);
    kani::assume(patch <= 5);
    (major, minor, patch)
}

struct TraceSync {
    ops: [Option<ReachOp>; 4],
    len: usize,
    fail_at: Option<u8>,
}

impl BarrierSync for TraceSync {
    type Error = Errno;

    fn sync_dir(&mut self) -> Result<(), Errno> {
        let step = self.len as u8;
        self.ops[self.len] = Some(ReachOp::SyncDir);
        self.len += 1;
        if self.fail_at == Some(step) {
            Err(Errno::IO)
        } else {
            Ok(())
        }
    }

    fn sync_fs(&mut self) -> Result<(), Errno> {
        let step = self.len as u8;
        self.ops[self.len] = Some(ReachOp::SyncFs);
        self.len += 1;
        if self.fail_at == Some(step) {
            Err(Errno::IO)
        } else {
            Ok(())
        }
    }
}

fn assert_plan_flags(
    plan: Plan,
    family: Family,
    fuse_format: Option<FuseFormat>,
    kernel: (u32, u32, u32),
) {
    let expected_each_file = kernel < (5, 8, 0)
        || matches!(family, Family::Smb | Family::Other)
        || (family == Family::Fuse && fuse_format.is_none());
    assert_eq!(plan.each_file, expected_each_file);

    let brackets_fs = matches!(family, Family::Fat | Family::Ntfs3)
        || (family == Family::Fuse && fuse_format.is_some());
    let expected_sync_fs = brackets_fs || !matches!(family, Family::Fuse | Family::Smb);
    let expected_sync_dir = brackets_fs || family == Family::Fuse;
    assert_eq!(plan.sync_fs, expected_sync_fs);
    assert_eq!(plan.sync_dir, expected_sync_dir);
}

fn assert_reach_sequence(
    family: Family,
    fuse_format: Option<FuseFormat>,
    removable: bool,
    ops: [Option<ReachOp>; 4],
    len: usize,
) {
    let brackets_fs = matches!(family, Family::Fat | Family::Ntfs3)
        || (family == Family::Fuse && fuse_format.is_some());
    if brackets_fs {
        assert_eq!(len, 3);
        assert_eq!(ops[0], Some(ReachOp::SyncDir));
        assert_eq!(ops[1], Some(ReachOp::SyncFs));
        assert_eq!(ops[2], Some(ReachOp::SyncDir));
    } else if family == Family::Fuse {
        assert_eq!(len, 1);
        assert_eq!(ops[0], Some(ReachOp::SyncDir));
    } else if family == Family::Smb {
        assert_eq!(len, usize::from(removable));
        if removable {
            assert_eq!(ops[0], Some(ReachOp::SyncDir));
        }
    } else if removable {
        assert_eq!(len, 2);
        assert_eq!(ops[0], Some(ReachOp::SyncFs));
        assert_eq!(ops[1], Some(ReachOp::SyncDir));
    } else {
        assert_eq!(len, 1);
        assert_eq!(ops[0], Some(ReachOp::SyncFs));
    }

    if removable {
        assert!(len >= 1 && ops[len - 1] == Some(ReachOp::SyncDir));
    }
}

#[kani::proof]
fn kani_verify_plan_matrix_and_reach_ordering() {
    let family = any_family();
    let fuse_format = any_fuse_format();
    let kernel = any_kernel();
    let removable: bool = kani::any();

    let plan = Plan::of_parts(family, fuse_format, kernel);
    assert_plan_flags(plan, family, fuse_format, kernel);

    let mut trace = TraceSync {
        ops: [None; 4],
        len: 0,
        fail_at: None,
    };
    let res = plan.reach_with(removable, &mut trace);
    assert!(res.is_ok());
    assert_reach_sequence(family, fuse_format, removable, trace.ops, trace.len);
}

#[kani::proof]
fn kani_verify_reach_error_short_circuit() {
    let family = any_family();
    let fuse_format = any_fuse_format();
    let kernel = if kani::any() { (5, 4, 0) } else { (6, 12, 0) };
    let removable: bool = kani::any();
    let fail_at: u8 = kani::any();
    kani::assume(fail_at <= 3);

    let plan = Plan::of_parts(family, fuse_format, kernel);
    let expected_steps: u8 = u8::from(plan.sync_dir && plan.sync_fs)
        + u8::from(plan.sync_fs)
        + u8::from(plan.sync_dir || removable);

    let mut trace = TraceSync {
        ops: [None; 4],
        len: 0,
        fail_at: Some(fail_at),
    };
    let res = plan.reach_with(removable, &mut trace);
    let calls = trace.len as u8;

    if fail_at < expected_steps {
        assert_eq!(res, Err(Errno::IO));
        assert_eq!(
            calls,
            fail_at + 1,
            "reach_with must short-circuit immediately on the first failing sync"
        );
    } else {
        assert_eq!(res, Ok(()));
        assert_eq!(calls, expected_steps);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KFdKind {
    Pinned(u8),
    OpenedDir(u8),
    Tmpfile(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct KFd {
    kind: KFdKind,
    mount: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DirOpenOutcome {
    Ok,
    Access,
    Io,
}

fn any_open_outcome() -> DirOpenOutcome {
    match kani::any::<u8>() {
        0 => DirOpenOutcome::Ok,
        1 => DirOpenOutcome::Access,
        2 => DirOpenOutcome::Io,
        _ => {
            kani::assume(false);
            unreachable!()
        }
    }
}

struct KOpenFs {
    family: Family,
    plan: Plan,
    mounts: [u8; 3],
    open_outcomes: [DirOpenOutcome; 3],
    tmpfile_ok: bool,
    open_dir_calls: std::cell::Cell<u8>,
    tmpfile_calls: std::cell::Cell<u8>,
}

impl OpenBarrierFs for KOpenFs {
    type Dir = u8;
    type Fd = KFd;
    type PinError = ();

    fn pin(&self, folder: &u8) -> Result<KFd, ()> {
        let idx = usize::from(*folder);
        Ok(KFd {
            kind: KFdKind::Pinned(*folder),
            mount: self.mounts[idx],
        })
    }

    fn mount_key(&self, fd: &KFd) -> MountKey {
        MountKey::Device(u64::from(fd.mount))
    }

    fn mount_info(&self, _fd: &KFd) -> (Family, Plan) {
        (self.family, self.plan)
    }

    fn open_dir(&self, fd: &KFd) -> Result<KFd, Errno> {
        self.open_dir_calls.set(self.open_dir_calls.get() + 1);
        let KFdKind::Pinned(folder) = fd.kind else {
            unreachable!()
        };
        match self.open_outcomes[usize::from(folder)] {
            DirOpenOutcome::Ok => Ok(KFd {
                kind: KFdKind::OpenedDir(folder),
                mount: fd.mount,
            }),
            DirOpenOutcome::Access => Err(Errno::ACCESS),
            DirOpenOutcome::Io => Err(Errno::IO),
        }
    }

    fn open_tmpfile(&self, fd: &KFd) -> Result<KFd, Errno> {
        self.tmpfile_calls.set(self.tmpfile_calls.get() + 1);
        let KFdKind::Pinned(folder) = fd.kind else {
            unreachable!()
        };
        if self.tmpfile_ok {
            Ok(KFd {
                kind: KFdKind::Tmpfile(folder),
                mount: fd.mount,
            })
        } else {
            Err(Errno::OPNOTSUPP)
        }
    }
}

fn expected_ancestor_fallback(
    fs: &KOpenFs,
    level: usize,
) -> (Result<KFd, OpenFdError<()>>, u8, u8) {
    if level < 3 && fs.mounts[level] == 0 {
        let calls = (level + 1) as u8;
        return match fs.open_outcomes[level] {
            DirOpenOutcome::Ok => (
                Ok(KFd {
                    kind: KFdKind::OpenedDir(level as u8),
                    mount: 0,
                }),
                calls,
                0,
            ),
            DirOpenOutcome::Io => (Err(OpenFdError::Open(Errno::IO)), calls, 0),
            DirOpenOutcome::Access => expected_ancestor_fallback(fs, level + 1),
        };
    }
    let open_calls = level as u8;
    if !stage::tmpfile_allowed(fs.family) {
        return (Err(OpenFdError::Open(Errno::ACCESS)), open_calls, 0);
    }
    if fs.tmpfile_ok {
        (
            Ok(KFd {
                kind: KFdKind::Tmpfile(0),
                mount: 0,
            }),
            open_calls,
            1,
        )
    } else {
        (Err(OpenFdError::Open(Errno::ACCESS)), open_calls, 1)
    }
}

fn expected_open_result(fs: &KOpenFs) -> (Result<KFd, OpenFdError<()>>, u8, u8) {
    if !fs.plan.sync_fs && !fs.plan.sync_dir {
        return (
            Ok(KFd {
                kind: KFdKind::Pinned(0),
                mount: 0,
            }),
            0,
            0,
        );
    }
    match fs.open_outcomes[0] {
        DirOpenOutcome::Ok => (
            Ok(KFd {
                kind: KFdKind::OpenedDir(0),
                mount: 0,
            }),
            1,
            0,
        ),
        DirOpenOutcome::Io => (Err(OpenFdError::Open(Errno::IO)), 1, 0),
        DirOpenOutcome::Access if fs.plan.sync_dir => (Err(OpenFdError::Open(Errno::ACCESS)), 1, 0),
        DirOpenOutcome::Access => expected_ancestor_fallback(fs, 1),
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn kani_verify_open_barrier_fd_target_and_fallbacks() {
    let family = any_family();
    let fuse_format = any_fuse_format();
    let plan = Plan::of_parts(family, fuse_format, (6, 12, 0));

    // Allow `[0, 1, 0]` to verify mount-crossing stops (`break`) rather than skips (`continue`).
    let parent_same_mount: bool = kani::any();
    let root_same_mount: bool = kani::any();
    let mounts = [0, u8::from(!parent_same_mount), u8::from(!root_same_mount)];
    let open_outcomes = [any_open_outcome(), any_open_outcome(), any_open_outcome()];
    let tmpfile_ok: bool = kani::any();

    let fs = KOpenFs {
        family,
        plan,
        mounts,
        open_outcomes,
        tmpfile_ok,
        open_dir_calls: std::cell::Cell::new(0),
        tmpfile_calls: std::cell::Cell::new(0),
    };

    let res = open_barrier_fd_with(&fs, [0u8, 1, 2]);
    let (expected_res, expected_open_calls, expected_tmpfile_calls) = expected_open_result(&fs);

    assert_eq!(res, expected_res);
    assert_eq!(fs.open_dir_calls.get(), expected_open_calls);
    assert_eq!(fs.tmpfile_calls.get(), expected_tmpfile_calls);

    if let Ok(fd) = res {
        assert_eq!(
            fd.mount, 0,
            "Barrier::open must never return an fd from a different mount"
        );
        if plan.sync_dir {
            assert_eq!(
                fd.kind,
                KFdKind::OpenedDir(0),
                "DURABILITY BUG: sync_dir barrier opened an ancestor or tmpfile instead of target dir"
            );
        }
        if matches!(fd.kind, KFdKind::Tmpfile(_)) {
            assert!(!plan.sync_dir && stage::tmpfile_allowed(family));
        }
    }
}
