// SPDX-License-Identifier: MIT

//! Pure in-memory adversarial filesystem implementing [`PlacementFs`].
//!
//! Runs the real production `placement::place` code against a deterministic,
//! cloneable directory/inode model with configurable mount quirks, lost RPC
//! replies, and concurrent adversary mutations injected at syscall boundaries.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
};

use rustix::{
    fs::{AtFlags, FileType, Mode, RenameFlags},
    io::Errno,
};

use super::{
    explorer::Decisions,
    invariants::{InitialFacts, RunAudit},
};
use crate::{
    adapters::{
        local_operations::{
            fs_ops::EntryStat,
            native_fs::LocalFileIdentity,
            placement::ops::{PlaceEntry, PlacementFs},
        },
        volume::MountCapabilities,
    },
    model::hidden_names::HiddenName,
    services::{IdentityTraits, InodeNumbers},
};

pub(super) type DirId = u32;
pub(super) const ROOT_DIR: DirId = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Owner {
    UserSource,
    UserPreexistingTarget,
    AdversaryArrival,
    AdversaryReplacedSource,
    StrataPlaceholder,
    StrataProbe,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NoReplaceSupport {
    Supported,
    Enosys,
    Eopnotsupp,
    Einval,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HardLinkSupport {
    Supported,
    Unsupported,
    RefusedForSourceOnly,
    /// `linkat` succeeds on disk but reports a different inode number (sshfs / noserverino).
    BrokenIdentity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OverEmptyDirSupport {
    Supported,
    NotEmpty,
    Eperm,
    /// rclone-style remote FUSE that merges folders instead of failing `ENOTEMPTY`.
    RemoteFuseMerge,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MountProfile {
    pub no_replace: NoReplaceSupport,
    pub hard_links: HardLinkSupport,
    pub over_empty_dir: OverEmptyDirSupport,
    pub inode_numbers: InodeNumbers,
    pub birth_times: bool,
    pub reuse_freed_ino: bool,
    pub cuts_long_names_renamed_over: bool,
    pub renames_folders_in_steps: bool,
    pub initial_caps: MountCapabilities,
}

impl Default for MountProfile {
    fn default() -> Self {
        Self {
            no_replace: NoReplaceSupport::Supported,
            hard_links: HardLinkSupport::Supported,
            over_empty_dir: OverEmptyDirSupport::Supported,
            inode_numbers: InodeNumbers::Kept,
            birth_times: true,
            reuse_freed_ino: false,
            cuts_long_names_renamed_over: false,
            renames_folders_in_steps: false,
            initial_caps: MountCapabilities::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AdversaryConfig {
    pub fault_budget: usize,
    pub race_target_arrival: bool,
    pub race_dir_arrival: bool,
    pub race_placeholder_mutation: bool,
    pub race_source_swap: bool,
    pub lost_reply: bool,
    pub unlink_io_error: bool,
}

#[derive(Clone, Debug)]
struct Inode {
    reported_ino: u64,
    kind: FileType,
    owner: Owner,
    size: u64,
    birth: Option<(i64, u32)>,
    content_tag: u64,
    symlink_target: Option<OsString>,
    dir_id: Option<DirId>,
}

#[derive(Clone, Debug)]
struct DirNode {
    parent: DirId,
    inode_id: u64,
    entries: BTreeMap<OsString, u64>,
}

#[derive(Clone, Debug)]
pub(super) struct FsSnapshot {
    entries: BTreeMap<String, (u64, Owner, FileType, Option<String>)>,
    live_tags: BTreeSet<u64>,
    arrival_tags: BTreeSet<u64>,
    live_symlinks: BTreeSet<String>,
    pub source_moved_by_adversary: bool,
}

impl FsSnapshot {
    pub(super) fn has_tag(&self, tag: u64) -> bool {
        self.live_tags.contains(&tag)
    }

    pub(super) fn has_symlink_to(&self, target: &str) -> bool {
        self.live_symlinks.contains(target)
    }

    pub(super) fn arrival_tags(&self) -> BTreeSet<u64> {
        self.arrival_tags.clone()
    }

    pub(super) fn entry_tag(&self, name: &str) -> Option<u64> {
        self.entries.get(name).map(|(tag, ..)| *tag)
    }

    pub(super) fn entry_has_tag(&self, name: &str, tag: u64) -> bool {
        self.entry_tag(name) == Some(tag)
    }

    pub(super) fn entry_is_symlink_to(&self, name: &str, target: &str) -> bool {
        self.entries.get(name).is_some_and(|(_, _, kind, link)| {
            *kind == FileType::Symlink && link.as_deref() == Some(target)
        })
    }

    pub(super) fn entry_summary(&self, name: &str) -> Option<(u64, Owner, FileType)> {
        self.entries
            .get(name)
            .map(|(tag, owner, kind, _)| (*tag, *owner, *kind))
    }
}

#[derive(Clone, Debug)]
pub(super) struct StepOutcome {
    pub label: String,
    pub is_adversary_action: bool,
    pub is_probe_op: bool,
    pub is_documented_reserved_rename: bool,
    pub is_documented_unlink_toctou: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RaceAction {
    None,
    ArriveFileAtTo,
    ArriveDirAtTo,
    WriteIntoPlaceholder,
    FillPlaceholderDir,
    SwapPlaceholderWithFile,
    SwapSource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReplyFault {
    Normal,
    LostAfterApply,
    LostWithoutApply,
}

pub(super) struct ModelFs<'a> {
    decisions: &'a Decisions,
    profile: MountProfile,
    adversary: AdversaryConfig,
    initial: InitialFacts,
    target_dir: DirId,
    state: RefCell<FsState>,
}

struct FsState {
    dirs: BTreeMap<DirId, DirNode>,
    inodes: BTreeMap<u64, Inode>,
    next_inode: u64,
    next_dir: DirId,
    next_tag: u64,
    next_birth: i64,
    next_probe: usize,
    freed_inos: Vec<u64>,
    caps: MountCapabilities,
    faults_remaining: usize,
    source_moved_by_adversary: bool,
    adversary_touched_to_after_commit: bool,
    /// Tracks whether an adversary mutated `to` strictly after Strata's last `stat(to)`
    /// with no other non-probe syscall in between.
    to_raced_since_last_stat: bool,
    trace: Vec<String>,
    audit: RunAudit,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Scenario<'a> {
    pub profile: MountProfile,
    pub adversary: AdversaryConfig,
    pub source_kind: FileType,
    pub preexisting_target: Option<FileType>,
    pub into_itself: bool,
    pub to_name: &'a str,
    pub expected_known: bool,
}

impl<'a> ModelFs<'a> {
    pub(super) fn new(
        decisions: &'a Decisions,
        scenario: Scenario<'_>,
    ) -> (Self, DirId, DirId, LocalFileIdentity) {
        let Scenario {
            profile,
            adversary,
            source_kind,
            preexisting_target,
            into_itself,
            to_name,
            expected_known,
        } = scenario;
        let mut caps = profile.initial_caps;
        caps.cuts_long_names_renamed_over = profile.cuts_long_names_renamed_over;
        caps.renames_folders_in_steps = profile.renames_folders_in_steps;
        caps.identity = IdentityTraits {
            numbers: profile.inode_numbers,
            folder_births: profile.birth_times,
            made_up_births: false,
        };

        let mut state = FsState {
            dirs: BTreeMap::new(),
            inodes: BTreeMap::new(),
            next_inode: 10,
            next_dir: 1,
            next_tag: 100,
            next_birth: 1_000,
            next_probe: 0,
            freed_inos: Vec::new(),
            caps,
            faults_remaining: adversary.fault_budget,
            source_moved_by_adversary: false,
            adversary_touched_to_after_commit: false,
            to_raced_since_last_stat: false,
            trace: Vec::new(),
            audit: RunAudit::default(),
        };

        let root_ino = state.alloc_inode(
            FileType::Directory,
            Owner::StrataProbe,
            0,
            None,
            Some(ROOT_DIR),
        );
        state.dirs.insert(
            ROOT_DIR,
            DirNode {
                parent: ROOT_DIR,
                inode_id: root_ino,
                entries: BTreeMap::new(),
            },
        );

        let symlink_target =
            (source_kind == FileType::Symlink).then(|| OsString::from("link-dest"));
        let source_ino = state.insert_entry(
            ROOT_DIR,
            OsStr::new("source"),
            source_kind,
            Owner::UserSource,
            if source_kind == FileType::RegularFile {
                10
            } else {
                0
            },
            symlink_target.clone(),
            profile.birth_times,
        );
        if source_kind == FileType::Directory {
            let src_dir = state.inodes[&source_ino].dir_id.expect("dir");
            let _ = state.insert_entry(
                src_dir,
                OsStr::new("inside"),
                FileType::RegularFile,
                Owner::UserSource,
                5,
                None,
                profile.birth_times,
            );
        }

        let target_dir = if into_itself {
            let src_dir = state.inodes[&source_ino]
                .dir_id
                .expect("source must be dir");
            let child_ino = state.insert_entry(
                src_dir,
                OsStr::new("child"),
                FileType::Directory,
                Owner::UserSource,
                0,
                None,
                profile.birth_times,
            );
            state.inodes[&child_ino].dir_id.expect("child dir")
        } else {
            ROOT_DIR
        };

        let preexisting_target_tag = preexisting_target.map(|kind| {
            let target_ino = state.insert_entry(
                target_dir,
                OsStr::new(to_name),
                kind,
                Owner::UserPreexistingTarget,
                if kind == FileType::RegularFile { 20 } else { 0 },
                (kind == FileType::Symlink).then(|| OsString::from("other-dest")),
                profile.birth_times,
            );
            state.inodes[&target_ino].content_tag
        });

        let source_stat = state.stat_inode(source_ino);
        let source_tag = state.inodes[&source_ino].content_tag;
        let allow_reserved_name_window = profile.no_replace != NoReplaceSupport::Supported
            && (profile.hard_links != HardLinkSupport::Supported
                || source_kind == FileType::Directory);

        let initial = InitialFacts {
            from_name: "source".to_owned(),
            to_name: to_name.to_owned(),
            source_tag,
            source_kind,
            source_symlink_target: symlink_target.map(|s| s.to_string_lossy().into_owned()),
            preexisting_target_tag,
            into_itself,
            allow_reserved_name_window,
            expected_known,
        };

        let fs = Self {
            decisions,
            profile,
            adversary,
            initial,
            target_dir,
            state: RefCell::new(state),
        };
        (fs, ROOT_DIR, target_dir, source_stat.identity)
    }

    pub(super) fn add_extra_source_hardlink(&self) {
        let mut state = self.state.borrow_mut();
        if let Some(src_ino) = state.lookup(ROOT_DIR, OsStr::new(&self.initial.from_name)) {
            state
                .dirs
                .get_mut(&ROOT_DIR)
                .expect("root")
                .entries
                .insert(OsString::from("other-hardlink"), src_ino);
        }
    }

    pub(super) fn finish(
        &self,
        result: Result<
            crate::adapters::local_operations::placement::Placed,
            crate::adapters::local_operations::placement::PlaceError,
        >,
    ) -> (RunAudit, Vec<String>, FsSnapshot) {
        let mut state = self.state.borrow_mut();
        let snap = state.snapshot(self.target_dir);
        let moved = state.source_moved_by_adversary;
        let touched = state.adversary_touched_to_after_commit;
        state
            .audit
            .check_postcondition(&self.initial, &snap, result, moved, touched);
        (state.audit.clone(), state.trace.clone(), snap)
    }

    fn is_probe_name(name: &OsStr) -> bool {
        name.to_string_lossy().starts_with(".strata-probe-")
    }

    fn maybe_inject_race(&self, op_label: &str, touches_from: bool, touches_to: bool) {
        let actions = {
            let state = self.state.borrow();
            if state.faults_remaining == 0 {
                return;
            }
            self.applicable_races(&state, touches_from, touches_to)
        };
        if actions.len() <= 1 {
            return;
        }
        let chosen = actions[self.decisions.choose(actions.len())];
        if chosen == RaceAction::None {
            return;
        }
        let mut state = self.state.borrow_mut();
        let before = state.snapshot(self.target_dir);
        state.faults_remaining -= 1;
        let label = format!("ADVERSARY before {op_label}: {chosen:?}");
        state.trace.push(label.clone());
        self.apply_race(&mut state, chosen);
        let after = state.snapshot(self.target_dir);
        let step = StepOutcome {
            label,
            is_adversary_action: true,
            is_probe_op: false,
            is_documented_reserved_rename: false,
            is_documented_unlink_toctou: false,
        };
        state
            .audit
            .check_step(&self.initial, &before, &after, &step);
    }

    fn applicable_races(
        &self,
        state: &FsState,
        touches_from: bool,
        touches_to: bool,
    ) -> Vec<RaceAction> {
        let mut actions = vec![RaceAction::None];
        if touches_to {
            let to_entry = state.lookup(self.target_dir, OsStr::new(&self.initial.to_name));
            match to_entry {
                None if self.adversary.race_target_arrival => {
                    actions.push(RaceAction::ArriveFileAtTo);
                    if self.adversary.race_dir_arrival {
                        actions.push(RaceAction::ArriveDirAtTo);
                    }
                }
                Some(ino)
                    if self.adversary.race_placeholder_mutation
                        && state.inodes[&ino].owner == Owner::StrataPlaceholder =>
                {
                    if state.inodes[&ino].kind == FileType::Directory {
                        actions.push(RaceAction::FillPlaceholderDir);
                    } else {
                        actions.push(RaceAction::WriteIntoPlaceholder);
                    }
                    actions.push(RaceAction::SwapPlaceholderWithFile);
                }
                _ => {}
            }
        }
        if touches_from
            && self.adversary.race_source_swap
            && !state.source_moved_by_adversary
            && state
                .lookup(ROOT_DIR, OsStr::new(&self.initial.from_name))
                .is_some_and(|ino| state.inodes[&ino].owner == Owner::UserSource)
        {
            actions.push(RaceAction::SwapSource);
        }
        actions
    }

    fn apply_race(&self, state: &mut FsState, action: RaceAction) {
        let to_name = OsString::from(&self.initial.to_name);
        match action {
            RaceAction::None => {}
            RaceAction::ArriveFileAtTo => {
                let _ = state.insert_entry(
                    self.target_dir,
                    &to_name,
                    FileType::RegularFile,
                    Owner::AdversaryArrival,
                    42,
                    None,
                    self.profile.birth_times,
                );
                state.to_raced_since_last_stat = true;
            }
            RaceAction::ArriveDirAtTo => {
                let dir_ino = state.insert_entry(
                    self.target_dir,
                    &to_name,
                    FileType::Directory,
                    Owner::AdversaryArrival,
                    0,
                    None,
                    self.profile.birth_times,
                );
                let dir_id = state.inodes[&dir_ino].dir_id.expect("dir");
                let _ = state.insert_entry(
                    dir_id,
                    OsStr::new("racer-child"),
                    FileType::RegularFile,
                    Owner::AdversaryArrival,
                    7,
                    None,
                    self.profile.birth_times,
                );
                state.to_raced_since_last_stat = true;
            }
            RaceAction::WriteIntoPlaceholder => {
                if let Some(ino) = state.lookup(self.target_dir, &to_name)
                    && let Some(inode) = state.inodes.get_mut(&ino)
                {
                    inode.size = 99;
                    inode.owner = Owner::AdversaryArrival;
                    let tag = state.next_tag;
                    state.next_tag += 1;
                    inode.content_tag = tag;
                    state.to_raced_since_last_stat = true;
                }
            }
            RaceAction::FillPlaceholderDir => {
                if let Some(ino) = state.lookup(self.target_dir, &to_name)
                    && let Some(dir_id) = state.inodes[&ino].dir_id
                {
                    let _ = state.insert_entry(
                        dir_id,
                        OsStr::new("racer-file"),
                        FileType::RegularFile,
                        Owner::AdversaryArrival,
                        13,
                        None,
                        self.profile.birth_times,
                    );
                    state.to_raced_since_last_stat = true;
                }
            }
            RaceAction::SwapPlaceholderWithFile => {
                if let Some(old_ino) = state.remove_entry(self.target_dir, &to_name) {
                    state.maybe_reclaim(old_ino, self.profile.reuse_freed_ino);
                }
                let _ = state.insert_entry(
                    self.target_dir,
                    &to_name,
                    FileType::RegularFile,
                    Owner::AdversaryArrival,
                    42,
                    None,
                    self.profile.birth_times,
                );
                state.to_raced_since_last_stat = true;
            }
            RaceAction::SwapSource => {
                let from_name = OsString::from(&self.initial.from_name);
                if let Some(old_ino) = state.remove_entry(ROOT_DIR, &from_name) {
                    state
                        .dirs
                        .get_mut(&ROOT_DIR)
                        .expect("root")
                        .entries
                        .insert(OsString::from(".adversary-kept-source"), old_ino);
                    state.source_moved_by_adversary = true;
                }
                let _ = state.insert_entry(
                    ROOT_DIR,
                    &from_name,
                    self.initial.source_kind,
                    Owner::AdversaryReplacedSource,
                    if self.initial.source_kind == FileType::RegularFile {
                        55
                    } else {
                        0
                    },
                    (self.initial.source_kind == FileType::Symlink)
                        .then(|| OsString::from("racer-link")),
                    self.profile.birth_times,
                );
            }
        }
    }

    fn choose_reply_fault(&self, is_probe: bool) -> ReplyFault {
        if is_probe || !self.adversary.lost_reply {
            return ReplyFault::Normal;
        }
        if self.state.borrow().faults_remaining == 0 {
            return ReplyFault::Normal;
        }
        match self.decisions.choose(3) {
            0 => ReplyFault::Normal,
            1 => {
                self.state.borrow_mut().faults_remaining -= 1;
                ReplyFault::LostAfterApply
            }
            _ => {
                self.state.borrow_mut().faults_remaining -= 1;
                ReplyFault::LostWithoutApply
            }
        }
    }

    fn record_and_audit(
        &self,
        before: FsSnapshot,
        label: String,
        is_probe_op: bool,
        is_documented_reserved_rename: bool,
        is_documented_unlink_toctou: bool,
    ) {
        let mut state = self.state.borrow_mut();
        let after = state.snapshot(self.target_dir);
        state.trace.push(label.clone());
        let step = StepOutcome {
            label,
            is_adversary_action: false,
            is_probe_op,
            is_documented_reserved_rename,
            is_documented_unlink_toctou,
        };
        state
            .audit
            .check_step(&self.initial, &before, &after, &step);
    }

    fn touches_to(&self, dir: DirId, name: &OsStr) -> bool {
        dir == self.target_dir && name == OsStr::new(&self.initial.to_name)
    }

    fn touches_from(&self, dir: DirId, name: &OsStr) -> bool {
        dir == ROOT_DIR && name == OsStr::new(&self.initial.from_name)
    }
}

impl FsState {
    fn alloc_inode(
        &mut self,
        kind: FileType,
        owner: Owner,
        size: u64,
        symlink_target: Option<OsString>,
        dir_id: Option<DirId>,
    ) -> u64 {
        let id = self.next_inode;
        self.next_inode += 1;
        let reported_ino = self.freed_inos.pop().unwrap_or(id);
        let tag = self.next_tag;
        self.next_tag += 1;
        self.inodes.insert(
            id,
            Inode {
                reported_ino,
                kind,
                owner,
                size,
                birth: None,
                content_tag: tag,
                symlink_target,
                dir_id,
            },
        );
        id
    }

    #[expect(clippy::too_many_arguments, reason = "internal model fixture helper")]
    fn insert_entry(
        &mut self,
        dir: DirId,
        name: &OsStr,
        kind: FileType,
        owner: Owner,
        size: u64,
        symlink_target: Option<OsString>,
        birth_times: bool,
    ) -> u64 {
        let dir_id = (kind == FileType::Directory).then(|| {
            let id = self.next_dir;
            self.next_dir += 1;
            id
        });
        let ino = self.alloc_inode(kind, owner, size, symlink_target, dir_id);
        if birth_times {
            let birth = self.next_birth;
            self.next_birth += 1;
            self.inodes.get_mut(&ino).expect("inode").birth = Some((birth, 0));
        }
        if let Some(child_dir) = dir_id {
            self.dirs.insert(
                child_dir,
                DirNode {
                    parent: dir,
                    inode_id: ino,
                    entries: BTreeMap::new(),
                },
            );
        }
        self.dirs
            .get_mut(&dir)
            .expect("dir")
            .entries
            .insert(name.to_os_string(), ino);
        ino
    }

    fn lookup(&self, dir: DirId, name: &OsStr) -> Option<u64> {
        if name == OsStr::new(".") {
            return Some(self.dirs[&dir].inode_id);
        }
        self.dirs.get(&dir)?.entries.get(name).copied()
    }

    fn remove_entry(&mut self, dir: DirId, name: &OsStr) -> Option<u64> {
        self.dirs.get_mut(&dir)?.entries.remove(name)
    }

    fn nlink(&self, ino: u64) -> u64 {
        let links = self
            .dirs
            .values()
            .flat_map(|dir| dir.entries.values())
            .filter(|&&id| id == ino)
            .count() as u64;
        if self
            .inodes
            .get(&ino)
            .is_some_and(|n| n.kind == FileType::Directory)
        {
            links.max(1) + 1
        } else {
            links
        }
    }

    fn maybe_reclaim(&mut self, ino: u64, reuse_freed_ino: bool) {
        let still_linked = self
            .dirs
            .values()
            .any(|dir| dir.entries.values().any(|&id| id == ino));
        if !still_linked
            && let Some(inode) = self.inodes.get(&ino)
            && reuse_freed_ino
        {
            self.freed_inos.push(inode.reported_ino);
        }
    }

    fn is_ancestor(&self, ancestor_ino: u64, mut dir: DirId) -> bool {
        for _ in 0..64 {
            let node = &self.dirs[&dir];
            if node.inode_id == ancestor_ino {
                return true;
            }
            if node.parent == dir {
                return false;
            }
            dir = node.parent;
        }
        false
    }

    fn stat_inode(&self, ino: u64) -> EntryStat {
        let node = &self.inodes[&ino];
        EntryStat {
            identity: LocalFileIdentity {
                device: 1,
                inode: node.reported_ino,
                kind: node.kind,
                birth: node.birth,
                handle: None,
            },
            kind: node.kind,
            mode: if node.kind == FileType::Directory {
                0o700
            } else {
                0o600
            },
            nlink: self.nlink(ino),
            size: node.size,
            blocks: 0,
            atime: (100, 0),
            mtime: (100, 0),
            ctime: (100, 0),
            uid: 1000,
            gid: 1000,
        }
    }

    fn snapshot(&self, target_dir: DirId) -> FsSnapshot {
        let mut entries = BTreeMap::new();
        for dir_id in [ROOT_DIR, target_dir] {
            if let Some(dir) = self.dirs.get(&dir_id) {
                for (name, &ino) in &dir.entries {
                    let node = &self.inodes[&ino];
                    entries.insert(
                        name.to_string_lossy().into_owned(),
                        (
                            node.content_tag,
                            node.owner,
                            node.kind,
                            node.symlink_target
                                .as_ref()
                                .map(|s| s.to_string_lossy().into_owned()),
                        ),
                    );
                }
            }
        }
        let mut live_tags = BTreeSet::new();
        let mut arrival_tags = BTreeSet::new();
        let mut live_symlinks = BTreeSet::new();
        self.collect_reachable(
            ROOT_DIR,
            &mut live_tags,
            &mut arrival_tags,
            &mut live_symlinks,
        );
        FsSnapshot {
            entries,
            live_tags,
            arrival_tags,
            live_symlinks,
            source_moved_by_adversary: self.source_moved_by_adversary,
        }
    }

    fn collect_reachable(
        &self,
        dir: DirId,
        live_tags: &mut BTreeSet<u64>,
        arrival_tags: &mut BTreeSet<u64>,
        live_symlinks: &mut BTreeSet<String>,
    ) {
        let Some(node) = self.dirs.get(&dir) else {
            return;
        };
        for &ino in node.entries.values() {
            let entry = &self.inodes[&ino];
            live_tags.insert(entry.content_tag);
            if entry.owner == Owner::AdversaryArrival {
                arrival_tags.insert(entry.content_tag);
            }
            if let Some(target) = &entry.symlink_target {
                live_symlinks.insert(target.to_string_lossy().into_owned());
            }
            if let Some(child_dir) = entry.dir_id {
                self.collect_reachable(child_dir, live_tags, arrival_tags, live_symlinks);
            }
        }
    }
}

impl PlacementFs for ModelFs<'_> {
    type Dir<'a> = DirId;
    type OwnedDir = DirId;
    type CreatedFile = u64;
    type MountId = u32;

    fn borrow_dir(owned: &Self::OwnedDir) -> Self::Dir<'_> {
        *owned
    }

    fn rename(
        &self,
        from: PlaceEntry<'_, DirId>,
        to: PlaceEntry<'_, DirId>,
        flags: RenameFlags,
    ) -> Result<(), Errno> {
        let is_probe = Self::is_probe_name(from.name) || Self::is_probe_name(to.name);
        if !is_probe {
            self.maybe_inject_race(
                &format!("rename({:?} -> {:?}, {:?})", from.name, to.name, flags),
                self.touches_from(from.dir, from.name),
                self.touches_to(to.dir, to.name),
            );
        }

        let fault = self.choose_reply_fault(is_probe);
        let before = self.state.borrow().snapshot(self.target_dir);
        let raced_after_stat = self.state.borrow().to_raced_since_last_stat;
        let result = if fault == ReplyFault::LostWithoutApply {
            Err(Errno::IO)
        } else {
            let mut state = self.state.borrow_mut();
            let applied = self.execute_rename(&mut state, from, to, flags);
            if applied.is_ok() && fault == ReplyFault::LostAfterApply {
                Err(Errno::IO)
            } else {
                applied
            }
        };

        let is_reserved_rename = flags.is_empty() && !is_probe && raced_after_stat;
        self.state.borrow_mut().to_raced_since_last_stat = false;
        self.record_and_audit(
            before,
            format!(
                "rename({:?} -> {:?}, {:?}, fault={fault:?}) => {result:?}",
                from.name, to.name, flags
            ),
            is_probe,
            is_reserved_rename,
            false,
        );
        result
    }

    fn link(&self, from: PlaceEntry<'_, DirId>, to: PlaceEntry<'_, DirId>) -> Result<(), Errno> {
        let is_probe = Self::is_probe_name(from.name) || Self::is_probe_name(to.name);
        if !is_probe {
            self.maybe_inject_race(
                &format!("link({:?} -> {:?})", from.name, to.name),
                self.touches_from(from.dir, from.name),
                self.touches_to(to.dir, to.name),
            );
        }

        let fault = self.choose_reply_fault(is_probe);
        let before = self.state.borrow().snapshot(self.target_dir);
        let result = if fault == ReplyFault::LostWithoutApply {
            Err(Errno::IO)
        } else {
            let mut state = self.state.borrow_mut();
            let applied = self.execute_link(&mut state, from, to, is_probe);
            if applied.is_ok() && fault == ReplyFault::LostAfterApply {
                Err(Errno::IO)
            } else {
                applied
            }
        };

        self.state.borrow_mut().to_raced_since_last_stat = false;
        self.record_and_audit(
            before,
            format!(
                "link({:?} -> {:?}, fault={fault:?}) => {result:?}",
                from.name, to.name
            ),
            is_probe,
            false,
            false,
        );
        result
    }

    fn unlink(&self, at: PlaceEntry<'_, DirId>, flags: AtFlags) -> Result<(), Errno> {
        let is_probe = Self::is_probe_name(at.name);
        if !is_probe {
            self.maybe_inject_race(
                &format!("unlink({:?}, {:?})", at.name, flags),
                self.touches_from(at.dir, at.name),
                self.touches_to(at.dir, at.name),
            );
        }

        let unlink_denied = !is_probe
            && self.adversary.unlink_io_error
            && self.state.borrow().faults_remaining > 0
            && self.decisions.choose(2) == 1;
        if unlink_denied {
            self.state.borrow_mut().faults_remaining -= 1;
        }
        let fault = if unlink_denied {
            ReplyFault::Normal
        } else {
            self.choose_reply_fault(is_probe)
        };
        let before = self.state.borrow().snapshot(self.target_dir);
        let raced_after_stat = self.state.borrow().to_raced_since_last_stat;
        let result = if unlink_denied {
            Err(Errno::ACCESS)
        } else if fault == ReplyFault::LostWithoutApply {
            Err(Errno::IO)
        } else {
            let mut state = self.state.borrow_mut();
            let applied = self.execute_unlink(&mut state, at, flags);
            if applied.is_ok() && fault == ReplyFault::LostAfterApply {
                Err(Errno::IO)
            } else {
                applied
            }
        };

        let is_unlink_toctou = !is_probe && self.touches_to(at.dir, at.name) && raced_after_stat;
        self.state.borrow_mut().to_raced_since_last_stat = false;
        self.record_and_audit(
            before,
            format!(
                "unlink({:?}, {:?}, denied={unlink_denied}, fault={fault:?}) => {result:?}",
                at.name, flags
            ),
            is_probe,
            false,
            is_unlink_toctou,
        );
        result
    }

    fn mkdir(&self, at: PlaceEntry<'_, DirId>, _mode: Mode) -> Result<(), Errno> {
        let is_probe = Self::is_probe_name(at.name);
        if !is_probe {
            self.maybe_inject_race(
                &format!("mkdir({:?})", at.name),
                false,
                self.touches_to(at.dir, at.name),
            );
        }
        let fault = self.choose_reply_fault(is_probe);
        let before = self.state.borrow().snapshot(self.target_dir);
        let result = if fault == ReplyFault::LostWithoutApply {
            Err(Errno::IO)
        } else {
            let mut state = self.state.borrow_mut();
            let applied = if state.lookup(at.dir, at.name).is_some() {
                Err(Errno::EXIST)
            } else {
                let owner = if is_probe {
                    Owner::StrataProbe
                } else {
                    Owner::StrataPlaceholder
                };
                let _ = state.insert_entry(
                    at.dir,
                    at.name,
                    FileType::Directory,
                    owner,
                    0,
                    None,
                    self.profile.birth_times,
                );
                Ok(())
            };
            if applied.is_ok() && fault == ReplyFault::LostAfterApply {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        self.state.borrow_mut().to_raced_since_last_stat = false;
        self.record_and_audit(
            before,
            format!("mkdir({:?}, fault={fault:?}) => {result:?}", at.name),
            is_probe,
            false,
            false,
        );
        result
    }

    fn symlink(&self, target: &OsStr, at: PlaceEntry<'_, DirId>) -> Result<(), Errno> {
        let is_probe = Self::is_probe_name(at.name);
        if !is_probe {
            self.maybe_inject_race(
                &format!("symlink({:?})", at.name),
                false,
                self.touches_to(at.dir, at.name),
            );
        }
        let fault = self.choose_reply_fault(is_probe);
        let before = self.state.borrow().snapshot(self.target_dir);
        let result = if fault == ReplyFault::LostWithoutApply {
            Err(Errno::IO)
        } else {
            let mut state = self.state.borrow_mut();
            let applied = if state.lookup(at.dir, at.name).is_some() {
                Err(Errno::EXIST)
            } else {
                let _ = state.insert_entry(
                    at.dir,
                    at.name,
                    FileType::Symlink,
                    Owner::UserSource,
                    0,
                    Some(target.to_os_string()),
                    self.profile.birth_times,
                );
                Ok(())
            };
            if applied.is_ok() && fault == ReplyFault::LostAfterApply {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        self.state.borrow_mut().to_raced_since_last_stat = false;
        self.record_and_audit(
            before,
            format!("symlink({:?}, fault={fault:?}) => {result:?}", at.name),
            is_probe,
            false,
            false,
        );
        result
    }

    fn readlink(&self, at: PlaceEntry<'_, DirId>) -> Result<OsString, Errno> {
        let state = self.state.borrow();
        let ino = state.lookup(at.dir, at.name).ok_or(Errno::NOENT)?;
        state.inodes[&ino]
            .symlink_target
            .clone()
            .ok_or(Errno::INVAL)
    }

    fn stat(&self, at: PlaceEntry<'_, DirId>, force_sync: bool) -> Result<EntryStat, Errno> {
        let is_probe = Self::is_probe_name(at.name);
        if !is_probe {
            self.maybe_inject_race(
                &format!("stat({:?}, sync={force_sync})", at.name),
                self.touches_from(at.dir, at.name),
                self.touches_to(at.dir, at.name),
            );
        }
        let mut state = self.state.borrow_mut();
        if self.touches_to(at.dir, at.name) {
            state.to_raced_since_last_stat = false;
        }
        let result = state
            .lookup(at.dir, at.name)
            .map(|ino| state.stat_inode(ino))
            .ok_or(Errno::NOENT);
        state.trace.push(format!(
            "stat({:?}, sync={force_sync}) => {:?}",
            at.name,
            result.map(|s| s.identity.inode)
        ));
        result
    }

    fn stat_dir(&self, dir: DirId) -> Result<EntryStat, Errno> {
        let state = self.state.borrow();
        let ino = state.dirs.get(&dir).ok_or(Errno::BADF)?.inode_id;
        Ok(state.stat_inode(ino))
    }

    fn stat_file(&self, file: &u64) -> Result<EntryStat, Errno> {
        let state = self.state.borrow();
        if state.inodes.contains_key(file) {
            Ok(state.stat_inode(*file))
        } else {
            Err(Errno::BADF)
        }
    }

    fn open_parent(&self, dir: DirId) -> Result<DirId, Errno> {
        let state = self.state.borrow();
        Ok(state.dirs.get(&dir).ok_or(Errno::BADF)?.parent)
    }

    fn create_exclusive(&self, at: PlaceEntry<'_, DirId>, _mode: Mode) -> Result<u64, Errno> {
        let is_probe = Self::is_probe_name(at.name);
        if !is_probe {
            self.maybe_inject_race(
                &format!("create_exclusive({:?})", at.name),
                false,
                self.touches_to(at.dir, at.name),
            );
        }
        let fault = self.choose_reply_fault(is_probe);
        let before = self.state.borrow().snapshot(self.target_dir);
        let result = if fault == ReplyFault::LostWithoutApply {
            Err(Errno::IO)
        } else {
            let mut state = self.state.borrow_mut();
            let applied = if state.lookup(at.dir, at.name).is_some() {
                Err(Errno::EXIST)
            } else {
                let owner = if is_probe {
                    Owner::StrataProbe
                } else {
                    Owner::StrataPlaceholder
                };
                Ok(state.insert_entry(
                    at.dir,
                    at.name,
                    FileType::RegularFile,
                    owner,
                    0,
                    None,
                    self.profile.birth_times,
                ))
            };
            if applied.is_ok() && fault == ReplyFault::LostAfterApply {
                Err(Errno::IO)
            } else {
                applied
            }
        };
        self.state.borrow_mut().to_raced_since_last_stat = false;
        self.record_and_audit(
            before,
            format!(
                "create_exclusive({:?}, fault={fault:?}) => {result:?}",
                at.name
            ),
            is_probe,
            false,
            false,
        );
        result
    }

    fn dir_is_empty(&self, dir: PlaceEntry<'_, DirId>) -> Result<bool, Errno> {
        let state = self.state.borrow();
        let dir_id = if dir.name == OsStr::new(".") {
            dir.dir
        } else {
            let ino = state.lookup(dir.dir, dir.name).ok_or(Errno::NOENT)?;
            state.inodes[&ino].dir_id.ok_or(Errno::NOTDIR)?
        };
        Ok(state.dirs[&dir_id].entries.is_empty())
    }

    fn dir_contains_name(&self, dir: DirId, name: &OsStr) -> Result<bool, Errno> {
        let state = self.state.borrow();
        Ok(state.dirs[&dir].entries.contains_key(name))
    }

    fn mount_id(&self, _dir: DirId) -> u32 {
        1
    }

    fn mount_capabilities(&self, _key: u32) -> MountCapabilities {
        self.state.borrow().caps
    }

    fn known_mount(&self, _dir: DirId, _key: u32) -> MountCapabilities {
        self.state.borrow().caps
    }

    fn identity_at(&self, _dir: DirId) -> IdentityTraits {
        self.state.borrow().caps.identity
    }

    fn learn_mount_capability(&self, _key: u32, learn: &mut dyn FnMut(&mut MountCapabilities)) {
        learn(&mut self.state.borrow_mut().caps);
    }

    fn fresh_hidden_name(&self, _hidden: HiddenName) -> OsString {
        let mut state = self.state.borrow_mut();
        let n = state.next_probe;
        state.next_probe += 1;
        OsString::from(format!(".strata-probe-{n}"))
    }
}

impl ModelFs<'_> {
    fn execute_rename(
        &self,
        state: &mut FsState,
        from: PlaceEntry<'_, DirId>,
        to: PlaceEntry<'_, DirId>,
        flags: RenameFlags,
    ) -> Result<(), Errno> {
        if flags.contains(RenameFlags::NOREPLACE) {
            match self.profile.no_replace {
                NoReplaceSupport::Supported => {}
                NoReplaceSupport::Enosys => return Err(Errno::NOSYS),
                NoReplaceSupport::Eopnotsupp => return Err(Errno::OPNOTSUPP),
                NoReplaceSupport::Einval => return Err(Errno::INVAL),
            }
        }
        let Some(src_ino) = state.lookup(from.dir, from.name) else {
            return Err(Errno::NOENT);
        };
        if state.inodes[&src_ino].kind == FileType::Directory && state.is_ancestor(src_ino, to.dir)
        {
            return Err(Errno::INVAL);
        }
        let existing = state.lookup(to.dir, to.name);
        if let Some(dst_ino) = existing {
            if flags.contains(RenameFlags::NOREPLACE) {
                return Err(Errno::EXIST);
            }
            self.check_plain_rename_target(state, src_ino, dst_ino)?;
        }
        state.remove_entry(from.dir, from.name);
        if let Some(old_dst) = state
            .dirs
            .get_mut(&to.dir)
            .expect("dir")
            .entries
            .insert(to.name.to_os_string(), src_ino)
        {
            state.maybe_reclaim(old_dst, self.profile.reuse_freed_ino);
        }
        if let Some(src_dir) = state.inodes[&src_ino].dir_id {
            state.dirs.get_mut(&src_dir).expect("dir").parent = to.dir;
        }
        Ok(())
    }

    fn check_plain_rename_target(
        &self,
        state: &FsState,
        src_ino: u64,
        dst_ino: u64,
    ) -> Result<(), Errno> {
        let src_dir = state.inodes[&src_ino].kind == FileType::Directory;
        let dst_dir = state.inodes[&dst_ino].kind == FileType::Directory;
        match (src_dir, dst_dir) {
            (true, false) => Err(Errno::NOTDIR),
            (false, true) => Err(Errno::ISDIR),
            (true, true) => {
                let dst_dir_id = state.inodes[&dst_ino].dir_id.expect("dir");
                let empty = state.dirs[&dst_dir_id].entries.is_empty();
                match self.profile.over_empty_dir {
                    OverEmptyDirSupport::Supported if empty => Ok(()),
                    OverEmptyDirSupport::Supported => Err(Errno::NOTEMPTY),
                    OverEmptyDirSupport::NotEmpty => Err(Errno::NOTEMPTY),
                    OverEmptyDirSupport::Eperm => Err(Errno::PERM),
                    OverEmptyDirSupport::RemoteFuseMerge => Ok(()),
                }
            }
            (false, false) => Ok(()),
        }
    }

    fn execute_link(
        &self,
        state: &mut FsState,
        from: PlaceEntry<'_, DirId>,
        to: PlaceEntry<'_, DirId>,
        is_probe: bool,
    ) -> Result<(), Errno> {
        match self.profile.hard_links {
            HardLinkSupport::Unsupported => return Err(Errno::OPNOTSUPP),
            HardLinkSupport::RefusedForSourceOnly if !is_probe => return Err(Errno::PERM),
            _ => {}
        }
        let Some(src_ino) = state.lookup(from.dir, from.name) else {
            return Err(Errno::NOENT);
        };
        if state.inodes[&src_ino].kind == FileType::Directory {
            return Err(Errno::PERM);
        }
        if state.lookup(to.dir, to.name).is_some() {
            return Err(Errno::EXIST);
        }
        if self.profile.hard_links == HardLinkSupport::BrokenIdentity {
            let src = state.inodes[&src_ino].clone();
            let fake_ino =
                state.alloc_inode(src.kind, src.owner, src.size, src.symlink_target, None);
            state.inodes.get_mut(&fake_ino).expect("inode").content_tag = src.content_tag;
            state.inodes.get_mut(&fake_ino).expect("inode").birth = src.birth;
            state
                .dirs
                .get_mut(&to.dir)
                .expect("dir")
                .entries
                .insert(to.name.to_os_string(), fake_ino);
        } else {
            state
                .dirs
                .get_mut(&to.dir)
                .expect("dir")
                .entries
                .insert(to.name.to_os_string(), src_ino);
        }
        Ok(())
    }

    fn execute_unlink(
        &self,
        state: &mut FsState,
        at: PlaceEntry<'_, DirId>,
        flags: AtFlags,
    ) -> Result<(), Errno> {
        let Some(ino) = state.lookup(at.dir, at.name) else {
            return Err(Errno::NOENT);
        };
        let is_dir = state.inodes[&ino].kind == FileType::Directory;
        let remove_dir = flags.contains(AtFlags::REMOVEDIR);
        if is_dir && !remove_dir {
            return Err(Errno::ISDIR);
        }
        if !is_dir && remove_dir {
            return Err(Errno::NOTDIR);
        }
        if is_dir {
            let dir_id = state.inodes[&ino].dir_id.expect("dir");
            if !state.dirs[&dir_id].entries.is_empty() {
                return Err(Errno::NOTEMPTY);
            }
        }
        state.remove_entry(at.dir, at.name);
        state.maybe_reclaim(ino, self.profile.reuse_freed_ino);
        Ok(())
    }
}
