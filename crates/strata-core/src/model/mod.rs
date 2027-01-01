// SPDX-License-Identifier: MIT

use std::{
    cmp::Ordering,
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use gio::prelude::*;

pub mod action;
mod archive;
mod gvfs_uri;
pub mod hidden_names;
mod load_handle;

pub use action::{
    ACTION_SCHEMA_VERSION, ActionConditions, ActionDefinition, ActionError, ActionInput,
    ActionRuntime, ArgumentToken, ErrorPolicy, ExecutionMode, FOLDER_CONTENT_TYPE, InputKind,
    InterpreterFamily, JobsPanel, MAX_ACTION_ID_CHARS, MAX_ACTION_NAME_CHARS, MenuPlacement,
    RunSpec, WorkingDirectory, expand_arguments, interpreter_family, suggest_id, valid_action_id,
};
pub use archive::{ArchiveCompression, ArchiveFormat, ArchiveLayout};
pub use gvfs_uri::{BracketedDeviceUri, authority_host_span, restore_authority_host};
pub use load_handle::LoadHandle;

/// A browsable destination. Native paths remain byte-safe and URI locations remain explicit.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum LocationKind {
    Native(Arc<Path>),
    Uri(Arc<str>),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Location {
    kind: LocationKind,
}

/// Returns `true` when `part` is a non-empty SMB domain or username without
/// credential or parameter delimiters.
pub fn is_plain_smb_userinfo_part(part: &str) -> bool {
    !part.is_empty() && !part.contains([':', ';', '='])
}

/// Returns `true` when `uri` uses GVfs's passwordless `smb://DOMAIN;user@host/share`
/// userinfo form rather than credential-bearing `auth_params`.
pub fn is_smb_domain_user(uri: &gio::glib::Uri) -> bool {
    if !uri.scheme().eq_ignore_ascii_case("smb") || uri.password().is_some() {
        return false;
    }
    let (Some(domain), Some(user)) = (uri.user(), uri.auth_params()) else {
        return false;
    };
    is_plain_smb_userinfo_part(&domain) && is_plain_smb_userinfo_part(&user)
}

pub fn uri_contains_credentials(uri: &gio::glib::Uri) -> bool {
    if uri.password().is_some() || uri.user().is_some_and(|user| user.contains([':', ';'])) {
        return true;
    }
    uri.auth_params().is_some() && !is_smb_domain_user(uri)
}

pub fn transfer_file_name(file: &gio::File) -> Option<OsString> {
    let basename = file.basename()?.into_os_string();
    if !file
        .parent()
        .is_some_and(|parent| parent.uri().as_str() == "trash:///")
    {
        return Some(basename);
    }
    let bytes = basename.as_bytes();
    // GVfs prefixes escaped home names with `; external names encode a file URI's path.
    if bytes.starts_with(b"`\\") || bytes.starts_with(b"``") {
        return Some(OsStr::from_bytes(&bytes[1..]).to_os_string());
    }
    if !bytes.starts_with(b"\\") {
        return Some(basename);
    }
    let mut leaf = Vec::new();
    let mut escaped = false;
    for &byte in bytes {
        if escaped {
            leaf.push(byte);
            escaped = false;
        } else if byte == b'`' {
            escaped = true;
        } else if byte == b'\\' {
            leaf.clear();
        } else {
            leaf.push(byte);
        }
    }
    if escaped {
        return None;
    }
    let leaf = gio::glib::Uri::unescape_bytes(std::str::from_utf8(&leaf).ok()?, Some("/")).ok()?;
    let bytes = leaf.as_ref();
    if bytes.is_empty() || bytes.contains(&0) || bytes == b"." || bytes == b".." {
        return None;
    }
    Some(OsStr::from_bytes(bytes).to_os_string())
}

pub const GIO_URI_PARSE_FLAGS: gio::glib::UriFlags = gio::glib::UriFlags::HAS_PASSWORD
    .union(gio::glib::UriFlags::HAS_AUTH_PARAMS)
    .union(gio::glib::UriFlags::ENCODED_PATH)
    .union(gio::glib::UriFlags::ENCODED_QUERY)
    .union(gio::glib::UriFlags::ENCODED_FRAGMENT);

/// Build flags matching `GIO_URI_PARSE_FLAGS`, so already-encoded components are not re-escaped.
pub const GIO_URI_BUILD_FLAGS: gio::glib::UriFlags = gio::glib::UriFlags::ENCODED_PATH
    .union(gio::glib::UriFlags::ENCODED_QUERY)
    .union(gio::glib::UriFlags::ENCODED_FRAGMENT);

/// Removes user-info (including an SMB domain), query, and fragment from a URI for logs.
pub fn diagnostic_uri(uri: &str) -> String {
    format_display_uri(uri, |_| {
        gio::glib::UriHideFlags::USERINFO
            | gio::glib::UriHideFlags::QUERY
            | gio::glib::UriHideFlags::FRAGMENT
    })
}

fn format_display_uri(
    uri: &str,
    hide_flags: impl FnOnce(&gio::glib::Uri) -> gio::glib::UriHideFlags,
) -> String {
    let bracketed = BracketedDeviceUri::parse(uri);
    let parse_input = bracketed
        .as_ref()
        .map(BracketedDeviceUri::with_placeholder_host);
    parse_display_uri(parse_input.as_deref().unwrap_or(uri))
        .map(|parsed| {
            let formatted = parsed.to_string_partial(hide_flags(&parsed)).to_string();
            match bracketed {
                Some(device) => device.restore_authority(formatted),
                None => formatted,
            }
        })
        .unwrap_or_else(|_| "<invalid-uri>".into())
}

fn parse_display_uri(uri: &str) -> Result<gio::glib::Uri, gio::glib::Error> {
    let encoded = gio::glib::Uri::parse(uri, GIO_URI_PARSE_FLAGS | gio::glib::UriFlags::NON_DNS);
    if encoded
        .as_ref()
        .is_ok_and(|parsed| path_has_encoded_slash(&parsed.path()))
    {
        return encoded;
    }
    gio::glib::Uri::parse(
        uri,
        gio::glib::UriFlags::HAS_PASSWORD
            | gio::glib::UriFlags::HAS_AUTH_PARAMS
            | gio::glib::UriFlags::NON_DNS,
    )
    .or(encoded)
}

fn uri_display_name(uri: &str, file_name: Option<OsString>) -> String {
    file_name
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| uri_leaf_name(uri))
}

fn uri_leaf_name(uri: &str) -> String {
    let bracketed = BracketedDeviceUri::parse(uri);
    let parse_input = bracketed
        .as_ref()
        .map(BracketedDeviceUri::with_placeholder_host);
    let flags = GIO_URI_PARSE_FLAGS.union(gio::glib::UriFlags::NON_DNS);
    let Ok(parsed) = gio::glib::Uri::parse(parse_input.as_deref().unwrap_or(uri), flags) else {
        return uri
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(uri)
            .into();
    };
    let path = parsed.path();
    let segment = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    if segment.is_empty() {
        if let Some(device) = bracketed {
            return device.decoded_host().into_owned();
        }
        return parsed
            .host()
            .filter(|host| !host.is_empty())
            .map_or_else(|| "/".to_owned(), String::from);
    }
    gio::glib::Uri::unescape_bytes(segment, None).map_or_else(
        |_| segment.to_owned(),
        |bytes| String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn path_has_encoded_slash(path: &str) -> bool {
    path.as_bytes().windows(3).any(|escape| {
        escape[0] == b'%' && escape[1] == b'2' && escape[2].eq_ignore_ascii_case(&b'f')
    })
}

pub fn rebase_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let suffix = path.strip_prefix(from).ok()?;
    Some(if suffix.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(suffix)
    })
}

pub const ADMIN_SCHEME: &str = "admin";

/// Whether GIO can reach GVfs's `admin://` backend in this session.
pub fn administrator_access_available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        gio::Vfs::default()
            .supported_uri_schemes()
            .iter()
            .any(|scheme| scheme.as_str() == ADMIN_SCHEME)
    })
}

fn uri_parent(uri: &str) -> Option<String> {
    let bracketed = BracketedDeviceUri::parse(uri);
    let parse_input = bracketed
        .as_ref()
        .map(BracketedDeviceUri::with_placeholder_host);
    let parsed = gio::glib::Uri::parse(
        parse_input.as_deref().unwrap_or(uri),
        GIO_URI_PARSE_FLAGS | gio::glib::UriFlags::NON_DNS,
    )
    .ok()?;
    let path = parsed.path();
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let parent_path = match trimmed.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((parent, _)) => parent,
        None => return None,
    };
    let (user, auth_params) = if uri_contains_credentials(&parsed) {
        (None, None)
    } else {
        (parsed.user(), parsed.auth_params())
    };
    let build_flags = if auth_params.is_some() {
        GIO_URI_BUILD_FLAGS | gio::glib::UriFlags::HAS_AUTH_PARAMS | gio::glib::UriFlags::NON_DNS
    } else {
        GIO_URI_BUILD_FLAGS | gio::glib::UriFlags::NON_DNS
    };
    let parent_uri = gio::glib::Uri::build_with_user(
        build_flags,
        &parsed.scheme(),
        user.as_deref(),
        None,
        auth_params.as_deref(),
        parsed.host().as_deref(),
        parsed.port(),
        parent_path,
        parsed.query().as_deref(),
        parsed.fragment().as_deref(),
    )
    .to_str()
    .to_string();
    let parent_uri = match bracketed {
        Some(device) => device.restore_authority(parent_uri),
        None => restore_authority_host(uri, parent_uri),
    };
    Some(if parent_uri.ends_with("///") {
        parent_uri
    } else {
        parent_uri.trim_end_matches('/').to_owned()
    })
}

fn uri_scheme_eq(uri: &str, scheme: &str) -> bool {
    gio::glib::Uri::parse_scheme(uri).is_some_and(|parsed| parsed.eq_ignore_ascii_case(scheme))
}

pub fn lexically_normalized(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    normalized
}

impl Location {
    pub fn local(path: impl Into<PathBuf>) -> Self {
        let path: PathBuf = path.into();
        Self {
            kind: LocationKind::Native(path.into()),
        }
    }

    pub fn uri(uri: impl Into<String>) -> Self {
        let uri: String = uri.into();
        Self {
            kind: LocationKind::Uri(uri.into()),
        }
    }

    pub fn native_path(&self) -> Option<&std::path::Path> {
        match &self.kind {
            LocationKind::Native(path) => Some(path),
            LocationKind::Uri(_) => None,
        }
    }

    pub fn uri_value(&self) -> Option<&str> {
        match &self.kind {
            LocationKind::Native(_) => None,
            LocationKind::Uri(uri) => Some(uri),
        }
    }

    /// A folder reached through GVfs's polkit-authorized `admin://` backend.
    pub fn is_administrator(&self) -> bool {
        self.uri_value()
            .is_some_and(|uri| uri_scheme_eq(uri, ADMIN_SCHEME))
    }

    /// The same native folder through `admin://`, which runs every operation as root.
    pub fn as_administrator(&self) -> Option<Self> {
        let path = self.native_path().filter(|path| path.is_absolute())?;
        let uri = gio::glib::filename_to_uri(path, None).ok()?;
        let rest = uri.strip_prefix("file://")?;
        Some(Self::uri(format!("{ADMIN_SCHEME}://{rest}")))
    }

    fn is_administrator_root(&self) -> bool {
        self.is_administrator() && self.parent().is_none()
    }

    /// Directory operations must reject virtual children as well as the root.
    pub fn is_recent_location(&self) -> bool {
        self.uri_value()
            .is_some_and(|uri| uri_scheme_eq(uri, "recent"))
    }

    pub fn is_recent_root(&self) -> bool {
        // Avoid GFile here: GVfs backends can SIGSEGV when tests call File APIs concurrently.
        self.uri_value().is_some_and(|uri| {
            if !uri_scheme_eq(uri, "recent") {
                return false;
            }
            uri.split_once(':')
                .is_some_and(|(_, rest)| rest.trim_start_matches('/').is_empty())
        })
    }

    pub fn parent(&self) -> Option<Self> {
        if self.is_recent_root() {
            return None;
        }
        match &self.kind {
            LocationKind::Native(path) => {
                let parent = path.parent()?;
                (parent != path.as_ref()).then(|| Self::local(parent))
            }
            LocationKind::Uri(uri)
                if uri.as_ref() == "trash:///" || uri.as_ref() == "network:///" =>
            {
                None
            }
            LocationKind::Uri(uri) => {
                // Walk the URI path. GVfs File::parent() can SIGSEGV on gphoto2
                // and similar backends when many tests call it concurrently.
                let canonical = uri_parent(uri)?;
                let location = Self::uri(canonical);
                (&location != self).then_some(location)
            }
        }
    }

    pub fn is_absolute_native(&self) -> bool {
        self.native_path().is_some_and(std::path::Path::is_absolute)
    }

    /// Byte-safe file name for native paths, and the decoded final segment for URIs.
    pub fn file_name(&self) -> Option<OsString> {
        match &self.kind {
            LocationKind::Native(path) => path.file_name().map(OsString::from),
            LocationKind::Uri(uri) => transfer_file_name(&gio::File::for_uri(uri))
                .and_then(|name| Path::new(&name).file_name().map(OsString::from)),
        }
    }

    /// Resolves a direct child by name, rejecting names that would escape `self`.
    pub fn child(&self, name: &std::ffi::OsStr) -> Option<Self> {
        if name.is_empty() || matches!(name.as_encoded_bytes(), b"." | b"..") {
            return None;
        }
        if name.as_encoded_bytes().contains(&b'/') {
            return None;
        }
        match &self.kind {
            LocationKind::Native(path) => Some(Self::local(path.join(name))),
            LocationKind::Uri(uri) => {
                let child = match BracketedDeviceUri::parse(uri) {
                    Some(device) => {
                        let child = gio::File::for_uri(&device.with_placeholder_base()).child(name);
                        device.restore_authority(child.uri().to_string())
                    }
                    None => gio::File::for_uri(uri).child(name).uri().to_string(),
                };
                Some(Self::uri(child))
            }
        }
    }

    /// Where an item lands when transferred into `destination` without renaming.
    pub fn transfer_target(&self, destination: &Self) -> Option<Self> {
        destination.child(&self.file_name()?)
    }

    /// `to` may be of the other kind, as in a move between a share and a local disk.
    pub fn rebase(&self, from: &Self, to: &Self) -> Option<Self> {
        if let (LocationKind::Native(path), LocationKind::Native(from), LocationKind::Native(to)) =
            (&self.kind, &from.kind, &to.kind)
        {
            return rebase_path(path, from, to).map(Self::local);
        }
        let self_bracketed = self.uri_value().and_then(BracketedDeviceUri::parse);
        let from_bracketed = from.uri_value().and_then(BracketedDeviceUri::parse);
        match (&self_bracketed, &from_bracketed) {
            (Some(child), Some(root)) if !child.same_device(root) => return None,
            (Some(_), None) | (None, Some(_)) => return None,
            _ => {}
        }
        let file = self.gio_file_for_rebase(false);
        let from_file = from.gio_file_for_rebase(false);
        if file.equal(&from_file) {
            return Some(to.clone());
        }
        let relative = from_file.relative_path(&file).or_else(|| {
            from_bracketed
                .filter(|device| device.tail == "/")
                .and_then(|device| {
                    gio::File::for_uri(&device.with_placeholder_root_prefix()).relative_path(&file)
                })
        })?;
        let relocated = to.gio_file_for_rebase(true).resolve_relative_path(relative);
        match &to.kind {
            LocationKind::Native(_) => relocated.path().map(Self::local),
            LocationKind::Uri(to_uri) => {
                let uri = relocated.uri().to_string();
                let uri = match BracketedDeviceUri::parse(to_uri) {
                    Some(device) => device.restore_authority(uri),
                    None => uri,
                };
                Some(Self::uri(uri))
            }
        }
    }

    fn gio_file_for_rebase(&self, as_target: bool) -> gio::File {
        match &self.kind {
            LocationKind::Native(path) => gio::File::for_path(path),
            LocationKind::Uri(uri) => BracketedDeviceUri::parse(uri).map_or_else(
                || gio::File::for_uri(uri),
                |device| {
                    let placeholder = if as_target {
                        device.with_placeholder_base()
                    } else {
                        device.with_placeholder_host()
                    };
                    gio::File::for_uri(&placeholder)
                },
            ),
        }
    }

    pub fn is_within(&self, other: &Self) -> bool {
        if let Some((path, parent)) = self.native_path().zip(other.native_path()) {
            return path.starts_with(parent);
        }
        let (Some(uri), Some(parent_uri)) = (self.uri_value(), other.uri_value()) else {
            return false;
        };
        let (file, parent) = match (
            BracketedDeviceUri::parse(uri),
            BracketedDeviceUri::parse(parent_uri),
        ) {
            (Some(child), Some(root)) => {
                if !child.same_device(&root) {
                    return false;
                }
                (
                    gio::File::for_uri(&child.with_placeholder_normalized()),
                    gio::File::for_uri(&root.with_placeholder_normalized()),
                )
            }
            (None, None) => return plain_uri_is_within(uri, parent_uri),
            _ => return false,
        };
        file.equal(&parent) || file.has_prefix(&parent)
    }

    pub fn compare(&self, other: &Self) -> Ordering {
        match (&self.kind, &other.kind) {
            (LocationKind::Native(left), LocationKind::Native(right)) => left.cmp(right),
            (LocationKind::Uri(left), LocationKind::Uri(right)) => left.cmp(right),
            (LocationKind::Native(_), LocationKind::Uri(_)) => Ordering::Less,
            (LocationKind::Uri(_), LocationKind::Native(_)) => Ordering::Greater,
        }
    }

    pub fn backend_name(&self) -> String {
        match &self.kind {
            LocationKind::Native(_) => "native".into(),
            LocationKind::Uri(uri) => gio::glib::Uri::parse_scheme(uri)
                .map(|scheme| scheme.to_string())
                .unwrap_or_else(|| "uri".into()),
        }
    }

    /// Returns a location with URI user-info, query, and fragment removed, for logs.
    pub fn diagnostic_path(&self) -> String {
        match &self.kind {
            LocationKind::Native(path) => path.to_string_lossy().into_owned(),
            LocationKind::Uri(uri) => diagnostic_uri(uri),
        }
    }

    /// Returns a UTF-8-safe representation without changing the native path.
    pub fn display_path(&self) -> String {
        match &self.kind {
            LocationKind::Native(path) => path.to_string_lossy().into_owned(),
            LocationKind::Uri(uri) => format_display_uri(uri, |parsed| {
                if uri_contains_credentials(parsed) {
                    gio::glib::UriHideFlags::USERINFO
                } else {
                    gio::glib::UriHideFlags::empty()
                }
            }),
        }
    }

    pub fn is_camera_photo_root(&self) -> bool {
        self.uri_value().is_some_and(|uri| {
            gio::glib::Uri::parse_scheme(uri).as_deref() == Some("gphoto2")
                && self.parent().is_none()
        })
    }

    pub fn contains_camera_photo_location(&self, location: &Self) -> bool {
        self.is_camera_photo_root()
            && self.uri_value().is_some_and(|uri| {
                // GIO's fallback URI implementation distinguishes a trailing root slash.
                location.is_within(self)
                    || location.is_within(&Self::uri(uri.trim_end_matches('/')))
            })
    }

    pub fn display_name(&self) -> String {
        if self.is_recent_root() {
            return crate::i18n::tr("Recent");
        }
        if self.is_camera_photo_root() {
            return crate::i18n::tr("Photos");
        }
        if self.is_administrator_root() {
            return crate::i18n::tr("Administrator");
        }
        match &self.kind {
            LocationKind::Native(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            LocationKind::Uri(uri) if uri.as_ref() == "trash:///" => crate::i18n::tr("Trash"),
            LocationKind::Uri(uri) if uri.as_ref() == "network:///" => crate::i18n::tr("Network"),
            LocationKind::Uri(uri) => uri_display_name(uri, self.file_name()),
        }
    }

    pub fn breadcrumbs(&self) -> Vec<Self> {
        if self.is_recent_root() {
            return vec![self.clone()];
        }
        if let Some(path) = self.native_path() {
            let mut locations: Vec<_> = path.ancestors().map(Self::local).collect();
            locations.reverse();
            return locations;
        }
        let mut locations = vec![self.clone()];
        while let Some(parent) = locations.last().and_then(Self::parent) {
            if locations.contains(&parent) {
                break;
            }
            locations.push(parent);
        }
        locations.reverse();
        locations
    }
}

fn file_matches_or_under(file: &gio::File, parent_uri: &str) -> bool {
    let parent = gio::File::for_uri(parent_uri);
    file.equal(&parent) || file.has_prefix(&parent)
}

fn trim_root(uri: &str) -> &str {
    if uri.ends_with('/') && !uri.ends_with(":///") {
        uri.trim_end_matches('/')
    } else {
        uri
    }
}

fn plain_uri_is_within(uri: &str, parent_uri: &str) -> bool {
    let file = gio::File::for_uri(uri);
    if file_matches_or_under(&file, parent_uri) {
        return true;
    }
    if parent_uri.ends_with(":///")
        && uri
            .get(..parent_uri.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(parent_uri))
    {
        return true;
    }
    if !parent_uri.ends_with('/')
        && !parent_uri.contains(['?', '#'])
        && file_matches_or_under(&file, &format!("{parent_uri}/"))
    {
        return true;
    }
    let (t_uri, t_parent) = (trim_root(uri), trim_root(parent_uri));
    if t_uri == uri && t_parent == parent_uri {
        return false;
    }
    file_matches_or_under(&gio::File::for_uri(t_uri), t_parent)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FolderSort {
    /// Not remembered per folder (remote, Trash, virtual roots): the column keeps its own sort.
    Unremembered,
    /// Remembered per folder but not set: the default sort applies.
    Default,
    Saved(SortKey, SortDirection, NameComparison),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SortKey {
    /// Camera-library-local streaming order; never a saved folder default.
    DeviceOrder,
    /// Recent-library-local use time; never a saved folder default.
    Recency,
    Name,
    Type,
    Size,
    Modified,
    Extension,
    Created,
    Duration,
    Dimensions,
    Unsorted,
}

impl SortKey {
    pub fn uses_media_metadata(self) -> bool {
        matches!(self, Self::Duration | Self::Dimensions)
    }

    pub fn uses_file_stat(self) -> bool {
        matches!(self, Self::Size | Self::Modified | Self::Created)
    }

    /// The direction a newly chosen field sorts in: largest, newest, and longest first.
    pub fn natural_direction(self) -> SortDirection {
        match self {
            Self::Recency
            | Self::Size
            | Self::Modified
            | Self::Created
            | Self::Duration
            | Self::Dimensions => SortDirection::Descending,
            Self::DeviceOrder | Self::Name | Self::Type | Self::Extension | Self::Unsorted => {
                SortDirection::Ascending
            }
        }
    }

    pub fn from_stored(value: &str) -> Option<Self> {
        match value {
            "name" => Some(Self::Name),
            "size" => Some(Self::Size),
            "modified" => Some(Self::Modified),
            "type" => Some(Self::Type),
            "extension" => Some(Self::Extension),
            "created" => Some(Self::Created),
            "duration" => Some(Self::Duration),
            "dimensions" => Some(Self::Dimensions),
            "unsorted" => Some(Self::Unsorted),
            _ => None,
        }
    }

    pub fn stored_name(self) -> Option<&'static str> {
        match self {
            Self::Name => Some("name"),
            Self::Size => Some("size"),
            Self::Modified => Some("modified"),
            Self::Type => Some("type"),
            Self::Extension => Some("extension"),
            Self::Created => Some("created"),
            Self::Duration => Some("duration"),
            Self::Dimensions => Some("dimensions"),
            Self::Unsorted => Some("unsorted"),
            Self::DeviceOrder | Self::Recency => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    pub fn from_stored(value: &str) -> Option<Self> {
        match value {
            "ascending" => Some(Self::Ascending),
            "descending" => Some(Self::Descending),
            _ => None,
        }
    }

    pub fn stored_name(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NameComparison {
    pub natural: bool,
    pub case_sensitive: bool,
}

impl Default for NameComparison {
    fn default() -> Self {
        Self {
            natural: true,
            case_sensitive: false,
        }
    }
}

pub type SortOptions = (SortKey, SortDirection, NameComparison);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewPreferences {
    pub show_hidden: bool,
    pub folders_first: bool,
    pub hidden_last: bool,
    pub sort_key: SortKey,
    pub sort_direction: SortDirection,
    pub name_comparison: NameComparison,
}

impl ViewPreferences {
    pub fn sort_options(&self) -> SortOptions {
        (self.sort_key, self.sort_direction, self.name_comparison)
    }

    pub fn set_sort_options(&mut self, (key, direction, comparison): SortOptions) {
        self.set_sort((key, direction));
        self.name_comparison = comparison;
    }

    pub fn sort(&self) -> (SortKey, SortDirection) {
        (self.sort_key, self.sort_direction)
    }

    pub fn set_sort(&mut self, (sort_key, sort_direction): (SortKey, SortDirection)) {
        self.sort_key = sort_key;
        self.sort_direction = sort_direction;
    }
}

impl Default for ViewPreferences {
    fn default() -> Self {
        Self {
            show_hidden: false,
            folders_first: true,
            hidden_last: false,
            sort_key: SortKey::Name,
            sort_direction: SortDirection::Ascending,
            name_comparison: NameComparison::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EntryKind {
    Directory,
    DirectorySymbolicLink,
    File,
    FileSymbolicLink,
    SymbolicLink,
    Other,
}

impl EntryKind {
    pub fn is_symbolic_link(self) -> bool {
        matches!(
            self,
            Self::DirectorySymbolicLink | Self::FileSymbolicLink | Self::SymbolicLink
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MetadataValue<T> {
    Unknown,
    Known(T),
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileEntry {
    pub location: Location,
    /// Physical source for virtual entries; `location` remains their operational identity.
    pub thumbnail_path: Option<PathBuf>,
    pub native_name: OsString,
    pub display_name: String,
    pub kind: EntryKind,
    pub size: MetadataValue<u64>,
    pub modified_unix_seconds: MetadataValue<i64>,
    pub created_unix_seconds: MetadataValue<i64>,
    pub recent_unix_seconds: MetadataValue<i64>,
    /// Registry handle for Recent rows; `location` instead identifies the real target.
    pub recent_uri: Option<String>,
    pub mode: MetadataValue<u32>,
    pub image_dimensions: MetadataValue<(u32, u32)>,
    pub child_count: MetadataValue<u64>,
    pub duration_seconds: MetadataValue<u64>,
    /// Whether the user may read and enter this native folder; `Unavailable` for other kinds.
    pub listable: MetadataValue<bool>,
    pub is_hidden: bool,
}

impl FileEntry {
    pub fn local_thumbnail_path(&self) -> Option<&Path> {
        self.location
            .native_path()
            .or(self.thumbnail_path.as_deref())
    }

    pub fn is_directory(&self) -> bool {
        matches!(
            self.kind,
            EntryKind::Directory | EntryKind::DirectorySymbolicLink
        )
    }

    /// A native folder the user can't read or enter, which only `admin://` opens.
    pub fn is_locked_folder(&self) -> bool {
        self.is_directory() && self.listable == MetadataValue::Known(false)
    }

    pub fn is_file(&self) -> bool {
        matches!(self.kind, EntryKind::File | EntryKind::FileSymbolicLink)
    }

    pub fn is_symbolic_link(&self) -> bool {
        self.kind.is_symbolic_link()
    }

    pub fn is_broken_symbolic_link(&self) -> bool {
        self.kind == EntryKind::SymbolicLink
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FolderColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

impl FolderColor {
    pub const ALL: [FolderColor; 7] = [
        FolderColor::Red,
        FolderColor::Orange,
        FolderColor::Yellow,
        FolderColor::Green,
        FolderColor::Blue,
        FolderColor::Purple,
        FolderColor::Gray,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Gray => "Gray",
        }
    }

    pub fn hex(self) -> &'static str {
        match self {
            Self::Red => "#e5484d",
            Self::Orange => "#f76b15",
            Self::Yellow => "#e5a50a",
            Self::Green => "#30a46c",
            Self::Blue => "#0090ff",
            Self::Purple => "#8e4ec6",
            Self::Gray => "#8b8d98",
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::Red => "folder-color-red",
            Self::Orange => "folder-color-orange",
            Self::Yellow => "folder-color-yellow",
            Self::Green => "folder-color-green",
            Self::Blue => "folder-color-blue",
            Self::Purple => "folder-color-purple",
            Self::Gray => "folder-color-gray",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "red" => Some(Self::Red),
            "orange" => Some(Self::Orange),
            "yellow" => Some(Self::Yellow),
            "green" => Some(Self::Green),
            "blue" => Some(Self::Blue),
            "purple" => Some(Self::Purple),
            "gray" | "grey" => Some(Self::Gray),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum FolderColorValue {
    Preset(FolderColor),
    Custom(String),
}

impl FolderColorValue {
    pub fn hex(&self) -> &str {
        match self {
            Self::Preset(color) => color.hex(),
            Self::Custom(hex) => hex.as_str(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if let Some(preset) = FolderColor::from_name(trimmed) {
            Some(Self::Preset(preset))
        } else if trimmed.starts_with('#')
            && (trimmed.len() == 7 || trimmed.len() == 4 || trimmed.len() == 9)
            && trimmed[1..].chars().all(|c| c.is_ascii_hexdigit())
        {
            Some(Self::Custom(trimmed.to_ascii_lowercase()))
        } else {
            None
        }
    }

    pub fn to_preference_string(&self) -> String {
        match self {
            Self::Preset(preset) => preset.name().to_ascii_lowercase(),
            Self::Custom(hex) => hex.to_ascii_lowercase(),
        }
    }
}

#[cfg(test)]
mod tests;
