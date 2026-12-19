// SPDX-License-Identifier: MIT

mod deletion;

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use ring::digest;
use rustix::{
    fs::{AtFlags, FileType, Mode, OFlags, ResolveFlags},
    io::Errno,
};

use super::{Failure, Mount, lock, restrictive};
use crate::{
    adapters::{
        local_operations::{
            cancelled_local_operation,
            deletion::bounded_local_worker_count,
            fs_ops::{Entry, EntryStat, FsOps, OffMain},
            io_error,
            leftovers::{self, Deadline, Refused},
            native_fs::{self, LocalFileIdentity},
            probes, translated_io_error,
            work_queue::{self, Group, Job, WorkQueue},
        },
        volume::{CoarseTimes, Family},
    },
    services::{Attributes, ExpectedSource, IdentityTraits, InodeNumbers, KeptCause, Proof},
};

pub(in crate::adapters::local_operations) use deletion::Removed;
pub(super) use deletion::{compare, delete, remove_placed};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

fn next_owner() -> u64 {
    NEXT_OWNER.fetch_add(1, Ordering::Relaxed)
}

#[derive(Default)]
pub(in crate::adapters::local_operations) struct Unlinks {
    state: Mutex<UnlinkState>,
    leftovers: Deadline,
}

#[derive(Default)]
struct UnlinkState {
    unlinked: HashMap<(u64, u64), Unlinked>,
    linked: HashMap<(u64, u64), Vec<LinkedName>>,
    registered: HashSet<u64>,
}

struct LinkedName {
    owner: u64,
    root: OffMain<Arc<OwnedFd>>,
    path: PathBuf,
}

impl UnlinkState {
    fn push_link(&mut self, key: (u64, u64), owner: u64, root: &Arc<OwnedFd>, path: PathBuf) {
        let entries = self.linked.entry(key).or_default();
        if !entries
            .iter()
            .any(|entry| entry.owner == owner && entry.path == path)
        {
            entries.push(LinkedName {
                owner,
                root: OffMain::new(root.clone()),
                path,
            });
        }
    }
}

pub(in crate::adapters::local_operations) struct OwnerGuard {
    unlinks: Option<Arc<Unlinks>>,
    owner: u64,
}

impl OwnerGuard {
    fn is_for(&self, unlinks: &Arc<Unlinks>, owner: u64) -> bool {
        self.owner == owner
            && self
                .unlinks
                .as_ref()
                .is_some_and(|held| Arc::ptr_eq(held, unlinks))
    }

    pub(super) fn disarm(&mut self) {
        self.unlinks = None;
    }
}

impl Drop for OwnerGuard {
    fn drop(&mut self) {
        if let Some(unlinks) = self.unlinks.take() {
            unlinks.unregister(self.owner);
        }
    }
}

impl Unlinks {
    pub(in crate::adapters::local_operations) fn leftovers(&self) -> &Deadline {
        &self.leftovers
    }

    pub(super) fn guard(self: &Arc<Self>, owner: u64) -> OwnerGuard {
        OwnerGuard {
            unlinks: Some(self.clone()),
            owner,
        }
    }

    pub(in crate::adapters::local_operations) fn register_manifest(
        self: &Arc<Self>,
        manifest: &mut Manifest,
    ) {
        let owner = manifest.root.owner;
        if self.register_folder(owner, &manifest.parent, &manifest.root) {
            manifest.attach_guard(self);
        }
    }

    pub(super) fn register_folder(&self, owner: u64, parent: &Arc<OwnedFd>, root: &Folder) -> bool {
        let mut names = HashMap::new();
        linked_names(root, Path::new(""), &mut names);
        if names.is_empty() {
            return false;
        }
        let mut state = lock(&self.state);
        if !state.registered.insert(owner) {
            return false;
        }
        for (key, paths) in names {
            for path in paths {
                state.push_link(key, owner, parent, path);
            }
        }
        true
    }

    fn note_link(&self, owner: u64, root: &Arc<OwnedFd>, key: (u64, u64), path: PathBuf) {
        let mut state = lock(&self.state);
        if !state.registered.contains(&owner) {
            state.push_link(key, owner, root, path);
        }
    }

    pub(super) fn unregister(&self, owner: u64) {
        let mut state = lock(&self.state);
        state.registered.remove(&owner);
        state.linked.retain(|_, entries| {
            entries.retain(|entry| entry.owner != owner);
            !entries.is_empty()
        });
    }

    #[cfg(test)]
    pub(in crate::adapters::local_operations) fn linked_entries_for_test(&self) -> usize {
        lock(&self.state).linked.values().map(Vec::len).sum()
    }
}

#[derive(Default)]
struct Unlinked {
    counts: Vec<u64>,
    left: Option<(i64, u32)>,
}

impl Unlinked {
    fn since(&self, nlink: u64) -> (u64, Option<(i64, u32)>) {
        let since = self.counts.iter().filter(|&&count| count <= nlink).count() as u64;
        let latest_followed = self.counts.last().is_some_and(|&count| count <= nlink);
        (since, self.left.filter(|_| latest_followed))
    }
}

/// The time tests pretend it is, which waits move on instead of sleeping.
#[cfg(any(test, feature = "test-support"))]
static TEST_NOW: Mutex<Option<SystemTime>> = Mutex::new(None);

#[cfg(test)]
pub(in crate::adapters::local_operations) fn set_clock_for_test(now: Option<SystemTime>) {
    *lock(&TEST_NOW) = now;
}

pub(in crate::adapters::local_operations) fn now() -> SystemTime {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(now) = *lock(&TEST_NOW) {
        return now;
    }
    SystemTime::now()
}

pub(in crate::adapters::local_operations) fn sleep(duration: Duration) {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(pretended) = lock(&TEST_NOW).as_mut() {
        *pretended += duration;
        return;
    }
    thread::sleep(duration);
}

enum Waited {
    Settled,
    Stopped,
    SetBack,
}

fn wait_until(unsettled: Unsettled, stopped: &dyn Fn() -> bool) -> Waited {
    loop {
        let now = now();
        if now < unsettled.read {
            return Waited::SetBack;
        }
        let left = unsettled.settled.duration_since(now).unwrap_or_default();
        if left.is_zero() {
            return Waited::Settled;
        }
        if stopped() {
            return Waited::Stopped;
        }
        #[cfg(any(test, feature = "test-support"))]
        if let Some(pretended) = lock(&TEST_NOW).as_mut() {
            *pretended = unsettled.settled;
            continue;
        }
        thread::sleep(left.min(Duration::from_millis(50)));
    }
}

const COARSE_CLOCK: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
pub(super) struct Unsettled {
    read: SystemTime,
    settled: SystemTime,
    ahead: Option<SystemTime>,
}

pub(super) fn unsettled(stat: &EntryStat, mount: &Mount, started: SystemTime) -> Option<Unsettled> {
    let (seconds, nanoseconds) = stat.mtime;
    let coarse = mount
        .coarse_times
        .or_else(|| CoarseTimes::whole_second(nanoseconds))
        .or_else(|| mount.family.coarse_clock(super::data::kernel()))?;
    let modified =
        UNIX_EPOCH.checked_add(Duration::new(u64::try_from(seconds).ok()?, nanoseconds))?;
    // Our clock stamps a time ahead of it only once it reaches that time; a
    // server's, which may run ahead of ours, may stamp it now.
    let stamped = if coarse.stamped_here {
        modified
    } else {
        modified.min(started)
    };
    let settled = stamped.checked_add(coarse.window.checked_add(COARSE_CLOCK)?)?;
    (started < settled).then_some(Unsettled {
        read: started,
        settled,
        ahead: (coarse.stamped_here && started < modified).then_some(modified),
    })
}

#[derive(Clone)]
pub(super) struct Contents {
    digest: digest::Digest,
    unsettled: Unsettled,
    /// How many leading bytes the digest covers, if not all of them.
    prefix: Option<u64>,
}

impl Contents {
    pub(super) fn new(digest: digest::Digest, unsettled: Unsettled) -> Self {
        Self {
            digest,
            unsettled,
            prefix: None,
        }
    }
}

pub(super) struct Read {
    pub stat: EntryStat,
    pub contents: Option<Contents>,
    pub copied: Option<digest::Digest>,
}

impl Read {
    pub(super) fn snapshot(&self) -> SourceSnapshot {
        SourceSnapshot::of(&self.stat, self.contents.clone())
    }
}

const MIB: usize = 1 << 20;

#[derive(Clone)]
pub(super) struct SourceSnapshot {
    identity: LocalFileIdentity,
    nlink: u64,
    size: u64,
    mtime: (i64, u32),
    ctime: (i64, u32),
    contents: Option<Box<Contents>>,
}

impl SourceSnapshot {
    fn of(stat: &EntryStat, contents: Option<Contents>) -> Self {
        Self {
            identity: stat.identity,
            nlink: stat.nlink,
            size: stat.size,
            mtime: stat.mtime,
            ctime: stat.ctime,
            contents: contents.map(Box::new),
        }
    }

    fn same_entry(&self, current: &EntryStat, traits: IdentityTraits) -> bool {
        let recorded = Attributes {
            size: self.size,
            mtime: self.mtime,
            ctime: None,
        };
        native_fs::compare(traits, self.identity, Some(recorded), current) == Proof::Same
            && (current.size, current.mtime) == (self.size, self.mtime)
    }

    /// Removing a name changes the ctime and link count of the others.
    fn holds(
        &self,
        current: &EntryStat,
        traits: IdentityTraits,
        (unlinked, left): (u64, Option<(i64, u32)>),
    ) -> bool {
        let same = self.same_entry(current, traits);
        if !counts_links(traits) {
            // Nothing tells which names of a file this deletion removed. Where
            // times are as coarse as FAT's, only a birth time tells a file put
            // in its place apart.
            return same && (current.ctime == self.ctime || self.nlink > 1);
        }
        // Every change to an entry moves its change time; the identity and
        // link count are defence in depth.
        same && current.nlink.checked_add(unlinked) == Some(self.nlink)
            && match unlinked {
                0 => current.ctime == self.ctime,
                _ => left == Some(current.ctime),
            }
    }
}

fn counts_links(traits: IdentityTraits) -> bool {
    traits.numbers != InodeNumbers::Renewed || traits.made_up_births
}

pub(super) fn changed(before: &EntryStat, after: &EntryStat) -> bool {
    before.size != after.size || before.mtime != after.mtime || before.ctime != after.ctime
}

struct LinkedSink {
    unlinks: Arc<Unlinks>,
    owner: u64,
    root: OffMain<Arc<OwnedFd>>,
    noted: Arc<AtomicBool>,
    path: PathBuf,
}

impl LinkedSink {
    fn child(&self, name: &OsStr) -> Self {
        Self {
            unlinks: self.unlinks.clone(),
            owner: self.owner,
            root: OffMain::new((*self.root).clone()),
            noted: self.noted.clone(),
            path: self.path.join(name),
        }
    }

    fn note(&self, name: &OsStr, identity: LocalFileIdentity, nlink: u64) {
        if nlink > 1 {
            self.noted.store(true, Ordering::Release);
            self.unlinks.note_link(
                self.owner,
                &self.root,
                (identity.device, identity.inode),
                self.path.join(name),
            );
        }
    }
}

pub(super) struct Folder {
    /// `None` for the folder holding the moved item, which stays.
    identity: Option<LocalFileIdentity>,
    owner: u64,
    sink: Option<LinkedSink>,
    children: Mutex<Vec<(OsString, Node)>>,
}

enum Node {
    Entry(SourceSnapshot),
    Folder(Arc<Folder>),
    Kept(KeptCause),
}

impl Node {
    fn has_hardlinks(&self) -> bool {
        match self {
            Self::Entry(snapshot) => snapshot.nlink > 1,
            Self::Folder(folder) => lock(&folder.children)
                .iter()
                .any(|(_, node)| node.has_hardlinks()),
            Self::Kept(_) => false,
        }
    }

    fn copied(&self) -> Self {
        match self {
            Self::Entry(snapshot) => Self::Entry(snapshot.clone()),
            Self::Folder(folder) => Self::Folder(Arc::new(Folder {
                identity: folder.identity,
                owner: folder.owner,
                sink: None,
                children: Mutex::new(
                    lock(&folder.children)
                        .iter()
                        .map(|(name, node)| (name.clone(), node.copied()))
                        .collect(),
                ),
            })),
            Self::Kept(cause) => Self::Kept(cause.clone()),
        }
    }
}

impl Folder {
    pub(super) fn root() -> Arc<Self> {
        Self::with_owner(next_owner())
    }

    fn with_owner(owner: u64) -> Arc<Self> {
        Arc::new(Self {
            identity: None,
            owner,
            sink: None,
            children: Mutex::default(),
        })
    }

    pub(super) fn root_in(parent: Arc<OwnedFd>, unlinks: Option<Arc<Unlinks>>) -> Arc<Self> {
        let owner = next_owner();
        let sink = unlinks.map(|unlinks| LinkedSink {
            unlinks,
            owner,
            root: OffMain::new(parent),
            noted: Arc::new(AtomicBool::new(false)),
            path: PathBuf::new(),
        });
        Arc::new(Self {
            identity: None,
            owner,
            sink,
            children: Mutex::default(),
        })
    }

    pub(super) fn owner(&self) -> u64 {
        self.owner
    }

    pub(super) fn noted_links(&self) -> bool {
        self.sink
            .as_ref()
            .is_some_and(|sink| sink.noted.load(Ordering::Acquire))
    }

    pub(super) fn note_link(&self, name: &OsStr, stat: &EntryStat) {
        if let Some(sink) = &self.sink {
            sink.note(name, stat.identity, stat.nlink);
        }
    }

    pub(super) fn folder(&self, name: &OsStr, identity: LocalFileIdentity) -> Arc<Self> {
        let folder = Arc::new(Self {
            identity: Some(identity),
            owner: self.owner,
            sink: self.sink.as_ref().map(|sink| sink.child(name)),
            children: Mutex::default(),
        });
        self.add(name, Node::Folder(folder.clone()));
        folder
    }

    pub(super) fn entry(&self, name: &OsStr, stat: &EntryStat) {
        self.add(name, Node::Entry(SourceSnapshot::of(stat, None)));
    }

    pub(super) fn file(&self, name: &OsStr, read: Read) {
        self.add(
            name,
            Node::Entry(SourceSnapshot::of(&read.stat, read.contents)),
        );
    }

    pub(super) fn keep(&self, name: &OsStr, cause: KeptCause) {
        self.add(name, Node::Kept(cause));
    }

    fn add(&self, name: &OsStr, node: Node) {
        if let (Some(sink), Node::Entry(snapshot)) = (&self.sink, &node) {
            sink.note(name, snapshot.identity, snapshot.nlink);
        }
        lock(&self.children).push((name.to_os_string(), node));
    }

    fn take(&self) -> Vec<(OsString, Node)> {
        std::mem::take(&mut *lock(&self.children))
    }
}

pub(super) struct Pending {
    folder: Arc<Folder>,
    name: OsString,
    /// Whether the deletion may open this name to compare its contents.
    openable: bool,
}

impl Pending {
    pub(super) fn new(folder: Arc<Folder>, name: &OsStr, openable: bool) -> Self {
        Self {
            folder,
            name: name.to_os_string(),
            openable,
        }
    }

    /// Recorded with the snapshot `Role::First` copied, so a link changed since that copy stays.
    pub(super) fn made(self, snapshot: SourceSnapshot) {
        if snapshot.contents.is_some() && !self.openable {
            return self.keep(KeptCause::Changed);
        }
        self.folder.add(&self.name, Node::Entry(snapshot));
    }

    pub(super) fn keep(self, cause: KeptCause) {
        self.folder.keep(&self.name, cause);
    }
}

pub(in crate::adapters::local_operations) struct Manifest {
    pub(super) parent: OffMain<Arc<OwnedFd>>,
    pub(super) root: Arc<Folder>,
    copies: Vec<Published>,
    guards: Vec<OffMain<OwnerGuard>>,
}

impl Manifest {
    fn attach_guard(&mut self, unlinks: &Arc<Unlinks>) {
        let owner = self.root.owner;
        if !self.guards.iter().any(|guard| guard.is_for(unlinks, owner)) {
            self.guards.push(OffMain::new(unlinks.guard(owner)));
        }
    }

    pub(in crate::adapters::local_operations) fn copied_to(&mut self, copy: Published) {
        self.copies.push(copy);
    }

    /// `from` and `to` are beneath the copy's root.
    pub(in crate::adapters::local_operations) fn follow_rename(&mut self, from: &Path, to: &Path) {
        for copy in &mut self.copies {
            copy.ownership.renamed(from, to);
        }
    }

    pub(in crate::adapters::local_operations) fn keep(&self, path: &Path, cause: KeptCause) {
        let mut folder = self.root.clone();
        let mut names = path.iter().peekable();
        while let Some(name) = names.next() {
            let mut children = lock(&folder.children);
            let Some((_, node)) = children.iter_mut().find(|(child, _)| child == name) else {
                return;
            };
            if names.peek().is_none() {
                *node = Node::Kept(cause);
                return;
            }
            let Node::Folder(next) = node else {
                return;
            };
            let next = next.clone();
            drop(children);
            folder = next;
        }
    }
}

/// A link's size is the length of its target.
fn has_state(kind: FileType) -> bool {
    matches!(kind, FileType::RegularFile | FileType::Symlink)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct State {
    size: u64,
    mtime: (i64, u32),
    contents: Option<digest::Digest>,
}

impl State {
    pub(super) fn of(stat: &EntryStat) -> Self {
        Self {
            size: stat.size,
            mtime: stat.mtime,
            contents: None,
        }
    }

    pub(super) fn holding(self, contents: digest::Digest) -> Self {
        Self {
            contents: Some(contents),
            ..self
        }
    }

    fn holds(&self, stat: &EntryStat) -> bool {
        self.size == stat.size && self.mtime == stat.mtime
    }

    pub(super) fn attributes(&self) -> Attributes {
        Attributes {
            size: self.size,
            mtime: self.mtime,
            ctime: None,
        }
    }

    pub(super) fn settle(&mut self, stat: &EntryStat) {
        if self.size == stat.size {
            self.mtime = stat.mtime;
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::adapters::local_operations) struct Ownership {
    identity: Option<LocalFileIdentity>,
    descendants: HashMap<PathBuf, LocalFileIdentity>,
    states: HashMap<PathBuf, State>,
}

impl Ownership {
    pub(super) fn new(identity: LocalFileIdentity) -> Self {
        Self {
            identity: Some(identity),
            descendants: HashMap::new(),
            states: HashMap::new(),
        }
    }

    pub(super) fn unproven() -> Self {
        Self {
            identity: None,
            descendants: HashMap::new(),
            states: HashMap::new(),
        }
    }

    pub(super) fn created(
        identity: LocalFileIdentity,
        descendants: impl IntoIterator<Item = (PathBuf, LocalFileIdentity)>,
    ) -> Self {
        Self {
            identity: Some(identity),
            descendants: descendants.into_iter().collect(),
            states: HashMap::new(),
        }
    }

    pub(super) fn with_written(
        mut self,
        written: &HashMap<(u64, u64), (LocalFileIdentity, State)>,
    ) -> Self {
        let lookup = |identity: LocalFileIdentity| {
            let (known, state) = written.get(&(identity.device, identity.inode))?;
            (*known == identity).then_some(*state)
        };
        if let Some(identity) = self.identity
            && let Some(state) = lookup(identity)
        {
            self.states.insert(PathBuf::new(), state);
        }
        for (path, &identity) in &self.descendants {
            if let Some(state) = lookup(identity) {
                self.states.insert(path.clone(), state);
            }
        }
        self
    }

    pub(in crate::adapters::local_operations) fn attributes(&self) -> Option<Attributes> {
        self.states.get(Path::new("")).map(State::attributes)
    }

    pub(super) fn of(stat: &EntryStat) -> Self {
        let mut owned = Self::new(stat.identity);
        if has_state(stat.kind) {
            owned.states.insert(PathBuf::new(), State::of(stat));
        }
        owned
    }

    /// An entry the operation renamed afterwards keeps its identity under its new name.
    fn renamed(&mut self, from: &Path, to: &Path) {
        let rebase = |path: &PathBuf| crate::model::rebase_path(path, from, to);
        self.descendants = std::mem::take(&mut self.descendants)
            .into_iter()
            .map(|(path, identity)| (rebase(&path).unwrap_or(path), identity))
            .collect();
        self.states = std::mem::take(&mut self.states)
            .into_iter()
            .map(|(path, state)| (rebase(&path).unwrap_or(path), state))
            .collect();
    }

    fn identity_at(&self, path: &Path) -> Option<LocalFileIdentity> {
        if path.as_os_str().is_empty() {
            self.identity
        } else {
            self.descendants.get(path).copied()
        }
    }

    fn unchanged(&self, path: &Path, stat: &EntryStat, traits: IdentityTraits) -> bool {
        entry_unchanged(
            self.identity_at(path),
            self.states.get(path).copied(),
            stat,
            traits,
        )
    }

    fn holds(
        &self,
        fs: &dyn FsOps,
        (at, path): (Entry<'_>, &Path),
        stat: &EntryStat,
        traits: IdentityTraits,
    ) -> bool {
        let state = self.states.get(path).copied();
        entry_holds_identity(self.identity_at(path), state, stat, traits)
            && state.is_none_or(|state| {
                state
                    .contents
                    .is_none_or(|contents| holds_contents(fs, at, stat, contents))
            })
    }

    pub(in crate::adapters::local_operations) fn discard(
        &self,
        fs: &dyn FsOps,
        at: Entry<'_>,
    ) -> bool {
        self.identity
            .is_some_and(|identity| identity.kind != FileType::Directory)
            && self.stays(fs, at)
            && matches!(fs.unlink(at, AtFlags::empty()), Ok(()) | Err(Errno::NOENT))
    }

    pub(super) fn stays(&self, fs: &dyn FsOps, at: Entry<'_>) -> bool {
        let Ok(stat) = fs.stat(at, true) else {
            return false;
        };
        let traits = Mount::new(fs, at.dir).identity_now(fs, at.dir);
        if !self.holds(fs, (at, Path::new("")), &stat, traits) {
            return false;
        }
        if self.descendants.is_empty() {
            return true;
        }
        let Ok(root) = fs.open_dir(at) else {
            return false;
        };
        if !fs
            .stat_fd(root.as_fd())
            .is_ok_and(|opened| opened.identity == stat.identity)
        {
            return false;
        }
        self.descendants.iter().all(|(path, _)| {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return false;
            };
            let Ok(dir) = fs.open_dir(Entry::new(&root, super::restrictive::beneath(parent)))
            else {
                return false;
            };
            let at = Entry::new(&dir, name);
            fs.stat(at, true)
                .is_ok_and(|stat| self.holds(fs, (at, path), &stat, traits))
        })
    }
}

fn entry_unchanged(
    identity: Option<LocalFileIdentity>,
    state: Option<State>,
    stat: &EntryStat,
    traits: IdentityTraits,
) -> bool {
    (stat.kind != FileType::RegularFile || state.is_some())
        && entry_holds_identity(identity, state, stat, traits)
}

fn entry_holds_identity(
    identity: Option<LocalFileIdentity>,
    state: Option<State>,
    stat: &EntryStat,
    traits: IdentityTraits,
) -> bool {
    let Some(identity) = identity else {
        return false;
    };
    let exact = stat.identity == identity;
    let same = if has_state(identity.kind) && state.is_none() {
        exact
    } else {
        let attributes = native_fs::beside_birth(identity, state.map(|s| s.attributes()));
        match native_fs::compare(traits, identity, attributes, stat) {
            Proof::Same => true,
            Proof::Different => false,
            Proof::Unproven => exact || native_fs::birth_reset_folder(traits, identity, stat),
        }
    };
    same && state.is_none_or(|state| state.holds(stat))
}

fn holds_contents(
    fs: &dyn FsOps,
    at: Entry<'_>,
    stat: &EntryStat,
    contents: digest::Digest,
) -> bool {
    let Ok(Some((file, opened))) = fs.open_source(at, false) else {
        return false;
    };
    opened.identity == stat.identity
        && digest_of(fs, file.as_fd(), stat.size.saturating_add(1), &|| false)
            .is_ok_and(|(digest, prefix)| prefix.is_none() && digest.as_ref() == contents.as_ref())
}

pub(in crate::adapters::local_operations) struct Published {
    parent: OffMain<Arc<OwnedFd>>,
    name: OsString,
    ownership: Ownership,
}

impl Published {
    pub(super) fn new(parent: Arc<OwnedFd>, name: OsString, identity: LocalFileIdentity) -> Self {
        Self::proven(parent, name, Ownership::new(identity))
    }

    pub(super) fn proven(parent: Arc<OwnedFd>, name: OsString, ownership: Ownership) -> Self {
        Self {
            parent: OffMain::new(parent),
            name,
            ownership,
        }
    }

    pub(super) fn ownership(&self) -> &Ownership {
        &self.ownership
    }

    fn stays(&self, fs: &dyn FsOps) -> bool {
        self.ownership
            .stays(fs, Entry::new(&**self.parent, &self.name))
    }
}

pub(super) fn snapshot(
    fs: &dyn FsOps,
    parent: Arc<OwnedFd>,
    name: &OsStr,
    expected: Option<&ExpectedSource>,
    cancelled: &AtomicBool,
) -> Result<Manifest, Failure> {
    let root = Folder::root();
    let listing = Listing {
        expected,
        ..Listing::of(fs, parent.as_fd(), false, false)
    };
    record(fs, listing, name, &root, cancelled, None, None)?;
    Ok(Manifest {
        parent: OffMain::new(parent),
        root,
        copies: Vec::new(),
        guards: Vec::new(),
    })
}

pub(in crate::adapters::local_operations) struct Placed {
    owner: u64,
    name: OsString,
    node: Node,
}

impl Placed {
    pub(super) fn owner(&self) -> u64 {
        self.owner
    }

    pub(super) fn has_hardlinks(&self) -> bool {
        self.node.has_hardlinks()
    }

    /// A fresh record to delete by, as deleting takes what it deletes.
    pub(super) fn root(&self) -> Arc<Folder> {
        let root = Folder::with_owner(self.owner);
        root.add(&self.name, self.node.copied());
        root
    }
}

const PLACED_ENTRIES: usize = 100_000;

#[cfg(any(test, feature = "test-support"))]
static TEST_PLACED_ENTRIES: Mutex<Option<usize>> = Mutex::new(None);

#[cfg(test)]
pub(in crate::adapters::local_operations) fn set_placed_entries_for_test(limit: Option<usize>) {
    *lock(&TEST_PLACED_ENTRIES) = limit;
}

pub(super) fn placed_entries() -> AtomicUsize {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(limit) = *lock(&TEST_PLACED_ENTRIES) {
        return AtomicUsize::new(limit);
    }
    AtomicUsize::new(PLACED_ENTRIES)
}

#[cfg(test)]
pub(super) fn placed(
    fs: &dyn FsOps,
    (dir, name): (BorrowedFd<'_>, &OsStr),
    cancelled: &AtomicBool,
    left: &AtomicUsize,
) -> Result<Placed, Failure> {
    let root = Folder::root();
    let budget = Budget {
        left,
        taken: AtomicUsize::new(0),
    };
    let listing = Listing::of(fs, dir, true, false);
    let recorded = record(fs, listing, name, &root, cancelled, Some(&budget), None)
        .and_then(|()| root.take().pop().ok_or(Failure::Changed));
    match recorded {
        Ok((name, node)) => Ok(Placed {
            owner: next_owner(),
            name,
            node,
        }),
        Err(failure) => {
            left.fetch_add(budget.taken.into_inner(), Ordering::AcqRel);
            Err(failure)
        }
    }
}

pub(super) fn placed_proven(
    fs: &dyn FsOps,
    (dir, name): (BorrowedFd<'_>, &OsStr),
    cancelled: &AtomicBool,
    left: &AtomicUsize,
    ownership: &Ownership,
) -> Result<Placed, Failure> {
    let root = Folder::root();
    let budget = Budget {
        left,
        taken: AtomicUsize::new(0),
    };
    let recorded = record(
        fs,
        Listing::of(fs, dir, true, true),
        name,
        &root,
        cancelled,
        Some(&budget),
        Some((ownership, Path::new(""))),
    )
    .and_then(|()| root.take().pop().ok_or(Failure::Changed));
    match recorded {
        Ok((name, node)) => Ok(Placed {
            owner: next_owner(),
            name,
            node,
        }),
        Err(failure) => {
            left.fetch_add(budget.taken.into_inner(), Ordering::AcqRel);
            Err(failure)
        }
    }
}

struct Budget<'a> {
    left: &'a AtomicUsize,
    taken: AtomicUsize,
}

pub(super) fn of(parent: Arc<OwnedFd>, root: Arc<Folder>, guard: Option<OwnerGuard>) -> Manifest {
    Manifest {
        parent: OffMain::new(parent),
        root,
        copies: Vec::new(),
        guards: guard.into_iter().map(OffMain::new).collect(),
    }
}

#[derive(Clone, Copy)]
struct Listing<'a> {
    dir: BorrowedFd<'a>,
    forced: bool,
    traits: Option<IdentityTraits>,
    expected: Option<&'a ExpectedSource>,
}

impl<'a> Listing<'a> {
    fn of(fs: &dyn FsOps, dir: BorrowedFd<'a>, placed: bool, with_traits: bool) -> Self {
        let mount = (with_traits || !placed).then(|| Mount::new(fs, dir));
        let forced = placed || mount.is_some_and(|mount| mount.caches_attributes());
        let traits = with_traits
            .then(|| mount.map(|mount| mount.identity_now(fs, dir)))
            .flatten();
        Self {
            dir,
            forced,
            traits,
            expected: None,
        }
    }
}

fn record(
    fs: &dyn FsOps,
    listing: Listing<'_>,
    name: &OsStr,
    folder: &Folder,
    cancelled: &AtomicBool,
    placed: Option<&Budget<'_>>,
    ownership: Option<(&Ownership, &Path)>,
) -> Result<(), Failure> {
    if cancelled.load(Ordering::Acquire) {
        return Err(Failure::Cancelled);
    }
    if let Some(budget) = placed {
        if budget
            .left
            .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            })
            .is_err()
        {
            return Err(Failure::Error(translated_io_error(
                "Too many entries to record",
            )));
        }
        budget.taken.fetch_add(1, Ordering::Relaxed);
    }
    let at = Entry {
        dir: listing.dir,
        name,
    };
    let stat = fs.stat(at, listing.forced || listing.expected.is_some())?;
    // GIO reopens the path later. Check the pinned parent and the very stat
    // that authorizes deletion, even when another parent has a hard link.
    if let Some(expected) = listing.expected
        && !probes::matches_source(expected, at, &stat)
    {
        return Err(Failure::Changed);
    }
    if let Some((owned, path)) = ownership
        && !owned.unchanged(path, &stat, listing.traits.unwrap_or_default())
    {
        return Err(Failure::Changed);
    }
    if placed.is_some() && stat.kind == FileType::RegularFile {
        folder.add(name, digested(fs, at, &stat, cancelled)?);
        return Ok(());
    }
    if !stat.is_directory() {
        folder.entry(name, &stat);
        return Ok(());
    }
    let opened = fs.open_dir(at)?;
    if fs.stat_fd(opened.as_fd())?.identity != stat.identity {
        return Err(Failure::Changed);
    }
    let recorded = folder.folder(name, stat.identity);
    let children = Listing::of(fs, opened.as_fd(), placed.is_some(), ownership.is_some());
    for (child, _) in fs.list(opened.as_fd())? {
        let child_path = ownership.map(|(_, path)| path.join(&child));
        record(
            fs,
            children,
            &child,
            &recorded,
            cancelled,
            placed,
            ownership
                .zip(child_path.as_deref())
                .map(|((owned, _), path)| (owned, path)),
        )
        .map_err(|failure| failure.named(&child))?;
    }
    Ok(())
}

fn digested(
    fs: &dyn FsOps,
    at: Entry<'_>,
    stat: &EntryStat,
    cancelled: &AtomicBool,
) -> Result<Node, Failure> {
    let Some(unsettled) = unsettled(stat, &Mount::new(fs, at.dir), now()) else {
        return Ok(Node::Entry(SourceSnapshot::of(stat, None)));
    };
    // Once the tick passes, any rewrite changes the times, so the bytes not
    // read by then need no digest.
    let stopped = || cancelled.load(Ordering::Acquire) || now() >= unsettled.settled;
    let read = || -> Result<Option<Option<Contents>>, Errno> {
        let Some((file, _)) = fs.open_source(at, false)? else {
            return Ok(None);
        };
        let end = stat.size.saturating_add(1);
        let (digest, prefix) = digest_of(fs, file.as_fd(), end, &stopped)?;
        let after = fs.stat_fd(file.as_fd())?;
        let contents = (prefix != Some(0)).then_some(Contents {
            digest,
            unsettled,
            prefix,
        });
        Ok((after.identity == stat.identity && !changed(stat, &after)).then_some(contents))
    };
    let read = read();
    if cancelled.load(Ordering::Acquire) {
        return Err(Failure::Cancelled);
    }
    Ok(match read {
        Ok(Some(contents)) => Node::Entry(SourceSnapshot::of(stat, contents)),
        // Nothing tells what was placed, so a deletion keeps it.
        _ => Node::Kept(KeptCause::Changed),
    })
}

fn digest_of(
    fs: &dyn FsOps,
    file: BorrowedFd<'_>,
    end: u64,
    stopped: &dyn Fn() -> bool,
) -> Result<(digest::Digest, Option<u64>), Errno> {
    let mut buffer = vec![0; usize::try_from(end).map_or(MIB, |end| end.clamp(64 << 10, MIB))];
    let mut digest = digest::Context::new(&digest::SHA256);
    let mut offset = 0;
    while offset < end {
        if stopped() {
            return Ok((digest.finish(), Some(offset)));
        }
        let wanted =
            usize::try_from(end - offset).map_or(buffer.len(), |left| left.min(buffer.len()));
        match fs.read_at(file, &mut buffer[..wanted], offset) {
            Ok(0) => break,
            Ok(read) => {
                digest.update(&buffer[..read]);
                offset += read as u64;
            }
            Err(Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
    Ok((digest.finish(), None))
}

fn linked_names(folder: &Folder, path: &Path, names: &mut HashMap<(u64, u64), Vec<PathBuf>>) {
    for (name, node) in lock(&folder.children).iter() {
        match node {
            Node::Entry(snapshot) if snapshot.nlink > 1 => names
                .entry((snapshot.identity.device, snapshot.identity.inode))
                .or_default()
                .push(path.join(name)),
            Node::Folder(folder) => linked_names(folder, &path.join(name), names),
            Node::Entry(_) | Node::Kept(_) => {}
        }
    }
}
