// SPDX-License-Identifier: MIT

//! Host-side [`PluginHostBridge`] implementation for Strata (`StrataHostBridge`).
//!
//! Enforces active-file scoping on `file_read_*`, bounded reads, clipboard size caps,
//! read-only filesystem queries, mandatory `bwrap` jailing for subprocess execution via
//! `strata_preview::sandbox::plugin_process::run_sandboxed`, live theme snapshots, and
//! bounded one-shot timers.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use strata_luau::{
    FsEntry, FsStat, HostError, HostResult, PluginHostBridge, ProcessRunOutput, ProcessRunRequest,
    ThemeInfo, UnixHttpGetRequest, UnixHttpResponse,
};
use strata_plugin_ir::ProcessScope;
use strata_preview::sandbox::Cancellation;
use strata_preview::sandbox::plugin_process::{
    DEFAULT_PLUGIN_OUTPUT_BYTES, DEFAULT_PLUGIN_PROCESS_TIMEOUT, PluginProcessError,
    PluginProcessRequest, ProcessMountScope, run_sandboxed,
};

/// Hard upper bound per host read operation (16 MiB).
pub(crate) const MAX_HOST_READ_BYTES: usize = 16 * 1024 * 1024;
/// Hard upper bound on text written to the clipboard by a plugin (1 MiB).
pub(crate) const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;
/// Hard upper bound on entries returned by `strata.fs.list_dir`.
const MAX_LIST_DIR_ENTRIES: usize = 2_048;
/// Maximum simultaneous pending timers across plugins.
const MAX_PENDING_TIMERS: usize = 64;
/// Maximum one-shot timer delay (5 minutes).
const MAX_TIMER_DELAY_MS: u64 = 300_000;

/// One-shot timer entry scheduled by a plugin via `strata.timer.after_ms`.
#[derive(Clone, Debug)]
pub(crate) struct ScheduledTimer {
    pub(crate) id: u64,
    pub(crate) plugin_id: String,
    pub(crate) action_id: String,
    pub(crate) fire_at: Instant,
}

/// Thread-safe bounded timer registry polled by the Luau worker loop.
pub(crate) struct TimerRegistry {
    next_id: AtomicU64,
    entries: Mutex<Vec<ScheduledTimer>>,
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Default for TimerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TimerRegistry {
    pub(crate) fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            entries: Mutex::new(Vec::new()),
            wake: Mutex::new(None),
        }
    }

    pub(crate) fn set_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        let mut slot = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = Some(waker);
    }

    pub(crate) fn schedule(
        &self,
        plugin_id: &str,
        delay_ms: u64,
        action_id: &str,
    ) -> HostResult<u64> {
        if action_id.trim().is_empty() {
            return Err(HostError::InvalidArgument(
                "timer action_id cannot be empty".to_owned(),
            ));
        }
        let clamped_ms = delay_ms.min(MAX_TIMER_DELAY_MS);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let fire_at = Instant::now() + Duration::from_millis(clamped_ms);

        {
            let mut list = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
            if list.len() >= MAX_PENDING_TIMERS {
                return Err(HostError::OperationFailed(
                    "too many pending plugin timers".to_owned(),
                ));
            }
            list.push(ScheduledTimer {
                id,
                plugin_id: plugin_id.to_owned(),
                action_id: action_id.to_owned(),
                fire_at,
            });
            list.sort_by_key(|entry| entry.fire_at);
        }

        let wake = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(wake) = wake {
            wake();
        }
        Ok(id)
    }

    pub(crate) fn cancel(&self, plugin_id: &str, timer_id: u64) {
        let mut list = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        list.retain(|entry| !(entry.id == timer_id && entry.plugin_id == plugin_id));
    }

    pub(crate) fn clear_for_plugin(&self, plugin_id: &str) {
        let mut list = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        list.retain(|entry| entry.plugin_id != plugin_id);
    }

    pub(crate) fn clear_all(&self) {
        let mut list = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        list.clear();
    }

    /// Pops all timers whose deadline has arrived by `now`.
    pub(crate) fn take_due(&self, now: Instant) -> Vec<ScheduledTimer> {
        let mut list = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let split = list.partition_point(|entry| entry.fire_at <= now);
        if split == 0 {
            return Vec::new();
        }
        list.drain(..split).collect()
    }

    /// Returns the duration until the earliest pending timer fires, if any.
    pub(crate) fn next_wait(&self, now: Instant) -> Option<Duration> {
        let list = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let earliest = list.first()?.fire_at;
        Some(earliest.saturating_duration_since(now))
    }
}

/// Hardened `GIT_*` environment variables unconditionally injected by the host after untrusted
/// env filtering so neither direct `git` calls nor wrapper binaries/interpreters can bypass them.
pub(crate) const HARDENED_GIT_ENV: &[(&str, &str)] = &[
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

/// Workspace mount and Git scope binding supplied by the annotator worker for `WorkspaceDir` runs.
#[derive(Clone, Debug)]
pub(crate) struct WorkspaceProcessContext {
    pub(crate) root: PathBuf,
    pub(crate) default_cwd_rel: PathBuf,
    pub(crate) extra_ro_binds: Vec<(PathBuf, PathBuf)>,
    pub(crate) host_env: Vec<(String, String)>,
}

/// Active `[process]` policy bound to a plugin ID for `strata.process.run` enforcement.
#[derive(Clone, Debug)]
pub(crate) struct ProcessPolicyContext {
    pub(crate) scope: ProcessScope,
    pub(crate) allowed_programs: Vec<String>,
    pub(crate) workspace: Option<WorkspaceProcessContext>,
}

/// RAII guard restoring a plugin's previous [`ProcessPolicyContext`] on drop.
pub(crate) struct ProcessPolicyGuard {
    map: Arc<Mutex<HashMap<String, ProcessPolicyContext>>>,
    plugin_id: String,
    prev: Option<ProcessPolicyContext>,
}

impl Drop for ProcessPolicyGuard {
    fn drop(&mut self) {
        let mut policies = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        match self.prev.take() {
            Some(prev) => {
                policies.insert(self.plugin_id.clone(), prev);
            }
            None => {
                policies.remove(&self.plugin_id);
            }
        }
    }
}

/// Active `[unix_http]` policy bound to a plugin ID for `strata.unix_http.get` enforcement.
#[derive(Clone, Debug)]
pub(crate) struct UnixHttpPolicyContext {
    pub(crate) allowed_sockets: Vec<String>,
    pub(crate) allowed_paths: Vec<String>,
}

/// RAII guard restoring a plugin's previous [`UnixHttpPolicyContext`] on drop.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "RAII scoped policy guard for hooks and tests")
)]
pub(crate) struct UnixHttpPolicyGuard {
    map: Arc<Mutex<HashMap<String, UnixHttpPolicyContext>>>,
    plugin_id: String,
    prev: Option<UnixHttpPolicyContext>,
}

impl Drop for UnixHttpPolicyGuard {
    fn drop(&mut self) {
        let mut policies = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        match self.prev.take() {
            Some(prev) => {
                policies.insert(self.plugin_id.clone(), prev);
            }
            None => {
                policies.remove(&self.plugin_id);
            }
        }
    }
}

/// RAII guard temporarily permitting `strata.clipboard.copy` during user-initiated sidebar actions.
pub(crate) struct ClipboardAllowedGuard {
    flag: Arc<AtomicBool>,
    prev: bool,
}

impl Drop for ClipboardAllowedGuard {
    fn drop(&mut self) {
        self.flag.store(self.prev, Ordering::Release);
    }
}

/// RAII guard restoring the bridge's active preview cancellation handle on drop.
pub(crate) struct ActiveCancelGuard {
    slot: Arc<Mutex<Option<Cancellation>>>,
    prev: Option<Cancellation>,
}

impl Drop for ActiveCancelGuard {
    fn drop(&mut self) {
        let mut guard = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = self.prev.take();
    }
}

/// Production [`PluginHostBridge`] connecting sandboxed Luau VMs to Strata services.
pub(crate) struct StrataHostBridge {
    theme: Arc<RwLock<ThemeInfo>>,
    active_cancel: Arc<Mutex<Option<Cancellation>>>,
    active_files: Mutex<HashMap<String, PathBuf>>,
    process_policies: Arc<Mutex<HashMap<String, ProcessPolicyContext>>>,
    unix_http_policies: Arc<Mutex<HashMap<String, UnixHttpPolicyContext>>>,
    clipboard_allowed: Arc<AtomicBool>,
    clipboard_sink: Arc<dyn Fn(String) + Send + Sync>,
    timers: Arc<TimerRegistry>,
}

impl StrataHostBridge {
    pub(crate) fn new(
        theme: Arc<RwLock<ThemeInfo>>,
        timers: Arc<TimerRegistry>,
        clipboard_sink: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Self {
        Self {
            theme,
            active_cancel: Arc::new(Mutex::new(None)),
            active_files: Mutex::new(HashMap::new()),
            process_policies: Arc::new(Mutex::new(HashMap::new())),
            unix_http_policies: Arc::new(Mutex::new(HashMap::new())),
            clipboard_allowed: Arc::new(AtomicBool::new(true)),
            clipboard_sink,
            timers,
        }
    }

    /// Configures whether `strata.clipboard.copy` is permitted by default on this bridge.
    pub(crate) fn set_clipboard_allowed(&self, allowed: bool) {
        self.clipboard_allowed.store(allowed, Ordering::Release);
    }

    /// Temporarily permits `strata.clipboard.copy` until the returned guard is dropped.
    pub(crate) fn allow_clipboard_scoped(&self) -> ClipboardAllowedGuard {
        let prev = self.clipboard_allowed.swap(true, Ordering::AcqRel);
        ClipboardAllowedGuard {
            flag: Arc::clone(&self.clipboard_allowed),
            prev,
        }
    }

    /// Sets or clears the persistent `[unix_http]` policy for `plugin_id`.
    pub(crate) fn set_unix_http_policy(
        &self,
        plugin_id: &str,
        policy: Option<UnixHttpPolicyContext>,
    ) {
        let mut policies = self
            .unix_http_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match policy {
            Some(p) => {
                policies.insert(plugin_id.to_owned(), p);
            }
            None => {
                policies.remove(plugin_id);
            }
        }
    }

    /// Temporarily binds a `[unix_http]` policy for `plugin_id` until the returned guard drops.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "RAII scoped policy helper for hooks and tests")
    )]
    pub(crate) fn push_unix_http_policy(
        &self,
        plugin_id: &str,
        policy: UnixHttpPolicyContext,
    ) -> UnixHttpPolicyGuard {
        let mut policies = self
            .unix_http_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let prev = policies.insert(plugin_id.to_owned(), policy);
        UnixHttpPolicyGuard {
            map: Arc::clone(&self.unix_http_policies),
            plugin_id: plugin_id.to_owned(),
            prev,
        }
    }

    /// Clears all bound `[unix_http]` policies across plugins.
    pub(crate) fn clear_all_unix_http_policies(&self) {
        self.unix_http_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Sets or clears the persistent `[process]` policy for `plugin_id`.
    pub(crate) fn set_process_policy(&self, plugin_id: &str, policy: Option<ProcessPolicyContext>) {
        let mut policies = self
            .process_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match policy {
            Some(p) => {
                policies.insert(plugin_id.to_owned(), p);
            }
            None => {
                policies.remove(plugin_id);
            }
        }
    }

    /// Clears all bound `[process]` policies across plugins.
    pub(crate) fn clear_all_process_policies(&self) {
        self.process_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Temporarily binds a `[process]` policy for `plugin_id` until the returned guard drops.
    pub(crate) fn push_process_policy(
        &self,
        plugin_id: &str,
        policy: ProcessPolicyContext,
    ) -> ProcessPolicyGuard {
        let mut policies = self
            .process_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let prev = policies.insert(plugin_id.to_owned(), policy);
        ProcessPolicyGuard {
            map: Arc::clone(&self.process_policies),
            plugin_id: plugin_id.to_owned(),
            prev,
        }
    }

    /// Records (or clears) the canonical active preview target file for `plugin_id`.
    pub(crate) fn set_active_file(&self, plugin_id: &str, path: Option<&Path>) {
        let mut files = self
            .active_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match path {
            Some(p) => {
                let canonical = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                files.insert(plugin_id.to_owned(), canonical);
            }
            None => {
                files.remove(plugin_id);
            }
        }
    }

    /// Clears all tracked active preview target files across plugins.
    pub(crate) fn clear_all_active_files(&self) {
        self.active_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Binds `cancel` as the active preview cancellation flag while a Luau hook executes.
    pub(crate) fn push_cancel(&self, cancel: Cancellation) -> ActiveCancelGuard {
        let mut guard = self
            .active_cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let prev = guard.replace(cancel);
        ActiveCancelGuard {
            slot: Arc::clone(&self.active_cancel),
            prev,
        }
    }

    fn current_cancel(&self) -> Cancellation {
        self.active_cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_default()
    }

    fn verify_active_file(&self, plugin_id: &str, file_path: &str) -> HostResult<PathBuf> {
        validate_path_str(file_path)?;
        let expected = self
            .active_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(plugin_id)
            .cloned()
            .ok_or_else(|| {
                HostError::Denied("no active preview target bound for plugin".to_owned())
            })?;
        let canonical = fs::canonicalize(file_path).map_err(map_io_error)?;
        if canonical != expected {
            return Err(HostError::Denied(
                "file path does not match active preview target".to_owned(),
            ));
        }
        Ok(canonical)
    }
}

impl PluginHostBridge for StrataHostBridge {
    fn file_read_text(
        &self,
        plugin_id: &str,
        file_path: &str,
        max_bytes: usize,
    ) -> HostResult<String> {
        let verified = self.verify_active_file(plugin_id, file_path)?;
        read_bounded_text_path(&verified, max_bytes)
    }

    fn file_read_bytes(
        &self,
        plugin_id: &str,
        file_path: &str,
        offset: u64,
        len: usize,
    ) -> HostResult<Vec<u8>> {
        let verified = self.verify_active_file(plugin_id, file_path)?;
        read_bounded_bytes_path(&verified, offset, len)
    }

    fn clipboard_copy(&self, _plugin_id: &str, text: &str) -> HostResult<()> {
        if !self.clipboard_allowed.load(Ordering::Acquire) {
            return Err(HostError::Denied(
                "clipboard access is only permitted during user-initiated actions".to_owned(),
            ));
        }
        if text.len() > MAX_CLIPBOARD_BYTES {
            return Err(HostError::InvalidArgument(format!(
                "clipboard payload exceeds {MAX_CLIPBOARD_BYTES} byte limit"
            )));
        }
        (self.clipboard_sink)(text.to_owned());
        Ok(())
    }

    fn fs_exists(&self, _plugin_id: &str, path: &str) -> HostResult<bool> {
        validate_path_str(path)?;
        Ok(Path::new(path).exists())
    }

    fn fs_read_text(&self, _plugin_id: &str, path: &str, max_bytes: usize) -> HostResult<String> {
        validate_path_str(path)?;
        read_bounded_text_path(Path::new(path), max_bytes)
    }

    fn fs_read_bytes(
        &self,
        _plugin_id: &str,
        path: &str,
        offset: u64,
        len: usize,
    ) -> HostResult<Vec<u8>> {
        validate_path_str(path)?;
        read_bounded_bytes_path(Path::new(path), offset, len)
    }

    fn fs_list_dir(&self, _plugin_id: &str, path: &str) -> HostResult<Vec<FsEntry>> {
        validate_path_str(path)?;
        let entries = fs::read_dir(path).map_err(map_io_error)?;
        let mut out = Vec::new();
        for item in entries.take(MAX_LIST_DIR_ENTRIES) {
            let Ok(entry) = item else {
                continue;
            };
            let entry_path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let sym_meta = fs::symlink_metadata(&entry_path).ok();
            let is_symlink = sym_meta
                .as_ref()
                .is_some_and(|m| m.file_type().is_symlink());
            let target_meta = if is_symlink {
                fs::metadata(&entry_path).ok().or(sym_meta)
            } else {
                sym_meta
            };
            let (is_dir, is_file, size) = match target_meta {
                Some(meta) => (meta.is_dir(), meta.is_file(), meta.len()),
                None => (false, false, 0),
            };
            out.push(FsEntry {
                name,
                path: entry_path.to_string_lossy().into_owned(),
                is_dir,
                is_file,
                is_symlink,
                size,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn fs_stat(&self, _plugin_id: &str, path: &str) -> HostResult<FsStat> {
        validate_path_str(path)?;
        let p = Path::new(path);
        let sym_meta = match fs::symlink_metadata(p) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(FsStat {
                    exists: false,
                    ..FsStat::default()
                });
            }
            Err(err) => return Err(map_io_error(err)),
        };
        let is_symlink = sym_meta.file_type().is_symlink();
        let meta = if is_symlink {
            fs::metadata(p).unwrap_or(sym_meta)
        } else {
            sym_meta
        };
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok());
        Ok(FsStat {
            exists: true,
            is_dir: meta.is_dir(),
            is_file: meta.is_file(),
            is_symlink,
            size: meta.len(),
            modified_unix,
        })
    }

    fn process_run(
        &self,
        plugin_id: &str,
        request: ProcessRunRequest,
    ) -> HostResult<ProcessRunOutput> {
        let policy = self
            .process_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(plugin_id)
            .cloned();
        let binary = request.binary;
        let sandbox_req = build_sandbox_process_request(policy.as_ref(), request)?;
        let cancel = self.current_cancel();
        match run_sandboxed(&sandbox_req, &cancel) {
            Ok(out) => {
                let (stdout, stdout_bytes) = if binary {
                    (String::new(), Some(out.stdout))
                } else {
                    (String::from_utf8_lossy(&out.stdout).into_owned(), None)
                };
                Ok(ProcessRunOutput {
                    exit_code: out.status,
                    stdout,
                    stdout_bytes,
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                    timed_out: out.timed_out,
                })
            }
            Err(PluginProcessError::TimedOut) => Ok(ProcessRunOutput {
                exit_code: -1,
                stdout: String::new(),
                stdout_bytes: None,
                stderr: "sandboxed plugin process timed out".to_owned(),
                timed_out: true,
            }),
            Err(PluginProcessError::SandboxUnavailable(reason)) => Err(HostError::Denied(reason)),
            Err(PluginProcessError::InvalidProgram(reason))
            | Err(PluginProcessError::InvalidInputFile(reason)) => {
                Err(HostError::InvalidArgument(reason))
            }
            Err(PluginProcessError::Cancelled) => Err(HostError::Cancelled),
            Err(PluginProcessError::Io(err)) => Err(map_io_error(err)),
        }
    }

    fn theme_info(&self) -> ThemeInfo {
        self.theme
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn i18n_tr(&self, key: &str) -> String {
        strata_core::i18n::tr(key)
    }

    fn timer_after_ms(&self, plugin_id: &str, delay_ms: u64, action_id: &str) -> HostResult<u64> {
        self.timers.schedule(plugin_id, delay_ms, action_id)
    }

    fn timer_cancel(&self, plugin_id: &str, timer_id: u64) -> HostResult<()> {
        self.timers.cancel(plugin_id, timer_id);
        Ok(())
    }

    fn unix_http_get(
        &self,
        plugin_id: &str,
        request: UnixHttpGetRequest,
    ) -> HostResult<UnixHttpResponse> {
        let policy = self
            .unix_http_policies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(plugin_id)
            .cloned();
        let cancel = self.current_cancel();
        super::unix_http::execute_get(policy.as_ref(), &request, &cancel)
    }
}

fn validate_path_str(path: &str) -> HostResult<()> {
    if path.is_empty() || path.contains('\0') {
        return Err(HostError::InvalidArgument(
            "path cannot be empty or contain NUL bytes".to_owned(),
        ));
    }
    Ok(())
}

fn read_bounded_bytes_path(path: &Path, offset: u64, len: usize) -> HostResult<Vec<u8>> {
    let limit = len.min(MAX_HOST_READ_BYTES);
    // Open with O_NONBLOCK so FIFOs/named pipes return immediately before the regular-file check.
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(map_io_error)?;
    let meta = file.metadata().map_err(map_io_error)?;
    if !meta.is_file() {
        return Err(HostError::InvalidArgument(format!(
            "`{}` is not a regular file",
            path.display()
        )));
    }
    if limit == 0 {
        return Ok(Vec::new());
    }
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).map_err(map_io_error)?;
    }
    let mut buf = Vec::with_capacity(limit.min(64 * 1024));
    file.take(limit as u64)
        .read_to_end(&mut buf)
        .map_err(map_io_error)?;
    Ok(buf)
}

fn read_bounded_text_path(path: &Path, max_bytes: usize) -> HostResult<String> {
    let limit = max_bytes.min(MAX_HOST_READ_BYTES);
    let mut bytes = read_bounded_bytes_path(path, 0, limit)?;
    if bytes.len() == limit {
        trim_incomplete_utf8_tail(&mut bytes);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub(super) fn trim_incomplete_utf8_tail(bytes: &mut Vec<u8>) {
    // At most 3 trailing bytes can form an incomplete UTF-8 scalar value.
    let tail_start = bytes.len().saturating_sub(4);
    if let Err(err) = std::str::from_utf8(&bytes[tail_start..])
        && err.error_len().is_none()
    {
        bytes.truncate(tail_start + err.valid_up_to());
    }
}

fn map_io_error(err: std::io::Error) -> HostError {
    match err.kind() {
        std::io::ErrorKind::NotFound => HostError::NotFound(err.to_string()),
        std::io::ErrorKind::PermissionDenied => HostError::Denied(err.to_string()),
        _ => HostError::OperationFailed(err.to_string()),
    }
}

/// Validates `[process]` allowlist/scope policy (failing closed when no policy is bound)
/// and constructs the hardened `bwrap` request.
pub(crate) fn build_sandbox_process_request(
    policy: Option<&ProcessPolicyContext>,
    request: ProcessRunRequest,
) -> HostResult<PluginProcessRequest> {
    let Some(policy) = policy else {
        return Err(HostError::Denied(
            "no active [process] policy bound for plugin".to_owned(),
        ));
    };
    if !policy.allowed_programs.is_empty()
        && !policy
            .allowed_programs
            .iter()
            .any(|a| a == &request.program)
    {
        return Err(HostError::Denied(format!(
            "program '{}' is not permitted by manifest [process].allowed_programs",
            request.program
        )));
    }

    let timeout = request
        .timeout_ms
        .filter(|&ms| ms > 0)
        .map_or(DEFAULT_PLUGIN_PROCESS_TIMEOUT, Duration::from_millis);
    let mut resolved = resolve_process_mount_and_env(policy, request.active_file, request.cwd)?;

    for &(key, val) in HARDENED_GIT_ENV {
        resolved.host_env.push((key.to_owned(), val.to_owned()));
    }

    Ok(PluginProcessRequest {
        program: request.program,
        args: request.args,
        mount_scope: resolved.mount_scope,
        stdin: request
            .stdin_bytes
            .or_else(|| request.stdin.map(String::into_bytes)),
        timeout,
        max_output_bytes: DEFAULT_PLUGIN_OUTPUT_BYTES,
        env: BTreeMap::new(),
        host_env: resolved.host_env,
    })
}

struct ResolvedProcessScope {
    mount_scope: ProcessMountScope,
    host_env: Vec<(String, String)>,
}

fn resolve_process_mount_and_env(
    policy: &ProcessPolicyContext,
    active_file: Option<String>,
    cwd: Option<String>,
) -> HostResult<ResolvedProcessScope> {
    match policy.scope {
        ProcessScope::ActiveFile => {
            let mount_scope = match active_file {
                Some(path) => ProcessMountScope::ActiveFile(PathBuf::from(path)),
                None => ProcessMountScope::None,
            };
            Ok(ResolvedProcessScope {
                mount_scope,
                host_env: Vec::new(),
            })
        }
        ProcessScope::Directory | ProcessScope::AncestorRoot => {
            let Some(ws) = policy.workspace.as_ref() else {
                return Err(HostError::Denied(
                    "process workspace scope is not active for this directory".to_owned(),
                ));
            };
            let cwd_rel = match cwd {
                Some(rel) => PathBuf::from(rel),
                None => ws.default_cwd_rel.clone(),
            };
            let mount_scope = ProcessMountScope::WorkspaceDir {
                root: ws.root.clone(),
                cwd_rel,
                extra_ro_binds: ws.extra_ro_binds.clone(),
            };
            Ok(ResolvedProcessScope {
                mount_scope,
                host_env: ws.host_env.clone(),
            })
        }
    }
}
