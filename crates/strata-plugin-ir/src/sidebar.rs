// SPDX-License-Identifier: MIT

//! Data types, resource limits, and URI validation for sidebar plugins (`api_version = 3`).

use std::net::Ipv6Addr;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::annotations::AnnotationTone;

/// Maximum sidebar sections a single plugin may declare in `[[sidebar.sections]]`.
pub const MAX_SIDEBAR_SECTIONS_PER_PLUGIN: usize = 4;
/// Maximum sidebar sections composed simultaneously across all active plugins.
pub const MAX_SIDEBAR_SECTIONS_GLOBAL: usize = 8;
/// Maximum items retained per sidebar section from a single `M.sidebar_items` snapshot.
pub const MAX_SIDEBAR_ITEMS_PER_SECTION: usize = 64;
/// Maximum context-menu actions retained per sidebar item.
pub const MAX_SIDEBAR_ACTIONS_PER_ITEM: usize = 8;
/// Maximum alternate network URIs retained per sidebar item for mounted-share matching.
pub const MAX_SIDEBAR_MATCH_URIS_PER_ITEM: usize = 4;
/// Maximum byte length for a declarative sidebar section `id`.
pub const MAX_SIDEBAR_SECTION_ID_BYTES: usize = 32;
/// Maximum byte length for a declarative sidebar section `title`.
pub const MAX_SIDEBAR_SECTION_TITLE_BYTES: usize = 48;
/// Maximum byte length for a [`SidebarItem::id`].
pub const MAX_SIDEBAR_ITEM_ID_BYTES: usize = 64;
/// Maximum byte length for sanitized [`SidebarItem::label`].
pub const MAX_SIDEBAR_LABEL_BYTES: usize = 64;
/// Maximum byte length for sanitized [`SidebarItem::subtitle`].
pub const MAX_SIDEBAR_SUBTITLE_BYTES: usize = 128;
/// Maximum byte length for sanitized [`SidebarBadge::text`].
pub const MAX_SIDEBAR_BADGE_TEXT_BYTES: usize = 24;
/// Maximum byte length for sanitized [`SidebarSectionUpdate::empty_text`] and `error_text`.
pub const MAX_SIDEBAR_STATUS_TEXT_BYTES: usize = 96;
/// Maximum byte length for a [`SidebarItemAction::id`].
pub const MAX_SIDEBAR_ACTION_ID_BYTES: usize = 32;
/// Maximum byte length for sanitized [`SidebarItemAction::label`].
pub const MAX_SIDEBAR_ACTION_LABEL_BYTES: usize = 48;
/// Maximum byte length for sanitized clipboard text in sidebar actions/results.
pub const MAX_SIDEBAR_COPY_TEXT_BYTES: usize = 2_048;
/// Maximum byte length for validated sidebar navigation URIs.
pub const MAX_SIDEBAR_URI_BYTES: usize = 1_024;
/// Minimum allowed `[sidebar].refresh_interval_ms` polling interval (5s).
pub const MIN_SIDEBAR_REFRESH_INTERVAL_MS: u64 = 5_000;
/// Maximum allowed `[sidebar].refresh_interval_ms` polling interval (1h).
pub const MAX_SIDEBAR_REFRESH_INTERVAL_MS: u64 = 3_600_000;
/// Maximum entries allowed in `[unix_http].allowed_sockets`.
pub const MAX_ALLOWED_UNIX_SOCKETS: usize = 8;
/// Maximum entries allowed in `[unix_http].allowed_paths`.
pub const MAX_ALLOWED_UNIX_HTTP_PATHS: usize = 16;
/// Maximum byte length for a Unix domain socket path (`sockaddr_un.sun_path` minus NUL).
pub const MAX_UNIX_HTTP_SOCKET_BYTES: usize = 107;
/// Maximum byte length for an allowlisted `[unix_http]` request path.
pub const MAX_UNIX_HTTP_PATH_BYTES: usize = 256;
/// Maximum byte length for an HTTP `Host` header in `strata.unix_http.get`.
pub const MAX_UNIX_HTTP_HOST_BYTES: usize = 128;
/// Maximum `strata.unix_http.get` invocations allowed per sidebar hook execution.
pub const MAX_UNIX_HTTP_CALLS_PER_HOOK: usize = 4;
/// Maximum decoded HTTP response body size returned by `strata.unix_http.get` (4 MiB).
pub const MAX_UNIX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Reason a sidebar plugin refresh was triggered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarRefreshTrigger {
    #[default]
    Startup,
    Interval,
    Manual,
    ConfigChange,
    Focus,
    Action,
}

/// Input context passed to `M.sidebar_items(ctx)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarRefreshCtx {
    #[serde(default)]
    pub trigger: SidebarRefreshTrigger,
}

/// Input context passed to `M.on_sidebar_action(ctx)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarActionCtx {
    pub section_id: String,
    pub item_id: String,
    pub action_id: String,
}

fn default_neutral_tone() -> AnnotationTone {
    AnnotationTone::Neutral
}

/// Trailing status dot or short pill badge rendered on a sidebar row.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SidebarBadge {
    #[serde(default = "default_neutral_tone")]
    pub tone: AnnotationTone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub dot: bool,
}

/// Behavior executed when the user selects a context-menu action on a [`SidebarItem`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SidebarActionKind {
    /// Opens a validated navigation URI in the invoking window.
    OpenUri { uri: String },
    /// Copies sanitized text to the clipboard (requires `Capability::Clipboard`).
    CopyText { text: String },
    /// Triggers an immediate `M.sidebar_items` refresh for the owning plugin.
    Refresh,
    /// Invokes the plugin's `M.on_sidebar_action(ctx)` hook on the sidebar worker.
    Callback,
}

/// Context-menu action attached to a [`SidebarItem`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SidebarItemAction {
    /// ASCII identifier (`[A-Za-z0-9._-]`, `1..=32` bytes), unique per item.
    pub id: String,
    /// Sanitized display label (`<= 48` bytes).
    pub label: String,
    /// Optional semantic icon name resolved via Strata's icon catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Dispatch kind and payload.
    #[serde(flatten)]
    pub kind: SidebarActionKind,
}

/// Single navigable or actionable entry inside a plugin sidebar section.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SidebarItem {
    /// ASCII identifier (`[A-Za-z0-9._:-]`, `1..=64` bytes; forbids `/`), unique per section.
    pub id: String,
    /// Sanitized primary row label (`<= 64` bytes).
    pub label: String,
    /// Optional accessible description / rail detail text (`<= 128` bytes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Optional named icon resolved against Strata's icon catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional validated navigation URI opened on primary click.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// Optional alternate validated network URIs representing the same remote target (at most 4),
    /// used for mounted-share deduplication (`claim_mounted_shares`), `Disconnect`, and active-row matching.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub match_uris: Vec<String>,
    /// Optional trailing status dot or badge pill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<SidebarBadge>,
    /// When `true`, dims the row and disables primary activation while keeping context actions.
    #[serde(default)]
    pub disabled: bool,
    /// Context-menu actions attached to this row (at most 8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<SidebarItemAction>,
}

impl SidebarItem {
    /// Iterates over the primary `uri` (if any) followed by all `match_uris`.
    pub fn all_uris(&self) -> impl Iterator<Item = &str> {
        self.uri
            .as_deref()
            .into_iter()
            .chain(self.match_uris.iter().map(String::as_str))
    }
}

/// Snapshot update for a single manifest-declared sidebar section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SidebarSectionUpdate {
    /// Section identifier matching an entry in `[[sidebar.sections]]`.
    pub id: String,
    /// Ordered items rendered inside this section (at most 64).
    #[serde(default)]
    pub items: Vec<SidebarItem>,
    /// Optional muted status text displayed when `items` is empty and `hide_when_empty` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_text: Option<String>,
    /// Optional status/error text displayed inside the section (suppresses `hide_when_empty`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_text: Option<String>,
}

/// Output returned by `M.sidebar_items(ctx)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarSnapshot {
    #[serde(default)]
    pub sections: Vec<SidebarSectionUpdate>,
}

/// Output returned by `M.on_sidebar_action(ctx)`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarActionResult {
    /// When `true`, requests an immediate `M.sidebar_items({ trigger = "action" })` refresh.
    #[serde(default)]
    pub refresh: bool,
    /// Optional sanitized text to copy to the clipboard (requires `Capability::Clipboard`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_text: Option<String>,
    /// Optional validated navigation URI to open in the invoking window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_uri: Option<String>,
}

/// Returns `true` when `id` is a valid sidebar item identifier (`1..=64` ASCII `[A-Za-z0-9._:-]`).
#[must_use]
pub fn is_valid_sidebar_item_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SIDEBAR_ITEM_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// Returns `true` when `id` is a valid sidebar action identifier (`1..=32` ASCII `[A-Za-z0-9._-]`).
#[must_use]
pub fn is_valid_sidebar_action_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SIDEBAR_ACTION_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Validates a plugin-supplied navigation URI against Strata's strict sidebar allowlist.
///
/// Permitted schemes: `sftp`, `smb`, `ftp`, `ftps`, `dav`, `davs`, and `file`.
/// Rejects control characters, NUL, whitespace, backslashes, queries/fragments,
/// malformed percent-encoding, `%00`, SSH flag/userinfo smuggling, unbracketed IPv6,
/// and `file://` path traversal.
pub fn validate_plugin_navigation_uri(raw: &str) -> Result<(), String> {
    validate_uri_basics(raw)?;

    let (scheme, after_scheme) = raw
        .split_once("://")
        .ok_or_else(|| "URI must include '://'".to_owned())?;

    match scheme {
        "file" => validate_file_uri(after_scheme),
        "sftp" | "smb" | "ftp" | "ftps" | "dav" | "davs" => validate_network_uri(after_scheme),
        other => Err(format!("URI scheme '{other}' is not permitted")),
    }
}

fn validate_uri_basics(raw: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Err("URI must not be empty".to_owned());
    }
    if raw.len() > MAX_SIDEBAR_URI_BYTES {
        return Err(format!(
            "URI exceeds maximum length ({MAX_SIDEBAR_URI_BYTES} bytes)"
        ));
    }
    for ch in raw.chars() {
        if ch == '\0' || ch.is_control() || ch.is_whitespace() || matches!(ch, '\\' | '?' | '#') {
            return Err("URI contains forbidden character".to_owned());
        }
    }
    validate_percent_encoding(raw)
}

fn validate_percent_encoding(raw: &str) -> Result<(), String> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len()
                || !bytes[i + 1].is_ascii_hexdigit()
                || !bytes[i + 2].is_ascii_hexdigit()
            {
                return Err("URI contains malformed percent-encoding".to_owned());
            }
            if bytes[i + 1] == b'0' && bytes[i + 2] == b'0' {
                return Err("URI must not contain percent-encoded NUL (%00)".to_owned());
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    Ok(())
}

fn validate_file_uri(after_scheme: &str) -> Result<(), String> {
    let path = if let Some(rest) = after_scheme.strip_prefix('/') {
        rest
    } else if let Some(rest) = after_scheme.strip_prefix("localhost/") {
        rest
    } else {
        return Err("file URI must start with 'file:///' or 'file://localhost/'".to_owned());
    };

    for segment in path.split('/') {
        let decoded = percent_decode_bytes(segment)?;
        if decoded.iter().any(|&b| b == 0 || b == b'\\' || b == b'/') {
            return Err("file URI path segment contains forbidden decoded character".to_owned());
        }
        if decoded == b".." {
            return Err("file URI must not contain '..' path segments".to_owned());
        }
    }
    Ok(())
}

fn validate_network_uri(after_scheme: &str) -> Result<(), String> {
    let authority = match after_scheme.find('/') {
        Some(idx) => &after_scheme[..idx],
        None => after_scheme,
    };
    if authority.is_empty() {
        return Err("network URI authority must not be empty".to_owned());
    }
    if authority.matches('@').count() > 1 {
        return Err("network URI authority may contain at most one '@'".to_owned());
    }

    let (userinfo, hostport) = match authority.split_once('@') {
        Some((user, hp)) => (Some(user), hp),
        None => (None, authority),
    };
    if let Some(user) = userinfo {
        validate_userinfo(user)?;
    }
    validate_hostport(hostport)
}

fn validate_userinfo(userinfo: &str) -> Result<(), String> {
    if userinfo.is_empty() {
        return Err("URI userinfo must not be empty".to_owned());
    }
    if userinfo.starts_with('-') {
        return Err("URI userinfo must not start with '-'".to_owned());
    }
    if userinfo.contains(':') || userinfo.contains(';') {
        return Err("URI userinfo must not contain ':' or ';'".to_owned());
    }
    let lower = userinfo.to_ascii_lowercase();
    for forbidden in ["%3a", "%3b", "%2f", "%40"] {
        if lower.contains(forbidden) {
            return Err(format!("URI userinfo must not contain '{forbidden}'"));
        }
    }
    let decoded = percent_decode_bytes(userinfo)?;
    if decoded.first() == Some(&b'-') {
        return Err("URI userinfo must not decode to leading '-'".to_owned());
    }
    Ok(())
}

fn validate_hostport(hostport: &str) -> Result<(), String> {
    if hostport.is_empty() {
        return Err("URI host must not be empty".to_owned());
    }
    if let Some(rest) = hostport.strip_prefix('[') {
        let (ipv6_str, tail) = rest
            .split_once(']')
            .ok_or_else(|| "unterminated IPv6 host literal".to_owned())?;
        Ipv6Addr::from_str(ipv6_str)
            .map_err(|_| format!("invalid IPv6 host literal '[{ipv6_str}]'"))?;
        if tail.is_empty() {
            return Ok(());
        }
        let port = tail
            .strip_prefix(':')
            .ok_or_else(|| "unexpected characters after IPv6 host literal".to_owned())?;
        return validate_port(port);
    }

    let (host, port_opt) = match hostport.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (hostport, None),
    };
    validate_hostname(host)?;
    if let Some(port) = port_opt {
        validate_port(port)?;
    }
    Ok(())
}

fn validate_hostname(host: &str) -> Result<(), String> {
    if host.is_empty() {
        return Err("URI host must not be empty".to_owned());
    }
    if host.starts_with('-') || host.starts_with('.') {
        return Err("URI host must not start with '-' or '.'".to_owned());
    }
    if host.contains("..") {
        return Err("URI host must not contain '..'".to_owned());
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return Err("URI host contains invalid character".to_owned());
    }
    Ok(())
}

fn validate_port(port: &str) -> Result<(), String> {
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid URI port '{port}'"));
    }
    let parsed = port
        .parse::<u16>()
        .map_err(|_| format!("URI port '{port}' is out of range"))?;
    if parsed == 0 {
        return Err("URI port must be in 1..=65535".to_owned());
    }
    Ok(())
}

fn percent_decode_bytes(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = hex_nibble(bytes[i + 1])?;
            let lo = hex_nibble(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err("invalid hex digit in percent-encoding".to_owned()),
    }
}

#[cfg(test)]
mod tests;
