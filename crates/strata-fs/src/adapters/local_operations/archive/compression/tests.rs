// SPDX-License-Identifier: MIT

mod encoding;
mod members;
mod publishing;

use super::super::fixtures::{
    COMPRESSION_STAGE, HomeTrashGuard, compression_stage_mode, names, never_cancelled,
    set_times_without_following, stages, tempdir_on_home_device, write_compression_fixture,
};
use super::{ArchiveError, inspect_archive_sources, process_umask, write_staged_archive};
use crate::{
    adapters::local_operations::tests::fs_quirks::{FsQuirks, Op, Quirks, Trash, recreated},
    services::{ArchiveFormat, PlacedSnapshot, ReplacedOriginal, TransferConflict},
    test_support::ASYNC_MAIN_CONTEXT_DEFAULT,
};
use rustix::io::Errno;
use std::{
    collections::BTreeMap,
    error::Error,
    ffi::OsString,
    fmt::Debug,
    fs,
    io::{Read, Write},
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const HOLD_LIMIT: Duration = Duration::from_secs(30);
const NFS_SUPER_MAGIC: rustix::fs::FsWord = 0x6969;
const TMPFS_MAGIC: rustix::fs::FsWord = 0x0102_1994;

type Staged = Result<(String, Option<ReplacedOriginal>, Option<PlacedSnapshot>), ArchiveError>;
type Compressed = Result<(String, Option<ReplacedOriginal>), ArchiveError>;

#[derive(Default)]
struct HeldWriter {
    held: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    spawned: std::cell::Cell<bool>,
}

impl HeldWriter {
    fn hold(&self) -> impl Fn() -> Result<(), String> + Send + 'static {
        let (held, released) = (self.held.clone(), self.released.clone());
        move || {
            held.store(true, Ordering::Release);
            let deadline = Instant::now() + HOLD_LIMIT;
            while !released.load(Ordering::Acquire) {
                if Instant::now() >= deadline {
                    return Err("writer never released".into());
                }
                std::thread::yield_now();
            }
            Ok(())
        }
    }

    fn spawn<T: 'static>(&self, fut: impl Future<Output = T> + 'static) -> glib::JoinHandle<T> {
        let ended = self.ended.clone();
        self.spawned.set(true);
        glib::MainContext::default().spawn_local(async move {
            let out = fut.await;
            ended.store(true, Ordering::Release);
            out
        })
    }

    fn wait_until_held<T: Debug + 'static>(
        &self,
        task: &mut glib::JoinHandle<T>,
    ) -> Result<(), String> {
        let ctx = glib::MainContext::default();
        let deadline = Instant::now() + HOLD_LIMIT;
        while !self.held.load(Ordering::Acquire) {
            if self.ended.load(Ordering::Acquire) {
                return Err(format!("ended early: {:?}", ctx.block_on(task)));
            }
            if Instant::now() >= deadline {
                return Err("writer timeout".into());
            }
            ctx.iteration(false);
            std::thread::yield_now();
        }
        Ok(())
    }

    fn release(&self) {
        self.released.store(true, Ordering::Release);
    }
}

impl Drop for HeldWriter {
    fn drop(&mut self) {
        self.release();
        if self.spawned.get() {
            let ctx = glib::MainContext::default();
            let deadline = Instant::now() + HOLD_LIMIT;
            while !self.ended.load(Ordering::Acquire) && Instant::now() < deadline {
                ctx.iteration(false);
                std::thread::yield_now();
            }
        }
    }
}

fn serial() -> Result<crate::test_support::MainContextGuard<'static>, String> {
    ASYNC_MAIN_CONTEXT_DEFAULT.lock().map_err(|e| e.to_string())
}

fn stage_archive(
    dest: &Path,
    archive: &Path,
    conflict: TransferConflict,
    bytes: &'static [u8],
) -> Staged {
    glib::MainContext::default().block_on(write_staged_archive(
        dest,
        archive,
        conflict,
        never_cancelled(),
        None,
        move |mut f| {
            f.write_all(bytes).map_err(|e| e.to_string())?;
            Ok(())
        },
    ))
}

fn publish_replacement(dest: &Path, conflict: TransferConflict) -> (Compressed, bool) {
    let encoded = Arc::new(AtomicBool::new(false));
    let w = encoded.clone();
    let res = glib::MainContext::default().block_on(write_staged_archive(
        dest,
        &dest.join("existing.zip"),
        conflict,
        never_cancelled(),
        None,
        move |mut f| {
            w.store(true, Ordering::Relaxed);
            f.write_all(b"replacement").map_err(|e| e.to_string())?;
            Ok(())
        },
    ));
    (res.map(|(n, o, _)| (n, o)), encoded.load(Ordering::Relaxed))
}
