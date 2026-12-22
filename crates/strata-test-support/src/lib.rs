// SPDX-License-Identifier: MIT

//! Test helpers shared by Strata's crates. A dev-dependency only: nothing here ships.

mod private_context;
pub mod temp_base;
#[cfg(test)]
mod tests;

pub use private_context::PrivateContext;

use std::{
    io::Write,
    sync::{Arc, Condvar, LockResult, Mutex, MutexGuard, Once, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use tracing_subscriber::fmt::MakeWriter;

pub struct TestMutex(Mutex<()>);

impl Default for TestMutex {
    fn default() -> Self {
        Self::new()
    }
}

impl TestMutex {
    pub const fn new() -> Self {
        Self(Mutex::new(()))
    }

    pub fn lock(&self) -> LockResult<MutexGuard<'_, ()>> {
        match self.0.lock() {
            Ok(guard) => Ok(guard),
            Err(error) => {
                self.0.clear_poison();
                Ok(error.into_inner())
            }
        }
    }
}

pub static ASYNC_MAIN_CONTEXT_DEFAULT: MainContextLock = MainContextLock(TestMutex::new());

pub struct MainContextLock(TestMutex);

pub struct MainContextGuard<'a> {
    _lock: MutexGuard<'a, ()>,
    first_source: u32,
}

impl MainContextLock {
    pub fn lock(&self) -> LockResult<MainContextGuard<'_>> {
        let lock = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(MainContextGuard {
            _lock: lock,
            first_source: next_source_id(),
        })
    }
}

impl Drop for MainContextGuard<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let context = glib::MainContext::default();
        for id in self.first_source..next_source_id() {
            if let Some(task) = task_at(&context, id) {
                task.destroy();
            }
        }
        settle(&context);
    }
}

const SETTLED_AFTER: Duration = Duration::from_millis(100);
const SETTLE_LIMIT: Duration = Duration::from_secs(2);

fn settle(context: &glib::MainContext) {
    let limit = Instant::now() + SETTLE_LIMIT;
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < SETTLED_AFTER && Instant::now() < limit {
        if context.iteration(false) {
            quiet_since = Instant::now();
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn next_source_id() -> u32 {
    next_source_id_in(&glib::MainContext::default())
}

fn next_source_id_in(context: &glib::MainContext) -> u32 {
    let probe = glib::idle_source_new(None, glib::Priority::LOW, || glib::ControlFlow::Break);
    let id = probe.attach(Some(context)).as_raw();
    probe.destroy();
    id
}

#[expect(unsafe_code, reason = "glib-rs does not list a context's sources")]
fn source_at(context: &glib::MainContext, id: u32) -> Option<glib::Source> {
    let id = std::num::NonZeroU32::new(id)?;
    // SAFETY: the id is not 0, the only value `SourceId` forbids.
    let id = unsafe { glib::translate::from_glib(id.get()) };
    context.find_source_by_id(&id)
}

#[expect(unsafe_code, reason = "glib-rs does not tell a context's tasks apart")]
fn task_at(context: &glib::MainContext, id: u32) -> Option<glib::Source> {
    static TASK_FUNCS: OnceLock<usize> = OnceLock::new();
    let funcs = |source: &glib::Source| {
        // SAFETY: a `Source` holds a reference to its `GSource`.
        unsafe { (*source.as_ptr()).source_funcs as usize }
    };
    let tasks = *TASK_FUNCS.get_or_init(|| {
        let task = PrivateContext::new().spawn(std::future::pending::<()>());
        let tasks = funcs(task.source());
        task.abort();
        tasks
    });
    source_at(context, id).filter(|source| funcs(source) == tasks)
}

#[derive(Clone, Default)]
pub struct LogWriter(Arc<Mutex<Vec<u8>>>);

pub struct LogWriterGuard<'a>(MutexGuard<'a, Vec<u8>>);

impl Write for LogWriterGuard<'_> {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.0.write(buffer)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl<'a> MakeWriter<'a> for LogWriter {
    type Writer = LogWriterGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        LogWriterGuard(self.0.lock().unwrap_or_else(|error| error.into_inner()))
    }
}

impl LogWriter {
    fn output(&self) -> String {
        let output = self.0.lock().unwrap_or_else(|error| error.into_inner());
        String::from_utf8_lossy(&output).into_owned()
    }
}

static LOG_CAPTURE: TestMutex = TestMutex::new();

static GLOBAL_SINK: Once = Once::new();

fn install_global_sink() {
    GLOBAL_SINK.call_once(|| {
        let sink = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(std::io::sink)
            .finish();
        let _installed = tracing::subscriber::set_global_default(sink);
    });
}

pub fn capture_logs(action: impl FnOnce()) -> String {
    install_global_sink();
    let _guard = LOG_CAPTURE.lock();
    let writer = LogWriter::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, action);
    writer.output()
}

pub fn captured_event<'a>(output: &'a str, message: &str) -> &'a str {
    output
        .lines()
        .find(|line| line.contains(message))
        .unwrap_or_else(|| panic!("missing {message:?} event in:\n{output}"))
}

pub fn create_empty_file(path: &std::path::Path) -> std::io::Result<()> {
    use rustix::fs::{Mode, OFlags};
    rustix::fs::open(
        path,
        OFlags::CREATE | OFlags::EXCL | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o644),
    )
    .map(drop)
    .map_err(std::io::Error::from)
}

#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<(bool, bool)>, Condvar)>);

impl Gate {
    pub fn racer(&self) -> Box<dyn FnMut() + Send> {
        let gate = self.clone();
        Box::new(move || {
            let (state, changed) = &*gate.0;
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            state.0 = true;
            changed.notify_all();
            while !state.1 {
                state = changed.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
        })
    }

    pub fn reached(&self) -> bool {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    pub fn release(&self) {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
        self.0.1.notify_all();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.release();
    }
}

pub fn serve_http_once(response: Vec<u8>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("loopback listener");
    let port = listener.local_addr().expect("listener address").port();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        // Read the request head first so the response isn't lost to a reset.
        let mut buffer = [0_u8; 8192];
        let mut used = 0;
        while used < buffer.len() {
            match stream.read(&mut buffer[used..]) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    used += count;
                    if buffer[..used].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
            }
        }
        let _ = stream.write_all(&response);
        let _ = stream.flush();
    });
    format!("http://127.0.0.1:{port}")
}

/// An HTTP server on this computer whose files a test can change while it runs.
pub struct FileServer {
    pub url: String,
    state: Arc<Mutex<Served>>,
}

#[derive(Default)]
struct Served {
    files: std::collections::BTreeMap<String, Vec<u8>>,
    requests: Vec<String>,
}

impl FileServer {
    pub fn start() -> Self {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("loopback listener");
        let port = listener.local_addr().expect("listener address").port();
        let state = Arc::new(Mutex::new(Served::default()));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let _ = answer(stream, &shared);
            }
        });
        Self {
            url: format!("http://127.0.0.1:{port}"),
            state,
        }
    }

    fn state(&self) -> MutexGuard<'_, Served> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Serves `bytes` at `path`, which starts with a slash.
    pub fn put(&self, path: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.state().files.insert(path.into(), bytes.into());
    }

    pub fn remove(&self, path: &str) {
        self.state().files.remove(path);
    }

    /// The paths asked for so far.
    pub fn requests(&self) -> Vec<String> {
        self.state().requests.clone()
    }
}

/// Answers one request. A file's `ETag` changes with its content.
fn answer(mut stream: std::net::TcpStream, state: &Mutex<Served>) -> std::io::Result<()> {
    use std::{
        hash::{DefaultHasher, Hash as _, Hasher as _},
        io::{BufRead as _, BufReader},
    };
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let head: Vec<String> = BufReader::new(&stream)
        .lines()
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .collect();
    let path = head
        .first()
        .and_then(|line| line.split(' ').nth(1))
        .unwrap_or_default()
        .to_owned();
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    let body = state.files.get(&path).cloned();
    state.requests.push(path);
    drop(state);
    let mut hasher = DefaultHasher::new();
    body.hash(&mut hasher);
    let etag = format!("\"{:x}\"", hasher.finish());
    let current = head
        .iter()
        .filter_map(|line| line.split_once(": "))
        .any(|(name, value)| name.eq_ignore_ascii_case("if-none-match") && value == etag);
    let (status, body) = match body {
        Some(_) if current => ("304 Not Modified", Vec::new()),
        Some(body) => ("200 OK", body),
        None => ("404 Not Found", Vec::new()),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)
}

pub fn distinct_device_dirs(name: &str) -> Option<(tempfile::TempDir, tempfile::TempDir)> {
    use std::os::unix::fs::MetadataExt;
    let dirs = (|| {
        let first = tempfile::tempdir().ok()?;
        let shm = std::path::Path::new("/dev/shm");
        if !shm.is_dir() {
            return None;
        }
        let second = tempfile::TempDir::new_in(shm).ok()?;
        let first_dev = std::fs::metadata(first.path()).ok()?.dev();
        let second_dev = std::fs::metadata(second.path()).ok()?.dev();
        (first_dev != second_dev).then_some((first, second))
    })();
    if dirs.is_none() {
        assert!(
            std::env::var_os("STRATA_REQUIRE_DEVICE_TESTS").is_none(),
            "{name} requires two filesystems: /dev/shm must be a distinct device from the temp dir"
        );
        eprintln!("Skipping {name}: /dev/shm is not a distinct device from the temp dir");
    }
    dirs
}

/// Names the one test an isolated child runs.
const ISOLATED_CHILD: &str = "STRATA_ISOLATED_TEST";

pub fn isolated_test(
    name: &str,
    extra_env: impl IntoIterator<Item = (impl AsRef<std::ffi::OsStr>, impl AsRef<std::ffi::OsStr>)>,
    prepare: impl FnOnce() -> bool,
    run: impl FnOnce(),
) {
    if std::env::var(ISOLATED_CHILD).as_deref() == Ok(name) {
        if prepare() {
            run();
        }
        return;
    }
    let extra_env: Vec<(std::ffi::OsString, std::ffi::OsString)> = extra_env
        .into_iter()
        .map(|(key, value)| (key.as_ref().to_owned(), value.as_ref().to_owned()))
        .collect();
    let sandbox = tempfile::tempdir().expect("isolated preferences");
    let home = sandbox.path().join("home");
    std::fs::create_dir_all(&home).expect("isolated home");
    let mut command = std::process::Command::new(std::env::current_exe().expect("test executable"));
    command
        // The parent already selected this exact case, including explicit --ignored runs.
        .args(["--exact", name, "--nocapture", "--include-ignored"])
        .env(ISOLATED_CHILD, name)
        .env_remove("XDG_CURRENT_DESKTOP")
        .env("HOME", home)
        .env("XDG_STATE_HOME", sandbox.path().join("state"))
        .env("XDG_CONFIG_HOME", sandbox.path().join("config"))
        .env("XDG_CACHE_HOME", sandbox.path().join("cache"))
        .env("XDG_DATA_HOME", sandbox.path().join("data"));
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let status = command.status().expect("isolated test starts");
    assert!(status.success(), "{name} failed");
}
