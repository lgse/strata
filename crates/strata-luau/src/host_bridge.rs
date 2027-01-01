// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{HostError, HostResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_file: bool,
    pub is_symlink: bool,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsStat {
    pub exists: bool,
    pub is_dir: bool,
    pub is_file: bool,
    pub is_symlink: bool,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_unix: Option<i64>,
}

/// The host MUST execute this command inside `bwrap` (never unsandboxed on the host).
/// `active_file` is populated solely by the Rust runtime from the active preview target
/// so the host can bind that single file read-only inside the sandbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRunRequest {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub binary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Optional relative POSIX working directory inside `/workspace` (ignored in `ActiveFile` mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_file: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRunOutput {
    pub exit_code: i32,
    pub stdout: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_bytes: Option<Vec<u8>>,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnixHttpGetRequest {
    pub socket: String,
    pub path: String,
    /// Query parameters the host percent-encodes and appends after the allowlisted `path`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub query: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnixHttpResponse {
    pub status: u16,
    pub body: String,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeInfo {
    pub is_light: bool,
    pub name: String,
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
}

impl Default for ThemeInfo {
    fn default() -> Self {
        Self {
            is_light: false,
            name: "default".to_owned(),
            tokens: BTreeMap::new(),
        }
    }
}

/// Every method defaults to an unsupported, denied, or no-op response, so a host
/// implements only the operations it supports.
pub trait PluginHostBridge: Send + Sync {
    // --- Scoped preview file access (requires NO `Fs` capability) ---

    fn file_read_text(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        _max_bytes: usize,
    ) -> HostResult<String> {
        Err(HostError::Unsupported("file_read_text".to_owned()))
    }

    fn file_read_bytes(
        &self,
        _plugin_id: &str,
        _file_path: &str,
        _offset: u64,
        _len: usize,
    ) -> HostResult<Vec<u8>> {
        Err(HostError::Unsupported("file_read_bytes".to_owned()))
    }

    // --- Clipboard (requires `Capability::Clipboard`) ---

    fn clipboard_copy(&self, _plugin_id: &str, _text: &str) -> HostResult<()> {
        Err(HostError::Unsupported("clipboard_copy".to_owned()))
    }

    // --- Read-only filesystem access (requires `Capability::Fs`) ---

    fn fs_exists(&self, _plugin_id: &str, _path: &str) -> HostResult<bool> {
        Err(HostError::Unsupported("fs_exists".to_owned()))
    }

    fn fs_read_text(&self, _plugin_id: &str, _path: &str, _max_bytes: usize) -> HostResult<String> {
        Err(HostError::Unsupported("fs_read_text".to_owned()))
    }

    fn fs_read_bytes(
        &self,
        _plugin_id: &str,
        _path: &str,
        _offset: u64,
        _len: usize,
    ) -> HostResult<Vec<u8>> {
        Err(HostError::Unsupported("fs_read_bytes".to_owned()))
    }

    fn fs_list_dir(&self, _plugin_id: &str, _path: &str) -> HostResult<Vec<FsEntry>> {
        Err(HostError::Unsupported("fs_list_dir".to_owned()))
    }

    fn fs_stat(&self, _plugin_id: &str, _path: &str) -> HostResult<FsStat> {
        Err(HostError::Unsupported("fs_stat".to_owned()))
    }

    // --- Sandboxed process execution (requires `Capability::Process`, host enforces `bwrap`) ---

    fn process_run(
        &self,
        _plugin_id: &str,
        _request: ProcessRunRequest,
    ) -> HostResult<ProcessRunOutput> {
        Err(HostError::Unsupported("process_run".to_owned()))
    }

    // --- Theme (no capability required) ---

    fn theme_info(&self) -> ThemeInfo {
        ThemeInfo::default()
    }

    // --- Localization ---

    /// The language Strata is shown in, such as `pt-BR`.
    fn locale(&self) -> String {
        "en".to_owned()
    }

    /// Translates `key` using the host's active locale catalog, falling back to `key` verbatim.
    /// For bundled plugins only, which `api.rs` enforces.
    fn i18n_tr(&self, key: &str) -> String {
        key.to_owned()
    }

    // --- Timers (requires `Capability::Timer`) ---

    fn timer_after_ms(
        &self,
        _plugin_id: &str,
        _delay_ms: u64,
        _action_id: &str,
    ) -> HostResult<u64> {
        Err(HostError::Unsupported("timer_after_ms".to_owned()))
    }

    fn timer_cancel(&self, _plugin_id: &str, _timer_id: u64) -> HostResult<()> {
        Err(HostError::Unsupported("timer_cancel".to_owned()))
    }

    // --- Read-only local Unix-socket HTTP GET (requires `Capability::UnixHttp`) ---

    /// Performs a read-only HTTP/1.1 GET request over a manifest-allowlisted Unix domain socket.
    fn unix_http_get(
        &self,
        _plugin_id: &str,
        _request: UnixHttpGetRequest,
    ) -> HostResult<UnixHttpResponse> {
        Err(HostError::Unsupported("unix_http_get".to_owned()))
    }
}

#[derive(Debug, Default)]
pub struct NoopHostBridge;

impl PluginHostBridge for NoopHostBridge {}
