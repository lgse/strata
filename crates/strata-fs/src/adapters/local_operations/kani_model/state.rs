// SPDX-License-Identifier: MIT

//! Flat scalar-slot state and directory/slot helpers for the shared Kani model.

use std::ffi::OsStr;

use rustix::fs::FileType;

use super::profile::KOwner;
use crate::adapters::{
    local_operations::{fs_ops::EntryStat, native_fs::LocalFileIdentity},
    volume::MountCapabilities,
};

pub(in crate::adapters::local_operations) const DIR_ROOT: u8 = 0;
pub(in crate::adapters::local_operations) const DIR_SOURCE: u8 = 1;
pub(in crate::adapters::local_operations) const DIR_CHILD: u8 = 2;
pub(in crate::adapters::local_operations) const DIR_ORIGINALS_0: u8 = 3;
pub(in crate::adapters::local_operations) const DIR_ORIGINALS_1: u8 = 4;
pub(in crate::adapters::local_operations) const DIR_OPENED_FROM: u8 = 5;
pub(in crate::adapters::local_operations) const DIR_OPENED_TO: u8 = 6;
pub(in crate::adapters::local_operations) const DIR_OPENED_PARKED: u8 = 7;
/// Base tag for immutable per-inode directory handles (`DIR_PINNED_BASE + canon_id`).
pub(super) const DIR_PINNED_BASE: u8 = 16;

#[derive(Clone, Copy, Debug)]
pub(in crate::adapters::local_operations) struct KSlot {
    /// Ground-truth canonical inode identity (distinct per created object).
    pub canon_id: u8,
    /// Inode number reported by `stat` (may be reused or altered on broken links).
    pub reported_ino: u64,
    pub kind: FileType,
    pub owner: KOwner,
    pub mode: u32,
    pub size: u64,
    pub birth: Option<(i64, u32)>,
    pub nlink: u8,
    pub is_source_data: bool,
    pub dir_non_empty: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::adapters::local_operations) enum SlotId {
    From,
    To,
    Originals0,
    Originals1,
    Parked,
    Probe0,
    Probe1,
}

pub(in crate::adapters::local_operations) struct KState {
    pub from: Option<KSlot>,
    pub to: Option<KSlot>,
    pub originals_0: Option<KSlot>,
    pub originals_1: Option<KSlot>,
    pub parked: Option<KSlot>,
    pub probe_0: Option<KSlot>,
    pub probe_1: Option<KSlot>,
    /// Tracks whether `from` is listed as `"S"` (true) or `"s"` (false) on case-insensitive mounts.
    pub from_upper: bool,
    /// When true, `visit_dir_names` lists `from` under a non-case-matching alias spelling (`"a~1"`).
    pub from_listed_short: bool,
    /// Models SMB's stale alias lookup cache after `from` is moved aside until `stat(to, true)`.
    pub stale_alias_active: bool,
    /// Tracks whether `to` was written under `"S"` (true) rather than `"t"` (false).
    pub to_is_upper_s: bool,
    /// Which originals directory handle currently holds `parked` (`DIR_ORIGINALS_0` or `DIR_ORIGINALS_1`).
    pub parked_in: u8,
    /// Tracks whether `parked` was stored under `"t"` (true) rather than `"s"` (false).
    pub parked_is_t: bool,
    /// Pinned inode `canon_id`s for open directory handles (modeling open dir fds).
    pub opened_from_canon: Option<u8>,
    pub opened_to_canon: Option<u8>,
    pub opened_parked_canon: Option<u8>,
    pub originals_0_canon: Option<u8>,
    pub originals_1_canon: Option<u8>,
    pub other_hardlink: bool,
    pub into_itself: bool,
    pub source_kind: FileType,
    pub preexisting_target_canon: Option<u8>,
    pub allow_reserved_window: bool,
    pub source_moved_by_adversary: bool,
    pub source_readlink_captured: bool,
    pub to_raced_since_last_stat: bool,
    pub probe_link_stat_pending: bool,
    pub caps: MountCapabilities,
    pub faults_remaining: u8,
    pub next_canon: u8,
    pub next_ino: u64,
    pub next_birth: i64,
    pub freed_ino: Option<u64>,
}

pub(super) struct NewSlotArgs {
    pub kind: FileType,
    pub owner: KOwner,
    pub size: u64,
    pub nlink: u8,
    pub is_source_data: bool,
    pub birth_times: bool,
    pub mode: Option<u32>,
}

pub(super) fn which_slot(dir: u8, name: &OsStr, case_insensitive: bool) -> Option<SlotId> {
    if matches!(dir, DIR_ORIGINALS_0 | DIR_ORIGINALS_1) {
        return Some(SlotId::Parked);
    }
    if !matches!(dir, DIR_ROOT | DIR_CHILD) {
        return None;
    }
    let bytes = name.as_encoded_bytes();
    match bytes.len() {
        1 => match bytes[0] {
            b's' => Some(SlotId::From),
            b'S' if case_insensitive => Some(SlotId::From),
            b'S' | b't' => Some(SlotId::To),
            _ => None,
        },
        2 => match (bytes[0], bytes[1]) {
            (b't', b'.') => Some(SlotId::To),
            (b'o', b'0') => Some(SlotId::Originals0),
            (b'o', b'1') => Some(SlotId::Originals1),
            (b'p', b'0') => Some(SlotId::Probe0),
            (b'p', b'1') => Some(SlotId::Probe1),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn fixed_dir_stat(inode: u64) -> EntryStat {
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

impl KState {
    pub(super) fn alloc_ino(&mut self) -> u64 {
        let ino = self.next_ino;
        self.next_ino += 1;
        ino
    }

    pub(super) fn new_slot(&mut self, args: NewSlotArgs) -> KSlot {
        let canon_id = self.next_canon;
        self.next_canon += 1;
        let reported_ino = self.freed_ino.take().unwrap_or_else(|| self.alloc_ino());
        let birth = if args.birth_times {
            let b = self.next_birth;
            self.next_birth += 1;
            Some((b, 0))
        } else {
            None
        };
        let default_mode = if args.kind == FileType::Directory {
            0o700
        } else {
            0o600
        };
        KSlot {
            canon_id,
            reported_ino,
            kind: args.kind,
            owner: args.owner,
            mode: args.mode.unwrap_or(default_mode),
            size: args.size,
            birth,
            nlink: args.nlink,
            is_source_data: args.is_source_data,
            dir_non_empty: false,
        }
    }

    pub(in crate::adapters::local_operations) fn slot(&self, which: SlotId) -> Option<KSlot> {
        match which {
            SlotId::From => self.from,
            SlotId::To => self.to,
            SlotId::Originals0 => self.originals_0,
            SlotId::Originals1 => self.originals_1,
            SlotId::Parked => self.parked,
            SlotId::Probe0 => self.probe_0,
            SlotId::Probe1 => self.probe_1,
        }
    }

    pub(in crate::adapters::local_operations) fn set_slot(
        &mut self,
        which: SlotId,
        value: Option<KSlot>,
    ) {
        match which {
            SlotId::From => self.from = value,
            SlotId::To => self.to = value,
            SlotId::Originals0 => self.originals_0 = value,
            SlotId::Originals1 => self.originals_1 = value,
            SlotId::Parked => self.parked = value,
            SlotId::Probe0 => self.probe_0 = value,
            SlotId::Probe1 => self.probe_1 = value,
        }
    }

    pub(in crate::adapters::local_operations) fn stat_slot(slot: KSlot) -> EntryStat {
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
            mode: slot.mode,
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

    fn update_sibling_nlink(&mut self, sibling: SlotId, canon_id: u8, new_nlink: u8) {
        if let Some(mut entry) = self.slot(sibling)
            && entry.canon_id == canon_id
        {
            entry.nlink = new_nlink;
            self.set_slot(sibling, Some(entry));
        }
    }

    pub(super) fn set_nlink_for_canon(&mut self, canon_id: u8, new_nlink: u8) {
        self.update_sibling_nlink(SlotId::From, canon_id, new_nlink);
        self.update_sibling_nlink(SlotId::To, canon_id, new_nlink);
        self.update_sibling_nlink(SlotId::Parked, canon_id, new_nlink);
        self.update_sibling_nlink(SlotId::Probe0, canon_id, new_nlink);
        self.update_sibling_nlink(SlotId::Probe1, canon_id, new_nlink);
    }

    pub(super) fn record_slot_name(
        &mut self,
        dir: u8,
        which: SlotId,
        name: &OsStr,
        case_insensitive: bool,
    ) {
        let bytes = name.as_encoded_bytes();
        let is_byte = |ch: u8| bytes.len() == 1 && bytes[0] == ch;
        match which {
            SlotId::From if case_insensitive => self.from_upper = is_byte(b'S'),
            SlotId::To if !case_insensitive => self.to_is_upper_s = is_byte(b'S'),
            SlotId::Parked => {
                self.parked_in = dir;
                self.parked_is_t = is_byte(b't');
            }
            _ => {}
        }
    }

    pub(super) fn originals_has_parked(&self, which: SlotId) -> bool {
        if self.parked.is_none() {
            return false;
        }
        match which {
            SlotId::Originals0 => self.parked_in == DIR_ORIGINALS_0,
            SlotId::Originals1 => self.parked_in == DIR_ORIGINALS_1,
            _ => false,
        }
    }

    pub(super) fn pin_dir_handle(&mut self, dir: u8, canon_id: u8) {
        match dir {
            DIR_OPENED_FROM => self.opened_from_canon = Some(canon_id),
            DIR_OPENED_TO => self.opened_to_canon = Some(canon_id),
            DIR_OPENED_PARKED => self.opened_parked_canon = Some(canon_id),
            DIR_ORIGINALS_0 => self.originals_0_canon = Some(canon_id),
            DIR_ORIGINALS_1 => self.originals_1_canon = Some(canon_id),
            _ => {}
        }
    }

    pub(super) fn find_slot_by_canon(&self, canon_id: u8) -> Option<SlotId> {
        if self.from.is_some_and(|s| s.canon_id == canon_id) {
            return Some(SlotId::From);
        }
        if self.to.is_some_and(|s| s.canon_id == canon_id) {
            return Some(SlotId::To);
        }
        if self.originals_0.is_some_and(|s| s.canon_id == canon_id) {
            return Some(SlotId::Originals0);
        }
        if self.originals_1.is_some_and(|s| s.canon_id == canon_id) {
            return Some(SlotId::Originals1);
        }
        if self.parked.is_some_and(|s| s.canon_id == canon_id) {
            return Some(SlotId::Parked);
        }
        if self.probe_0.is_some_and(|s| s.canon_id == canon_id) {
            return Some(SlotId::Probe0);
        }
        if self.probe_1.is_some_and(|s| s.canon_id == canon_id) {
            return Some(SlotId::Probe1);
        }
        None
    }

    pub(super) fn resolve_dir_slot(&self, dir: u8) -> Option<SlotId> {
        if dir >= DIR_PINNED_BASE {
            return self.find_slot_by_canon(dir - DIR_PINNED_BASE);
        }
        if dir == DIR_SOURCE {
            return Some(SlotId::From);
        }
        let canon_id = match dir {
            DIR_OPENED_FROM => self.opened_from_canon?,
            DIR_OPENED_TO => self.opened_to_canon?,
            DIR_OPENED_PARKED => self.opened_parked_canon?,
            DIR_ORIGINALS_0 => self.originals_0_canon?,
            DIR_ORIGINALS_1 => self.originals_1_canon?,
            _ => return None,
        };
        self.find_slot_by_canon(canon_id)
    }

    /// Decrements nlink on any surviving link to `canon_id` and returns `Some(slot)` if last link.
    pub(super) fn drop_entry(&mut self, which: SlotId, reuse_freed_ino: bool) -> Option<KSlot> {
        let removed = self.slot(which)?;
        self.set_slot(which, None);
        let new_nlink = removed.nlink.saturating_sub(1);
        match which {
            SlotId::From => {
                self.update_sibling_nlink(SlotId::To, removed.canon_id, new_nlink);
                self.update_sibling_nlink(SlotId::Parked, removed.canon_id, new_nlink);
            }
            SlotId::To => {
                self.update_sibling_nlink(SlotId::From, removed.canon_id, new_nlink);
                self.update_sibling_nlink(SlotId::Parked, removed.canon_id, new_nlink);
            }
            SlotId::Parked => {
                self.update_sibling_nlink(SlotId::From, removed.canon_id, new_nlink);
                self.update_sibling_nlink(SlotId::To, removed.canon_id, new_nlink);
            }
            SlotId::Probe0 => {
                self.update_sibling_nlink(SlotId::Probe1, removed.canon_id, new_nlink);
            }
            SlotId::Probe1 => {
                self.update_sibling_nlink(SlotId::Probe0, removed.canon_id, new_nlink);
            }
            SlotId::Originals0 | SlotId::Originals1 => {}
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

    pub(in crate::adapters::local_operations) fn source_conserved(&self) -> bool {
        self.source_moved_by_adversary
            || self.other_hardlink
            || self.from.is_some_and(|s| s.is_source_data)
            || self.to.is_some_and(|s| s.is_source_data)
            || self.parked.is_some_and(|s| s.is_source_data)
    }
}
