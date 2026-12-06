// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    ffi::{OsStr, OsString},
    ops::ControlFlow,
};

use rustix::{
    fs::{AtFlags, FileType, Mode, RenameFlags},
    io::Errno,
};

use super::{
    profile::{
        KAdversary, KConfig, KExchange, KExtraProfile, KHardLinks, KInitial, KInodeNumbers,
        KMountProfile, KNoReplace, KOverEmptyDir, KOwner, KStepEvent, NoopObserver, StepObserver,
    },
    state::{
        DIR_CHILD, DIR_ORIGINALS_0, DIR_ORIGINALS_1, DIR_PINNED_BASE, DIR_ROOT, DIR_SOURCE, KSlot,
        KState, NewSlotArgs, SlotId, fixed_dir_stat, which_slot,
    },
};
use crate::{
    adapters::{
        local_operations::{
            fs_ops::EntryStat,
            leftovers::Refused,
            native_fs::LocalFileIdentity,
            placement::{AsideFs, PlaceEntry, PlaceError, PlacementFs, Probed, probe_with},
        },
        volume::MountCapabilities,
    },
    model::hidden_names::HiddenName,
    services::IdentityTraits,
};

pub(in crate::adapters::local_operations) struct KaniFs<O: StepObserver = NoopObserver> {
    pub profile: KMountProfile,
    pub extra: KExtraProfile,
    pub adversary: KAdversary,
    pub state: RefCell<KState>,
    observer: O,
}

impl<O: StepObserver> KaniFs<O> {
    pub(in crate::adapters::local_operations) fn new(
        config: KConfig,
        initial: KInitial,
        observer: O,
    ) -> (Self, u8, u8, LocalFileIdentity) {
        let mut state = Self::base_state(config, initial);
        let src_nlink = if initial.extra_hardlink { 2 } else { 1 };
        let mut src = state.new_slot(NewSlotArgs {
            kind: initial.source_kind,
            owner: KOwner::UserSource,
            size: match initial.source_kind {
                FileType::RegularFile => 10,
                FileType::Symlink => 1,
                _ => 0,
            },
            nlink: src_nlink,
            is_source_data: true,
            birth_times: config.profile.birth_times,
            mode: initial.source_mode,
        });
        src.dir_non_empty =
            initial.source_kind == FileType::Directory && initial.source_dir_non_empty;
        let src_id = KState::stat_slot(src).identity;
        state.from = Some(src);

        if let Some(kind) = initial.preexisting_target {
            let target = state.new_slot(NewSlotArgs {
                kind,
                owner: KOwner::UserPreexistingTarget,
                size: if kind == FileType::RegularFile { 20 } else { 0 },
                nlink: 1,
                is_source_data: false,
                birth_times: config.profile.birth_times,
                mode: None,
            });
            state.preexisting_target_canon = Some(target.canon_id);
            state.to = Some(target);
        }

        let to_dir = if initial.into_itself {
            DIR_CHILD
        } else {
            DIR_ROOT
        };
        (
            Self {
                profile: config.profile,
                extra: config.extra,
                adversary: config.adversary,
                state: RefCell::new(state),
                observer,
            },
            DIR_ROOT,
            to_dir,
            src_id,
        )
    }

    #[allow(dead_code)]
    pub(in crate::adapters::local_operations) fn empty(config: KConfig, observer: O) -> Self {
        let state = Self::base_state(config, KInitial::default());
        Self {
            profile: config.profile,
            extra: config.extra,
            adversary: config.adversary,
            state: RefCell::new(state),
            observer,
        }
    }

    pub(in crate::adapters::local_operations) fn with_parked(
        config: KConfig,
        initial: KInitial,
        observer: O,
    ) -> (Self, EntryStat, u8) {
        let mut state = Self::base_state(config, initial);
        let orig_dir = state.new_slot(NewSlotArgs {
            kind: FileType::Directory,
            owner: KOwner::StrataOriginals,
            size: 0,
            nlink: 1,
            is_source_data: false,
            birth_times: config.profile.birth_times,
            mode: Some(0o700),
        });
        state.originals_0 = Some(orig_dir);
        state.originals_0_canon = Some(orig_dir.canon_id);
        let src = state.new_slot(NewSlotArgs {
            kind: initial.source_kind,
            owner: KOwner::UserSource,
            size: match initial.source_kind {
                FileType::RegularFile => 10,
                FileType::Symlink => 1,
                _ => 0,
            },
            nlink: 1,
            is_source_data: true,
            birth_times: config.profile.birth_times,
            mode: initial.source_mode,
        });
        let src_stat = KState::stat_slot(src);
        let src_canon = src.canon_id;
        state.parked = Some(src);
        state.parked_in = DIR_ORIGINALS_0;
        state.parked_is_t = true;

        if let Some(kind) = initial.preexisting_target {
            let target = state.new_slot(NewSlotArgs {
                kind,
                owner: KOwner::UserPreexistingTarget,
                size: if kind == FileType::RegularFile { 20 } else { 0 },
                nlink: 1,
                is_source_data: false,
                birth_times: config.profile.birth_times,
                mode: None,
            });
            state.preexisting_target_canon = Some(target.canon_id);
            state.to = Some(target);
        }

        (
            Self {
                profile: config.profile,
                extra: config.extra,
                adversary: config.adversary,
                state: RefCell::new(state),
                observer,
            },
            src_stat,
            src_canon,
        )
    }

    fn base_state(config: KConfig, initial: KInitial) -> KState {
        let mut caps = MountCapabilities::default();
        caps.renames_folders_in_steps = config.profile.renames_folders_in_steps;
        caps.identity = IdentityTraits {
            numbers: config.profile.inode_numbers.into_numbers(),
            folder_births: config.profile.birth_times,
            made_up_births: config.extra.made_up_births,
        };
        KState {
            from: None,
            to: None,
            originals_0: None,
            originals_1: None,
            parked: None,
            probe_0: None,
            probe_1: None,
            from_upper: false,
            from_listed_short: false,
            stale_alias_active: false,
            to_is_upper_s: false,
            parked_in: DIR_ORIGINALS_0,
            parked_is_t: false,
            originals_0_canon: None,
            originals_1_canon: None,
            other_hardlink: initial.extra_hardlink,
            into_itself: initial.into_itself,
            source_kind: initial.source_kind,
            preexisting_target_canon: None,
            allow_reserved_window: config.profile.no_replace != KNoReplace::Supported
                && (config.profile.hard_links != KHardLinks::Supported
                    || initial.source_kind == FileType::Directory),
            source_moved_by_adversary: false,
            source_readlink_captured: false,
            to_raced_since_last_stat: false,
            probe_link_stat_pending: false,
            caps,
            faults_remaining: config.adversary.fault_budget,
            next_canon: 1,
            next_ino: 100,
            next_birth: 1_000,
            freed_ino: None,
        }
    }

    fn notify_step(&self, state: &KState, event: KStepEvent) {
        self.observer.on_step(state, event);
    }

    fn maybe_inject_race(&self, touches_from: bool, touches_to: bool) {
        if !self.adversary.race_target_arrival
            && !self.adversary.race_placeholder_mutation
            && !self.adversary.race_source_swap
            && !self.extra.race_from_arrival
        {
            return;
        }
        let mut state = self.state.borrow_mut();
        if state.faults_remaining == 0 {
            return;
        }
        if touches_to && self.maybe_race_to(&mut state) {
            return;
        }
        if touches_from {
            self.maybe_race_from(&mut state);
        }
    }

    fn maybe_race_to(&self, state: &mut KState) -> bool {
        match state.to {
            None if self.adversary.race_target_arrival && kani::any() => {
                state.faults_remaining -= 1;
                let arr = state.new_slot(NewSlotArgs {
                    kind: FileType::RegularFile,
                    owner: KOwner::AdversaryArrival,
                    size: 42,
                    nlink: 1,
                    is_source_data: false,
                    birth_times: self.profile.birth_times,
                    mode: None,
                });
                state.to = Some(arr);
                state.to_raced_since_last_stat = true;
                true
            }
            Some(placeholder)
                if self.adversary.race_placeholder_mutation
                    && placeholder.owner == KOwner::StrataPlaceholder
                    && kani::any() =>
            {
                state.faults_remaining -= 1;
                self.mutate_slot(state, SlotId::To, placeholder);
                state.to_raced_since_last_stat = true;
                true
            }
            _ => false,
        }
    }

    fn mutate_slot(&self, state: &mut KState, slot_id: SlotId, mut p: KSlot) {
        if p.kind == FileType::Directory && kani::any() {
            p.dir_non_empty = true;
            p.owner = KOwner::AdversaryArrival;
            state.set_slot(slot_id, Some(p));
        } else if p.kind != FileType::Directory && kani::any() {
            p.size = 99;
            p.owner = KOwner::AdversaryArrival;
            state.set_slot(slot_id, Some(p));
        } else {
            let _ = state.drop_entry(slot_id, self.profile.reuse_freed_ino);
            let arr = state.new_slot(NewSlotArgs {
                kind: FileType::RegularFile,
                owner: KOwner::AdversaryArrival,
                size: 42,
                nlink: 1,
                is_source_data: false,
                birth_times: self.profile.birth_times,
                mode: None,
            });
            state.set_slot(slot_id, Some(arr));
        }
    }

    fn maybe_race_ci_from(&self, state: &mut KState) -> bool {
        if !self.extra.case_insensitive {
            return false;
        }
        match state.from {
            None if self.adversary.race_target_arrival && state.parked.is_some() && kani::any() => {
                state.faults_remaining -= 1;
                let arr = state.new_slot(NewSlotArgs {
                    kind: FileType::RegularFile,
                    owner: KOwner::AdversaryArrival,
                    size: 42,
                    nlink: 1,
                    is_source_data: false,
                    birth_times: self.profile.birth_times,
                    mode: None,
                });
                state.from = Some(arr);
                state.from_upper = kani::any();
                state.to_raced_since_last_stat = true;
                true
            }
            Some(placeholder)
                if self.adversary.race_placeholder_mutation
                    && placeholder.owner == KOwner::StrataPlaceholder
                    && kani::any() =>
            {
                state.faults_remaining -= 1;
                self.mutate_slot(state, SlotId::From, placeholder);
                state.to_raced_since_last_stat = true;
                true
            }
            _ => false,
        }
    }

    fn maybe_race_from(&self, state: &mut KState) {
        if self.maybe_race_ci_from(state) {
            return;
        }
        if self.extra.race_from_arrival && state.from.is_none() && kani::any() {
            state.faults_remaining -= 1;
            let arrival = state.new_slot(NewSlotArgs {
                kind: FileType::RegularFile,
                owner: KOwner::AdversaryArrival,
                size: 42,
                nlink: 1,
                is_source_data: false,
                birth_times: self.profile.birth_times,
                mode: None,
            });
            state.from = Some(arrival);
            return;
        }
        if self.adversary.race_source_swap
            && !state.source_moved_by_adversary
            && let Some(old) = state.from
            && old.owner == KOwner::UserSource
            && kani::any()
        {
            state.faults_remaining -= 1;
            state.source_moved_by_adversary = true;
            let kind = state.source_kind;
            let mut replacement = state.new_slot(NewSlotArgs {
                kind,
                owner: KOwner::AdversaryReplacedSource,
                size: match kind {
                    FileType::RegularFile => 55,
                    FileType::Symlink => 1,
                    _ => 0,
                },
                nlink: 1,
                is_source_data: false,
                birth_times: self.profile.birth_times,
                mode: Some(old.mode),
            });
            if self.extra.made_up_births
                && self.profile.inode_numbers == KInodeNumbers::Renewed
                && kind == FileType::RegularFile
                && kani::any()
            {
                replacement.reported_ino = old.reported_ino;
                replacement.birth = old.birth;
            }
            state.from = Some(replacement);
        }
    }

    fn maybe_race_probe(&self, which: Option<SlotId>) -> bool {
        if !self.extra.race_probe_mutation {
            return false;
        }
        let Some(w @ (SlotId::Probe0 | SlotId::Probe1)) = which else {
            return false;
        };
        let mut state = self.state.borrow_mut();
        if state.faults_remaining == 0 {
            return false;
        }
        if let Some(p) = state.slot(w)
            && p.owner == KOwner::StrataPlaceholder
            && kani::any()
        {
            state.faults_remaining -= 1;
            self.mutate_slot(&mut state, w, p);
            return true;
        }
        false
    }

    fn maybe_race_parked(&self, touches_parked: bool) {
        if !self.extra.race_parked_swap || !touches_parked {
            return;
        }
        let mut state = self.state.borrow_mut();
        if state.faults_remaining == 0 || state.source_moved_by_adversary || !kani::any::<bool>() {
            return;
        }
        let Some(old) = state.parked else {
            return;
        };
        if old.owner != KOwner::UserSource {
            return;
        }
        state.faults_remaining -= 1;
        state.source_moved_by_adversary = true;
        let kind = old.kind;
        let mut replacement = state.new_slot(NewSlotArgs {
            kind,
            owner: KOwner::AdversaryReplacedSource,
            size: match kind {
                FileType::RegularFile => 55,
                FileType::Symlink => 1,
                _ => 0,
            },
            nlink: 1,
            is_source_data: false,
            birth_times: self.profile.birth_times,
            mode: Some(old.mode),
        });
        if self.extra.made_up_births
            && self.profile.inode_numbers == KInodeNumbers::Renewed
            && kind == FileType::RegularFile
            && kani::any()
        {
            replacement.reported_ino = old.reported_ino;
            replacement.birth = old.birth;
        }
        state.parked = Some(replacement);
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

    fn check_rename_flags(&self, flags: RenameFlags) -> Result<(), Errno> {
        if flags.contains(RenameFlags::NOREPLACE) {
            match self.profile.no_replace {
                KNoReplace::Supported => {}
                KNoReplace::Enosys => return Err(Errno::NOSYS),
                KNoReplace::Eopnotsupp => return Err(Errno::OPNOTSUPP),
                KNoReplace::Einval => return Err(Errno::INVAL),
            }
        }
        Ok(())
    }

    fn check_overwrite_target(
        &self,
        src: KSlot,
        dst: KSlot,
        flags: RenameFlags,
    ) -> Result<(), Errno> {
        if flags.contains(RenameFlags::NOREPLACE) {
            return Err(Errno::EXIST);
        }
        let src_dir = src.kind == FileType::Directory;
        let dst_dir = dst.kind == FileType::Directory;
        match (src_dir, dst_dir) {
            (true, false) => Err(Errno::NOTDIR),
            (false, true) => Err(Errno::ISDIR),
            (true, true) => match self.profile.over_empty_dir {
                KOverEmptyDir::Supported if !dst.dir_non_empty => Ok(()),
                KOverEmptyDir::Supported | KOverEmptyDir::NotEmpty => Err(Errno::NOTEMPTY),
                KOverEmptyDir::Eperm => Err(Errno::PERM),
            },
            (false, false) => {
                if self.extra.refuse_rename_over_file {
                    Err(Errno::PERM)
                } else {
                    Ok(())
                }
            }
        }
    }

    fn exec_exchange(
        &self,
        state: &mut KState,
        from: PlaceEntry<'_, u8>,
        to: PlaceEntry<'_, u8>,
    ) -> Result<Option<KSlot>, Errno> {
        match self.extra.exchange {
            KExchange::Supported => {}
            KExchange::Unsupported => return Err(Errno::OPNOTSUPP),
            KExchange::Denied => return Err(Errno::PERM),
        }
        let from_which =
            which_slot(from.dir, from.name, self.extra.case_insensitive).ok_or(Errno::NOENT)?;
        let to_which =
            which_slot(to.dir, to.name, self.extra.case_insensitive).ok_or(Errno::NOENT)?;
        let mut src = state.slot(from_which).ok_or(Errno::NOENT)?;
        let mut dst = state.slot(to_which).ok_or(Errno::NOENT)?;
        if from_which == to_which {
            return Ok(None);
        }
        if self.extra.readonly_dir_refuses_move && from.dir != to.dir {
            let src_locked = src.kind == FileType::Directory && src.mode & 0o200 == 0;
            let dst_locked = dst.kind == FileType::Directory && dst.mode & 0o200 == 0;
            if src_locked || dst_locked {
                return Err(Errno::ACCESS);
            }
        }
        if self.extra.renew_ino_on_rename && kani::any() {
            src.reported_ino = state.alloc_ino();
        }
        if self.extra.renew_ino_on_rename && kani::any() {
            dst.reported_ino = state.alloc_ino();
        }
        state.set_slot(from_which, Some(dst));
        state.set_slot(to_which, Some(src));
        state.record_slot_name(from.dir, from_which, from.name, self.extra.case_insensitive);
        state.record_slot_name(to.dir, to_which, to.name, self.extra.case_insensitive);
        Ok(None)
    }

    fn exec_rename(
        &self,
        state: &mut KState,
        from: PlaceEntry<'_, u8>,
        to: PlaceEntry<'_, u8>,
        flags: RenameFlags,
    ) -> Result<Option<KSlot>, Errno> {
        if flags.contains(RenameFlags::EXCHANGE) {
            return self.exec_exchange(state, from, to);
        }
        self.check_rename_flags(flags)?;
        let from_which =
            which_slot(from.dir, from.name, self.extra.case_insensitive).ok_or(Errno::NOENT)?;
        let mut src = state.slot(from_which).ok_or(Errno::NOENT)?;
        if src.kind == FileType::Directory && state.into_itself && to.dir == DIR_CHILD {
            return Err(Errno::INVAL);
        }
        if self.extra.readonly_dir_refuses_move
            && src.kind == FileType::Directory
            && src.mode & 0o200 == 0
            && from.dir != to.dir
        {
            return Err(Errno::ACCESS);
        }
        let to_which =
            which_slot(to.dir, to.name, self.extra.case_insensitive).ok_or(Errno::INVAL)?;
        if self.extra.stale_alias_cache && state.stale_alias_active && to_which == SlotId::From {
            return Err(Errno::EXIST);
        }
        if let Some(dst) = state.slot(to_which) {
            if from_which == to_which || src.canon_id == dst.canon_id {
                return if flags.contains(RenameFlags::NOREPLACE) {
                    Err(Errno::EXIST)
                } else {
                    Ok(None)
                };
            }
            self.check_overwrite_target(src, dst, flags)?;
        }
        if self.extra.renew_ino_on_rename && kani::any() {
            src.reported_ino = state.alloc_ino();
        }
        let destroyed = state.drop_entry(to_which, self.profile.reuse_freed_ino);
        state.set_slot(to_which, Some(src));
        state.set_slot(from_which, None);
        if self.extra.stale_alias_cache
            && self.extra.case_insensitive
            && from_which == SlotId::From
            && to_which == SlotId::Parked
        {
            state.stale_alias_active = true;
        }
        state.record_slot_name(to.dir, to_which, to.name, self.extra.case_insensitive);
        Ok(destroyed)
    }

    fn exec_link(
        &self,
        state: &mut KState,
        from: PlaceEntry<'_, u8>,
        to: PlaceEntry<'_, u8>,
    ) -> Result<(), Errno> {
        let from_which =
            which_slot(from.dir, from.name, self.extra.case_insensitive).ok_or(Errno::NOENT)?;
        let mut src = state.slot(from_which).ok_or(Errno::NOENT)?;
        match self.profile.hard_links {
            KHardLinks::Unsupported => return Err(Errno::OPNOTSUPP),
            KHardLinks::RefusedForSourceOnly if src.owner != KOwner::StrataPlaceholder => {
                return Err(Errno::PERM);
            }
            _ => {}
        }
        if src.kind == FileType::Directory {
            return Err(Errno::PERM);
        }
        let to_which =
            which_slot(to.dir, to.name, self.extra.case_insensitive).ok_or(Errno::INVAL)?;
        if (self.extra.stale_alias_cache && state.stale_alias_active && to_which == SlotId::From)
            || state.slot(to_which).is_some()
        {
            return Err(Errno::EXIST);
        }
        if self.profile.hard_links == KHardLinks::BrokenIdentity {
            let mut fake = state.new_slot(NewSlotArgs {
                kind: src.kind,
                owner: src.owner,
                size: src.size,
                nlink: 1,
                is_source_data: src.is_source_data,
                birth_times: false,
                mode: Some(src.mode),
            });
            fake.birth = src.birth;
            state.set_slot(to_which, Some(fake));
        } else {
            src.nlink += 1;
            state.set_nlink_for_canon(src.canon_id, src.nlink);
            state.set_slot(to_which, Some(src));
        }
        state.record_slot_name(to.dir, to_which, to.name, self.extra.case_insensitive);
        Ok(())
    }

    fn exec_unlink(
        &self,
        state: &mut KState,
        which: Option<SlotId>,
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
        if is_dir && (slot.dir_non_empty || state.originals_has_parked(w)) {
            return Err(Errno::NOTEMPTY);
        }
        Ok(state.drop_entry(w, self.profile.reuse_freed_ino))
    }
}

impl<O: StepObserver> PlacementFs for KaniFs<O> {
    type Dir<'a> = u8;
    type OwnedDir = u8;
    type CreatedFile = KSlot;
    type Pin = u8;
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
        let from_which = which_slot(from.dir, from.name, self.extra.case_insensitive);
        let to_which = which_slot(to.dir, to.name, self.extra.case_insensitive);
        let touches_from = from_which == Some(SlotId::From) || to_which == Some(SlotId::From);
        let touches_to = from_which == Some(SlotId::To) || to_which == Some(SlotId::To);
        let touches_parked = from_which == Some(SlotId::Parked) || to_which == Some(SlotId::Parked);
        self.maybe_inject_race(touches_from, touches_to);
        let _ = self.maybe_race_probe(from_which);
        let probe_to_raced_now = self.maybe_race_probe(to_which);
        self.maybe_race_parked(touches_parked);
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
        let is_target_slot = to_which == Some(SlotId::To)
            || (self.extra.case_insensitive && to_which == Some(SlotId::From));
        let is_reserved_rename = flags.is_empty()
            && ((is_target_slot && raced)
                || (matches!(to_which, Some(SlotId::Probe0 | SlotId::Probe1))
                    && probe_to_raced_now));
        if touches_to || (self.extra.case_insensitive && touches_from) {
            state.to_raced_since_last_stat = false;
        }
        self.notify_step(
            &state,
            KStepEvent {
                destroyed,
                is_reserved_rename,
                is_unlink_toctou: false,
                chmod_canon: None,
            },
        );
        result
    }

    fn link(&self, from: PlaceEntry<'_, u8>, to: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        let from_which = which_slot(from.dir, from.name, self.extra.case_insensitive);
        let to_which = which_slot(to.dir, to.name, self.extra.case_insensitive);
        let touches_from = from_which == Some(SlotId::From) || to_which == Some(SlotId::From);
        let touches_to = from_which == Some(SlotId::To) || to_which == Some(SlotId::To);
        let touches_parked = from_which == Some(SlotId::Parked) || to_which == Some(SlotId::Parked);
        self.maybe_inject_race(touches_from, touches_to);
        let _ = self.maybe_race_probe(from_which);
        let _ = self.maybe_race_probe(to_which);
        self.maybe_race_parked(touches_parked);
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
        if touches_to {
            state.to_raced_since_last_stat = false;
        }
        if matches!(to_which, Some(SlotId::Probe0 | SlotId::Probe1)) && result.is_ok() {
            state.probe_link_stat_pending = true;
        }
        self.notify_step(&state, KStepEvent::none());
        result
    }

    fn unlink(&self, at: PlaceEntry<'_, u8>, flags: AtFlags) -> Result<(), Errno> {
        let which = which_slot(at.dir, at.name, self.extra.case_insensitive);
        let touches_to = which == Some(SlotId::To);
        self.maybe_inject_race(which == Some(SlotId::From), touches_to);
        let probe_raced_now = self.maybe_race_probe(which);
        self.maybe_race_parked(which == Some(SlotId::Parked));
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
        let is_target_slot =
            touches_to || (self.extra.case_insensitive && which == Some(SlotId::From));
        let is_unlink_toctou = (is_target_slot && raced) || probe_raced_now;
        if is_target_slot {
            state.to_raced_since_last_stat = false;
        }
        self.notify_step(
            &state,
            KStepEvent {
                destroyed,
                is_reserved_rename: false,
                is_unlink_toctou,
                chmod_canon: None,
            },
        );
        result
    }

    fn mkdir(&self, at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<(), Errno> {
        let which = which_slot(at.dir, at.name, self.extra.case_insensitive);
        let touches_to = which == Some(SlotId::To);
        self.maybe_inject_race(false, touches_to);
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let result = if fault == 2 {
            Err(Errno::IO)
        } else {
            let applied = match which {
                None => Err(Errno::INVAL),
                Some(w)
                    if (self.extra.stale_alias_cache
                        && state.stale_alias_active
                        && w == SlotId::From)
                        || state.slot(w).is_some() =>
                {
                    Err(Errno::EXIST)
                }
                Some(w) => {
                    let owner = if matches!(w, SlotId::Originals0 | SlotId::Originals1) {
                        KOwner::StrataOriginals
                    } else {
                        KOwner::StrataPlaceholder
                    };
                    let placeholder = state.new_slot(NewSlotArgs {
                        kind: FileType::Directory,
                        owner,
                        size: 0,
                        nlink: 1,
                        is_source_data: false,
                        birth_times: self.profile.birth_times,
                        mode: None,
                    });
                    state.set_slot(w, Some(placeholder));
                    state.record_slot_name(at.dir, w, at.name, self.extra.case_insensitive);
                    Ok(())
                }
            };
            if applied.is_ok() && fault == 1 {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        if touches_to {
            state.to_raced_since_last_stat = false;
        }
        self.notify_step(&state, KStepEvent::none());
        result
    }

    fn symlink(&self, target: &OsStr, at: PlaceEntry<'_, u8>) -> Result<(), Errno> {
        let which = which_slot(at.dir, at.name, self.extra.case_insensitive);
        let touches_to = which == Some(SlotId::To);
        self.maybe_inject_race(false, touches_to);
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let result = if fault == 2 {
            Err(Errno::IO)
        } else {
            let applied = match which {
                None => Err(Errno::INVAL),
                Some(w)
                    if (self.extra.stale_alias_cache
                        && state.stale_alias_active
                        && w == SlotId::From)
                        || state.slot(w).is_some() =>
                {
                    Err(Errno::EXIST)
                }
                Some(w) => {
                    let link = state.new_slot(NewSlotArgs {
                        kind: FileType::Symlink,
                        owner: KOwner::UserSource,
                        size: target.as_encoded_bytes().len() as u64,
                        nlink: 1,
                        is_source_data: target.as_encoded_bytes() == b"L",
                        birth_times: self.profile.birth_times,
                        mode: None,
                    });
                    state.set_slot(w, Some(link));
                    state.record_slot_name(at.dir, w, at.name, self.extra.case_insensitive);
                    Ok(())
                }
            };
            if applied.is_ok() && fault == 1 {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        if touches_to {
            state.to_raced_since_last_stat = false;
        }
        self.notify_step(&state, KStepEvent::none());
        result
    }

    fn readlink(&self, at: PlaceEntry<'_, u8>) -> Result<OsString, Errno> {
        let mut state = self.state.borrow_mut();
        let slot = which_slot(at.dir, at.name, self.extra.case_insensitive)
            .and_then(|w| state.slot(w))
            .ok_or(Errno::NOENT)?;
        if slot.kind != FileType::Symlink {
            return Err(Errno::INVAL);
        }
        if slot.is_source_data {
            state.source_readlink_captured = true;
        }
        Ok(OsString::from(if slot.is_source_data { "L" } else { "R" }))
    }

    fn stat(&self, at: PlaceEntry<'_, u8>, force_sync: bool) -> Result<EntryStat, Errno> {
        let which = which_slot(at.dir, at.name, self.extra.case_insensitive);
        self.maybe_inject_race(which == Some(SlotId::From), which == Some(SlotId::To));
        self.maybe_race_probe(which);
        self.maybe_race_parked(which == Some(SlotId::Parked));
        let mut state = self.state.borrow_mut();
        let first_probe_link_stat = matches!(which, Some(SlotId::Probe0 | SlotId::Probe1))
            && force_sync
            && state.probe_link_stat_pending;
        if matches!(which, Some(SlotId::Probe0 | SlotId::Probe1)) && force_sync {
            state.probe_link_stat_pending = false;
        }
        if self.extra.stat_io_error && state.faults_remaining > 0 {
            let allow_fault =
                !self.extra.stat_io_error_non_final_only || !force_sync || first_probe_link_stat;
            if allow_fault && kani::any() {
                state.faults_remaining -= 1;
                return Err(Errno::IO);
            }
        }
        if which == Some(SlotId::To) || (self.extra.case_insensitive && which == Some(SlotId::From))
        {
            state.to_raced_since_last_stat = false;
        }
        if self.extra.stale_to_cache && which == Some(SlotId::To) && state.faults_remaining > 0 {
            if let Some(cached) = state.to {
                state.faults_remaining -= 1;
                let _ = state.drop_entry(SlotId::To, self.profile.reuse_freed_ino);
                if !force_sync {
                    return Ok(KState::stat_slot(cached));
                }
                return Err(Errno::NOENT);
            }
        }
        if self.extra.stale_alias_cache && which == Some(SlotId::From) {
            if force_sync {
                state.stale_alias_active = false;
            } else if state.stale_alias_active
                && let Some(parked) = state.parked
            {
                return Ok(KState::stat_slot(parked));
            }
        }
        let slot = which.and_then(|w| state.slot(w)).ok_or(Errno::NOENT)?;
        let mut stat = KState::stat_slot(slot);
        if self.extra.case_insensitive
            && self.extra.alias_distinct_ino
            && which == Some(SlotId::From)
        {
            let bytes = at.name.as_encoded_bytes();
            let lookup_upper = bytes.len() == 1 && bytes[0] == b'S';
            if lookup_upper != state.from_upper {
                stat.identity.inode = stat.identity.inode.wrapping_add(1_000_000);
            }
        }
        Ok(stat)
    }

    fn stat_dir(&self, dir: u8) -> Result<EntryStat, Errno> {
        let state = self.state.borrow();
        match dir {
            DIR_ROOT => Ok(fixed_dir_stat(1)),
            DIR_CHILD => Ok(fixed_dir_stat(2)),
            other => state
                .resolve_dir_slot(other)
                .and_then(|w| state.slot(w))
                .map(KState::stat_slot)
                .ok_or(Errno::BADF),
        }
    }

    fn stat_file(&self, file: &KSlot) -> Result<EntryStat, Errno> {
        if self.extra.stat_io_error {
            let mut state = self.state.borrow_mut();
            if state.faults_remaining > 0 && kani::any() {
                state.faults_remaining -= 1;
                return Err(Errno::IO);
            }
        }
        Ok(KState::stat_slot(*file))
    }

    fn pin_entry(&self, at: PlaceEntry<'_, u8>) -> Result<u8, Errno> {
        let which = which_slot(at.dir, at.name, self.extra.case_insensitive);
        self.maybe_inject_race(which == Some(SlotId::From), which == Some(SlotId::To));
        self.maybe_race_parked(which == Some(SlotId::Parked));
        let state = self.state.borrow();
        let slot = which.and_then(|w| state.slot(w)).ok_or(Errno::NOENT)?;
        Ok(slot.canon_id)
    }

    fn stat_pin(&self, pin: &u8) -> Result<EntryStat, Errno> {
        let state = self.state.borrow();
        state
            .find_slot_by_canon(*pin)
            .and_then(|w| state.slot(w))
            .map(KState::stat_slot)
            .ok_or(Errno::NOENT)
    }

    fn open_parent(&self, dir: u8) -> Result<u8, Errno> {
        Ok(match dir {
            DIR_CHILD => DIR_SOURCE,
            DIR_SOURCE | DIR_ROOT | DIR_ORIGINALS_0 | DIR_ORIGINALS_1 => DIR_ROOT,
            _ => return Err(Errno::BADF),
        })
    }

    fn create_exclusive(&self, at: PlaceEntry<'_, u8>, _mode: Mode) -> Result<KSlot, Errno> {
        let which = which_slot(at.dir, at.name, self.extra.case_insensitive);
        let touches_to = which == Some(SlotId::To);
        self.maybe_inject_race(false, touches_to);
        let fault = self.choose_lost_reply();
        let mut state = self.state.borrow_mut();
        let result = if fault == 2 {
            Err(Errno::IO)
        } else {
            let applied = match which {
                None => Err(Errno::INVAL),
                Some(w)
                    if (self.extra.stale_alias_cache
                        && state.stale_alias_active
                        && w == SlotId::From)
                        || state.slot(w).is_some() =>
                {
                    Err(Errno::EXIST)
                }
                Some(w) => {
                    let placeholder = state.new_slot(NewSlotArgs {
                        kind: FileType::RegularFile,
                        owner: KOwner::StrataPlaceholder,
                        size: 0,
                        nlink: 1,
                        is_source_data: false,
                        birth_times: self.profile.birth_times,
                        mode: None,
                    });
                    state.set_slot(w, Some(placeholder));
                    state.record_slot_name(at.dir, w, at.name, self.extra.case_insensitive);
                    Ok(placeholder)
                }
            };
            if applied.is_ok() && fault == 1 {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        if touches_to {
            state.to_raced_since_last_stat = false;
        }
        self.notify_step(&state, KStepEvent::none());
        result
    }

    fn dir_is_empty(&self, dir: PlaceEntry<'_, u8>) -> Result<bool, Errno> {
        let state = self.state.borrow();
        let which =
            which_slot(dir.dir, dir.name, self.extra.case_insensitive).ok_or(Errno::NOENT)?;
        let slot = state.slot(which).ok_or(Errno::NOENT)?;
        if slot.kind != FileType::Directory {
            return Err(Errno::NOTDIR);
        }
        if state.originals_has_parked(which) {
            return Ok(false);
        }
        Ok(!slot.dir_non_empty)
    }

    fn dir_contains_name(&self, dir: u8, name: &OsStr) -> Result<bool, Errno> {
        let state = self.state.borrow();
        let Some(which) = which_slot(dir, name, self.extra.case_insensitive) else {
            return Ok(false);
        };
        if state.slot(which).is_none() {
            return Ok(false);
        }
        let bytes = name.as_encoded_bytes();
        let is_byte = |ch: u8| bytes.len() == 1 && bytes[0] == ch;
        let exact = match which {
            SlotId::From => is_byte(if state.from_upper { b'S' } else { b's' }),
            SlotId::To => is_byte(if state.to_is_upper_s { b'S' } else { b't' }),
            SlotId::Parked => {
                state.parked_in == dir && is_byte(if state.parked_is_t { b't' } else { b's' })
            }
            _ => true,
        };
        Ok(exact)
    }

    fn fresh_hidden_name(&self, hidden: HiddenName, attempt: usize) -> OsString {
        let name = match (hidden, attempt) {
            (HiddenName::Originals, 0) => "o0",
            (HiddenName::Originals, _) => "o1",
            (_, 0) => "p0",
            (_, _) => "p1",
        };
        OsString::from(name)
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
        dir: u8,
        renames: bool,
        links: bool,
        folders: bool,
    ) -> Result<Probed, Errno> {
        if self.extra.real_probe {
            return probe_with(self, dir, renames, links, folders);
        }
        let no_replace = renames.then_some(self.profile.no_replace == KNoReplace::Supported);
        let (hard_links, links_keep_numbers) = if links {
            match self.profile.hard_links {
                KHardLinks::Supported | KHardLinks::RefusedForSourceOnly => (Some(true), true),
                KHardLinks::Unsupported | KHardLinks::BrokenIdentity => (Some(false), false),
            }
        } else {
            (None, false)
        };
        let no_replace_refused = no_replace == Some(false)
            || (!renames && self.state.borrow().caps.no_replace == Some(false));
        let rename_over_file = (links && hard_links == Some(false) && no_replace_refused)
            .then_some(!self.extra.refuse_rename_over_file);
        let rename_over_empty_directory = if folders {
            match self.profile.over_empty_dir {
                KOverEmptyDir::Supported => Some(true),
                KOverEmptyDir::NotEmpty => Some(false),
                KOverEmptyDir::Eperm => None,
            }
        } else {
            None
        };
        Ok(Probed {
            no_replace,
            hard_links,
            rename_over_file,
            rename_over_empty_directory,
            links_keep_numbers,
        })
    }
}

impl<O: StepObserver> AsideFs for KaniFs<O> {
    fn open_beneath(&self, dir: u8, name: &OsStr) -> Result<u8, PlaceError> {
        let which = which_slot(dir, name, self.extra.case_insensitive);
        self.maybe_inject_race(which == Some(SlotId::From), which == Some(SlotId::To));
        self.maybe_race_parked(which == Some(SlotId::Parked));
        let mut state = self.state.borrow_mut();
        let which = which.ok_or(PlaceError::Io(Errno::NOENT))?;
        let slot = state.slot(which).ok_or(PlaceError::Io(Errno::NOENT))?;
        if slot.kind != FileType::Directory {
            return Err(PlaceError::Io(Errno::NOTDIR));
        }
        let handle = match which {
            SlotId::Originals0 => DIR_ORIGINALS_0,
            SlotId::Originals1 => DIR_ORIGINALS_1,
            SlotId::From | SlotId::To | SlotId::Parked => {
                return Ok(DIR_PINNED_BASE + slot.canon_id);
            }
            SlotId::Probe0 | SlotId::Probe1 => return Err(PlaceError::Io(Errno::NOENT)),
        };
        state.pin_dir_handle(handle, slot.canon_id);
        Ok(handle)
    }

    fn open_dir(&self, at: PlaceEntry<'_, u8>) -> Result<u8, Errno> {
        let which = which_slot(at.dir, at.name, self.extra.case_insensitive);
        self.maybe_inject_race(which == Some(SlotId::From), which == Some(SlotId::To));
        self.maybe_race_parked(which == Some(SlotId::Parked));
        let state = self.state.borrow();
        let which = which.ok_or(Errno::NOENT)?;
        let slot = state.slot(which).ok_or(Errno::NOENT)?;
        if slot.kind != FileType::Directory {
            return Err(Errno::NOTDIR);
        }
        if matches!(which, SlotId::Probe0 | SlotId::Probe1) {
            return Err(Errno::NOENT);
        }
        Ok(DIR_PINNED_BASE + slot.canon_id)
    }

    fn chmod_dir(&self, dir: u8, mode: u32) -> Result<(), Errno> {
        if !self.extra.readonly_dir_refuses_move && !self.adversary.unlink_io_error {
            return Err(Errno::ACCESS);
        }
        let mut state = self.state.borrow_mut();
        let which = state.resolve_dir_slot(dir).ok_or(Errno::BADF)?;
        let mut slot = state.slot(which).ok_or(Errno::BADF)?;
        slot.mode = mode & 0o7777;
        state.set_slot(which, Some(slot));
        self.notify_step(
            &state,
            KStepEvent {
                chmod_canon: Some(slot.canon_id),
                ..KStepEvent::none()
            },
        );
        Ok(())
    }

    fn remove_originals_dir(&self, dir: u8, name: &OsStr, held: u8) -> Result<(), Refused> {
        let mut state = self.state.borrow_mut();
        let which = which_slot(dir, name, self.extra.case_insensitive)
            .ok_or(Refused::Changed(Errno::NOENT))?;
        let named = state.slot(which).ok_or(Refused::Changed(Errno::NOENT))?;
        let held_slot = state
            .resolve_dir_slot(held)
            .and_then(|w| state.slot(w))
            .ok_or(Refused::Changed(Errno::NOENT))?;
        if KState::stat_slot(named).identity != KState::stat_slot(held_slot).identity {
            return Err(Refused::Changed(Errno::NOENT));
        }
        if state.originals_has_parked(which) || named.dir_non_empty {
            return Err(Refused::Os(Errno::NOTEMPTY));
        }
        if self.extra.remove_originals_fails && state.faults_remaining > 0 && kani::any() {
            state.faults_remaining -= 1;
            return Err(Refused::StillOpen(Errno::NOTEMPTY));
        }
        let destroyed = state.drop_entry(which, self.profile.reuse_freed_ino);
        self.notify_step(
            &state,
            KStepEvent {
                destroyed,
                is_reserved_rename: false,
                is_unlink_toctou: false,
                chmod_canon: None,
            },
        );
        Ok(())
    }

    fn exchange_fs_allowed(&self, _dir: u8) -> bool {
        self.extra.exchange_fs_allowed
    }

    fn visit_dir_names(
        &self,
        dir: u8,
        visit: &mut dyn FnMut(&OsStr) -> ControlFlow<()>,
    ) -> Result<(), Errno> {
        let state = self.state.borrow();
        if matches!(dir, DIR_ORIGINALS_0 | DIR_ORIGINALS_1) {
            if state.parked.is_some() && state.parked_in == dir {
                let name = if state.parked_is_t { "t" } else { "s" };
                let _ = visit(OsStr::new(name));
            }
            return Ok(());
        }
        if !matches!(dir, DIR_ROOT | DIR_CHILD) {
            return Err(Errno::BADF);
        }
        let from_name = if state.from_listed_short {
            "a~1"
        } else if state.from_upper {
            "S"
        } else {
            "s"
        };
        let to_name = if state.to_is_upper_s { "S" } else { "t" };
        let mut emit = |present: bool, name: &str| present && visit(OsStr::new(name)).is_break();
        let _ = emit(state.from.is_some(), from_name)
            || emit(state.to.is_some(), to_name)
            || emit(state.originals_0.is_some(), "o0")
            || emit(state.originals_1.is_some(), "o1")
            || emit(state.probe_0.is_some(), "p0")
            || emit(state.probe_1.is_some(), "p1");
        Ok(())
    }
}
