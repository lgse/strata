// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::path::{Component, Path};

use crate::annotations::{
    MAX_ALLOWED_PROGRAMS, MAX_ANCESTOR_MARKERS, MAX_CHILD_MARKERS, MAX_COLUMN_ID_BYTES,
    MAX_COLUMN_TITLE_BYTES, MAX_COLUMN_WIDTH, MAX_COLUMNS_PER_PLUGIN, MAX_WATCH_ROOT_PATHS,
    MIN_COLUMN_WIDTH,
};
use crate::search::{MAX_SEARCH_LABEL_BYTES, is_control_or_bidi_char};
use crate::sidebar::{
    MAX_ALLOWED_UNIX_HTTP_PATHS, MAX_ALLOWED_UNIX_SOCKETS, MAX_SIDEBAR_REFRESH_INTERVAL_MS,
    MAX_SIDEBAR_SECTION_ID_BYTES, MAX_SIDEBAR_SECTION_TITLE_BYTES, MAX_SIDEBAR_SECTIONS_PER_PLUGIN,
    MAX_UNIX_HTTP_HOST_BYTES, MAX_UNIX_HTTP_PATH_BYTES, MAX_UNIX_HTTP_SOCKET_BYTES,
    MIN_SIDEBAR_REFRESH_INTERVAL_MS,
};

use super::{
    AnnotationMatcher, Capability, ColumnDeclaration, ManifestError, PluginKind, PluginManifest,
    ProcessPolicy, ProcessScope, SearchManifest, SettingFieldKind, SettingFieldSchema,
    SidebarManifest, SidebarSectionDeclaration, UnixHttpPolicy, validation_err,
};

pub(super) fn validate_annotations_and_process(
    manifest: &PluginManifest,
) -> Result<(), ManifestError> {
    if manifest.has_kind(PluginKind::Annotations) && manifest.api_version < 2 {
        return Err(validation_err(
            &manifest.id,
            "annotations plugins require api_version >= 2",
        ));
    }
    if let Some(ref annotations) = manifest.annotations {
        validate_annotation_matcher(&manifest.id, annotations, &manifest.settings_schema)?;
    }
    match (
        manifest.has_capability(Capability::Process),
        manifest.process.as_ref(),
    ) {
        (_, Some(process)) => validate_process_policy(manifest, process)?,
        (true, None) => {
            return Err(validation_err(
                &manifest.id,
                "'process' capability requires a [process] table that lists allowed_programs",
            ));
        }
        (false, None) => {}
    }
    Ok(())
}

fn validate_annotation_matcher(
    plugin_id: &str,
    matcher: &AnnotationMatcher,
    settings_schema: &[SettingFieldSchema],
) -> Result<(), ManifestError> {
    validate_rel_path_list(
        plugin_id,
        "[annotations].ancestor_markers",
        &matcher.ancestor_markers,
        MAX_ANCESTOR_MARKERS,
    )?;
    validate_single_segment_list(
        plugin_id,
        "[annotations].child_markers",
        &matcher.child_markers,
        MAX_CHILD_MARKERS,
    )?;
    validate_rel_path_list(
        plugin_id,
        "[annotations].watch_root_paths",
        &matcher.watch_root_paths,
        MAX_WATCH_ROOT_PATHS,
    )?;
    if let Some(ref setting_key) = matcher.exclude_paths_setting {
        validate_exclude_paths_setting(plugin_id, setting_key, settings_schema)?;
    }
    validate_columns(plugin_id, &matcher.columns)?;
    Ok(())
}

fn validate_rel_path_list(
    plugin_id: &str,
    field: &str,
    paths: &[String],
    max_entries: usize,
) -> Result<(), ManifestError> {
    if paths.len() > max_entries {
        return Err(validation_err(
            plugin_id,
            format!("{field} may contain at most {max_entries} entries"),
        ));
    }
    for entry in paths {
        validate_safe_rel_path(plugin_id, field, entry)?;
    }
    Ok(())
}

fn validate_safe_rel_path(plugin_id: &str, field: &str, raw: &str) -> Result<(), ManifestError> {
    if raw.trim().is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(validation_err(
            plugin_id,
            format!("{field} entry '{raw}' must be a non-empty relative POSIX path"),
        ));
    }
    let mut has_normal = false;
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(validation_err(
                    plugin_id,
                    format!("{field} entry '{raw}' must not escape root"),
                ));
            }
        }
    }
    if !has_normal {
        return Err(validation_err(
            plugin_id,
            format!("{field} entry '{raw}' must contain a path segment"),
        ));
    }
    Ok(())
}

fn validate_single_segment_list(
    plugin_id: &str,
    field: &str,
    segments: &[String],
    max_entries: usize,
) -> Result<(), ManifestError> {
    if segments.len() > max_entries {
        return Err(validation_err(
            plugin_id,
            format!("{field} may contain at most {max_entries} entries"),
        ));
    }
    for seg in segments {
        let invalid = seg.trim().is_empty()
            || seg == "."
            || seg == ".."
            || seg.contains('/')
            || seg.contains('\\')
            || seg.contains('\0');
        if invalid {
            return Err(validation_err(
                plugin_id,
                format!("{field} entry '{seg}' must be a single relative path segment"),
            ));
        }
    }
    Ok(())
}

fn validate_exclude_paths_setting(
    plugin_id: &str,
    key: &str,
    settings_schema: &[SettingFieldSchema],
) -> Result<(), ManifestError> {
    if key.trim().is_empty() || key.chars().any(char::is_whitespace) {
        return Err(validation_err(
            plugin_id,
            "[annotations].exclude_paths_setting must be a non-empty setting key",
        ));
    }
    let matches_string_list = settings_schema
        .iter()
        .any(|f| f.key == key && matches!(f.kind, SettingFieldKind::StringList));
    if !matches_string_list {
        return Err(validation_err(
            plugin_id,
            format!(
                "[annotations].exclude_paths_setting '{key}' must reference a string_list field in [[settings_schema]]"
            ),
        ));
    }
    Ok(())
}

fn validate_columns(plugin_id: &str, columns: &[ColumnDeclaration]) -> Result<(), ManifestError> {
    if columns.len() > MAX_COLUMNS_PER_PLUGIN {
        return Err(validation_err(
            plugin_id,
            format!("[[annotations.columns]] may declare at most {MAX_COLUMNS_PER_PLUGIN} columns"),
        ));
    }
    let mut seen_ids = HashSet::new();
    for col in columns {
        validate_column(plugin_id, col, &mut seen_ids)?;
    }
    Ok(())
}

fn validate_column<'a>(
    plugin_id: &str,
    col: &'a ColumnDeclaration,
    seen_ids: &mut HashSet<&'a str>,
) -> Result<(), ManifestError> {
    if !is_valid_column_id(&col.id) {
        return Err(validation_err(
            plugin_id,
            format!(
                "column id '{}' must be 1..={MAX_COLUMN_ID_BYTES} ASCII chars matching [a-z0-9_-]",
                col.id
            ),
        ));
    }
    if !seen_ids.insert(col.id.as_str()) {
        return Err(validation_err(
            plugin_id,
            format!("duplicate annotation column id '{}'", col.id),
        ));
    }
    if col.title.trim().is_empty() || col.title.len() > MAX_COLUMN_TITLE_BYTES {
        return Err(validation_err(
            plugin_id,
            format!(
                "column '{}' title must be non-empty and at most {MAX_COLUMN_TITLE_BYTES} bytes",
                col.id
            ),
        ));
    }
    validate_column_layout_and_sort(plugin_id, col)
}

fn validate_column_layout_and_sort(
    plugin_id: &str,
    col: &ColumnDeclaration,
) -> Result<(), ManifestError> {
    if !(MIN_COLUMN_WIDTH..=MAX_COLUMN_WIDTH).contains(&col.width) {
        return Err(validation_err(
            plugin_id,
            format!(
                "column '{}' width {} must be in {MIN_COLUMN_WIDTH}..={MAX_COLUMN_WIDTH}",
                col.id, col.width
            ),
        ));
    }
    if !(MIN_COLUMN_WIDTH..=col.width).contains(&col.min_width) {
        return Err(validation_err(
            plugin_id,
            format!(
                "column '{}' min_width {} must be in {MIN_COLUMN_WIDTH}..={}",
                col.id, col.min_width, col.width
            ),
        ));
    }
    if let Some(rank) = col.default_sort_rank
        && !rank.is_finite()
    {
        return Err(validation_err(
            plugin_id,
            format!("column '{}' default_sort_rank must be finite", col.id),
        ));
    }
    if let Some(ref after) = col.default_after
        && !is_valid_column_id(after)
    {
        return Err(validation_err(
            plugin_id,
            format!("column '{}' default_after '{after}' is invalid", col.id),
        ));
    }
    Ok(())
}

fn is_valid_column_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_COLUMN_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn validate_process_policy(
    manifest: &PluginManifest,
    process: &ProcessPolicy,
) -> Result<(), ManifestError> {
    if !manifest.has_capability(Capability::Process) {
        return Err(validation_err(
            &manifest.id,
            "[process] section requires 'process' in capabilities",
        ));
    }
    if process.allowed_programs.is_empty() {
        return Err(validation_err(
            &manifest.id,
            "[process].allowed_programs must name at least one program",
        ));
    }
    if process.scope == ProcessScope::AncestorRoot {
        let has_markers = manifest
            .annotations
            .as_ref()
            .is_some_and(|a| !a.ancestor_markers.is_empty());
        if !has_markers {
            return Err(validation_err(
                &manifest.id,
                "[process].scope = 'ancestor_root' requires non-empty [annotations].ancestor_markers",
            ));
        }
    }
    if process.allowed_programs.len() > MAX_ALLOWED_PROGRAMS {
        return Err(validation_err(
            &manifest.id,
            format!(
                "[process].allowed_programs may contain at most {MAX_ALLOWED_PROGRAMS} entries"
            ),
        ));
    }
    for prog in &process.allowed_programs {
        if !is_valid_program_name(prog) {
            return Err(validation_err(
                &manifest.id,
                format!(
                    "[process].allowed_programs entry '{prog}' must be a single command name matching [A-Za-z0-9._+-]"
                ),
            ));
        }
    }
    Ok(())
}

fn is_valid_program_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

pub(super) fn validate_sidebar_and_unix_http(
    manifest: &PluginManifest,
) -> Result<(), ManifestError> {
    validate_sidebar_manifest(manifest)?;
    validate_unix_http_policy(manifest)?;
    Ok(())
}

fn validate_sidebar_manifest(manifest: &PluginManifest) -> Result<(), ManifestError> {
    let has_kind = manifest.has_kind(PluginKind::Sidebar);
    match (has_kind, manifest.sidebar.as_ref()) {
        (false, None) => return Ok(()),
        (false, Some(_)) => {
            return Err(validation_err(
                &manifest.id,
                "[sidebar] section requires 'sidebar' in kinds",
            ));
        }
        (true, None) => {
            if manifest.api_version < 3 {
                return Err(validation_err(
                    &manifest.id,
                    "sidebar plugins require api_version >= 3",
                ));
            }
            return Err(validation_err(
                &manifest.id,
                "sidebar plugins must define a [sidebar] table with at least one section",
            ));
        }
        (true, Some(sidebar)) => {
            if manifest.api_version < 3 {
                return Err(validation_err(
                    &manifest.id,
                    "sidebar plugins require api_version >= 3",
                ));
            }
            validate_sidebar_table(&manifest.id, sidebar)?;
        }
    }
    Ok(())
}

fn validate_sidebar_table(plugin_id: &str, sidebar: &SidebarManifest) -> Result<(), ManifestError> {
    if let Some(ms) = sidebar.refresh_interval_ms
        && !(MIN_SIDEBAR_REFRESH_INTERVAL_MS..=MAX_SIDEBAR_REFRESH_INTERVAL_MS).contains(&ms)
    {
        return Err(validation_err(
            plugin_id,
            format!(
                "[sidebar].refresh_interval_ms ({ms}) must be in {MIN_SIDEBAR_REFRESH_INTERVAL_MS}..={MAX_SIDEBAR_REFRESH_INTERVAL_MS}"
            ),
        ));
    }
    if sidebar.sections.is_empty() || sidebar.sections.len() > MAX_SIDEBAR_SECTIONS_PER_PLUGIN {
        return Err(validation_err(
            plugin_id,
            format!(
                "[[sidebar.sections]] must declare between 1 and {MAX_SIDEBAR_SECTIONS_PER_PLUGIN} sections"
            ),
        ));
    }
    let mut seen_ids = HashSet::new();
    for section in &sidebar.sections {
        validate_sidebar_section(plugin_id, section, &mut seen_ids)?;
    }
    Ok(())
}

fn validate_sidebar_section<'a>(
    plugin_id: &str,
    section: &'a SidebarSectionDeclaration,
    seen_ids: &mut HashSet<&'a str>,
) -> Result<(), ManifestError> {
    if !is_valid_sidebar_section_id(&section.id) {
        return Err(validation_err(
            plugin_id,
            format!(
                "sidebar section id '{}' must be 1..={MAX_SIDEBAR_SECTION_ID_BYTES} ASCII chars matching [a-z0-9_-]",
                section.id
            ),
        ));
    }
    if !seen_ids.insert(section.id.as_str()) {
        return Err(validation_err(
            plugin_id,
            format!("duplicate sidebar section id '{}'", section.id),
        ));
    }
    if section.title.trim().is_empty()
        || section.title.len() > MAX_SIDEBAR_SECTION_TITLE_BYTES
        || section.title.chars().any(char::is_control)
    {
        return Err(validation_err(
            plugin_id,
            format!(
                "sidebar section '{}' title must be non-empty, <= {MAX_SIDEBAR_SECTION_TITLE_BYTES} bytes, with no control characters",
                section.id
            ),
        ));
    }
    Ok(())
}

fn is_valid_sidebar_section_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SIDEBAR_SECTION_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

pub(super) fn validate_search_manifest(manifest: &PluginManifest) -> Result<(), ManifestError> {
    let has_kind = manifest.has_kind(PluginKind::Search);
    if has_kind && manifest.api_version < 4 {
        return Err(validation_err(
            &manifest.id,
            "search plugins require api_version >= 4",
        ));
    }
    match (has_kind, manifest.search.as_ref()) {
        (false, None) => Ok(()),
        (false, Some(_)) => Err(validation_err(
            &manifest.id,
            "[search] section requires 'search' in kinds",
        )),
        (true, None) => Err(validation_err(
            &manifest.id,
            "search plugins must define a [search] table with a label",
        )),
        (true, Some(search)) => validate_search_table(&manifest.id, search),
    }
}

fn validate_search_table(plugin_id: &str, search: &SearchManifest) -> Result<(), ManifestError> {
    if search.label.trim().is_empty()
        || search.label.len() > MAX_SEARCH_LABEL_BYTES
        || search.label.chars().any(is_control_or_bidi_char)
    {
        return Err(validation_err(
            plugin_id,
            format!(
                "[search].label must be non-empty, <= {MAX_SEARCH_LABEL_BYTES} bytes, with no control or bidi formatting characters"
            ),
        ));
    }
    Ok(())
}

fn validate_unix_http_policy(manifest: &PluginManifest) -> Result<(), ManifestError> {
    let has_cap = manifest.has_capability(Capability::UnixHttp);
    match (has_cap, manifest.unix_http.as_ref()) {
        (false, None) => return Ok(()),
        (false, Some(_)) => {
            return Err(validation_err(
                &manifest.id,
                "[unix_http] section requires 'unix_http' in capabilities",
            ));
        }
        (true, None) => {
            if manifest.api_version < 3 {
                return Err(validation_err(
                    &manifest.id,
                    "'unix_http' capability requires api_version >= 3",
                ));
            }
            return Err(validation_err(
                &manifest.id,
                "'unix_http' capability requires a [unix_http] policy table",
            ));
        }
        (true, Some(policy)) => {
            if manifest.api_version < 3 {
                return Err(validation_err(
                    &manifest.id,
                    "'unix_http' capability requires api_version >= 3",
                ));
            }
            validate_unix_http_table(&manifest.id, policy)?;
        }
    }
    Ok(())
}

fn validate_unix_http_table(plugin_id: &str, policy: &UnixHttpPolicy) -> Result<(), ManifestError> {
    if policy.allowed_sockets.is_empty() || policy.allowed_sockets.len() > MAX_ALLOWED_UNIX_SOCKETS
    {
        return Err(validation_err(
            plugin_id,
            format!(
                "[unix_http].allowed_sockets must contain between 1 and {MAX_ALLOWED_UNIX_SOCKETS} entries"
            ),
        ));
    }
    for socket in &policy.allowed_sockets {
        if let Err(reason) = validate_unix_http_socket_path(socket) {
            return Err(validation_err(
                plugin_id,
                format!("[unix_http].allowed_sockets entry '{socket}': {reason}"),
            ));
        }
    }
    if policy.allowed_paths.is_empty() || policy.allowed_paths.len() > MAX_ALLOWED_UNIX_HTTP_PATHS {
        return Err(validation_err(
            plugin_id,
            format!(
                "[unix_http].allowed_paths must contain between 1 and {MAX_ALLOWED_UNIX_HTTP_PATHS} entries"
            ),
        ));
    }
    for path in &policy.allowed_paths {
        if let Err(reason) = validate_unix_http_path(path) {
            return Err(validation_err(
                plugin_id,
                format!("[unix_http].allowed_paths entry '{path}': {reason}"),
            ));
        }
    }
    Ok(())
}

const RESERVED_SOCKET_ROOTS: &[&str] = &[
    "proc", "dev", "sys", "etc", "usr", "bin", "lib", "lib64", "boot", "root",
];

fn is_sensitive_ipc_component(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    const NAMES: &[&str] = &[
        "bus",
        "pulse",
        "gnupg",
        "keyring",
        "gcr",
        "at-spi",
        "dbus",
        "systemd",
        ".x11-unix",
        "snapd.socket",
        "snapd-snap.socket",
    ];
    // Container and VM runtimes answer a GET with secrets and are root-equivalent to talk to.
    const PREFIXES: &[&str] = &[
        "wayland-",
        "pipewire-",
        "ssh-",
        "at-spi",
        "docker",
        "podman",
        "containerd",
        "crio",
        "libvirt",
        "lxd",
        "incus",
    ];
    NAMES.contains(&lower.as_str()) || PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
}

/// Validates a Unix domain socket path for `[unix_http].allowed_sockets` and runtime socket
/// re-verification after parent canonicalization.
pub fn validate_unix_http_socket_path(raw: &str) -> Result<(), String> {
    if raw.is_empty() || raw.len() > MAX_UNIX_HTTP_SOCKET_BYTES {
        return Err(format!(
            "socket path must be 1..={MAX_UNIX_HTTP_SOCKET_BYTES} bytes"
        ));
    }
    if raw.starts_with('@')
        || raw.contains('\0')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("socket path contains forbidden characters or abstract prefix".to_owned());
    }
    let Some(stripped) = raw.strip_prefix('/') else {
        return Err("socket path must be an absolute POSIX path".to_owned());
    };
    if stripped.is_empty() || raw.ends_with('/') {
        return Err("socket path must point to a socket node, not a directory".to_owned());
    }

    let mut segments = Vec::new();
    for seg in stripped.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(
                "socket path must be a clean POSIX path without '.', '..', or '//'".to_owned(),
            );
        }
        segments.push(seg);
    }

    let mut normal_count = 0usize;
    for comp in Path::new(raw).components() {
        match comp {
            Component::RootDir => {}
            Component::Normal(_) => normal_count += 1,
            Component::CurDir | Component::ParentDir | Component::Prefix(_) => {
                return Err("socket path contains disallowed path component".to_owned());
            }
        }
    }
    if normal_count == 0 {
        return Err("socket path must contain at least one path segment".to_owned());
    }

    if let Some(first) = segments.first()
        && RESERVED_SOCKET_ROOTS.contains(first)
    {
        return Err(format!(
            "socket path under reserved system prefix '/{first}' is forbidden"
        ));
    }
    for seg in &segments {
        if is_sensitive_ipc_component(seg) {
            return Err(format!(
                "socket path targeting sensitive session IPC component '{seg}' is forbidden"
            ));
        }
    }
    Ok(())
}

/// Validates an HTTP request path for `[unix_http].allowed_paths` and `strata.unix_http.get`.
pub fn validate_unix_http_path(raw: &str) -> Result<(), String> {
    if !raw.starts_with('/') || raw.len() > MAX_UNIX_HTTP_PATH_BYTES {
        return Err(format!(
            "request path must start with '/' and be <= {MAX_UNIX_HTTP_PATH_BYTES} bytes"
        ));
    }
    if !raw.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err("request path must contain only printable ASCII without whitespace".to_owned());
    }
    if raw.contains('?') || raw.contains('#') || raw.contains('%') || raw.contains('\\') {
        return Err("request path must not contain '?', '#', '%', or '\\'".to_owned());
    }
    if raw.contains("//")
        || raw.contains("/./")
        || raw.ends_with("/.")
        || raw.contains("/../")
        || raw.ends_with("/..")
    {
        return Err("request path must not contain '//', '/./', or '/../' segments".to_owned());
    }
    Ok(())
}

/// Validates an optional HTTP `Host` header value (`hostname[:port]`) for `strata.unix_http.get`.
pub fn validate_unix_http_host(raw: &str) -> Result<(), String> {
    if raw.is_empty() || raw.len() > MAX_UNIX_HTTP_HOST_BYTES {
        return Err(format!(
            "host header must be 1..={MAX_UNIX_HTTP_HOST_BYTES} bytes"
        ));
    }
    let (hostname, port_opt) = match raw.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (raw, None),
    };
    if hostname.is_empty()
        || !hostname
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(format!("invalid host header '{raw}'"));
    }
    if let Some(port) = port_opt {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid port in host header '{raw}'"));
        }
        let parsed = port
            .parse::<u16>()
            .map_err(|_| format!("port out of range in host header '{raw}'"))?;
        if parsed == 0 {
            return Err("host header port must be in 1..=65535".to_owned());
        }
    }
    Ok(())
}
