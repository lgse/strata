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
/// Fixed read-only mount directory inside the sandbox where a workspace directory is bound.
pub const SANDBOX_WORKSPACE_DIR: &str = "/workspace";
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

const BLOCKED_ENV_PREFIXES: &[&str] = &[
    "LD_",
    "DYLD_",
    "GLIBC_",
    "BASH_FUNC_",
    "XDG_",
    "MALLOC_",
    "GIT_",
];

const RESERVED_SANDBOX_PREFIXES: &[&str] = &[
    "/proc",
    "/dev",
    "/tmp",
    "/etc",
    "/lib",
    "/lib64",
    "/bin",
    "/usr",
    SANDBOX_INPUT_DIR,
    SANDBOX_WORKSPACE_DIR,
];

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

/// Read-only host mount scope exposed inside the `bwrap` sandbox.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ProcessMountScope {
    /// No host files or workspace directories are mounted.
    #[default]
    None,
    /// Mounts a single canonical preview file read-only at `/input/<sanitized_name>`.
    ActiveFile(PathBuf),
    /// Mounts a canonical host directory read-only at `/workspace`, sets `--chdir`,
    /// and optionally binds additional host-validated read-only paths.
    WorkspaceDir {
        /// Canonical host directory mounted read-only at `/workspace`.
        root: PathBuf,
        /// Validated relative path inside `root` passed to `bwrap --chdir`.
        cwd_rel: PathBuf,
        /// Additional host-validated read-only binds `(canonical_host_path, sandbox_abs_path)`.
        extra_ro_binds: Vec<(PathBuf, PathBuf)>,
    },
}

/// Request describing one sandboxed subprocess invocation from a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginProcessRequest {
    pub program: String,
    pub args: Vec<String>,
    pub mount_scope: ProcessMountScope,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    pub env: BTreeMap<String, String>,
    /// Host-injected environment variables applied AFTER untrusted `env` filtering.
    pub host_env: Vec<(String, String)>,
}

impl PluginProcessRequest {
    /// Creates a request with default timeout (5s) and output cap (8 MiB).
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            mount_scope: ProcessMountScope::None,
            stdin: None,
            timeout: DEFAULT_PLUGIN_PROCESS_TIMEOUT,
            max_output_bytes: DEFAULT_PLUGIN_OUTPUT_BYTES,
            env: BTreeMap::new(),
            host_env: Vec::new(),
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

struct BoundWorkspaceDir {
    original_root: PathBuf,
    canonical_root: PathBuf,
    original_dir: PathBuf,
    canonical_dir: PathBuf,
    sandbox_chdir: PathBuf,
    extra_ro_binds: Vec<(PathBuf, PathBuf)>,
}

enum ResolvedMountScope {
    None,
    ActiveFile(BoundInputFile),
    WorkspaceDir(BoundWorkspaceDir),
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

fn resolve_mount_scope(
    scope: &ProcessMountScope,
) -> Result<ResolvedMountScope, PluginProcessError> {
    match scope {
        ProcessMountScope::None => Ok(ResolvedMountScope::None),
        ProcessMountScope::ActiveFile(path) => {
            Ok(ResolvedMountScope::ActiveFile(resolve_input_file(path)?))
        }
        ProcessMountScope::WorkspaceDir {
            root,
            cwd_rel,
            extra_ro_binds,
        } => Ok(ResolvedMountScope::WorkspaceDir(resolve_workspace_dir(
            root,
            cwd_rel,
            extra_ro_binds,
        )?)),
    }
}

fn resolve_workspace_dir(
    root: &Path,
    cwd_rel: &Path,
    extra_ro_binds: &[(PathBuf, PathBuf)],
) -> Result<BoundWorkspaceDir, PluginProcessError> {
    if root.as_os_str().is_empty() || root.to_string_lossy().contains('\0') {
        return Err(PluginProcessError::InvalidInputFile(
            "workspace root path is empty or contains NUL".to_owned(),
        ));
    }
    let canonical_root = fs::canonicalize(root).map_err(|error| {
        PluginProcessError::InvalidInputFile(format!(
            "cannot resolve workspace root `{}`: {error}",
            root.display()
        ))
    })?;
    let root_meta = fs::metadata(&canonical_root).map_err(|error| {
        PluginProcessError::InvalidInputFile(format!(
            "cannot stat workspace root `{}`: {error}",
            canonical_root.display()
        ))
    })?;
    if !root_meta.is_dir() {
        return Err(PluginProcessError::InvalidInputFile(format!(
            "workspace root `{}` is not a directory",
            root.display()
        )));
    }

    let (original_dir, canonical_dir, sandbox_chdir) =
        resolve_workspace_cwd(root, &canonical_root, cwd_rel)?;

    let mut resolved_extra = Vec::with_capacity(extra_ro_binds.len());
    for (host_path, sandbox_path) in extra_ro_binds {
        resolved_extra.push(validate_extra_ro_bind(host_path, sandbox_path)?);
    }

    Ok(BoundWorkspaceDir {
        original_root: root.to_path_buf(),
        canonical_root,
        original_dir,
        canonical_dir,
        sandbox_chdir,
        extra_ro_binds: resolved_extra,
    })
}

fn resolve_workspace_cwd(
    root: &Path,
    canonical_root: &Path,
    cwd_rel: &Path,
) -> Result<(PathBuf, PathBuf, PathBuf), PluginProcessError> {
    let normalized_rel = validate_cwd_rel(cwd_rel)?;
    if normalized_rel.as_os_str().is_empty() {
        return Ok((
            root.to_path_buf(),
            canonical_root.to_path_buf(),
            PathBuf::from(SANDBOX_WORKSPACE_DIR),
        ));
    }
    let joined = canonical_root.join(&normalized_rel);
    let canon_dir = fs::canonicalize(&joined).map_err(|error| {
        PluginProcessError::InvalidInputFile(format!(
            "cannot resolve workspace cwd `{}`: {error}",
            normalized_rel.display()
        ))
    })?;
    if !canon_dir.starts_with(canonical_root) || !fs::metadata(&canon_dir).is_ok_and(|m| m.is_dir())
    {
        return Err(PluginProcessError::InvalidInputFile(format!(
            "workspace cwd `{}` escapes workspace root or is not a directory",
            normalized_rel.display()
        )));
    }
    Ok((
        root.join(&normalized_rel),
        canon_dir,
        Path::new(SANDBOX_WORKSPACE_DIR).join(&normalized_rel),
    ))
}

fn validate_cwd_rel(cwd_rel: &Path) -> Result<PathBuf, PluginProcessError> {
    let raw = cwd_rel.to_string_lossy();
    if raw.contains('\0') || raw.contains('\\') {
        return Err(PluginProcessError::InvalidInputFile(
            "workspace cwd cannot contain NUL or backslash".to_owned(),
        ));
    }
    let mut normalized = PathBuf::new();
    for comp in cwd_rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => normalized.push(seg),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PluginProcessError::InvalidInputFile(format!(
                    "workspace cwd `{}` must be relative and stay inside workspace",
                    cwd_rel.display()
                )));
            }
        }
    }
    Ok(normalized)
}

fn validate_extra_ro_bind(
    host_path: &Path,
    sandbox_path: &Path,
) -> Result<(PathBuf, PathBuf), PluginProcessError> {
    if host_path.as_os_str().is_empty() || host_path.to_string_lossy().contains('\0') {
        return Err(PluginProcessError::InvalidInputFile(
            "extra_ro_bind host path is empty or contains NUL".to_owned(),
        ));
    }
    let sandbox_raw = sandbox_path.to_string_lossy();
    if !sandbox_path.is_absolute() || sandbox_raw.contains('\0') || sandbox_raw.contains('\\') {
        return Err(PluginProcessError::InvalidInputFile(format!(
            "extra_ro_bind sandbox path `{}` must be a clean absolute POSIX path",
            sandbox_path.display()
        )));
    }
    let mut normal_count = 0usize;
    for comp in sandbox_path.components() {
        match comp {
            Component::RootDir => {}
            Component::Normal(_) => normal_count += 1,
            Component::CurDir | Component::ParentDir | Component::Prefix(_) => {
                return Err(PluginProcessError::InvalidInputFile(format!(
                    "extra_ro_bind sandbox path `{}` cannot contain relative components",
                    sandbox_path.display()
                )));
            }
        }
    }
    if normal_count == 0
        || RESERVED_SANDBOX_PREFIXES
            .iter()
            .any(|prefix| sandbox_path.starts_with(prefix))
    {
        return Err(PluginProcessError::InvalidInputFile(format!(
            "extra_ro_bind sandbox path `{}` targets a reserved sandbox location",
            sandbox_path.display()
        )));
    }
    let canonical_host = fs::canonicalize(host_path).map_err(|error| {
        PluginProcessError::InvalidInputFile(format!(
            "cannot resolve extra_ro_bind `{}`: {error}",
            host_path.display()
        ))
    })?;
    Ok((canonical_host, sandbox_path.to_path_buf()))
}

fn is_valid_env_ident(key: &str) -> bool {
    let mut bytes = key.bytes();
    let valid_first = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_');
    valid_first && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_safe_env_var(key: &str, value: &str) -> bool {
    if !is_valid_env_ident(key) || value.len() > MAX_ENV_VALUE_BYTES || value.contains('\0') {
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

fn is_valid_host_env_var(key: &str, value: &str) -> bool {
    is_valid_env_ident(key) && value.len() <= MAX_ENV_VALUE_BYTES && !value.contains('\0')
}

fn rewrite_args(
    args: &[String],
    mount_scope: &ResolvedMountScope,
) -> Result<Vec<String>, PluginProcessError> {
    let mut rewritten = Vec::with_capacity(args.len());
    for arg in args {
        if arg.contains('\0') {
            return Err(PluginProcessError::InvalidProgram(
                "argument cannot contain NUL bytes".to_owned(),
            ));
        }
        let mapped = match mount_scope {
            ResolvedMountScope::ActiveFile(bound) => rewrite_active_file_arg(arg, bound),
            ResolvedMountScope::WorkspaceDir(ws) => rewrite_workspace_arg(arg, ws),
            ResolvedMountScope::None => arg.clone(),
        };
        rewritten.push(mapped);
    }
    Ok(rewritten)
}

fn rewrite_active_file_arg(arg: &str, bound: &BoundInputFile) -> String {
    let sandbox_str = bound.sandbox_path.to_string_lossy();
    let matches_host = bound.original.to_str().is_some_and(|s| arg == s)
        || bound.canonical.to_str().is_some_and(|s| arg == s);
    if arg == "{file}" || matches_host {
        sandbox_str.into_owned()
    } else if arg.contains("{file}") {
        arg.replace("{file}", &sandbox_str)
    } else {
        arg.to_owned()
    }
}

fn rewrite_workspace_arg(arg: &str, ws: &BoundWorkspaceDir) -> String {
    let sandbox_dir = ws.sandbox_chdir.to_string_lossy();
    let matches_dir = ws.original_dir.to_str().is_some_and(|s| arg == s)
        || ws.canonical_dir.to_str().is_some_and(|s| arg == s);
    let matches_root = ws.original_root.to_str().is_some_and(|s| arg == s)
        || ws.canonical_root.to_str().is_some_and(|s| arg == s);
    if arg == "{dir}" || matches_dir {
        sandbox_dir.into_owned()
    } else if arg == "{root}" || matches_root {
        SANDBOX_WORKSPACE_DIR.to_owned()
    } else if arg.contains("{dir}") || arg.contains("{root}") {
        arg.replace("{root}", SANDBOX_WORKSPACE_DIR)
            .replace("{dir}", &sandbox_dir)
    } else {
        arg.to_owned()
    }
}

fn append_sandbox_binds(
    command: &mut Command,
    runtime: &Runtime,
    mount_scope: &ResolvedMountScope,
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
    match mount_scope {
        ResolvedMountScope::None => {}
        ResolvedMountScope::ActiveFile(bound) => {
            command
                .arg("--ro-bind")
                .arg(&bound.canonical)
                .arg(&bound.sandbox_path);
        }
        ResolvedMountScope::WorkspaceDir(ws) => {
            command
                .arg("--ro-bind")
                .arg(&ws.canonical_root)
                .arg(SANDBOX_WORKSPACE_DIR);
            for (host_canon, sandbox_abs) in &ws.extra_ro_binds {
                command.arg("--ro-bind").arg(host_canon).arg(sandbox_abs);
            }
            command.arg("--chdir").arg(&ws.sandbox_chdir);
        }
    }
}

fn build_bwrap_command(
    bwrap: &Path,
    runtime: &Runtime,
    request: &PluginProcessRequest,
    mount_scope: &ResolvedMountScope,
) -> Result<Command, PluginProcessError> {
    validate_program(&request.program, &runtime.root)?;
    let rewritten_args = rewrite_args(&request.args, mount_scope)?;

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
    for (key, value) in &request.host_env {
        if is_valid_host_env_var(key, value) {
            command.args(["--setenv", key.as_str(), value.as_str()]);
        } else {
            tracing::warn!(env_key = %key, "ignoring malformed host_env entry");
        }
    }
    append_sandbox_binds(&mut command, runtime, mount_scope);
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

    let resolved_scope = resolve_mount_scope(&request.mount_scope)?;
    let mut command = build_bwrap_command(bwrap, runtime, request, &resolved_scope)?;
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
