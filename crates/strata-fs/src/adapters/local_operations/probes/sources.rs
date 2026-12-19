// SPDX-License-Identifier: MIT

use super::super::{fs_ops::EntryStat, mount_profile, native_fs};
use super::*;
use crate::{
    adapters::local_files,
    model::FileEntry,
    services::{ExpectedSource, ExpectedSources, Proof, SourceIdentity},
};
use std::{
    ffi::OsStr,
    os::fd::{AsFd, BorrowedFd},
    time::Duration,
};

#[derive(Debug)]
pub struct Source {
    pub expected: ExpectedSource,
    pub size: Option<u64>,
    pub entry: Option<FileEntry>,
}

#[derive(Debug)]
pub enum SourceError {
    Missing,
    Unavailable(io::Error),
    Cancelled,
}

type Answer = Result<Source, SourceError>;

fn unavailable() -> SourceError {
    SourceError::Unavailable(io::ErrorKind::Unsupported.into())
}

fn classify(error: Errno) -> SourceError {
    if absent(error) {
        SourceError::Missing
    } else {
        SourceError::Unavailable(error.into())
    }
}

pub(in crate::adapters::local_operations) fn at_source(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    stat: &EntryStat,
) -> Result<ExpectedSource, SourceError> {
    let path = native_fs::opened_path(parent).map_err(SourceError::Unavailable)?;
    let identity = ItemIdentity {
        traits: mount_profile::identity_at(fs(), parent),
        evidence: stat.identity.evidence(stat.file_attributes()),
    };
    Ok(ExpectedSource {
        key: Location::local(path.join(name)),
        folder: stat.is_directory(),
        link: stat.kind == FileType::Symlink,
        identity: SourceIdentity::Native(identity),
    })
}

fn native(parent: &OwnedFd, name: &OsStr) -> Answer {
    let stat = fs()
        .stat(Entry::new(parent, name), true)
        .map_err(classify)?;
    let expected = at_source(parent.as_fd(), name, &stat)?;
    Ok(Source {
        expected,
        size: Some(stat.size),
        entry: None,
    })
}

fn local_batch(
    folder: &Path,
    names: Vec<(usize, OsString)>,
    cancel: &gio::Cancellable,
    progress: &Progress,
) -> Vec<(usize, Answer)> {
    let dir = open_folder(folder);
    progress.answered(&dir);
    names
        .into_iter()
        .map(|(i, name)| {
            let result = if cancel.is_cancelled() {
                Err(SourceError::Cancelled)
            } else {
                match &dir {
                    Ok(fd) => native(fd, &name),
                    Err(e) => Err(classify(*e)),
                }
            };
            (i, result)
        })
        .collect()
}

pub(super) fn remote_info(location: &Location, info: gio::FileInfo) -> Answer {
    let attr = |key| {
        info.attribute_string(key)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let identity = match (attr("id::filesystem"), attr("id::file")) {
        (Some(volume), Some(file)) => SourceIdentity::Remote(
            mount_lanes::authority(location.uri_value().ok_or_else(unavailable)?),
            volume,
            file,
        ),
        _ => SourceIdentity::Unsupported,
    };
    let link = info.is_symlink() || info.file_type() == gio::FileType::SymbolicLink;
    let folder = !link && info.file_type() == gio::FileType::Directory;
    let size = info
        .has_attribute("standard::size")
        .then(|| u64::try_from(info.size()).ok())
        .flatten();
    let entry = local_files::entry_from_info(location.clone(), info);
    if entry.location != *location {
        return Err(unavailable());
    }
    Ok(Source {
        expected: ExpectedSource {
            key: location.clone(),
            folder,
            link,
            identity,
        },
        size,
        entry: Some(entry),
    })
}

async fn remote(location: &Location, cancel: &gio::Cancellable) -> Answer {
    let uri = location.uri_value().ok_or_else(unavailable)?;
    let file = gio::File::for_uri(uri);
    let attrs = format!("{},id::filesystem,id::file", local_files::FULL_ATTRIBUTES);
    let query = gio::CancellableFuture::new(
        file.query_info_future(
            &attrs,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        ),
        cancel.clone(),
    );
    match mount_lanes::run_remote(mount_lanes::authority(uri), Class::Interactive, query).await {
        Ok(Ok(Ok(info))) => remote_info(location, info),
        Ok(Ok(Err(e)))
            if e.matches(gio::IOErrorEnum::NotFound)
                || e.matches(gio::IOErrorEnum::NotDirectory) =>
        {
            Err(SourceError::Missing)
        }
        Ok(Ok(Err(e))) => Err(SourceError::Unavailable(io::Error::other(e))),
        Ok(Err(_)) => Err(SourceError::Cancelled),
        Err(e) => Err(SourceError::Unavailable(unanswered(e))),
    }
}

async fn bounded<T>(work: impl Future<Output = T>) -> Option<T> {
    futures_lite::future::race(async { Some(work.await) }, async {
        glib::timeout_future(Duration::from_secs(10)).await;
        None
    })
    .await
}

type Job = (Option<PathBuf>, Vec<(usize, OsString)>);

async fn probe_group(
    job: Job,
    loc: &Location,
    cancel: &gio::Cancellable,
    avoid: Arc<HashSet<PathBuf>>,
) -> Vec<(usize, Answer)> {
    let (folder, names) = job;
    let Some(folder) = folder else {
        let i = names[0].0;
        let answer = bounded(remote(loc, cancel))
            .await
            .unwrap_or_else(|| Err(timed_out()));
        return vec![(i, answer)];
    };
    let indices: Vec<_> = names.iter().map(|(i, _)| *i).collect();
    let worker = cancel.clone();
    let work = mount_lanes::run(&folder.clone(), Class::Interactive, move |progress| {
        let batch = local_batch(&folder, names, &worker, progress);
        let resolved = batch
            .iter()
            .find_map(|(_, result)| result.as_ref().ok()?.expected.key.native_path()?.parent());
        if resolved.is_some_and(|real| !independent_folder(&folder, real, &avoid)) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        Ok(batch)
    });
    let error = match bounded(work).await {
        Some(Ok(Ok(batch))) => return batch,
        Some(Ok(Err(error))) => error,
        Some(Err(reason)) => unanswered(reason),
        None => io::ErrorKind::TimedOut.into(),
    };
    indices
        .into_iter()
        .map(|i| (i, Err(SourceError::Unavailable(error.kind().into()))))
        .collect()
}

fn timed_out() -> SourceError {
    SourceError::Unavailable(io::ErrorKind::TimedOut.into())
}

/// Read one parent per worker, with a bounded number of outstanding calls. The returned
/// slots have the same order as the request, including failures.
pub async fn sources(locations: &[Location], cancel: &gio::Cancellable) -> Vec<Answer> {
    probe_sources(locations, cancel, Arc::default()).await
}

async fn probe_sources(
    locations: &[Location],
    cancel: &gio::Cancellable,
    avoid: Arc<HashSet<PathBuf>>,
) -> Vec<Answer> {
    let mut groups = BTreeMap::<PathBuf, Vec<(usize, OsString)>>::new();
    let mut jobs = Vec::new();
    let mounts = mount_watch::latest();
    let points: HashSet<&Path> = mounts.points().map(|(_, p)| p).collect();
    for (i, location) in locations.iter().enumerate() {
        if let Some(path) = location.native_path() {
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
                && path.is_absolute()
                && !points.contains(path)
            {
                groups
                    .entry(parent.to_owned())
                    .or_default()
                    .push((i, name.to_owned()));
            }
        } else {
            jobs.push((None, vec![(i, OsString::new())]));
        }
    }
    jobs.extend(groups.into_iter().map(|(p, n)| (Some(p), n)));
    let mut results: Vec<Answer> = locations.iter().map(|_| Err(unavailable())).collect();
    let context = glib::MainContext::ref_thread_default();
    let jobs = std::rc::Rc::new(std::cell::RefCell::new(jobs.into_iter()));
    let locations = std::rc::Rc::new(locations.to_vec());
    let mut workers = Vec::new();
    for _ in 0..8.min(jobs.borrow().len()) {
        let jobs = jobs.clone();
        let locations = locations.clone();
        let cancel = cancel.clone();
        let avoid = avoid.clone();
        workers.push(context.spawn_local(async move {
            let mut answers = Vec::new();
            while !cancel.is_cancelled() {
                let Some(job) = jobs.borrow_mut().next() else {
                    break;
                };
                let i = job.1[0].0;
                answers.extend(probe_group(job, &locations[i], &cancel, avoid.clone()).await);
            }
            answers
        }));
    }
    for worker in workers {
        if let Ok(batch) = worker.await {
            for (index, answer) in batch {
                results[index] = answer;
            }
        }
    }
    if cancel.is_cancelled() {
        results.fill_with(|| Err(SourceError::Cancelled));
    }
    results
}

pub fn source_error() -> glib::Error {
    glib::Error::new(
        gio::IOErrorEnum::Failed,
        &crate::i18n::tr("The item's location could not be verified."),
    )
}

/// An opened parent tells us where a lookup ended, but moving an intermediate
/// link (or a directory containing it) would break the next lookup by name.
/// Only replay aliased paths, and never include a source's final component.
fn independent_folder(folder: &Path, resolved: &Path, sources: &HashSet<PathBuf>) -> bool {
    if sources.is_empty() || folder == resolved {
        return true;
    }
    let mut current = PathBuf::new();
    // Linux permits at most 40 symlink traversals per lookup. Bound the
    // replay too, in case a link changed since the kernel resolved the path.
    let mut remaining = 40;
    walk_folder(folder, &mut current, sources, &mut remaining).is_some() && current == resolved
}

fn walk_folder(
    folder: &Path,
    current: &mut PathBuf,
    sources: &HashSet<PathBuf>,
    remaining: &mut u8,
) -> Option<()> {
    use std::path::Component;
    for part in folder.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir => {
                current.pop();
                continue;
            }
            Component::RootDir => {
                current.push(part);
                continue;
            }
            Component::Normal(name) => current.push(name),
            Component::Prefix(_) => return None,
        }
        if sources.contains(current) {
            return None;
        }
        if current.symlink_metadata().ok()?.is_symlink() {
            *remaining = remaining.checked_sub(1)?;
            let target = current.read_link().ok()?;
            current.pop();
            walk_folder(&target, current, sources, remaining)?;
        }
    }
    Some(())
}

pub async fn validate_sources(
    expected: &ExpectedSources,
    locations: &[Location],
    destination: Option<&Location>,
    cancel: &gio::Cancellable,
) -> Result<(), glib::Error> {
    validate_batch(
        expected,
        locations,
        destination.map(|d| (d, &[][..])),
        cancel,
    )
    .await
}

async fn resolved_destination(
    location: &Location,
    avoid: Arc<HashSet<PathBuf>>,
) -> Result<Location, glib::Error> {
    let Some(path) = location.native_path() else {
        return Ok(location.clone());
    };
    let folder = path.to_owned();
    bounded(mount_lanes::run(path, Class::Interactive, move |_| {
        let real = folder.canonicalize().ok()?;
        independent_folder(&folder, &real, &avoid).then_some(Location::local(real))
    }))
    .await
    .and_then(Result::ok)
    .flatten()
    .ok_or_else(source_error)
}

pub(in crate::adapters::local_operations) async fn validate_batch(
    expected: &ExpectedSources,
    locations: &[Location],
    destination: Option<(&Location, &[OsString])>,
    cancel: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let mut avoid = Arc::new(
        locations
            .iter()
            .filter_map(|loc| expected.get(loc))
            .filter(|old| old.folder || old.link)
            .filter_map(|old| old.key.native_path().map(Path::to_owned))
            .collect::<HashSet<_>>(),
    );
    let mut keys = HashSet::new();
    if let Some((folder, names)) = destination {
        let resolved = resolved_destination(folder, avoid.clone()).await?;
        if resolved
            .native_path()
            .is_some_and(|path| path.ancestors().any(|p| avoid.contains(p)))
        {
            return Err(source_error());
        }
        // Replacing or merging a destination can also break another item's
        // access path. Check these names before the first sibling moves.
        for name in names {
            let target = resolved.child(name).ok_or_else(source_error)?;
            if let Some(path) = target.native_path() {
                Arc::make_mut(&mut avoid).insert(path.to_owned());
            }
            keys.insert(target);
        }
    }
    let current = probe_sources(locations, cancel, avoid).await;
    for (loc, answer) in locations.iter().zip(current) {
        let old = expected.get(loc).ok_or_else(source_error)?;
        let now = answer.map_err(|_| source_error())?;
        if old.proof(&now.expected) != Proof::Same || !keys.insert(old.key.clone()) {
            return Err(source_error());
        }
    }
    for loc in locations {
        for path in [loc, &expected[loc].key] {
            if std::iter::successors(path.parent(), Location::parent)
                .any(|p| keys.contains(&p) || expected.contains_key(&p))
            {
                return Err(source_error());
            }
        }
    }
    cancel.set_error_if_cancelled()
}

pub(in crate::adapters::local_operations) fn matches_source(
    old: &ExpectedSource,
    entry: Entry<'_>,
    stat: &EntryStat,
) -> bool {
    at_source(entry.dir, entry.name, stat).is_ok_and(|now| old.proof(&now) == Proof::Same)
}

/// A synchronous handoff for a platform data writer. The reader must not be left waiting
/// on a stalled mount. At most two blocked workers can outlive their requests.
pub fn exportable(expected: &ExpectedSources) -> bool {
    use std::sync::{Mutex, mpsc};
    static LANES: [Mutex<()>; 2] = [Mutex::new(()), Mutex::new(())];
    if expected.is_empty() || expected.keys().any(|loc| loc.native_path().is_none()) {
        return false;
    }
    let (send, recv) = mpsc::sync_channel(1);
    let expected = expected.clone();
    let worker = std::thread::Builder::new()
        .name("check-export".into())
        .spawn(move || {
            let Some(_slot) = LANES.iter().find_map(|lock| lock.try_lock().ok()) else {
                return;
            };
            let valid = expected.iter().all(|(loc, old)| {
                let Some(path) = loc.native_path() else {
                    return false;
                };
                let Some((dir, name)) = path.parent().zip(path.file_name()) else {
                    return false;
                };
                open_folder(dir).is_ok_and(|fd| {
                    native(&fd, name).is_ok_and(|now| old.proof(&now.expected) == Proof::Same)
                })
            });
            let _ = send.send(valid);
        });
    worker.is_ok() && recv.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
}
