// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `placement::place` using Kani/CBMC.
//!
//! Uses a flat, zero-array, zero-allocation [`KaniFs`] implementing [`PlacementFs`]
//! (tracking `from` and `to` directly as scalar fields rather than indexed tables)
//! so CBMC can symbolically verify the real production `place_with` code across
//! all mount quirk combinations, item kinds, and adversarial fault schedules in
//! seconds.

use std::{
    cell::RefCell,
    ffi::{OsStr, OsString},
};

use rustix::{
    fs::{AtFlags, FileType, Mode, RenameFlags},
    io::Errno,
};

use super::{PlaceEntry, PlaceError, Placed, mount::Probed, ops::PlacementFs, place_with};
use crate::{
    adapters::{
        local_operations::{fs_ops::EntryStat, native_fs::LocalFileIdentity},
        volume::MountCapabilities,
    },
    services::{IdentityTraits, InodeNumbers},
};

const DIR_ROOT: u8 = 0;
const DIR_SOURCE: u8 = 1;
const DIR_CHILD: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
enum KNoReplace {
    Supported,
    Enosys,
    Eopnotsupp,
    Einval,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
enum KHardLinks {
    Supported,
    Unsupported,
    RefusedForSourceOnly,
    BrokenIdentity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
enum KOverEmptyDir {
    Supported,
    NotEmpty,
    Eperm,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
enum KInodeNumbers {
    Kept,
    Renewed,
    Unknown,
}

impl KInodeNumbers {
    fn into_numbers(self) -> InodeNumbers {
        match self {
            Self::Kept => InodeNumbers::Kept,
            Self::Renewed => InodeNumbers::Renewed,
            Self::Unknown => InodeNumbers::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, kani::Arbitrary)]
enum KKind {
    File,
    Dir,
    Symlink,
}

impl KKind {
    fn to_file_type(self) -> FileType {
        match self {
            Self::File => FileType::RegularFile,
            Self::Dir => FileType::Directory,
            Self::Symlink => FileType::Symlink,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KOwner {
    UserSource,
    UserPreexistingTarget,
    AdversaryArrival,
    AdversaryReplacedSource,
    StrataPlaceholder,
}

#[derive(Clone, Copy, Debug, kani::Arbitrary)]
struct KMountProfile {
    no_replace: KNoReplace,
    hard_links: KHardLinks,
    over_empty_dir: KOverEmptyDir,
    inode_numbers: KInodeNumbers,
    birth_times: bool,
    reuse_freed_ino: bool,
    renames_folders_in_steps: bool,
}

#[derive(Clone, Copy, Debug)]
struct KAdversary {
    fault_budget: u8,
    race_target_arrival: bool,
    race_placeholder_mutation: bool,
    race_source_swap: bool,
    lost_reply: bool,
    unlink_io_error: bool,
}

#[derive(Clone, Copy, Debug)]
struct KSlot {
    /// Ground-truth canonical inode identity (distinct per created object).
    canon_id: u8,
    /// Inode number reported by `stat` (may be reused or altered on broken links).
    reported_ino: u64,
    kind: FileType,
    owner: KOwner,
    size: u64,
    birth: Option<(i64, u32)>,
    nlink: u8,
    is_source_data: bool,
    dir_non_empty: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Which {
    From,
    To,
}

struct KState {
    from: Option<KSlot>,
    to: Option<KSlot>,
    other_hardlink: bool,
    into_itself: bool,
    source_kind: FileType,
    preexisting_target_canon: Option<u8>,
    allow_reserved_window: bool,
    source_moved_by_adversary: bool,
    to_raced_since_last_stat: bool,
    caps: MountCapabilities,
    faults_remaining: u8,
    next_canon: u8,
    next_ino: u64,
    next_birth: i64,
    freed_ino: Option<u64>,
}

struct KaniFs {
    profile: KMountProfile,
    adversary: KAdversary,
    state: RefCell<KState>,
}

fn which_slot(name: &OsStr) -> Option<Which> {
    match name.as_encoded_bytes() {
        b"s" => Some(Which::From),
        b"t" => Some(Which::To),
        _ => None,
    }
}

impl KState {
    fn new_slot(
        &mut self,
        kind: FileType,
        owner: KOwner,
        size: u64,
        nlink: u8,
        is_source_data: bool,
        birth_times: bool,
    ) -> KSlot {
        let canon_id = self.next_canon;
        self.next_canon += 1;
        let reported_ino = self.freed_ino.take().unwrap_or_else(|| {
            let i = self.next_ino;
            self.next_ino += 1;
            i
        });
        let birth = if birth_times {
            let b = self.next_birth;
            self.next_birth += 1;
            Some((b, 0))
        } else {
            None
        };
        KSlot {
            canon_id,
            reported_ino,
            kind,
            owner,
            size,
            birth,
            nlink,
            is_source_data,
            dir_non_empty: false,
        }
    }

    fn slot(&self, which: Which) -> Option<KSlot> {
        match which {
            Which::From => self.from,
            Which::To => self.to,
        }
    }

    fn set_slot(&mut self, which: Which, value: Option<KSlot>) {
        match which {
            Which::From => self.from = value,
            Which::To => self.to = value,
        }
    }

    fn stat_slot(slot: KSlot) -> EntryStat {
        let nlink = if slot.kind == FileType::Directory {
            u64::from(slot.nlink.max(1)) + 1
        } else {
            u64::from(slot.nlink)
        };
        EntryStat {
            identity: LocalFileIdentity {
                device: 1,
                inode: slot.reported_ino,
                kind: slot.kind,
                birth: slot.birth,
                handle: None,
            },
            kind: slot.kind,
            mode: if slot.kind == FileType::Directory {
                0o700
            } else {
                0o600
            },
            nlink,
            size: slot.size,
            blocks: 0,
            atime: (100, 0),
            mtime: (100, 0),
            ctime: (100, 0),
            uid: 1000,
            gid: 1000,
        }
    }

    /// Decrements nlink on any surviving link to `canon_id` and returns `Some(slot)` if last link.
    fn drop_entry(&mut self, which: Which, reuse_freed_ino: bool) -> Option<KSlot> {
        let removed = self.slot(which)?;
        self.set_slot(which, None);
        let new_nlink = removed.nlink.saturating_sub(1);
        let other = match which {
            Which::From => Which::To,
            Which::To => Which::From,
        };
        if let Some(mut sibling) = self.slot(other)
            && sibling.canon_id == removed.canon_id
        {
            sibling.nlink = new_nlink;
            self.set_slot(other, Some(sibling));
        }
        if new_nlink == 0 {
            if reuse_freed_ino {
                self.freed_ino = Some(removed.reported_ino);
            }
            Some(removed)
        } else {
            None
        }
    }

    fn source_conserved(&self) -> bool {
        self.source_moved_by_adversary
            || self.other_hardlink
            || self.from.is_some_and(|s| s.is_source_data)
            || self.to.is_some_and(|s| s.is_source_data)
    }

    fn assert_step_invariants(
        &self,
        destroyed: Option<KSlot>,
        is_reserved_rename: bool,
        is_unlink_toctou: bool,
    ) {
        assert!(
            self.source_conserved(),
            "DATA LOSS: source item disappeared from filesystem"
        );
        if let Some(target_canon) = self.preexisting_target_canon {
            assert!(
                self.to.is_some_and(|s| s.canon_id == target_canon),
                "DATA LOSS: preexisting target was altered or removed"
            );
        }
        if let Some(lost) = destroyed
            && lost.owner == KOwner::AdversaryArrival
        {
            let documented = (is_reserved_rename && self.allow_reserved_window) || is_unlink_toctou;
            assert!(
                documented,
                "DATA LOSS: concurrent arrival overwritten/unlinked outside documented window"
            );
        }
    }
}

impl KaniFs {
    fn new(
        profile: KMountProfile,
        adversary: KAdversary,
        source_kind: FileType,
        preexisting_target: Option<FileType>,
        into_itself: bool,
        extra_hardlink: bool,
    ) -> (Self, u8, u8, LocalFileIdentity) {
        let mut caps = MountCapabilities::default();
        caps.renames_folders_in_steps = profile.renames_folders_in_steps;
        caps.identity = IdentityTraits {
            numbers: profile.inode_numbers.into_numbers(),
            folder_births: profile.birth_times,
            made_up_births: false,
        };

        let mut state = KState {
            from: None,
            to: None,
            other_hardlink: extra_hardlink,
            into_itself,
            source_kind,
            preexisting_target_canon: None,
            allow_reserved_window: profile.no_replace != KNoReplace::Supported
                && (profile.hard_links != KHardLinks::Supported
                    || source_kind == FileType::Directory),
            source_moved_by_adversary: false,
            to_raced_since_last_stat: false,
            caps,
            faults_remaining: adversary.fault_budget,
            next_canon: 1,
            next_ino: 100,
            next_birth: 1_000,
            freed_ino: None,
        };

        let src_nlink = if extra_hardlink { 2 } else { 1 };
        let src = state.new_slot(
            source_kind,
            KOwner::UserSource,
            if source_kind == FileType::RegularFile {
                10
            } else {
                0
            },
            src_nlink,
            true,
            profile.birth_times,
        );
        let src_id = KState::stat_slot(src).identity;
        state.from = Some(src);

        if let Some(kind) = preexisting_target {
            let target = state.new_slot(
                kind,
                KOwner::UserPreexistingTarget,
                if kind == FileType::RegularFile { 20 } else { 0 },
                1,
                false,
                profile.birth_times,
            );
            state.preexisting_target_canon = Some(target.canon_id);
            state.to = Some(target);
        }

        let to_dir = if into_itself { DIR_CHILD } else { DIR_ROOT };
        (
            Self {
                profile,
                adversary,
                state: RefCell::new(state),
            },
            DIR_ROOT,
            to_dir,
            src_id,
        )
    }

    fn maybe_inject_race(&self, touches_from: bool, touches_to: bool) {
        if !self.adversary.race_target_arrival
            && !self.adversary.race_placeholder_mutation
            && !self.adversary.race_source_swap
        {
            return;
        }
        let mut state = self.state.borrow_mut();
        if state.faults_remaining == 0 {
            return;
        }
        if touches_to {
            match state.to {
                None if self.adversary.race_target_arrival && kani::any() => {
                    state.faults_remaining -= 1;
                    let arr = state.new_slot(
                        FileType::RegularFile,
                        KOwner::AdversaryArrival,
                        42,
                        1,
                        false,
                        self.profile.birth_times,
                    );
                    state.to = Some(arr);
                    state.to_raced_since_last_stat = true;
                    return;
                }
                Some(mut p)
                    if self.adversary.race_placeholder_mutation
                        && p.owner == KOwner::StrataPlaceholder
                        && kani::any() =>
                {
                    state.faults_remaining -= 1;
                    if p.kind == FileType::Directory && kani::any() {
                        p.dir_non_empty = true;
                        p.owner = KOwner::AdversaryArrival;
                        state.to = Some(p);
                    } else if p.kind != FileType::Directory && kani::any() {
                        p.size = 99;
                        p.owner = KOwner::AdversaryArrival;
                        state.to = Some(p);
                    } else {
                        let _ = state.drop_entry(Which::To, self.profile.reuse_freed_ino);
                        let arr = state.new_slot(
                            FileType::RegularFile,
                            KOwner::AdversaryArrival,
                            42,
                            1,
                            false,
                            self.profile.birth_times,
                        );
                        state.to = Some(arr);
                    }
                    state.to_raced_since_last_stat = true;
                    return;
                }
                _ => {}
            }
        }
        if touches_from
            && self.adversary.race_source_swap
            && !state.source_moved_by_adversary
            && state.from.is_some_and(|s| s.owner == KOwner::UserSource)
            && kani::any()
        {
            state.faults_remaining -= 1;
            state.source_moved_by_adversary = true;
            let kind = state.source_kind;
            let replacement = state.new_slot(
                kind,
                KOwner::AdversaryReplacedSource,
                if kind == FileType::RegularFile { 55 } else { 0 },
                1,
                false,
                self.profile.birth_times,
            );
            state.from = Some(replacement);
        }
    }

    fn choose_lost_reply(&self) -> u8 {
        if !self.adversary.lost_reply {
            return 0;
        }
        let mut state = self.state.borrow_mut();
        if state.faults_remaining == 0 {
            return 0;
        }
        let choice: u8 = kani::any();
        kani::assume(choice < 3);
        if choice != 0 {
            state.faults_remaining -= 1;
        }
        choice
    }
}

impl PlacementFs for KaniFs {
    type Dir<'a> = u8;
    type OwnedDir = u8;
    type CreatedFile = KSlot;
    type MountId = u8;

    fn borrow_dir(owned: &Self::OwnedDir) -> Self::Dir<'_> {
        *owned
    }

    fn rename(
        &self,
        from: PlaceEntry<'_, u8>,
        to: PlaceEntry<'_, u8>,
        flags: RenameFlags,
    ) -> Result<(), Errno> {
        self.maybe_inject_race(true, true);
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let raced = state.to_raced_since_last_stat;
        let (result, destroyed) = if fault == 2 {
            (Err(Errno::IO), None)
        } else {
            match self.exec_rename(&mut state, from, to, flags) {
                Ok(destroyed) if fault == 1 => (Err(Errno::IO), destroyed),
                Ok(destroyed) => (Ok(()), destroyed),
                Err(err) => (Err(err), None),
            }
        };
        let is_reserved_rename = flags.is_empty() && raced;
        state.to_raced_since_last_stat = false;
        state.assert_step_invariants(destroyed, is_reserved_rename, false);
        result
    }

    fn link(&self, from: PlaceEntry<'_, u8>, to: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        self.maybe_inject_race(true, true);
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let result = if fault == 2 {
            Err(Errno::IO)
        } else {
            let applied = self.exec_link(&mut state, from, to);
            if applied.is_ok() && fault == 1 {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        state.to_raced_since_last_stat = false;
        state.assert_step_invariants(None, false, false);
        result
    }

    fn unlink(&self, at: PlaceEntry<'_, u8>, flags: AtFlags) -> Result<(), Errno> {
        let which = which_slot(at.name);
        self.maybe_inject_race(which == Some(Which::From), which == Some(Which::To));
        let denied = self.adversary.unlink_io_error
            && self.state.borrow().faults_remaining > 0
            && kani::any();
        if denied {
            self.state.borrow_mut().faults_remaining -= 1;
        }
        let fault = if denied { 0 } else { self.choose_lost_reply() };
        let mut state = self.state.borrow_mut();
        let raced = state.to_raced_since_last_stat;
        let (result, destroyed) = if denied {
            (Err(Errno::ACCESS), None)
        } else if fault == 2 {
            (Err(Errno::IO), None)
        } else {
            match self.exec_unlink(&mut state, which, flags) {
                Ok(destroyed) if fault == 1 => (Err(Errno::IO), destroyed),
                Ok(destroyed) => (Ok(()), destroyed),
                Err(err) => (Err(err), None),
            }
        };
        let is_unlink_toctou = which == Some(Which::To) && raced;
        state.to_raced_since_last_stat = false;
        state.assert_step_invariants(destroyed, false, is_unlink_toctou);
        result
    }

    fn mkdir(&self, at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<(), Errno> {
        let which = which_slot(at.name);
        self.maybe_inject_race(false, which == Some(Which::To));
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let result = if fault == 2 {
            Err(Errno::IO)
        } else {
            let applied = match which {
                None => Err(Errno::INVAL),
                Some(w) if state.slot(w).is_some() => Err(Errno::EXIST),
                Some(w) => {
                    let placeholder = state.new_slot(
                        FileType::Directory,
                        KOwner::StrataPlaceholder,
                        0,
                        1,
                        false,
                        self.profile.birth_times,
                    );
                    state.set_slot(w, Some(placeholder));
                    Ok(())
                }
            };
            if applied.is_ok() && fault == 1 {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        state.to_raced_since_last_stat = false;
        state.assert_step_invariants(None, false, false);
        result
    }

    fn symlink(&self, target: &OsStr, at: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        let which = which_slot(at.name);
        self.maybe_inject_race(false, which == Some(Which::To));
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let result = if fault == 2 {
            Err(Errno::IO)
        } else {
            let applied = match which {
                None => Err(Errno::INVAL),
                Some(w) if state.slot(w).is_some() => Err(Errno::EXIST),
                Some(w) => {
                    let link = state.new_slot(
                        FileType::Symlink,
                        KOwner::UserSource,
                        0,
                        1,
                        target.as_encoded_bytes() == b"L",
                        self.profile.birth_times,
                    );
                    state.set_slot(w, Some(link));
                    Ok(())
                }
            };
            if applied.is_ok() && fault == 1 {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        state.to_raced_since_last_stat = false;
        state.assert_step_invariants(None, false, false);
        result
    }

    fn readlink(&self, at: PlaceEntry<'_, u8>) -> Result<OsString, Errno> {
        let state = self.state.borrow();
        let slot = which_slot(at.name)
            .and_then(|w| state.slot(w))
            .ok_or(Errno::NOENT)?;
        if slot.kind != FileType::Symlink {
            return Err(Errno::INVAL);
        }
        Ok(OsString::from(if slot.is_source_data { "L" } else { "R" }))
    }

    fn stat(&self, at: PlaceEntry<'_, u8>, _force_sync: bool) -> Result<EntryStat, Errno> {
        let which = which_slot(at.name);
        self.maybe_inject_race(which == Some(Which::From), which == Some(Which::To));
        let mut state = self.state.borrow_mut();
        if which == Some(Which::To) {
            state.to_raced_since_last_stat = false;
        }
        let slot = which.and_then(|w| state.slot(w)).ok_or(Errno::NOENT)?;
        Ok(KState::stat_slot(slot))
    }

    fn stat_dir(&self, dir: u8) -> Result<EntryStat, Errno> {
        let state = self.state.borrow();
        match dir {
            DIR_ROOT => Ok(EntryStat {
                identity: LocalFileIdentity {
                    device: 1,
                    inode: 1,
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
            }),
            DIR_SOURCE => state.from.map(KState::stat_slot).ok_or(Errno::BADF),
            DIR_CHILD => Ok(EntryStat {
                identity: LocalFileIdentity {
                    device: 1,
                    inode: 2,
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
            }),
            _ => Err(Errno::BADF),
        }
    }

    fn stat_file(&self, file: &KSlot) -> Result<EntryStat, Errno> {
        Ok(KState::stat_slot(*file))
    }

    fn open_parent(&self, dir: u8) -> Result<u8, Errno> {
        Ok(match dir {
            DIR_CHILD => DIR_SOURCE,
            DIR_SOURCE | DIR_ROOT => DIR_ROOT,
            _ => return Err(Errno::BADF),
        })
    }

    fn create_exclusive(&self, at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<KSlot, Errno> {
        let which = which_slot(at.name);
        self.maybe_inject_race(false, which == Some(Which::To));
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let result = if fault == 2 {
            Err(Errno::IO)
        } else {
            let applied = match which {
                None => Err(Errno::INVAL),
                Some(w) if state.slot(w).is_some() => Err(Errno::EXIST),
                Some(w) => {
                    let placeholder = state.new_slot(
                        FileType::RegularFile,
                        KOwner::StrataPlaceholder,
                        0,
                        1,
                        false,
                        self.profile.birth_times,
                    );
                    state.set_slot(w, Some(placeholder));
                    Ok(placeholder)
                }
            };
            if applied.is_ok() && fault == 1 {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        state.to_raced_since_last_stat = false;
        state.assert_step_invariants(None, false, false);
        result
    }

    fn dir_is_empty(&self, dir: PlaceEntry<'_, u8>) -> Result<bool, Errno> {
        let state = self.state.borrow();
        let slot = which_slot(dir.name)
            .and_then(|w| state.slot(w))
            .ok_or(Errno::NOENT)?;
        if slot.kind != FileType::Directory {
            return Err(Errno::NOTDIR);
        }
        Ok(!slot.dir_non_empty)
    }

    fn dir_contains_name(&self, _dir: u8, name: &OsStr) -> Result<bool, Errno> {
        let state = self.state.borrow();
        Ok(which_slot(name).and_then(|w| state.slot(w)).is_some())
    }

    fn mount_id(&self, _dir: u8) -> u8 {
        1
    }

    fn mount_capabilities(&self, _key: u8) -> MountCapabilities {
        self.state.borrow().caps
    }

    fn known_mount(&self, _dir: u8, _key: u8) -> MountCapabilities {
        self.state.borrow().caps
    }

    fn identity_at(&self, _dir: u8) -> IdentityTraits {
        self.state.borrow().caps.identity
    }

    fn learn_mount_capability(&self, _key: u8, learn: &mut dyn FnMut(&mut MountCapabilities)) {
        learn(&mut self.state.borrow_mut().caps);
    }

    fn probe_mount(
        &self,
        _dir: u8,
        renames: bool,
        links: bool,
        folders: bool,
    ) -> Result<Probed, Errno> {
        let no_replace = renames.then_some(self.profile.no_replace == KNoReplace::Supported);
        let (hard_links, links_keep_numbers) = if links {
            match self.profile.hard_links {
                KHardLinks::Supported | KHardLinks::RefusedForSourceOnly => (Some(true), true),
                KHardLinks::Unsupported | KHardLinks::BrokenIdentity => (Some(false), false),
            }
        } else {
            (None, false)
        };
        let rename_over_empty_directory = folders.then_some(match self.profile.over_empty_dir {
            KOverEmptyDir::Supported => true,
            KOverEmptyDir::NotEmpty | KOverEmptyDir::Eperm => false,
        });
        Ok(Probed {
            no_replace,
            hard_links,
            rename_over_empty_directory,
            links_keep_numbers,
        })
    }
}

impl KaniFs {
    fn exec_rename(
        &self,
        state: &mut KState,
        from: PlaceEntry<'_, u8>,
        to: PlaceEntry<'_, u8>,
        flags: RenameFlags,
    ) -> Result<Option<KSlot>, Errno> {
        if flags.contains(RenameFlags::NOREPLACE) {
            match self.profile.no_replace {
                KNoReplace::Supported => {}
                KNoReplace::Enosys => return Err(Errno::NOSYS),
                KNoReplace::Eopnotsupp => return Err(Errno::OPNOTSUPP),
                KNoReplace::Einval => return Err(Errno::INVAL),
            }
        }
        let src = which_slot(from.name)
            .and_then(|w| state.slot(w))
            .ok_or(Errno::NOENT)?;
        if src.kind == FileType::Directory && state.into_itself && to.dir == DIR_CHILD {
            return Err(Errno::INVAL);
        }
        let to_which = which_slot(to.name).ok_or(Errno::INVAL)?;
        if let Some(dst) = state.slot(to_which) {
            if flags.contains(RenameFlags::NOREPLACE) {
                return Err(Errno::EXIST);
            }
            let src_dir = src.kind == FileType::Directory;
            let dst_dir = dst.kind == FileType::Directory;
            match (src_dir, dst_dir) {
                (true, false) => return Err(Errno::NOTDIR),
                (false, true) => return Err(Errno::ISDIR),
                (true, true) => match self.profile.over_empty_dir {
                    KOverEmptyDir::Supported if !dst.dir_non_empty => {}
                    KOverEmptyDir::Supported | KOverEmptyDir::NotEmpty => {
                        return Err(Errno::NOTEMPTY);
                    }
                    KOverEmptyDir::Eperm => return Err(Errno::PERM),
                },
                (false, false) => {}
            }
        }
        let destroyed = state.drop_entry(to_which, self.profile.reuse_freed_ino);
        state.set_slot(to_which, Some(src));
        state.from = None;
        Ok(destroyed)
    }

    fn exec_link(
        &self,
        state: &mut KState,
        from: PlaceEntry<'_, u8>,
        to: PlaceEntry<'_, u8>,
    ) -> Result<(), Errno> {
        match self.profile.hard_links {
            KHardLinks::Unsupported => return Err(Errno::OPNOTSUPP),
            KHardLinks::RefusedForSourceOnly => return Err(Errno::PERM),
            _ => {}
        }
        let mut src = which_slot(from.name)
            .and_then(|w| state.slot(w))
            .ok_or(Errno::NOENT)?;
        if src.kind == FileType::Directory {
            return Err(Errno::PERM);
        }
        let to_which = which_slot(to.name).ok_or(Errno::INVAL)?;
        if state.slot(to_which).is_some() {
            return Err(Errno::EXIST);
        }
        if self.profile.hard_links == KHardLinks::BrokenIdentity {
            let mut fake =
                state.new_slot(src.kind, src.owner, src.size, 1, src.is_source_data, false);
            fake.birth = src.birth;
            state.set_slot(to_which, Some(fake));
        } else {
            src.nlink += 1;
            state.from = Some(src);
            state.set_slot(to_which, Some(src));
        }
        Ok(())
    }

    fn exec_unlink(
        &self,
        state: &mut KState,
        which: Option<Which>,
        flags: AtFlags,
    ) -> Result<Option<KSlot>, Errno> {
        let w = which.ok_or(Errno::NOENT)?;
        let slot = state.slot(w).ok_or(Errno::NOENT)?;
        let is_dir = slot.kind == FileType::Directory;
        let remove_dir = flags.contains(AtFlags::REMOVEDIR);
        if is_dir && !remove_dir {
            return Err(Errno::ISDIR);
        }
        if !is_dir && remove_dir {
            return Err(Errno::NOTDIR);
        }
        if is_dir && slot.dir_non_empty {
            return Err(Errno::NOTEMPTY);
        }
        Ok(state.drop_entry(w, self.profile.reuse_freed_ino))
    }
}

fn check_final_postconditions(
    fs: &KaniFs,
    result: Result<Placed, PlaceError>,
    expected_known: bool,
) {
    let state = fs.state.borrow();
    assert!(
        state.source_conserved(),
        "FINAL DATA LOSS: source disappeared"
    );
    if state.preexisting_target_canon.is_some() {
        assert!(
            result.is_err(),
            "preexisting target existed but place returned Ok"
        );
    }
    if let Ok(placed) = result {
        let to_ok = match state.to {
            Some(slot) if placed == Placed::RecreatedSymlink => {
                slot.kind == FileType::Symlink && slot.is_source_data
            }
            Some(slot) => slot.is_source_data,
            None => false,
        };
        assert!(
            to_ok || (state.source_moved_by_adversary && !expected_known),
            "POSTCONDITION: Ok returned without source at target"
        );
        if !state.source_moved_by_adversary {
            assert!(
                !state.from.is_some_and(|s| s.is_source_data),
                "POSTCONDITION: source still remains at from"
            );
        }
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_symlink_placement() {
    let profile: KMountProfile = kani::any();
    let expected_known: bool = kani::any();
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: true,
        race_placeholder_mutation: true,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };
    let (fs, from_dir, to_dir, src_id) =
        KaniFs::new(profile, adversary, FileType::Symlink, None, false, false);
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        expected_known.then_some(src_id),
    );
    check_final_postconditions(&fs, result, expected_known);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_hardlinked_source_placement() {
    let profile: KMountProfile = kani::any();
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: true,
    };
    let (fs, from_dir, to_dir, src_id) =
        KaniFs::new(profile, adversary, FileType::RegularFile, None, false, true);
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        Some(src_id),
    );
    check_final_postconditions(&fs, result, true);
    let state = fs.state.borrow();
    assert!(
        state.from.is_some() || state.to.is_some(),
        "HARDLINKED SOURCE DROPPED: neither source nor target remains"
    );
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_file_placement() {
    let profile: KMountProfile = kani::any();
    let expected_known: bool = kani::any();
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: true,
        race_placeholder_mutation: true,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        profile,
        adversary,
        FileType::RegularFile,
        None,
        false,
        false,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        expected_known.then_some(src_id),
    );
    check_final_postconditions(&fs, result, expected_known);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_directory_placement() {
    let profile: KMountProfile = kani::any();
    let expected_known: bool = kani::any();
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: true,
        race_placeholder_mutation: true,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };
    let (fs, from_dir, to_dir, src_id) =
        KaniFs::new(profile, adversary, FileType::Directory, None, false, false);
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        expected_known.then_some(src_id),
    );
    check_final_postconditions(&fs, result, expected_known);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_preexisting_target_preserved() {
    let profile: KMountProfile = kani::any();
    let src_kind: KKind = kani::any();
    let target_is_dir: bool = kani::any();
    let target_kind = if target_is_dir {
        FileType::Directory
    } else {
        FileType::RegularFile
    };
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: false,
        race_placeholder_mutation: false,
        race_source_swap: true,
        lost_reply: true,
        unlink_io_error: true,
    };
    let (fs, from_dir, to_dir, src_id) = KaniFs::new(
        profile,
        adversary,
        src_kind.to_file_type(),
        Some(target_kind),
        false,
        false,
    );
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        Some(src_id),
    );
    check_final_postconditions(&fs, result, true);
}

#[kani::proof]
#[kani::unwind(4)]
fn kani_verify_directory_into_itself() {
    let profile: KMountProfile = kani::any();
    let adversary = KAdversary {
        fault_budget: 1,
        race_target_arrival: true,
        race_placeholder_mutation: false,
        race_source_swap: false,
        lost_reply: true,
        unlink_io_error: false,
    };
    let (fs, from_dir, to_dir, src_id) =
        KaniFs::new(profile, adversary, FileType::Directory, None, true, false);
    let result = place_with(
        &fs,
        PlaceEntry::new(from_dir, OsStr::new("s")),
        PlaceEntry::new(to_dir, OsStr::new("t")),
        Some(src_id),
    );
    assert!(result.is_err(), "moving directory into itself must fail");
    check_final_postconditions(&fs, result, true);
}
