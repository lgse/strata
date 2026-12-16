// SPDX-License-Identifier: MIT

use super::*;

pub(in crate::adapters::local_operations::copy_engine) fn delete(
    fs: &'static dyn FsOps,
    manifest: Manifest,
    unlinks: Arc<Unlinks>,
    cancelled: Arc<AtomicBool>,
) -> (Vec<(PathBuf, KeptCause)>, Result<(), glib::Error>) {
    let Manifest {
        parent,
        root,
        copies,
        guards,
    } = manifest;
    // Deleting what only a copy that is gone held would lose it.
    if copies.iter().any(|copy| !copy.stays(fs)) {
        drop(guards);
        let kept = root
            .take()
            .into_iter()
            .map(|(name, _)| (PathBuf::from(name), KeptCause::CopyGone))
            .collect();
        return (kept, Ok(()));
    }
    let removed = remove(fs, parent.into_inner(), &root, unlinks, cancelled);
    drop(guards);
    (removed.kept, removed.result)
}

pub(in crate::adapters::local_operations) struct Removed {
    pub kept: Vec<(PathBuf, KeptCause)>,
    pub removed: bool,
    pub result: Result<(), glib::Error>,
}

fn remove(
    fs: &'static dyn FsOps,
    parent: Arc<OwnedFd>,
    root: &Folder,
    unlinks: Arc<Unlinks>,
    cancelled: Arc<AtomicBool>,
) -> Removed {
    walk(fs, parent, root, unlinks, cancelled, false, false)
}

pub(in crate::adapters::local_operations::copy_engine) fn remove_placed(
    fs: &'static dyn FsOps,
    parent: Arc<OwnedFd>,
    root: &Folder,
    unlinks: Arc<Unlinks>,
    cancelled: Arc<AtomicBool>,
) -> Removed {
    walk(fs, parent, root, unlinks, cancelled, false, true)
}

pub(in crate::adapters::local_operations::copy_engine) fn compare(
    fs: &'static dyn FsOps,
    parent: Arc<OwnedFd>,
    root: &Folder,
    unlinks: Arc<Unlinks>,
    cancelled: Arc<AtomicBool>,
) -> Removed {
    walk(fs, parent, root, unlinks, cancelled, true, false)
}

fn walk(
    fs: &'static dyn FsOps,
    parent: Arc<OwnedFd>,
    root: &Folder,
    unlinks: Arc<Unlinks>,
    cancelled: Arc<AtomicBool>,
    compare_only: bool,
    own_folders: bool,
) -> Removed {
    let mount = Mount::new(fs, parent.as_fd());
    let identity = mount.identity_now(fs, parent.as_fd());
    let owner = root.owner;
    let _guard = (!compare_only).then(|| unlinks.guard(owner));
    if counts_links(identity) && !compare_only {
        unlinks.register_folder(owner, &parent, root);
    }
    let deletion = Arc::new(Deletion {
        fs,
        identity,
        owner,
        unlinks,
        kept: Mutex::default(),
        removed: AtomicBool::new(false),
        compare_only,
        own_folders: own_folders.then_some(mount.family),
    });
    let steps = deletion.steps(root, Path::new(""));
    let workers = match steps.as_slice() {
        // A moved file has no folder to share out.
        [(_, _, Step::Entry(_))] => 1,
        _ => {
            let available = thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1);
            let rotational = fs.rotational(parent.as_fd()) == Some(true);
            bounded_local_worker_count(available, rotational)
        }
    };
    let queue = Arc::new(WorkQueue::new(cancelled));
    for (name, path, step) in steps {
        let at = At {
            deletion: deletion.clone(),
            parent: parent.clone(),
            name,
            path,
        };
        queue.enqueue(Removal {
            at,
            step,
            completion: None,
        });
    }
    work_queue::run_workers(&queue, workers, Some(10), |work| {
        thread::Builder::new().spawn(work)
    });
    drop(_guard);
    Removed {
        kept: std::mem::take(&mut *lock(&deletion.kept)),
        removed: deletion.removed.load(Ordering::Acquire),
        result: queue.result(),
    }
}

fn stat_beneath(
    fs: &dyn FsOps,
    root: BorrowedFd<'_>,
    path: &Path,
    force_sync: bool,
) -> Option<EntryStat> {
    let name = path.file_name()?;
    let parent = path.parent()?;
    if parent.as_os_str().is_empty() {
        return fs.stat(Entry { dir: root, name }, force_sync).ok();
    }
    // Omit NO_XDEV so hardlinks inside a nested mount under the moved tree still resolve,
    // while blocking symlinks, magiclinks, and `..` escapes.
    let dir = native_fs::retry_local_open(|| {
        fs.open_at(
            Entry {
                dir: root,
                name: parent.as_os_str(),
            },
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            Some(ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS),
        )
    })
    .ok()?;
    fs.stat(Entry::new(&dir, name), force_sync).ok()
}

struct Deletion {
    fs: &'static dyn FsOps,
    identity: IdentityTraits,
    owner: u64,
    unlinks: Arc<Unlinks>,
    kept: Mutex<Vec<(PathBuf, KeptCause)>>,
    removed: AtomicBool,
    compare_only: bool,
    own_folders: Option<Family>,
}

impl Deletion {
    fn keep(&self, path: PathBuf, cause: KeptCause) {
        lock(&self.kept).push((path, cause));
    }

    fn holds_others(&self, at: Entry<'_>, path: &Path) -> bool {
        let kept: HashSet<OsString> = lock(&self.kept)
            .iter()
            .filter_map(|(kept, _)| kept.strip_prefix(path).ok()?.iter().next())
            .map(OsStr::to_os_string)
            .collect();
        self.fs
            .open_dir(at)
            .and_then(|opened| self.fs.list(opened.as_fd()))
            .map_or(true, |entries| {
                entries.iter().any(|(name, _)| !kept.contains(name))
            })
    }

    fn added_to(&self, opened: BorrowedFd<'_>, folder: &Folder) -> Result<bool, Errno> {
        let recorded: HashSet<OsString> = lock(&folder.children)
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        Ok(self
            .fs
            .list(opened)?
            .iter()
            .any(|(name, _)| !recorded.contains(name)))
    }

    fn failed(&self, path: PathBuf, error: Errno) {
        match error {
            // The copy holds it, and its source is gone, as a move leaves it.
            Errno::NOENT => {
                tracing::debug!(?path, "a moved source was gone before it was deleted");
            }
            error => self.keep(path, KeptCause::Undeletable(error.raw_os_error())),
        }
    }

    fn steps(&self, folder: &Folder, path: &Path) -> Vec<(OsString, PathBuf, Step)> {
        let mut steps = Vec::new();
        for (name, node) in folder.take() {
            let path = path.join(&name);
            let step = match node {
                Node::Kept(cause) => {
                    self.keep(path, cause);
                    continue;
                }
                Node::Entry(snapshot) => Step::Entry(snapshot),
                Node::Folder(folder) => Step::Folder(folder),
            };
            steps.push((name, path, step));
        }
        steps
    }

    fn same(&self, current: &EntryStat, identity: Option<LocalFileIdentity>) -> bool {
        identity.is_some_and(|identity| {
            native_fs::compare(self.identity, identity, None, current) != Proof::Different
        })
    }

    fn left_after_removing(
        &self,
        state: &mut UnlinkState,
        (key, path): ((u64, u64), &Path),
        snapshot: &SourceSnapshot,
    ) -> Option<(i64, u32)> {
        let names = state.linked.get_mut(&key)?;
        names.retain(|entry| !(entry.owner == self.owner && entry.path == path));
        if !counts_links(self.identity) {
            return None;
        }
        names.iter().find_map(|entry| {
            let stat = stat_beneath(self.fs, entry.root.as_fd(), &entry.path, true)?;
            snapshot
                .same_entry(&stat, self.identity)
                .then_some(stat.ctime)
        })
    }

    fn loosen(&self, at: Entry<'_>, fd: &Arc<OwnedFd>, mode: u32) -> Option<Loosened> {
        let family = self.own_folders.filter(|_| !self.compare_only)?;
        (mode & 0o700 != 0o700 && restrictive::open_to_owner(self.fs, at, fd.as_fd(), mode, family))
            .then(|| Loosened {
                fs: self.fs,
                fd: fd.clone(),
                mode: Some(mode),
            })
    }
}

struct Loosened {
    fs: &'static dyn FsOps,
    fd: Arc<OwnedFd>,
    mode: Option<u32>,
}

impl Loosened {
    fn into_mode(mut self) -> Option<u32> {
        self.mode.take()
    }
}

impl Drop for Loosened {
    fn drop(&mut self) {
        if let Some(mode) = self.mode {
            let _ = self.fs.chmod_fd(self.fd.as_fd(), mode);
        }
    }
}

struct At {
    deletion: Arc<Deletion>,
    parent: Arc<OwnedFd>,
    name: OsString,
    path: PathBuf,
}

struct Removal {
    at: At,
    step: Step,
    completion: Option<Arc<Group<Removal>>>,
}

enum Step {
    Folder(Arc<Folder>),
    Entry(SourceSnapshot),
    Rmdir(Arc<OwnedFd>, Option<Loosened>),
}

impl Job for Removal {
    type Error = glib::Error;

    fn run(self, queue: &WorkQueue<Self>) {
        if queue.is_stopped() {
            return;
        }
        let Self {
            at,
            step,
            completion,
        } = self;
        // Each step consumes its directory handle before another worker can run rmdir.
        // SMB can report success while leaving an open directory in place.
        let completed = match step {
            Step::Folder(folder) => at.folder(&folder, completion, queue),
            Step::Entry(snapshot) => {
                at.entry(&snapshot, &|| queue.is_stopped());
                completion
            }
            Step::Rmdir(opened, loosened) => {
                at.rmdir(opened, loosened, &|| queue.is_stopped());
                completion
            }
        };
        queue.complete(completed);
    }

    fn cancelled() -> glib::Error {
        cancelled_local_operation()
    }

    fn panicked() -> glib::Error {
        translated_io_error("The deletion stopped unexpectedly")
    }

    fn not_started(error: io::Error) -> glib::Error {
        io_error(rust_i18n::t!(
            "Could not start the deletion: %{error}",
            error = error
        ))
    }

    fn into_completion(self) -> Option<Arc<Group<Self>>> {
        self.completion
    }
}

impl At {
    fn entry_at(&self) -> Entry<'_> {
        Entry::new(&*self.parent, &self.name)
    }

    fn folder(
        self,
        folder: &Folder,
        completion: Option<Arc<Group<Removal>>>,
        queue: &WorkQueue<Removal>,
    ) -> Option<Arc<Group<Removal>>> {
        let deletion = self.deletion.clone();
        let fs = deletion.fs;
        let opened = fs
            .open_dir(self.entry_at())
            .and_then(|fd| fs.stat_fd(fd.as_fd()).map(|stat| (fd, stat)))
            .and_then(|(fd, stat)| {
                let added = deletion.compare_only && deletion.added_to(fd.as_fd(), folder)?;
                Ok((fd, stat, added))
            });
        let (fd, mode) = match opened {
            Ok((fd, current, false)) if deletion.same(&current, folder.identity) => {
                (Arc::new(fd), current.mode)
            }
            Ok(_) | Err(Errno::NOTDIR | Errno::LOOP) => {
                deletion.keep(self.path, KeptCause::Changed);
                return completion;
            }
            Err(error) => {
                deletion.failed(self.path, error);
                return completion;
            }
        };
        let loosened = deletion.loosen(self.entry_at(), &fd, mode);
        let steps = deletion.steps(folder, &self.path);
        let rmdir = Removal {
            at: self,
            step: Step::Rmdir(fd.clone(), loosened),
            completion,
        };
        // Count this job too, since it holds fd while scheduling the children.
        let group = Group::new(steps.len() + 1, rmdir);
        for (name, path, step) in steps {
            let at = Self {
                deletion: deletion.clone(),
                parent: fd.clone(),
                name,
                path,
            };
            queue.enqueue(Removal {
                at,
                step,
                completion: Some(group.clone()),
            });
        }
        Some(group)
    }

    fn entry(self, snapshot: &SourceSnapshot, stopped: &dyn Fn() -> bool) {
        let deletion = &self.deletion;
        let fs = deletion.fs;
        let ahead = snapshot
            .contents
            .as_ref()
            .and_then(|contents| contents.unsettled.ahead)
            .filter(|&modified| now() < modified);
        // Compared before the stat below, which sees any later rewrite.
        let compared = match &snapshot.contents {
            Some(contents) if ahead.is_none() => {
                match self.same_contents(contents, snapshot.size, stopped) {
                    None => return,
                    Some(Ok(Some(file))) => Some(file),
                    Some(Ok(None)) => return deletion.keep(self.path.clone(), KeptCause::Changed),
                    Some(Err(error)) => return deletion.failed(self.path.clone(), error),
                }
            }
            _ => None,
        };
        let key = (snapshot.identity.device, snapshot.identity.inode);
        // Checking, removing and counting a name of a file with several
        // names must not interleave with another name's check.
        let mut state = (snapshot.nlink > 1).then(|| lock(&deletion.unlinks.state));
        let since = state
            .as_ref()
            .and_then(|state| state.unlinked.get(&key))
            .map_or((0, None), |unlinked| unlinked.since(snapshot.nlink));
        let current = fs.stat(self.entry_at(), true);
        // Only the file compared may go, not one renamed over its name since;
        // its open descriptor keeps its inode number. Closed before the
        // unlink, as FUSE and NFS rename a file unlinked while open aside.
        let compared_here = compared.is_none_or(|file| {
            let opened = fs.stat_fd(file.as_fd());
            matches!((&current, opened), (Ok(current), Ok(opened)) if opened.identity == current.identity)
        });
        // Left uncompared only while the clock has not reached its time.
        let still_ahead = ahead.is_none_or(|modified| now() < modified);
        let unchanged = compared_here
            && still_ahead
            && current
                .as_ref()
                .is_ok_and(|current| snapshot.holds(current, deletion.identity, since));
        match current {
            Ok(_) if unchanged && deletion.compare_only => {}
            Ok(current) if unchanged => match fs.unlink(self.entry_at(), AtFlags::empty()) {
                Ok(()) => {
                    deletion.removed.store(true, Ordering::Release);
                    if let Some(state) = &mut state {
                        let left = deletion.left_after_removing(state, (key, &self.path), snapshot);
                        let unlinked = state.unlinked.entry(key).or_default();
                        unlinked.counts.push(current.nlink);
                        unlinked.left = left;
                    }
                }
                Err(error) => deletion.failed(self.path.clone(), error),
            },
            Ok(_) => deletion.keep(self.path.clone(), KeptCause::Changed),
            Err(error) => deletion.failed(self.path.clone(), error),
        }
    }

    fn same_contents(
        &self,
        contents: &Contents,
        size: u64,
        stopped: &dyn Fn() -> bool,
    ) -> Option<Result<Option<OwnedFd>, Errno>> {
        match wait_until(contents.unsettled, stopped) {
            Waited::Settled => {}
            Waited::Stopped => return None,
            Waited::SetBack => return Some(Ok(None)),
        }
        let fs = self.deletion.fs;
        let file = match fs.open_source(self.entry_at(), false) {
            Ok(Some((file, _))) => file,
            Ok(None) => return Some(Ok(None)),
            Err(error) => return Some(Err(error)),
        };
        // A byte past what the copy holds tells a file that grew.
        let end = contents.prefix.unwrap_or(size.saturating_add(1));
        match digest_of(fs, file.as_fd(), end, stopped) {
            Ok((_, Some(_))) => None,
            Ok((digest, None)) => Some(Ok(
                (digest.as_ref() == contents.digest.as_ref()).then_some(file)
            )),
            Err(error) => Some(Err(error)),
        }
    }

    fn rmdir(self, opened: Arc<OwnedFd>, loosened: Option<Loosened>, stopped: &dyn Fn() -> bool) {
        let deletion = &self.deletion;
        if deletion.compare_only {
            return;
        }
        let fs = deletion.fs;
        // An open folder keeps its inode number even where numbers change
        // between the copy and the deletion, so the name must report it.
        let named = fs
            .stat(self.entry_at(), false)
            .and_then(|named| Ok((named, fs.stat_fd(opened.as_fd())?)));
        let identity = match named {
            Ok((named, opened)) if named.identity == opened.identity => opened.identity,
            Ok(_) => return deletion.keep(self.path.clone(), KeptCause::Changed),
            Err(error) => return deletion.failed(self.path.clone(), error),
        };
        let mode = loosened.and_then(Loosened::into_mode);
        drop(opened);
        let leftovers = &deletion.unlinks.leftovers;
        let unchanged = || {
            fs.stat(self.entry_at(), false)
                .is_ok_and(|current| deletion.same(&current, Some(identity)))
        };
        match leftovers::remove_folder(fs, self.entry_at(), leftovers, stopped, &unchanged) {
            Ok(()) => return deletion.removed.store(true, Ordering::Release),
            Err(Refused::Os(Errno::NOENT)) => return,
            Err(Refused::Changed(_)) => {
                return deletion.keep(self.path.clone(), KeptCause::Changed);
            }
            Err(Refused::Stopped(_)) => {}
            Err(Refused::StillOpen(errno)) => match leftovers::holder(fs, self.entry_at()) {
                None if errno == Errno::ACCESS => deletion.failed(self.path.clone(), errno),
                holder => deletion.keep(self.path.clone(), KeptCause::StillOpen(holder)),
            },
            // Entries added meanwhile stay, and so does their folder.
            Err(Refused::Os(Errno::NOTEMPTY | Errno::EXIST)) => {
                if deletion.holds_others(self.entry_at(), &self.path) {
                    deletion.keep(self.path.clone(), KeptCause::Changed);
                }
            }
            Err(refused) => deletion.failed(self.path.clone(), refused.errno()),
        }
        if let Some(mode) = mode
            && let Ok(folder) = fs.open_dir(self.entry_at())
            && fs
                .stat_fd(folder.as_fd())
                .is_ok_and(|current| deletion.same(&current, Some(identity)))
        {
            let _ = fs.chmod_fd(folder.as_fd(), mode);
        }
    }
}
