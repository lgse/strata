// SPDX-License-Identifier: MIT

use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{self, Write},
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use futures_channel::oneshot;

use super::{FileStamp, LinkPolicy, file_stamp};
use crate::util::ui_thread;

const EXIT_FLUSH_WAIT: Duration = Duration::from_secs(10);

type Job = Box<dyn FnOnce() + Send>;

#[cfg(test)]
type DiskOpHook = Box<dyn FnOnce(&Path) + Send>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Policy {
    State,
    Config,
}

impl Policy {
    fn link_policy(self) -> LinkPolicy {
        match self {
            Self::State => LinkPolicy::Reject,
            Self::Config => LinkPolicy::FollowUserOwned,
        }
    }
}

fn apply_save(
    path: &Path,
    contents: Option<Vec<u8>>,
    policy: Policy,
) -> io::Result<Option<FileStamp>> {
    match contents {
        Some(contents) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            super::atomic_write_with(path, policy.link_policy(), |file| file.write_all(&contents))
                .map(Some)
        }
        None => super::remove_with(path, policy.link_policy()).map(|()| None),
    }
}

type Produce = Box<dyn FnOnce() -> io::Result<Vec<u8>> + Send>;

/// Also returns a lock the writer holds until the file has been replaced.
type ProduceLocked = Box<dyn FnOnce(&Path) -> io::Result<(Vec<u8>, Option<fs::File>)> + Send>;
type OnWritten = Box<dyn FnOnce(&Path, FileStamp) + Send>;

enum Contents {
    Bytes(Vec<u8>),
    Produced(Produce),
    ProducedLocked(ProduceLocked, OnWritten),
    Removed,
}

struct Save {
    contents: Contents,
    policy: Policy,
    failure: Option<&'static str>,
    done: Vec<oneshot::Sender<io::Result<Option<FileStamp>>>>,
}

enum Task {
    Run(Job),
    Save { path: PathBuf, save: Save },
}

#[derive(Default)]
struct Queue {
    tasks: VecDeque<Task>,
    running: bool,
    submitted: u64,
}

impl Queue {
    /// Finds a pending save for `path` that can absorb a newer save without
    /// reordering across any intervening `Task::Run` barrier.
    fn pending_save(&mut self, path: &Path) -> Option<&mut Save> {
        for task in self.tasks.iter_mut().rev() {
            match task {
                Task::Run(_) => return None,
                Task::Save {
                    path: existing,
                    save,
                } if existing == path => return Some(save),
                Task::Save { .. } => {}
            }
        }
        None
    }
}

pub struct Writer {
    queue: Mutex<Queue>,
    wake: Condvar,
    idle: Condvar,
    known: Mutex<HashMap<PathBuf, FileStamp>>,
    #[cfg(test)]
    after_disk_op: Mutex<Option<DiskOpHook>>,
}

impl Writer {
    pub fn start(name: &str) -> &'static Self {
        let writer: &'static Self = Box::leak(Box::new(Self {
            queue: Mutex::default(),
            wake: Condvar::new(),
            idle: Condvar::new(),
            known: Mutex::default(),
            #[cfg(test)]
            after_disk_op: Mutex::default(),
        }));
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || writer.work())
            .expect("settings writer thread");
        writer
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) {
        let mut queue = self.lock();
        loop {
            let Some(task) = queue.tasks.pop_front() else {
                self.idle.notify_all();
                queue = self
                    .wake
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            queue.running = true;
            drop(queue);
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| match task {
                Task::Run(job) => job(),
                Task::Save { path, save } => self.write(&path, save),
            }));
            if outcome.is_err() {
                tracing::error!("a settings file job panicked");
            }
            queue = self.lock();
            queue.running = false;
        }
    }

    fn write(&self, path: &Path, save: Save) {
        let mut _lock = None;
        let mut on_written = None;
        let contents = match save.contents {
            Contents::Bytes(contents) => Ok(Some(contents)),
            Contents::Produced(produce) => produce().map(Some),
            Contents::ProducedLocked(produce, written) => produce(path).map(|(contents, lock)| {
                _lock = lock;
                on_written = Some(written);
                Some(contents)
            }),
            Contents::Removed => Ok(None),
        };
        let result = contents.and_then(|contents| apply_save(path, contents, save.policy));
        #[cfg(test)]
        if let Some(hook) = self
            .after_disk_op
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            hook(path);
        }
        if let Ok(stamp) = result {
            self.note(path, stamp);
            if let (Some(written), Some(stamp)) = (on_written, stamp) {
                written(path, stamp);
            }
        }
        if let (Err(error), Some(failure)) = (&result, save.failure) {
            tracing::warn!(%error, path = %path.display(), "{failure}");
        }
        let mut done = save.done;
        let newest = done.pop();
        for older in done {
            let _ = older.send(
                result
                    .as_ref()
                    .copied()
                    .map_err(|error| io::Error::new(error.kind(), error.to_string())),
            );
        }
        if let Some(newest) = newest {
            let _ = newest.send(result);
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<PathBuf, FileStamp>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, path: &Path, stamp: Option<FileStamp>) {
        match stamp {
            Some(stamp) => self.known().insert(path.to_path_buf(), stamp),
            None => self.known().remove(path),
        };
    }

    fn changed_elsewhere(&self, path: &Path) -> Option<FileStamp> {
        file_stamp(path).filter(|stamp| self.known().get(path) != Some(stamp))
    }

    fn reread<T>(
        &self,
        path: &Path,
        parse: impl FnOnce(&str) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let Some(stamp) = self.changed_elsewhere(path) else {
            return Ok(None);
        };
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let parsed = parse(&contents)?;
        self.note(path, Some(stamp));
        Ok(Some(parsed))
    }

    fn submit(&self, task: Task) {
        let mut queue = self.lock();
        queue.tasks.push_back(task);
        queue.submitted += 1;
        drop(queue);
        self.wake.notify_one();
    }

    pub fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (send, receive) = oneshot::channel();
        self.submit(Task::Run(Box::new(move || {
            let _ = send.send(job());
        })));
        receive
    }

    fn save(
        &self,
        path: PathBuf,
        contents: Contents,
        policy: Policy,
        failure: Option<&'static str>,
    ) -> oneshot::Receiver<io::Result<Option<FileStamp>>> {
        let (send, receive) = oneshot::channel();
        let mut queue = self.lock();
        let superseded = if let Some(waiting) = queue.pending_save(&path) {
            let previous = std::mem::replace(&mut waiting.contents, contents);
            waiting.policy = policy;
            waiting.failure = failure;
            waiting.done.push(send);
            Some(previous)
        } else {
            queue.tasks.push_back(Task::Save {
                path,
                save: Save {
                    contents,
                    policy,
                    failure,
                    done: vec![send],
                },
            });
            None
        };
        queue.submitted += 1;
        drop(queue);
        self.wake.notify_one();
        drop(superseded);
        receive
    }

    pub fn flush(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let mut queue = self.lock();
        while queue.running || !queue.tasks.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            queue = self
                .idle
                .wait_timeout(queue, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    #[cfg(test)]
    fn on_next_disk_op(&self, hook: impl FnOnce(&Path) + Send + 'static) {
        *self
            .after_disk_op
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Box::new(hook));
    }

    #[cfg(any(test, feature = "test-support"))]
    fn submitted(&self) -> u64 {
        self.lock().submitted
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn hold(&self) -> Held {
        let (started, wait_started) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        drop(self.run(move || {
            let _ = started.send(());
            let _ = released.recv();
        }));
        wait_started.recv().expect("held writer");
        Held(release)
    }
}

#[cfg(any(test, feature = "test-support"))]
pub struct Held(
    #[expect(dead_code, reason = "dropping it releases the writer")] std::sync::mpsc::Sender<()>,
);

fn shared() -> &'static Writer {
    static SHARED: OnceLock<&'static Writer> = OnceLock::new();
    SHARED.get_or_init(|| Writer::start("strata-settings"))
}

pub fn run<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    shared().run(job)
}

pub fn save(
    path: PathBuf,
    contents: Option<Vec<u8>>,
    policy: Policy,
    failure: Option<&'static str>,
) -> oneshot::Receiver<io::Result<Option<FileStamp>>> {
    let contents = contents.map_or(Contents::Removed, Contents::Bytes);
    shared().save(path, contents, policy, failure)
}

pub fn save_produced(
    path: PathBuf,
    policy: Policy,
    failure: &'static str,
    produce: impl FnOnce() -> io::Result<Vec<u8>> + Send + 'static,
) {
    let contents = Contents::Produced(Box::new(produce));
    drop(shared().save(path, contents, policy, Some(failure)));
}

/// Runs `written` after a successful replace, while the producer's lock is still
/// held and before the next save can start. Coalesced requests only run the newest
/// producer and its matching callback.
pub fn save_locked(
    path: PathBuf,
    policy: Policy,
    produce: impl FnOnce(&Path) -> io::Result<(Vec<u8>, Option<fs::File>)> + Send + 'static,
    written: impl FnOnce(&Path, FileStamp) + Send + 'static,
) -> oneshot::Receiver<io::Result<Option<FileStamp>>> {
    shared().save(
        path,
        Contents::ProducedLocked(Box::new(produce), Box::new(written)),
        policy,
        None,
    )
}

pub fn reread<T: Send + 'static>(
    path: PathBuf,
    parse: impl FnOnce(&str) -> io::Result<T> + Send + 'static,
) -> oneshot::Receiver<io::Result<Option<T>>> {
    let writer = shared();
    writer.run(move || writer.reread(&path, parse))
}

pub fn note(path: &Path, stamp: Option<FileStamp>) {
    shared().note(path, stamp);
}

pub fn flush(wait: Duration) -> bool {
    ui_thread::assert_off();
    shared().flush(wait)
}

pub fn flush_at_exit() {
    let _exit = ui_thread::allow(ui_thread::Exception::ExitFlush);
    if !flush(EXIT_FLUSH_WAIT) {
        tracing::warn!("quitting before Strata's own files finished saving");
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn hold() -> Held {
    shared().hold()
}

#[cfg(any(test, feature = "test-support"))]
pub fn settle() {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let submitted = shared().submitted();
        {
            let _allowed = ui_thread::allow(ui_thread::Exception::TestSetup);
            assert!(
                flush(deadline.saturating_duration_since(Instant::now())),
                "the settings writer did not finish"
            );
        }
        for _ in 0..100 {
            if !context.iteration(false) {
                break;
            }
        }
        if shared().submitted() == submitted && shared().flush(Duration::ZERO) {
            return;
        }
        assert!(Instant::now() < deadline, "the settings writer kept busy");
    }
}

#[cfg(test)]
mod tests;
