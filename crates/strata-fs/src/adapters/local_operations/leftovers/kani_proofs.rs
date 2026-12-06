// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `leftovers` (`held_only_with`,
//! `remove_folder_with`, `remove_held_folder_with`, `put_item_with`,
//! `same_inode_with`, recovery cancellation accounting, and `sweep_probe_with`)
//! using Kani/CBMC.

use std::{
    cell::{Cell, RefCell},
    ffi::{OsStr, OsString},
    ops::ControlFlow,
    time::{Duration, UNIX_EPOCH},
};

use rustix::{
    fs::{AtFlags, FileType, Mode, RenameFlags},
    io::Errno,
};

use super::{
    LeftoversFs, PROBES_STALE_AFTER, ProbeSlot, PutOutcome, PutSource, RecoveryFlags,
    RecoveryOutcome, Refused, RemoveHooks, apply_container_disposition, finalize_container,
    held_only_with, put_item_with, recovery_outcome, remove_folder_with, remove_held_folder_with,
    sweep_claimed_probe_with, sweep_probe_with,
};
use crate::{
    adapters::{
        local_operations::{
            deferred_close::Wait,
            fs_ops::EntryStat,
            kani_model::{
                DIR_ORIGINALS_0, DIR_ROOT, KAdversary, KConfig, KExtraProfile, KHardLinks,
                KInitial, KInodeNumbers, KMountProfile, KNoReplace, KOverEmptyDir, KOwner, KSlot,
                KState, KStepEvent, KaniFs, StepObserver,
            },
            native_fs::LocalFileIdentity,
            placement::{AsideFs, PlaceEntry, PlaceError, PlacementFs},
        },
        volume::{MountCapabilities, SillyNames},
    },
    model::hidden_names::{ForeignLeftover, HiddenName},
    services::IdentityTraits,
};

// ---------------------------------------------------------------------------
// 1. Minimal flat FS for held_only_with / remove_folder_with / remove_held_folder_with
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KSilly {
    None,
    Nfs,
    Fuse,
    Smb,
    Unlisted,
}

impl KSilly {
    fn into_silly(self) -> Option<SillyNames> {
        match self {
            Self::None => None,
            Self::Nfs => Some(SillyNames::Renamed(ForeignLeftover::Nfs)),
            Self::Fuse => Some(SillyNames::Renamed(ForeignLeftover::Fuse)),
            Self::Smb => Some(SillyNames::Renamed(ForeignLeftover::Smb)),
            Self::Unlisted => Some(SillyNames::Unlisted),
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KDirContents {
    Empty,
    UserFile,
    NfsLeftover,
    FuseLeftover,
    SmbLeftover,
    MixedLeftovers,
}

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KShortDirContents {
    Empty,
    UserFile,
}

impl KShortDirContents {
    fn into_full(self) -> KDirContents {
        match self {
            Self::Empty => KDirContents::Empty,
            Self::UserFile => KDirContents::UserFile,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KShortSilly {
    None,
    Nfs,
    Unlisted,
}

impl KShortSilly {
    fn into_full(self) -> KSilly {
        match self {
            Self::None => KSilly::None,
            Self::Nfs => KSilly::Nfs,
            Self::Unlisted => KSilly::Unlisted,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KUnlinkErr {
    NotEmpty,
    Exist,
    Access,
    Io,
}

impl KUnlinkErr {
    fn into_errno(self) -> Errno {
        match self {
            Self::NotEmpty => Errno::NOTEMPTY,
            Self::Exist => Errno::EXIST,
            Self::Access => Errno::ACCESS,
            Self::Io => Errno::IO,
        }
    }
}

fn dir_stat_with_ino(inode: u64) -> EntryStat {
    EntryStat {
        identity: LocalFileIdentity {
            device: 1,
            inode,
            kind: FileType::Directory,
            birth: None,
            handle: None,
        },
        kind: FileType::Directory,
        mode: 0o700,
        nlink: 2,
        size: 0,
        blocks: 0,
        atime: (100, 0),
        mtime: (100, 0),
        ctime: (100, 0),
        uid: 1000,
        gid: 1000,
    }
}

struct RemoveDirFs {
    caps: MountCapabilities,
    contents: Cell<KDirContents>,
    clears_at: u8,
    succeeds_at: u8,
    unlink_err: KUnlinkErr,
    unlinks: Cell<u8>,
    removed: Cell<bool>,
    named_ino: Cell<u64>,
    held_ino: u64,
    swaps_after_unlink: u8,
    saw_stopped: Cell<bool>,
    saw_changed: Cell<bool>,
    check_stopped_on_unlink: bool,
}

impl RemoveDirFs {
    fn new(
        silly: KSilly,
        has_deferred: bool,
        contents: KDirContents,
        unlink_err: KUnlinkErr,
    ) -> Self {
        let mut caps = MountCapabilities::default();
        caps.silly_names = silly.into_silly();
        if has_deferred {
            caps.deferred_close = Some(Duration::from_millis(50));
        }
        Self {
            caps,
            contents: Cell::new(contents),
            clears_at: 255,
            succeeds_at: 255,
            unlink_err,
            unlinks: Cell::new(0),
            removed: Cell::new(false),
            named_ino: Cell::new(100),
            held_ino: 100,
            swaps_after_unlink: 255,
            saw_stopped: Cell::new(false),
            saw_changed: Cell::new(false),
            check_stopped_on_unlink: true,
        }
    }
}

impl PlacementFs for RemoveDirFs {
    type Dir<'a> = u8;
    type OwnedDir = u8;
    type CreatedFile = u8;
    type MountId = u8;

    fn borrow_dir(owned: &u8) -> u8 {
        *owned
    }

    fn rename(
        &self,
        _from: PlaceEntry<'_, u8>,
        _to: PlaceEntry<'_, u8>,
        _flags: RenameFlags,
    ) -> Result<(), Errno> {
        unreachable!()
    }

    fn link(&self, _from: PlaceEntry<'_, u8>, _to: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        unreachable!()
    }

    fn unlink(&self, _at: PlaceEntry<'_, u8>, flags: AtFlags) -> Result<(), Errno> {
        assert!(flags.contains(AtFlags::REMOVEDIR));
        assert!(
            !self.saw_changed.get(),
            "UNSAFE UNLINK: called unlink(REMOVEDIR) after unchanged() returned false"
        );
        if self.check_stopped_on_unlink {
            assert!(
                !self.saw_stopped.get(),
                "CANCEL VIOLATION: called unlink(REMOVEDIR) after stopped() returned true"
            );
        }
        let n = self.unlinks.get();
        self.unlinks.set(n + 1);
        if n >= self.swaps_after_unlink {
            self.named_ino.set(999);
        }
        if n >= self.clears_at && self.contents.get() != KDirContents::UserFile {
            self.contents.set(KDirContents::Empty);
        }
        if self.contents.get() == KDirContents::UserFile {
            return Err(Errno::NOTEMPTY);
        }
        if n >= self.succeeds_at && self.contents.get() == KDirContents::Empty {
            assert_eq!(
                self.named_ino.get(),
                self.held_ino,
                "SWAP VIOLATION: removed a swapped-in directory"
            );
            self.removed.set(true);
            return Ok(());
        }
        Err(self.unlink_err.into_errno())
    }

    fn mkdir(&self, _at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<(), Errno> {
        unreachable!()
    }

    fn symlink(&self, _target: &OsStr, _at: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        unreachable!()
    }

    fn readlink(&self, _at: PlaceEntry<'_, u8>) -> Result<OsString, Errno> {
        unreachable!()
    }

    fn stat(&self, _at: PlaceEntry<'_, u8>, _force_sync: bool) -> Result<EntryStat, Errno> {
        Ok(dir_stat_with_ino(self.named_ino.get()))
    }

    fn stat_dir(&self, _dir: u8) -> Result<EntryStat, Errno> {
        Ok(dir_stat_with_ino(self.held_ino))
    }

    fn stat_file(&self, _file: &u8) -> Result<EntryStat, Errno> {
        unreachable!()
    }

    fn open_parent(&self, _dir: u8) -> Result<u8, Errno> {
        unreachable!()
    }

    fn create_exclusive(&self, _at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<u8, Errno> {
        unreachable!()
    }

    fn dir_is_empty(&self, _dir: PlaceEntry<'_, u8>) -> Result<bool, Errno> {
        unreachable!()
    }

    fn dir_contains_name(&self, _dir: u8, _name: &OsStr) -> Result<bool, Errno> {
        unreachable!()
    }

    fn fresh_hidden_name(&self, _hidden: HiddenName, _attempt: usize) -> OsString {
        unreachable!()
    }

    fn mount_id(&self, _dir: u8) -> u8 {
        1
    }

    fn mount_capabilities(&self, _key: u8) -> MountCapabilities {
        self.caps
    }

    fn known_mount(&self, _dir: u8, _key: u8) -> MountCapabilities {
        self.caps
    }

    fn identity_at(&self, _dir: u8) -> IdentityTraits {
        self.caps.identity
    }

    fn learn_mount_capability(&self, _key: u8, _learn: &mut dyn FnMut(&mut MountCapabilities)) {}
}

impl AsideFs for RemoveDirFs {
    fn open_beneath(&self, _dir: u8, _name: &OsStr) -> Result<u8, PlaceError> {
        unreachable!()
    }

    fn open_pin(&self, _at: PlaceEntry<'_, u8>) -> Result<u8, Errno> {
        unreachable!()
    }

    fn open_dir(&self, _at: PlaceEntry<'_, u8>) -> Result<u8, Errno> {
        unreachable!()
    }

    fn chmod_dir(&self, _dir: u8, _mode: u32) -> Result<(), Errno> {
        unreachable!()
    }

    fn remove_originals_dir(&self, _dir: u8, _name: &OsStr, _held: u8) -> Result<(), Refused> {
        unreachable!()
    }

    fn exchange_fs_allowed(&self, _dir: u8) -> bool {
        false
    }

    fn visit_dir_names(
        &self,
        _dir: u8,
        _visit: &mut dyn FnMut(&OsStr) -> ControlFlow<()>,
    ) -> Result<(), Errno> {
        unreachable!()
    }
}

impl LeftoversFs for RemoveDirFs {
    fn visit_entry_names(
        &self,
        _at: PlaceEntry<'_, u8>,
        visit: &mut dyn FnMut(&OsStr) -> ControlFlow<()>,
    ) -> Result<(), Errno> {
        match self.contents.get() {
            KDirContents::Empty => {}
            KDirContents::UserFile => {
                let _ = visit(OsStr::new("u"));
            }
            KDirContents::NfsLeftover => {
                let _ = visit(OsStr::new(".nfs000000000000005e000000de"));
            }
            KDirContents::FuseLeftover => {
                let _ = visit(OsStr::new(".fuse_hidden0000000000000001"));
            }
            KDirContents::SmbLeftover => {
                let _ = visit(OsStr::new(".__smbfile_silly1"));
            }
            KDirContents::MixedLeftovers => {
                if visit(OsStr::new(".nfs000000000000005e000000de")).is_continue() {
                    let _ = visit(OsStr::new(".__smbfile_silly1"));
                }
            }
        }
        Ok(())
    }
}

#[kani::proof]
#[kani::unwind(28)]
fn kani_verify_held_only_classification() {
    let silly: KSilly = kani::any();
    let contents: KDirContents = kani::any();
    let unlink_err: KUnlinkErr = kani::any();

    let fs = RemoveDirFs::new(silly, false, contents, unlink_err);
    let held = held_only_with(
        &fs,
        PlaceEntry::new(0, OsStr::new("dir")),
        unlink_err.into_errno(),
    );

    let expected_held = match (silly, contents, unlink_err) {
        (KSilly::None, _, _) => false,
        (_, KDirContents::UserFile | KDirContents::MixedLeftovers, _) => false,
        (_, _, KUnlinkErr::Io) => false,
        (
            KSilly::Nfs,
            KDirContents::Empty | KDirContents::NfsLeftover,
            KUnlinkErr::NotEmpty | KUnlinkErr::Exist,
        ) => true,
        (
            KSilly::Fuse,
            KDirContents::Empty | KDirContents::FuseLeftover,
            KUnlinkErr::NotEmpty | KUnlinkErr::Exist,
        ) => true,
        (
            KSilly::Smb,
            KDirContents::Empty | KDirContents::SmbLeftover,
            KUnlinkErr::NotEmpty | KUnlinkErr::Exist,
        ) => true,
        (
            KSilly::Unlisted,
            KDirContents::Empty,
            KUnlinkErr::NotEmpty | KUnlinkErr::Exist | KUnlinkErr::Access,
        ) => true,
        _ => false,
    };
    assert_eq!(held.is_some(), expected_held);
    if let Some(held) = held {
        assert_eq!(
            held.emptied,
            contents == KDirContents::Empty && unlink_err != KUnlinkErr::Access
        );
    }
}

#[kani::proof]
#[kani::unwind(9)]
fn kani_verify_remove_folder_safety_and_termination() {
    let silly: KShortSilly = kani::any();
    let has_deferred: bool = kani::any();
    let contents: KShortDirContents = kani::any();
    let unlink_err: KUnlinkErr = kani::any();
    let clears_at: u8 = kani::any();
    kani::assume(clears_at <= 4);
    let succeeds_at: u8 = kani::any();
    kani::assume(succeeds_at <= 4);
    let stopped_at: u8 = kani::any();
    kani::assume(stopped_at <= 5);
    let changed_at: u8 = kani::any();
    kani::assume(changed_at <= 5);

    let mut fs = RemoveDirFs::new(
        silly.into_full(),
        has_deferred,
        contents.into_full(),
        unlink_err,
    );
    fs.clears_at = clears_at;
    fs.succeeds_at = succeeds_at;
    let elapsed_ms = Cell::new(0u64);
    let changed_calls = Cell::new(0u8);

    let stopped = || {
        let is_stopped = fs.unlinks.get() >= stopped_at;
        if is_stopped {
            fs.saw_stopped.set(true);
        }
        is_stopped
    };
    let unchanged = || {
        let c = changed_calls.get();
        changed_calls.set(c + 1);
        let ok = c < changed_at;
        if !ok {
            fs.saw_changed.set(true);
        }
        ok
    };
    let mut start_wait = |_budget| Wait::since(UNIX_EPOCH, Duration::from_millis(30));
    let mut pause_wait = |wait: &mut Wait, stop: &dyn Fn() -> bool| {
        let elapsed = Duration::from_millis(elapsed_ms.get());
        wait.pause_with(Some(elapsed), stop, |d| {
            elapsed_ms.set(elapsed_ms.get() + d.as_millis() as u64);
        })
    };
    let mut hooks = RemoveHooks {
        start_wait: &mut start_wait,
        pause_wait: &mut pause_wait,
        stopped: &stopped,
    };

    let result = remove_folder_with(
        &fs,
        PlaceEntry::new(0, OsStr::new("dir")),
        &mut hooks,
        &unchanged,
    );

    if contents == KShortDirContents::UserFile {
        assert!(!fs.removed.get(), "non-empty user directory was removed");
        assert!(
            matches!(result, Err(Refused::Os(_) | Refused::Stopped(_))),
            "non-empty user directory must fail with Os or Stopped"
        );
    }
    if stopped_at == 0 {
        assert!(matches!(result, Err(Refused::Stopped(_))));
        assert_eq!(
            fs.unlinks.get(),
            0,
            "must not unlink when already stopped on entry"
        );
    }
    if stopped_at == 1 && fs.unlinks.get() >= 2 {
        panic!("AT_ONCE CANCEL BUG: retried unlink(REMOVEDIR) while stopped() was true");
    }
    assert!(
        fs.unlinks.get() <= 7,
        "remove_folder_with exceeded bounded retry count"
    );
}

#[kani::proof]
#[kani::unwind(8)]
fn kani_verify_remove_held_folder_swap_guard() {
    let silly: KShortSilly = kani::any();
    let initial_swapped: bool = kani::any();
    let swap_after_first: bool = kani::any();
    let stopped_on_entry: bool = kani::any();
    let unlink_err: KUnlinkErr = kani::any();

    let mut fs = RemoveDirFs::new(silly.into_full(), true, KDirContents::Empty, unlink_err);
    fs.check_stopped_on_unlink = false;
    if initial_swapped {
        fs.named_ino.set(999);
    }
    if swap_after_first {
        fs.swaps_after_unlink = 0;
        fs.succeeds_at = 1;
    }

    let elapsed_ms = Cell::new(0u64);
    let mut start_wait = |_budget| Wait::since(UNIX_EPOCH, Duration::from_millis(30));
    let mut pause_wait = |wait: &mut Wait, stop: &dyn Fn() -> bool| {
        let elapsed = Duration::from_millis(elapsed_ms.get());
        wait.pause_with(Some(elapsed), stop, |d| {
            elapsed_ms.set(elapsed_ms.get() + d.as_millis() as u64);
        })
    };
    let stopped = || stopped_on_entry;
    let mut hooks = RemoveHooks {
        start_wait: &mut start_wait,
        pause_wait: &mut pause_wait,
        stopped: &stopped,
    };

    let result =
        remove_held_folder_with(&fs, PlaceEntry::new(0, OsStr::new("orig")), 1, &mut hooks);

    if stopped_on_entry {
        assert!(matches!(result, Err(Refused::Stopped(_))));
        assert_eq!(fs.unlinks.get(), 0, "must not unlink when stopped on entry");
        return;
    }
    if initial_swapped {
        assert!(matches!(result, Err(Refused::Changed(_))));
        assert_eq!(
            fs.unlinks.get(),
            0,
            "must not unlink initially swapped folder"
        );
    }
    if swap_after_first {
        assert!(
            !fs.removed.get(),
            "must never remove a swapped-in directory"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Recovery::put (`put_item_with` & `same_inode_with`) proofs over KaniFs
// ---------------------------------------------------------------------------

struct PutStepObserver {
    allow_preexisting_check: bool,
}

impl StepObserver for PutStepObserver {
    fn on_step(&self, state: &KState, event: KStepEvent) {
        assert!(
            state.source_conserved(),
            "DATA LOSS: user entry inside originals vanished during Recovery::put"
        );
        if self.allow_preexisting_check
            && let Some(target_canon) = state.preexisting_target_canon
        {
            assert!(
                state.to.is_some_and(|s| s.canon_id == target_canon),
                "DATA LOSS: preexisting target at destination was clobbered"
            );
        }
        if let Some(lost) = event.destroyed
            && lost.owner == KOwner::AdversaryArrival
        {
            let documented =
                (event.is_reserved_rename && state.allow_reserved_window) || event.is_unlink_toctou;
            assert!(
                documented,
                "DATA LOSS: concurrent arrival overwritten outside documented window"
            );
        }
    }
}

fn verify_put_item_conservation(source_kind: FileType, preexisting_target: Option<FileType>) {
    let profile = KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: kani::any(),
        birth_times: kani::any(),
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    };
    let config = KConfig {
        profile,
        extra: KExtraProfile::default(),
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: preexisting_target.is_none() && kani::any(),
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: kani::any(),
            unlink_io_error: false,
        },
    };
    let initial = KInitial {
        source_kind,
        preexisting_target,
        ..KInitial::default()
    };
    let (fs, src_stat, _src_canon) = KaniFs::with_parked(
        config,
        initial,
        PutStepObserver {
            allow_preexisting_check: true,
        },
    );

    let outcome = put_item_with(
        &fs,
        PutSource {
            entry: PlaceEntry::new(DIR_ORIGINALS_0, OsStr::new("t")),
            stat: &src_stat,
        },
        PlaceEntry::new(DIR_ROOT, OsStr::new("t")),
        [OsStr::new("s")],
    );

    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "FINAL DATA LOSS: user item vanished during Recovery::put"
    );
    if let Some(target_canon) = state.preexisting_target_canon {
        assert!(
            state.to.is_some_and(|s| s.canon_id == target_canon),
            "FINAL DATA LOSS: preexisting target clobbered"
        );
    }
    match outcome {
        PutOutcome::Restored => {
            assert!(
                state.to.is_some_and(|s| s.is_source_data),
                "Restored returned without user item at destination"
            );
        }
        PutOutcome::Renamed(_) => {
            assert!(
                state.from.is_some_and(|s| s.is_source_data),
                "Renamed returned without user item at numbered destination"
            );
        }
        PutOutcome::Failed(_) => {}
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_item_file_free_target() {
    verify_put_item_conservation(FileType::RegularFile, None);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_item_file_preexisting_target() {
    let target = if kani::any() {
        FileType::RegularFile
    } else {
        FileType::Directory
    };
    verify_put_item_conservation(FileType::RegularFile, Some(target));
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_item_dir_and_symlink_conservation() {
    let source_kind = if kani::any() {
        FileType::Directory
    } else {
        FileType::Symlink
    };
    let preexisting = if kani::any() {
        Some(FileType::RegularFile)
    } else {
        None
    };
    verify_put_item_conservation(source_kind, preexisting);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_item_same_inode_renewed_and_made_up_births() {
    let renewed: bool = kani::any();
    let made_up_births: bool = !renewed || kani::any();
    let profile = KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: if renewed {
            KInodeNumbers::Renewed
        } else {
            KInodeNumbers::Kept
        },
        birth_times: false,
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    };
    let mut extra = KExtraProfile::default();
    extra.made_up_births = made_up_births;
    let config = KConfig {
        profile,
        extra,
        adversary: KAdversary {
            fault_budget: 0,
            race_target_arrival: false,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: false,
            unlink_io_error: false,
        },
    };
    let (fs, _, _src_canon) = KaniFs::with_parked(
        config,
        KInitial::default(),
        PutStepObserver {
            allow_preexisting_check: true,
        },
    );

    let src_stat = {
        let mut state = fs.state.borrow_mut();
        let mut parked = state.parked.expect("parked");
        parked.nlink = 2;
        state.parked = Some(parked);

        let distinct = KSlot {
            canon_id: state.next_canon,
            reported_ino: parked.reported_ino,
            kind: FileType::RegularFile,
            owner: KOwner::UserPreexistingTarget,
            mode: parked.mode,
            size: parked.size,
            birth: parked.birth,
            nlink: 2,
            is_source_data: false,
            dir_non_empty: false,
        };
        state.next_canon += 1;
        state.preexisting_target_canon = Some(distinct.canon_id);
        state.to = Some(distinct);
        KState::stat_slot(parked)
    };

    let outcome = put_item_with(
        &fs,
        PutSource {
            entry: PlaceEntry::new(DIR_ORIGINALS_0, OsStr::new("t")),
            stat: &src_stat,
        },
        PlaceEntry::new(DIR_ROOT, OsStr::new("t")),
        [OsStr::new("s")],
    );

    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "SAME_INODE DATA LOSS: user item unlinked falsely on Renewed/made_up_births mount"
    );
    assert_eq!(
        outcome,
        PutOutcome::Renamed(OsStr::new("s")),
        "distinct file on Renewed/made_up_births mount must fall through to numbered restore"
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_item_same_inode_stale_cache() {
    let profile = KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: KInodeNumbers::Kept,
        birth_times: false,
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    };
    let mut extra = KExtraProfile::default();
    extra.stale_to_cache = true;
    let config = KConfig {
        profile,
        extra,
        adversary: KAdversary {
            fault_budget: 1,
            race_target_arrival: false,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: false,
            unlink_io_error: false,
        },
    };
    let (fs, _, _src_canon) = KaniFs::with_parked(
        config,
        KInitial::default(),
        PutStepObserver {
            allow_preexisting_check: false,
        },
    );

    let src_stat = {
        let mut state = fs.state.borrow_mut();
        let mut parked = state.parked.expect("parked");
        parked.nlink = 2;
        state.parked = Some(parked);
        state.to = Some(parked);
        KState::stat_slot(parked)
    };

    let outcome = put_item_with(
        &fs,
        PutSource {
            entry: PlaceEntry::new(DIR_ORIGINALS_0, OsStr::new("t")),
            stat: &src_stat,
        },
        PlaceEntry::new(DIR_ROOT, OsStr::new("t")),
        [OsStr::new("s")],
    );

    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "SAME_INODE DATA LOSS: stale un-synced stat caused unlink of last remaining copy"
    );
    assert_eq!(
        outcome,
        PutOutcome::Renamed(OsStr::new("s")),
        "stale-cache server-unlinked target must fall through to numbered restore"
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_put_item_same_inode_genuine_hardlink() {
    let profile = KMountProfile {
        no_replace: KNoReplace::Supported,
        hard_links: KHardLinks::Supported,
        over_empty_dir: KOverEmptyDir::Supported,
        inode_numbers: KInodeNumbers::Kept,
        birth_times: kani::any(),
        reuse_freed_ino: false,
        renames_folders_in_steps: false,
    };
    let config = KConfig {
        profile,
        extra: KExtraProfile::default(),
        adversary: KAdversary {
            fault_budget: 0,
            race_target_arrival: false,
            race_placeholder_mutation: false,
            race_source_swap: false,
            lost_reply: false,
            unlink_io_error: false,
        },
    };
    let (fs, _, _src_canon) = KaniFs::with_parked(
        config,
        KInitial::default(),
        PutStepObserver {
            allow_preexisting_check: false,
        },
    );
    let src_stat = {
        let mut state = fs.state.borrow_mut();
        let mut parked = state.parked.expect("parked");
        parked.nlink = 2;
        state.parked = Some(parked);
        state.to = Some(parked);
        KState::stat_slot(parked)
    };

    let outcome = put_item_with(
        &fs,
        PutSource {
            entry: PlaceEntry::new(DIR_ORIGINALS_0, OsStr::new("t")),
            stat: &src_stat,
        },
        PlaceEntry::new(DIR_ROOT, OsStr::new("t")),
        std::iter::empty::<&OsStr>(),
    );

    let state = fs.state.borrow();
    assert_eq!(outcome, PutOutcome::Restored);
    assert!(
        state.parked.is_none(),
        "duplicate link in originals should be unlinked"
    );
    assert!(
        state.to.is_some_and(|s| s.is_source_data && s.nlink == 1),
        "destination hardlink must survive with nlink == 1"
    );
}

// ---------------------------------------------------------------------------
// 3. Recovery cancellation accounting proof
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum CancelPhase {
    BeforeItem,
    AfterItemBeforeRemove,
    DuringRemove,
    Never,
}

#[kani::proof]
#[kani::unwind(7)]
fn kani_verify_recovery_cancel_accounting() {
    let item_present: bool = kani::any();
    let cancel_phase: CancelPhase = kani::any();

    let mut fs = RemoveDirFs::new(
        KSilly::Nfs,
        false,
        KDirContents::Empty,
        KUnlinkErr::NotEmpty,
    );
    fs.check_stopped_on_unlink = false;
    fs.succeeds_at = if cancel_phase == CancelPhase::Never {
        0
    } else {
        255
    };

    let mut flags = RecoveryFlags::default();
    let mut item_restored = false;
    let mut item_not_attempted = false;

    if item_present {
        if cancel_phase == CancelPhase::BeforeItem {
            flags.has_not_attempted = true;
            item_not_attempted = true;
        } else {
            item_restored = true;
        }
    }

    let elapsed_ms = Cell::new(0u64);
    let mut start_wait = |_budget| Wait::since(UNIX_EPOCH, Duration::from_millis(30));
    let mut pause_wait = |wait: &mut Wait, stop: &dyn Fn() -> bool| {
        let elapsed = Duration::from_millis(elapsed_ms.get());
        wait.pause_with(Some(elapsed), stop, |d| {
            elapsed_ms.set(elapsed_ms.get() + d.as_millis() as u64);
        })
    };
    let stopped = || match cancel_phase {
        CancelPhase::BeforeItem | CancelPhase::AfterItemBeforeRemove => true,
        CancelPhase::DuringRemove => fs.unlinks.get() >= 1,
        CancelPhase::Never => false,
    };
    let mut hooks = RemoveHooks {
        start_wait: &mut start_wait,
        pause_wait: &mut pause_wait,
        stopped: &stopped,
    };

    let disposition = finalize_container(
        &fs,
        PlaceEntry::new(0, OsStr::new(".strata-originals-0")),
        1,
        &mut hooks,
    );
    let refused = apply_container_disposition(&mut flags, disposition);
    assert!(refused.is_none());
    let outcome = recovery_outcome(flags);

    if item_present {
        assert!(
            item_restored ^ item_not_attempted,
            "every user item must be partitioned into restored or not_attempted"
        );
    }
    if flags.removed {
        assert!(
            !item_not_attempted,
            "removed == true with item not attempted"
        );
    }
    if cancel_phase != CancelPhase::Never {
        assert_eq!(
            outcome,
            RecoveryOutcome::Cancelled,
            "CANCEL MISREPORTING: cancelled recovery emitted non-Cancelled outcome"
        );
    } else {
        assert_eq!(outcome, RecoveryOutcome::Restored);
        assert!(flags.removed);
    }
}

// ---------------------------------------------------------------------------
// 4. sweep_probes safety & young-probe aging proofs
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KSweepName {
    ValidProbe,
    UserFile,
    OriginalsDir,
}

impl KSweepName {
    fn as_os_str(self) -> &'static OsStr {
        match self {
            Self::ValidProbe => OsStr::new(".strata-probe-00000000-0000-0000-0000-000000000000"),
            Self::UserFile => OsStr::new("notes.txt"),
            Self::OriginalsDir => {
                OsStr::new(".strata-originals-00000000-0000-0000-0000-000000000000")
            }
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KSweepKind {
    EmptyFile,
    NonEmptyFile,
    EmptyDir,
    Symlink,
}

struct SweepEntryState {
    present: bool,
    kind: FileType,
    size: u64,
    mtime_secs: i64,
    ino: u64,
    stale_cache_mutated: bool,
    unlinked: bool,
    stat_calls: u8,
}

struct SweepFs {
    state: RefCell<SweepEntryState>,
}

impl SweepFs {
    fn stat_of(kind: FileType, size: u64, mtime_secs: i64, ino: u64) -> EntryStat {
        EntryStat {
            identity: LocalFileIdentity {
                device: 1,
                inode: ino,
                kind,
                birth: None,
                handle: None,
            },
            kind,
            mode: if kind == FileType::Directory {
                0o700
            } else {
                0o600
            },
            nlink: 1,
            size,
            blocks: 0,
            atime: (mtime_secs, 0),
            mtime: (mtime_secs, 0),
            ctime: (mtime_secs, 0),
            uid: 1000,
            gid: 1000,
        }
    }
}

impl PlacementFs for SweepFs {
    type Dir<'a> = u8;
    type OwnedDir = u8;
    type CreatedFile = u8;
    type MountId = u8;

    fn borrow_dir(owned: &u8) -> u8 {
        *owned
    }

    fn rename(
        &self,
        _from: PlaceEntry<'_, u8>,
        _to: PlaceEntry<'_, u8>,
        _flags: RenameFlags,
    ) -> Result<(), Errno> {
        unreachable!()
    }

    fn link(&self, _from: PlaceEntry<'_, u8>, _to: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        unreachable!()
    }

    fn unlink(&self, _at: PlaceEntry<'_, u8>, _flags: AtFlags) -> Result<(), Errno> {
        let mut s = self.state.borrow_mut();
        if !s.present {
            return Err(Errno::NOENT);
        }
        assert!(
            !s.stale_cache_mutated,
            "STALE CACHE UNLINK: sweep_probes unlinked a mutated/replaced entry without force_sync"
        );
        s.present = false;
        s.unlinked = true;
        Ok(())
    }

    fn mkdir(&self, _at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<(), Errno> {
        unreachable!()
    }

    fn symlink(&self, _target: &OsStr, _at: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        unreachable!()
    }

    fn readlink(&self, _at: PlaceEntry<'_, u8>) -> Result<OsString, Errno> {
        unreachable!()
    }

    fn stat(&self, _at: PlaceEntry<'_, u8>, force_sync: bool) -> Result<EntryStat, Errno> {
        let mut s = self.state.borrow_mut();
        s.stat_calls += 1;
        if !s.present {
            return Err(Errno::NOENT);
        }
        if s.stale_cache_mutated && force_sync {
            return Ok(Self::stat_of(
                FileType::RegularFile,
                99,
                s.mtime_secs,
                s.ino + 1,
            ));
        }
        Ok(Self::stat_of(s.kind, s.size, s.mtime_secs, s.ino))
    }

    fn stat_dir(&self, _dir: u8) -> Result<EntryStat, Errno> {
        unreachable!()
    }

    fn stat_file(&self, _file: &u8) -> Result<EntryStat, Errno> {
        unreachable!()
    }

    fn open_parent(&self, _dir: u8) -> Result<u8, Errno> {
        unreachable!()
    }

    fn create_exclusive(&self, _at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<u8, Errno> {
        unreachable!()
    }

    fn dir_is_empty(&self, _dir: PlaceEntry<'_, u8>) -> Result<bool, Errno> {
        unreachable!()
    }

    fn dir_contains_name(&self, _dir: u8, _name: &OsStr) -> Result<bool, Errno> {
        unreachable!()
    }

    fn fresh_hidden_name(&self, _hidden: HiddenName, _attempt: usize) -> OsString {
        unreachable!()
    }

    fn mount_id(&self, _dir: u8) -> u8 {
        1
    }

    fn mount_capabilities(&self, _key: u8) -> MountCapabilities {
        MountCapabilities::default()
    }

    fn known_mount(&self, _dir: u8, _key: u8) -> MountCapabilities {
        MountCapabilities::default()
    }

    fn identity_at(&self, _dir: u8) -> IdentityTraits {
        IdentityTraits::default()
    }

    fn learn_mount_capability(&self, _key: u8, _learn: &mut dyn FnMut(&mut MountCapabilities)) {}
}

#[kani::proof]
#[kani::unwind(40)]
fn kani_verify_sweep_probes_rejects_non_probes() {
    let base: i64 = 10_000;
    let mtime_secs = base - (PROBES_STALE_AFTER.as_secs() as i64) - 60;
    let now = UNIX_EPOCH + Duration::from_secs(base as u64);

    for (name, expect_unlink) in [
        (KSweepName::UserFile, false),
        (KSweepName::OriginalsDir, false),
        (KSweepName::ValidProbe, true),
    ] {
        let fs = SweepFs {
            state: RefCell::new(SweepEntryState {
                present: true,
                kind: FileType::RegularFile,
                size: 0,
                mtime_secs,
                ino: 50,
                stale_cache_mutated: false,
                unlinked: false,
                stat_calls: 0,
            }),
        };
        let mut slot = ProbeSlot::default();
        sweep_probe_with(
            &fs,
            PlaceEntry::new(0, name.as_os_str()),
            now,
            &mut slot,
            |_| {},
        );
        assert_eq!(
            fs.state.borrow().unlinked,
            expect_unlink,
            "sweep_probes must only ever unlink valid probe names"
        );
        if !expect_unlink {
            assert_eq!(
                fs.state.borrow().stat_calls,
                0,
                "non-probe names must not even be stated"
            );
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, kani::Arbitrary)]
enum KSweepAge {
    Stale,
    Young,
    NegativeMtime,
    FutureMtime,
    MaxMtime,
}

#[kani::proof]
#[kani::unwind(6)]
fn kani_verify_sweep_probes_safety_and_aging() {
    let kind_choice: KSweepKind = kani::any();
    let age_choice: KSweepAge = kani::any();
    let stale_cache_mutated: bool = kani::any();
    let transient_open_fail: bool = kani::any();

    let (kind, size) = match kind_choice {
        KSweepKind::EmptyFile => (FileType::RegularFile, 0),
        KSweepKind::NonEmptyFile => (FileType::RegularFile, 12),
        KSweepKind::EmptyDir => (FileType::Directory, 0),
        KSweepKind::Symlink => (FileType::Symlink, 0),
    };
    let base: i64 = 10_000;
    let mtime_secs = match age_choice {
        KSweepAge::Stale => base - (PROBES_STALE_AFTER.as_secs() as i64) - 60,
        KSweepAge::Young => base,
        KSweepAge::NegativeMtime => -60,
        KSweepAge::FutureMtime => base + (PROBES_STALE_AFTER.as_secs() as i64) * 4,
        KSweepAge::MaxMtime => i64::MAX,
    };
    let t1 = UNIX_EPOCH + Duration::from_secs((base + 1800) as u64);
    let t1_still_young = UNIX_EPOCH + Duration::from_secs((base + 2400) as u64);
    let t2_stale =
        UNIX_EPOCH + Duration::from_secs((base as u64) + PROBES_STALE_AFTER.as_secs() + 60);

    let fs = SweepFs {
        state: RefCell::new(SweepEntryState {
            present: true,
            kind,
            size,
            mtime_secs,
            ino: 50,
            stale_cache_mutated,
            unlinked: false,
            stat_calls: 0,
        }),
    };
    let mut slot = ProbeSlot::default();
    let entry = PlaceEntry::new(0, OsStr::new("p"));

    // Simulate a transient open_local_parent_directory failure: restoring previous slot must
    // leave the entry claimable on the next sweep rather than wedged in InFlight.
    if transient_open_fail {
        let prev = slot.claim(t1).expect("fresh slot must claim");
        assert!(
            slot.claim(t1).is_none(),
            "in-flight slot must reject concurrent claim"
        );
        slot = prev;
    }

    // Sweep 1 at t1.
    if slot.claim(t1).is_some() {
        let out = sweep_claimed_probe_with(&fs, entry, t1, &mut |_| {});
        slot.finish(out);
    }
    let valid_kind = matches!(kind_choice, KSweepKind::EmptyFile | KSweepKind::EmptyDir);
    let can_delete_at_t1 = valid_kind && age_choice == KSweepAge::Stale && !stale_cache_mutated;
    assert_eq!(
        fs.state.borrow().unlinked,
        can_delete_at_t1,
        "sweep 1 unlinked wrong entry or failed to unlink stale valid probe"
    );

    // Sweep 1b while still young must not re-stat.
    let stats_after_t1 = fs.state.borrow().stat_calls;
    if slot.claim(t1_still_young).is_some() {
        let out = sweep_claimed_probe_with(&fs, entry, t1_still_young, &mut |_| {});
        slot.finish(out);
    }
    assert_eq!(
        fs.state.borrow().stat_calls,
        stats_after_t1,
        "young/extreme probe should not be re-stated before stale_at"
    );

    // Sweep 2 after probe has aged past PROBES_STALE_AFTER.
    if slot.claim(t2_stale).is_some() {
        let out = sweep_claimed_probe_with(&fs, entry, t2_stale, &mut |_| {});
        slot.finish(out);
    }
    let should_be_deleted_by_t2 = valid_kind
        && matches!(age_choice, KSweepAge::Stale | KSweepAge::Young)
        && !stale_cache_mutated;
    assert_eq!(
        fs.state.borrow().unlinked,
        should_be_deleted_by_t2,
        "YOUNG PROBE SUPPRESSION: young probe was permanently suppressed in SWEPT after aging past 1h"
    );
}
