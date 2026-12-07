// SPDX-License-Identifier: MIT

//! Bubblewrap (`bwrap`) sandboxed process runner for Luau plugins.
//!
//! Always fails closed when `bwrap` or the sandbox runtime root is unavailable;
//! plugin commands never execute unsandboxed on the host.

use std::{
    collections::BTreeMap,
    fmt, fs,
    io::{self, Read, Write},
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Component, Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::{Pid, Signal, kill_process_group},
};

use super::{
    ADDRESS_SPACE_LIMIT_BYTES, Cancellation, process::child_pidfd, runtime, runtime::Runtime,
};

/// Fixed read-only mount directory inside the sandbox where the active preview file is bound.
pub const SANDBOX_INPUT_DIR: &str = "/input";
/// Default wall-clock timeout applied when a request does not specify one.
pub const DEFAULT_PLUGIN_PROCESS_TIMEOUT: Duration = Duration::from_secs(5);
/// Hard upper bound on wall-clock execution time for any plugin subprocess.
pub const MAX_PLUGIN_PROCESS_TIMEOUT: Duration = Duration::from_secs(10);
/// Default per-stream stdout/stderr capture limit (8 MiB).
pub const DEFAULT_PLUGIN_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
/// Hard upper bound on per-stream stdout/stderr capture size (16 MiB).
pub const MAX_PLUGIN_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

const PLUGIN_TMPFS_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
const PLUGIN_FILE_SIZE_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
const DRAIN_AFTER_TRUNCATE_BYTES: usize = 64 * 1024;
const MAX_SAFE_FILENAME_LEN: usize = 128;
const MAX_ENV_VALUE_BYTES: usize = 4096;
const WAIT_POLL_QUANTUM: Duration = Duration::from_millis(20);

const PLUGIN_SYSTEM_BINDS: &[&str] = &[
    "/lib",
    "/lib64",
    "/bin",
    "/etc/fonts",
    "/etc/ssl",
    "/etc/ld.so.cache",
    "/var/cache/fontconfig",
];

const BLOCKED_ENV_PREFIXES: &[&str] = &["LD_", "DYLD_", "GLIBC_", "BASH_FUNC_", "XDG_", "MALLOC_"];

const BLOCKED_ENV_NAMES: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "TEMP",
    "TMP",
    "LC_ALL",
    "IFS",
    "ENV",
    "BASH_ENV",
    "CDPATH",
    "GLOBIGNORE",
    "SHELLOPTS",
    "BASHOPTS",
    "PS4",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "PYTHONHOME",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
    "NODE_OPTIONS",
    "GCONV_PATH",
    "HOSTALIASES",
    "LOCALDOMAIN",
    "RES_OPTIONS",
    "GDK_PIXBUF_MODULE_FILE",
];

/// Request describing one sandboxed subprocess invocation from a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginProcessRequest {
    pub program: String,
    pub args: Vec<String>,
    pub active_file: Option<PathBuf>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    pub env: BTreeMap<String, String>,
}

impl PluginProcessRequest {
    /// Creates a request with default timeout (5s) and output cap (8 MiB).
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            active_file: None,
            stdin: None,
            timeout: DEFAULT_PLUGIN_PROCESS_TIMEOUT,
            max_output_bytes: DEFAULT_PLUGIN_OUTPUT_BYTES,
            env: BTreeMap::new(),
        }
    }

    fn effective_timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_PLUGIN_PROCESS_TIMEOUT
        } else {
            self.timeout.min(MAX_PLUGIN_PROCESS_TIMEOUT)
        }
    }

    fn effective_max_output_bytes(&self) -> usize {
        if self.max_output_bytes == 0 {
            DEFAULT_PLUGIN_OUTPUT_BYTES
        } else {
            self.max_output_bytes.min(MAX_PLUGIN_OUTPUT_BYTES)
        }
    }
}

/// Captured result of a completed sandboxed plugin subprocess.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginProcessOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub truncated: bool,
}

/// Failure modes of [`run_sandboxed`].
#[derive(Debug)]
pub enum PluginProcessError {
    SandboxUnavailable(String),
    InvalidProgram(String),
    InvalidInputFile(String),
    TimedOut,
    Cancelled,
    Io(io::Error),
}

impl fmt::Display for PluginProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SandboxUnavailable(reason) => write!(formatter, "{reason}"),
            Self::InvalidProgram(reason) => write!(formatter, "invalid plugin program: {reason}"),
            Self::InvalidInputFile(reason) => {
                write!(formatter, "invalid plugin input file: {reason}")
            }
            Self::TimedOut => write!(formatter, "sandboxed plugin process timed out"),
            Self::Cancelled => write!(formatter, "sandboxed plugin process cancelled"),
            Self::Io(error) => write!(formatter, "sandboxed plugin process I/O error: {error}"),
        }
    }
}

impl std::error::Error for PluginProcessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PluginProcessError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

struct BoundInputFile {
    original: PathBuf,
    canonical: PathBuf,
    sandbox_path: PathBuf,
}

/// Computes the deterministic, sanitized read-only mount path inside the sandbox for `host_file`.
pub fn sandbox_input_path(host_file: &Path) -> PathBuf {
    Path::new(SANDBOX_INPUT_DIR).join(safe_input_filename(host_file))
}

fn safe_input_filename(host_file: &Path) -> String {
    let Some(raw) = host_file.file_name().and_then(|name| name.to_str()) else {
        return "file".to_owned();
    };
    let sanitized: String = raw
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = sanitized.trim_start_matches('.');
    if trimmed.is_empty() {
        return "file".to_owned();
    }
    if trimmed.len() <= MAX_SAFE_FILENAME_LEN {
        return trimmed.to_owned();
    }
    if let Some((stem, ext)) = trimmed.rsplit_once('.')
        && !stem.is_empty()
        && ext.len() <= 16
    {
        let keep_stem = MAX_SAFE_FILENAME_LEN.saturating_sub(ext.len() + 1);
        return format!("{}.{ext}", &stem[..keep_stem.min(stem.len())]);
    }
    trimmed[..MAX_SAFE_FILENAME_LEN].to_owned()
}

fn validate_program(program: &str, runtime_root: &str) -> Result<(), PluginProcessError> {
    if program.is_empty() || program.trim().is_empty() {
        return Err(PluginProcessError::InvalidProgram(
            "program name cannot be empty".to_owned(),
        ));
    }
    if program.contains('\0') {
        return Err(PluginProcessError::InvalidProgram(
            "program name cannot contain NUL bytes".to_owned(),
        ));
    }
    let path = Path::new(program);
    if !program.contains('/') {
        let single_name = matches!(
            path.components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(part)] if *part == program
        );
        return if single_name {
            Ok(())
        } else {
            Err(PluginProcessError::InvalidProgram(format!(
                "invalid command name `{program}`"
            )))
        };
    }
    if !path.is_absolute() {
        return Err(PluginProcessError::InvalidProgram(format!(
            "relative paths are not allowed: `{program}`"
        )));
    }
    let plain_components = path
        .components()
        .all(|component| matches!(component, Component::RootDir | Component::Normal(_)));
    if !plain_components {
        return Err(PluginProcessError::InvalidProgram(format!(
            "path traversal is not allowed: `{program}`"
        )));
    }
    if path.starts_with(runtime_root) || path.starts_with("/bin") {
        Ok(())
    } else {
        Err(PluginProcessError::InvalidProgram(format!(
            "program path `{program}` is outside sandbox runtime root `{runtime_root}`"
        )))
    }
}

fn resolve_input_file(path: &Path) -> Result<BoundInputFile, PluginProcessError> {
    if path.as_os_str().is_empty() || path.to_string_lossy().contains('\0') {
        return Err(PluginProcessError::InvalidInputFile(
            "input file path is empty or contains NUL".to_owned(),
        ));
    }
    let canonical = fs::canonicalize(path).map_err(|error| {
        PluginProcessError::InvalidInputFile(format!(
            "cannot resolve `{}`: {error}",
            path.display()
        ))
    })?;
    let metadata = fs::metadata(&canonical).map_err(|error| {
        PluginProcessError::InvalidInputFile(format!(
            "cannot stat `{}`: {error}",
            canonical.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(PluginProcessError::InvalidInputFile(format!(
            "`{}` is not a regular file",
            path.display()
        )));
    }
    Ok(BoundInputFile {
        original: path.to_path_buf(),
        canonical,
        sandbox_path: sandbox_input_path(path),
    })
}

fn is_safe_env_var(key: &str, value: &str) -> bool {
    if key.is_empty() || value.len() > MAX_ENV_VALUE_BYTES || value.contains('\0') {
        return false;
    }
    let mut bytes = key.bytes();
    let valid_first = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_');
    if !valid_first || !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
        return false;
    }
    let upper = key.to_ascii_uppercase();
    if BLOCKED_ENV_NAMES.contains(&upper.as_str()) {
        return false;
    }
    !BLOCKED_ENV_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
}

fn rewrite_args(
    args: &[String],
    active_file: Option<&BoundInputFile>,
) -> Result<Vec<String>, PluginProcessError> {
    let mut rewritten = Vec::with_capacity(args.len());
    for arg in args {
        if arg.contains('\0') {
            return Err(PluginProcessError::InvalidProgram(
                "argument cannot contain NUL bytes".to_owned(),
            ));
        }
        let mapped = match active_file {
            Some(bound) => {
                let sandbox_str = bound.sandbox_path.to_string_lossy();
                let matches_host = bound.original.to_str().is_some_and(|s| arg == s)
                    || bound.canonical.to_str().is_some_and(|s| arg == s);
                if arg == "{file}" || matches_host {
                    sandbox_str.into_owned()
                } else if arg.contains("{file}") {
                    arg.replace("{file}", &sandbox_str)
                } else {
                    arg.clone()
                }
            }
            None => arg.clone(),
        };
        rewritten.push(mapped);
    }
    Ok(rewritten)
}

fn append_sandbox_binds(
    command: &mut Command,
    runtime: &Runtime,
    active_file: Option<&BoundInputFile>,
) {
    command.args([
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--size",
        &PLUGIN_TMPFS_LIMIT_BYTES.to_string(),
        "--tmpfs",
        "/tmp",
        "--dir",
        SANDBOX_INPUT_DIR,
        "--dir",
        "/etc",
        "--ro-bind",
        runtime.root.as_str(),
        runtime.root.as_str(),
    ]);
    for bind in PLUGIN_SYSTEM_BINDS {
        command.args(["--ro-bind-try", bind, bind]);
    }
    if let Some(bound) = active_file {
        command
            .arg("--ro-bind")
            .arg(&bound.canonical)
            .arg(&bound.sandbox_path);
    }
}

fn build_bwrap_command(
    bwrap: &Path,
    runtime: &Runtime,
    request: &PluginProcessRequest,
    active_file: Option<&BoundInputFile>,
) -> Result<Command, PluginProcessError> {
    validate_program(&request.program, &runtime.root)?;
    let rewritten_args = rewrite_args(&request.args, active_file)?;

    let mut command = Command::new(bwrap);
    command.args([
        "--die-with-parent",
        "--unshare-all",
        "--new-session",
        "--clearenv",
        "--setenv",
        "PATH",
        runtime.path.as_str(),
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "HOME",
        "/nonexistent",
        "--setenv",
        "TMPDIR",
        "/tmp",
        "--setenv",
        "XDG_CACHE_HOME",
        "/tmp/cache",
        "--setenv",
        "MALLOC_ARENA_MAX",
        "1",
    ]);
    for (key, value) in &request.env {
        if is_safe_env_var(key, value) {
            command.args(["--setenv", key.as_str(), value.as_str()]);
        } else {
            tracing::debug!(env_key = %key, "dropping disallowed plugin subprocess env var");
        }
    }
    append_sandbox_binds(&mut command, runtime, active_file);
    command.arg("--");
    if Path::new(&runtime.prlimit).is_file() {
        command
            .arg(&runtime.prlimit)
            .arg(format!("--as={ADDRESS_SPACE_LIMIT_BYTES}"))
            .arg(format!("--cpu={}", MAX_PLUGIN_PROCESS_TIMEOUT.as_secs()))
            .arg(format!("--fsize={PLUGIN_FILE_SIZE_LIMIT_BYTES}"))
            .arg("--");
    }
    command.arg(&request.program);
    command.args(&rewritten_args);
    Ok(command)
}

/// Runs `request` inside a strict `bwrap` sandbox, enforcing cancellation, timeout, and output caps.
///
/// Always fails closed with [`PluginProcessError::SandboxUnavailable`] if `bwrap` or the sandbox
/// runtime root is missing.
pub fn run_sandboxed(
    request: &PluginProcessRequest,
    cancel: &Cancellation,
) -> Result<PluginProcessOutput, PluginProcessError> {
    let bwrap = crate::trusted_command::resolve_unprivileged("bwrap").map_err(|error| {
        PluginProcessError::SandboxUnavailable(super::sandbox_unavailable(&error))
    })?;
    run_sandboxed_with_bwrap(Some(&bwrap), runtime::current(), request, cancel)
}

fn run_sandboxed_with_bwrap(
    bwrap: Option<&Path>,
    runtime: &Runtime,
    request: &PluginProcessRequest,
    cancel: &Cancellation,
) -> Result<PluginProcessOutput, PluginProcessError> {
    if cancel.is_cancelled() {
        return Err(PluginProcessError::Cancelled);
    }
    let Some(bwrap) = bwrap.filter(|path| path.is_file()) else {
        return Err(PluginProcessError::SandboxUnavailable(
            super::sandbox_unavailable("bwrap binary not found"),
        ));
    };
    if !Path::new(&runtime.root).is_dir() {
        return Err(PluginProcessError::SandboxUnavailable(format!(
            "sandbox runtime root `{}` is unavailable",
            runtime.root
        )));
    }

    let bound_input = request
        .active_file
        .as_deref()
        .map(resolve_input_file)
        .transpose()?;
    let mut command = build_bwrap_command(bwrap, runtime, request, bound_input.as_ref())?;
    command.stdin(if request.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    command.process_group(0);

    let mut child = command.spawn().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            PluginProcessError::SandboxUnavailable(super::sandbox_start_failed(&error))
        } else {
            PluginProcessError::Io(error)
        }
    })?;

    execute_monitored_child(&mut child, request, cancel)
}

fn execute_monitored_child(
    child: &mut Child,
    request: &PluginProcessRequest,
    cancel: &Cancellation,
) -> Result<PluginProcessOutput, PluginProcessError> {
    let max_output = request.effective_max_output_bytes();
    let timeout = request.effective_timeout();
    let stdin_pipe = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdin_handle = match (stdin_pipe, request.stdin.clone()) {
        (Some(mut pipe), Some(bytes)) => Some(thread::spawn(move || {
            let _ = pipe.write_all(&bytes);
        })),
        _ => None,
    };
    let stdout_handle =
        stdout_pipe.map(|pipe| thread::spawn(move || read_bounded_stream(pipe, max_output)));
    let stderr_handle =
        stderr_pipe.map(|pipe| thread::spawn(move || read_bounded_stream(pipe, max_output)));

    let wait_result = wait_with_timeout_and_cancel(child, timeout, cancel);
    if wait_result.is_err() {
        kill_and_reap(child);
    }

    if let Some(handle) = stdin_handle {
        let _ = handle.join();
    }
    let (stdout, stdout_truncated) = stdout_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let (stderr, stderr_truncated) = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();

    let status = wait_result?;
    Ok(PluginProcessOutput {
        status: exit_status_code(status),
        stdout,
        stderr,
        timed_out: false,
        truncated: stdout_truncated || stderr_truncated,
    })
}

fn read_bounded_stream(mut reader: impl Read, limit: usize) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let mut truncated = false;
    let mut drained_extra = 0usize;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                let remaining = limit.saturating_sub(output.len());
                let take = remaining.min(read);
                if take > 0 {
                    output.extend_from_slice(&chunk[..take]);
                }
                if take < read {
                    truncated = true;
                    drained_extra = drained_extra.saturating_add(read - take);
                    if drained_extra >= DRAIN_AFTER_TRUNCATE_BYTES {
                        break;
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (output, truncated)
}

fn wait_with_timeout_and_cancel(
    child: &mut Child,
    timeout: Duration,
    cancel: &Cancellation,
) -> Result<ExitStatus, PluginProcessError> {
    let deadline = Instant::now() + timeout;
    let pidfd = child_pidfd(child);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if cancel.is_cancelled() {
            return Err(PluginProcessError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(PluginProcessError::TimedOut);
        }
        wait_step(pidfd.as_ref(), deadline);
    }
}

fn wait_step(pidfd: Option<&rustix::fd::OwnedFd>, deadline: Instant) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let quantum = remaining.min(WAIT_POLL_QUANTUM);
    let Some(pidfd) = pidfd else {
        thread::sleep(quantum);
        return;
    };
    let timeout = Timespec {
        tv_sec: quantum.as_secs() as i64,
        tv_nsec: i64::from(quantum.subsec_nanos()),
    };
    let mut fds = [PollFd::new(pidfd, PollFlags::IN)];
    if poll(&mut fds, Some(&timeout)).is_err() {
        thread::sleep(Duration::from_millis(1));
    }
}

fn kill_and_reap(child: &mut Child) {
    if let Ok(raw_pid) = i32::try_from(child.id())
        && let Some(process_group) = Pid::from_raw(raw_pid)
    {
        let _ = kill_process_group(process_group, Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn exit_status_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| status.signal().map_or(-1, |signal| 128 + signal))
}

#[cfg(test)]
mod tests;
