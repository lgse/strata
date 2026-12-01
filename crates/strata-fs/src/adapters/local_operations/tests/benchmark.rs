// SPDX-License-Identifier: MIT

use super::*;

pub(super) struct Benchmark {
    pub(super) count: usize,
    pub(super) root: PathBuf,
    pub(super) unique: u128,
}

impl Benchmark {
    pub(super) fn from_env(default_count: usize) -> Result<Self, Box<dyn Error>> {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos();
        let count = std::env::var("STRATA_DELETE_BENCH_FILES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default_count);
        let root = std::env::var_os("STRATA_DELETE_BENCH_ROOT")
            .map(PathBuf::from)
            .unwrap_or(std::env::current_dir()?.join("target/delete-benchmark"));
        fs::create_dir_all(&root)?;
        Ok(Self {
            count,
            root,
            unique,
        })
    }
    pub(super) fn tree(&self, label: &str) -> Result<PathBuf, Box<dyn Error>> {
        let root = self.root.join(format!("{label}-{}", self.unique));
        fs::create_dir(&root)?;
        for d in 0..256usize.min(self.count.max(1)) {
            fs::create_dir(root.join(format!("dir-{d}")))?;
        }
        for i in 0..self.count {
            fs::File::create(root.join(format!("dir-{}/item-{i}", i % 256)))?;
        }
        Ok(root)
    }
    pub(super) fn sync(&self) -> Result<(), Box<dyn Error>> {
        use rustix::fs::{Mode, OFlags, open, syncfs};
        syncfs(open(
            &self.root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?)?;
        Ok(())
    }
    pub(super) fn files_per_second(&self, elapsed: Duration) -> f64 {
        self.count as f64 / elapsed.as_secs_f64().max(f64::EPSILON)
    }
}

pub(super) fn worker_counts() -> Vec<usize> {
    let avail = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .max(1);
    let mut counts = vec![1, 2, 4, avail];
    counts.sort_unstable();
    counts.dedup();
    counts.retain(|w| *w <= avail);
    counts
}

fn parent_and_name(root: &Path) -> Result<(OwnedFd, OsString), Box<dyn Error>> {
    Ok((
        open_local_parent_directory(root.parent().ok_or("no parent")?)?,
        root.file_name().ok_or("no name")?.to_owned(),
    ))
}

pub(super) fn delete_sequentially(root: &Path) -> Result<Duration, Box<dyn Error>> {
    let (parent, name) = parent_and_name(root)?;
    let t0 = Instant::now();
    glib::MainContext::default()
        .block_on(sequential_delete_local(parent, name))
        .map_err(io::Error::other)?;
    Ok(t0.elapsed())
}

pub(super) fn delete_with_workers(
    root: &Path,
    workers: Option<usize>,
) -> Result<(usize, Duration), Box<dyn Error>> {
    let (parent, name) = parent_and_name(root)?;
    let target = PinnedEntry {
        parent: Arc::new(parent),
        name,
        identity: None,
    };
    let detected = super::super::local_delete_worker_count(std::slice::from_ref(&target));
    let t0 = Instant::now();
    super::super::parallel_delete_local_blocking_with_workers(
        vec![target],
        Arc::new(AtomicBool::new(false)),
        workers.unwrap_or(detected),
        &Default::default(),
    )
    .map_err(io::Error::other)?;
    Ok((detected, t0.elapsed()))
}

pub(super) fn report(
    bench: &Benchmark,
    serial: Duration,
    prod_w: usize,
    meas: &[(usize, Duration)],
) -> Result<(), Box<dyn Error>> {
    let at = |w| meas.iter().find(|m| m.0 == w).map(|m| m.1);
    let (prod, single) = (at(prod_w).ok_or("missing prod")?, at(1).ok_or("missing 1")?);
    println!("files: {}; production workers: {prod_w}", bench.count);
    println!(
        "legacy sequential: {:.3}s ({:.0} files/s)",
        serial.as_secs_f64(),
        bench.files_per_second(serial)
    );
    for (w, e) in meas {
        println!(
            "workers={w}: elapsed={:.3}s ({:.0} files/s)",
            e.as_secs_f64(),
            bench.files_per_second(*e)
        );
    }
    println!(
        "production parallel speedup: {:.2}x; end-to-end speedup: {:.2}x",
        single.as_secs_f64() / prod.as_secs_f64().max(f64::EPSILON),
        serial.as_secs_f64() / prod.as_secs_f64().max(f64::EPSILON)
    );
    Ok(())
}

fn sequential_delete_local(
    parent: OwnedFd,
    name: OsString,
) -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
    use super::super::{
        LocalDeleteStep, ensure_local_delete_target_unchanged, open_local_delete_target,
        run_local_delete_step,
    };
    let s = |e: io::Error| e.to_string();
    Box::pin(async move {
        let (sp, sn) = (parent.try_clone().map_err(s)?, name.clone());
        let step = run_local_delete_step(move || {
            open_local_delete_target(&sp, &sn, None, false).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?;
        let LocalDeleteStep::Directory { handle, children } = step else {
            return Ok(());
        };
        for child in children {
            let (cp, ch, cn) = (
                parent.try_clone().map_err(s)?,
                handle.try_clone().map_err(s)?,
                name.clone(),
            );
            run_local_delete_step(move || ensure_local_delete_target_unchanged(&cp, &cn, &ch))
                .await
                .map_err(|e| e.to_string())?;
            sequential_delete_local(handle.try_clone().map_err(s)?, child).await?;
        }
        run_local_delete_step(move || {
            ensure_local_delete_target_unchanged(&parent, &name, &handle)?;
            rustix::fs::unlinkat(&parent, &name, rustix::fs::AtFlags::REMOVEDIR)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())
    })
}
