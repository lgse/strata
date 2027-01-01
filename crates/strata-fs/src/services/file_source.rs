// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    fmt,
    path::Path,
    rc::Rc,
    time::{Duration, SystemTime},
};

use super::{ItemIdentity, Proof};
pub use crate::error_text::{
    UNEXPECTED_SYSTEM_ERROR, error_detail, io_error_detail, io_error_message, io_error_reason,
    system_error_text,
};
pub use crate::model::LoadHandle;
use crate::model::{
    BracketedDeviceUri, FileEntry, GIO_URI_BUILD_FLAGS, GIO_URI_PARSE_FLAGS, Location,
    MetadataValue, is_plain_smb_userinfo_part, restore_authority_host, uri_contains_credentials,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct RequestId(pub u64);

#[derive(Clone, Debug)]
pub struct DirectoryRequest {
    pub id: RequestId,
    pub location: Location,
    pub batch_size: usize,
    pub include_metadata: bool,
    pub max_entries: usize,
    pub time_budget: Duration,
    pub background: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LocationValidationError {
    Empty,
    InvalidUri,
    NotAbsolute,
    Missing,
    NotDirectory,
    Inaccessible,
    NotMounted(Location),
    Mountable(Location),
    Unavailable(String),
    /// An English source message, translated by [`LocationValidationError::message`].
    UnsupportedShorthand(&'static str),
    UnsupportedScheme(String),
    /// A chooser policy refusal, held as an English source message.
    Refused(&'static str),
    EmbeddedCredential,
    NotAuthorized,
    /// Already localized by [`backend_unavailable_message`] or [`network_failure_message`].
    ///
    /// [`network_failure_message`]: super::network_failure_message
    BackendUnavailable(String),
}

impl From<std::io::Error> for LocationValidationError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::Missing,
            std::io::ErrorKind::PermissionDenied => Self::Inaccessible,
            std::io::ErrorKind::NotADirectory => Self::NotDirectory,
            _ => Self::Unavailable(io_error_detail(&error)),
        }
    }
}

impl fmt::Display for LocationValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("Enter a location."),
            Self::InvalidUri => formatter.write_str("Enter a valid URI."),
            Self::NotAbsolute => formatter.write_str("Enter an absolute path."),
            Self::Missing => formatter.write_str("That location does not exist."),
            Self::NotDirectory => formatter.write_str("That location is not a directory."),
            Self::Inaccessible => {
                formatter.write_str("You do not have permission to open that location.")
            }
            Self::NotMounted(_) => formatter.write_str("That location is not mounted yet."),
            Self::Mountable(_) => formatter.write_str("That location needs to be mounted first."),
            Self::Unavailable(message) => {
                write!(formatter, "Unable to open that location: {message}")
            }
            Self::UnsupportedShorthand(message) | Self::Refused(message) => {
                formatter.write_str(message)
            }
            Self::UnsupportedScheme(scheme) => write!(
                formatter,
                "The {scheme}:// scheme isn't supported. Use an absolute local path or one of: \
                 smb://, sftp://, ftp://, ftps://, dav://, davs://, admin://, or recent:///."
            ),
            Self::EmbeddedCredential => formatter.write_str(
                "Passwords typed into the address bar aren't accepted. Enter the address \
                 without a password, you'll be prompted to sign in securely.",
            ),
            Self::NotAuthorized => formatter.write_str("Administrator access wasn't granted."),
            Self::BackendUnavailable(message) => formatter.write_str(message),
        }
    }
}

impl LocationValidationError {
    /// Localized text for dialogs; `Display` stays English.
    pub fn message(&self) -> String {
        use crate::i18n::tr;
        match self {
            Self::Empty => tr("Enter a location."),
            Self::InvalidUri => tr("Enter a valid URI."),
            Self::NotAbsolute => tr("Enter an absolute path."),
            Self::Missing => tr("That location does not exist."),
            Self::NotDirectory => tr("That location is not a directory."),
            Self::Inaccessible => tr("You do not have permission to open that location."),
            Self::NotMounted(_) => tr("That location is not mounted yet."),
            Self::Mountable(_) => tr("That location needs to be mounted first."),
            Self::Unavailable(message) => rust_i18n::t!(
                "Unable to open that location: %{error}",
                error = message
            )
            .into_owned(),
            Self::UnsupportedShorthand(message) | Self::Refused(message) => tr(message),
            Self::UnsupportedScheme(scheme) => rust_i18n::t!(
                "The %{scheme}:// scheme isn't supported. Use an absolute local path or one of: smb://, sftp://, ftp://, ftps://, dav://, davs://, admin://, or recent:///.",
                scheme = scheme
            )
            .into_owned(),
            Self::EmbeddedCredential => tr(
                "Passwords typed into the address bar aren't accepted. Enter the address without a password, you'll be prompted to sign in securely.",
            ),
            Self::NotAuthorized => tr("Administrator access wasn't granted."),
            Self::BackendUnavailable(message) => message.clone(),
        }
    }
}

pub const INVALID_NAME_REASON: &str = "The name isn\u{2019}t valid at this location";

/// Localized common GIO failures; application-owned errors retain their detail.
pub fn gio_error_message(error: &glib::Error) -> String {
    gio_error_reason(error)
        .map(crate::i18n::tr)
        .unwrap_or_else(|| error.message().to_owned())
}

/// Platform backend wording is diagnostic detail, not an application-owned message.
pub fn gio_backend_error_message(error: &glib::Error) -> String {
    let reason = gio_error_reason(error)
        .or_else(|| describes_refused_credentials(error.message()).then_some("Permission denied"))
        .unwrap_or_else(|| {
            tracing::debug!(
                error = %sanitize_failure_message(error.message()),
                "unrecognized GIO backend error"
            );
            UNEXPECTED_SYSTEM_ERROR
        });
    crate::i18n::tr(reason)
}

pub fn describes_refused_credentials(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "permission denied",
        "authentication failed",
        "authentication required",
        "auth fail",
        "too many authentication failures",
        "logon failure",
        "invalid credentials",
    ]
    .iter()
    .any(|reason| message.contains(reason))
}

pub fn gio_device_error_message(error: &glib::Error) -> String {
    if error.matches(gio::IOErrorEnum::Failed) && describes_busy_device(error.message()) {
        return crate::i18n::tr("The item is in use");
    }
    gio_error_message(error)
}

/// Whole phrases, because these messages also carry device labels and mount paths.
pub(super) fn describes_busy_device(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    ["resource busy", "mount point busy", "target is busy"]
        .iter()
        .any(|reason| message.contains(reason))
}

fn gio_error_reason(error: &glib::Error) -> Option<&'static str> {
    use gio::IOErrorEnum;
    Some(match error.kind::<IOErrorEnum>() {
        Some(IOErrorEnum::NotFound) => "No such file or folder",
        Some(IOErrorEnum::PermissionDenied) => "Permission denied",
        Some(IOErrorEnum::NotDirectory) => "Not a folder",
        Some(IOErrorEnum::NoSpace) => "There is not enough space on the device",
        Some(IOErrorEnum::ReadOnly) => "The file system is read-only",
        Some(IOErrorEnum::TimedOut) => "The operation timed out",
        Some(IOErrorEnum::Exists) => "An item with that name already exists",
        Some(IOErrorEnum::NotEmpty) => "The folder is not empty",
        Some(IOErrorEnum::IsDirectory) => "The item is a folder",
        Some(IOErrorEnum::FilenameTooLong) => "The name is too long",
        Some(IOErrorEnum::InvalidFilename) => INVALID_NAME_REASON,
        Some(IOErrorEnum::Busy) => "The item is in use",
        Some(IOErrorEnum::ConnectionRefused) => "The connection was refused",
        Some(IOErrorEnum::HostUnreachable) => "The server cannot be reached",
        Some(IOErrorEnum::NetworkUnreachable) => "The network is unreachable",
        Some(IOErrorEnum::HostNotFound) => "Could not find the server",
        Some(IOErrorEnum::TooManyLinks) => "There are too many levels of symbolic links",
        Some(IOErrorEnum::NotMounted) => "The location is not mounted",
        _ => return None,
    })
}

/// [`gio_error_message`] for the `%{error}` slot after a colon; see [`error_detail`].
pub fn gio_error_detail(error: &glib::Error) -> String {
    error_detail(gio_error_message(error))
}

fn backend_package_hint(scheme: &str) -> Option<(&'static str, &'static str)> {
    match scheme.to_ascii_lowercase().as_str() {
        "smb" => Some(("gvfs-smb", "gvfs-backends")),
        "sftp" | "ftp" | "ftps" => Some(("gvfs", "gvfs-backends")),
        "dav" | "davs" => Some(("gvfs-dnssd", "gvfs-backends")),
        _ => None,
    }
}

/// Localized, because every caller presents it directly.
pub fn backend_unavailable_message(uri: &str) -> String {
    let scheme = uri.split("://").next().unwrap_or(uri);
    if super::network_discovery::is_network_scheme(scheme) {
        return super::network_discovery::unavailable_message();
    }
    match backend_package_hint(scheme) {
        Some((package, alternative)) => rust_i18n::t!(
            "The %{scheme}:// backend isn't installed. Install your distribution's GVfs %{scheme} backend, commonly packaged as %{package} or %{alternative}, then try again.",
            scheme = scheme,
            package = package,
            alternative = alternative
        ),
        None => rust_i18n::t!(
            "The %{scheme}:// backend isn't installed on this system, so %{scheme}:// locations can't be opened. Install the matching GVfs backend from your distribution, then try again.",
            scheme = scheme
        ),
    }
    .into_owned()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UriCredentials {
    pub username: String,
    pub domain: Option<String>,
    pub password: String,
}

fn to_str_preserving_host(input: &str, uri: &glib::Uri) -> String {
    restore_authority_host(input, uri.to_str().to_string())
}

fn extract_smb_domain_credentials(
    uri: &glib::Uri,
    domain: &str,
    auth_params: Option<&str>,
) -> Option<(Option<String>, Option<String>, UriCredentials)> {
    if !uri.scheme().eq_ignore_ascii_case("smb")
        || uri.password().is_some()
        || !is_plain_smb_userinfo_part(domain)
    {
        return None;
    }
    let (smb_user, smb_password) = auth_params?.split_once(':')?;
    if !is_plain_smb_userinfo_part(smb_user) {
        return None;
    }
    Some((
        Some(domain.to_owned()),
        Some(smb_user.to_owned()),
        UriCredentials {
            username: smb_user.to_owned(),
            domain: Some(domain.to_owned()),
            password: smb_password.to_owned(),
        },
    ))
}

fn extract_uri_credentials(uri: &glib::Uri) -> (Option<String>, Option<String>, UriCredentials) {
    let mut username = uri.user().map(|user| user.to_string()).unwrap_or_default();
    let mut password = uri.password().map(|password| password.to_string());
    let mut auth_params = uri.auth_params().map(|params| params.to_string());

    if let Some(extracted) = extract_smb_domain_credentials(uri, &username, auth_params.as_deref())
    {
        return extracted;
    }

    if password.is_none()
        && let Some((user, embedded_password)) = username.split_once(':')
    {
        password = Some(embedded_password.to_owned());
        username = user.to_owned();
    }
    if auth_params.is_none()
        && let Some((user, embedded_params)) = username.split_once(';')
    {
        auth_params = Some(embedded_params.to_owned());
        username = user.to_owned();
    }
    if password.is_none() {
        password = auth_params
            .as_deref()
            .and_then(|params| params.strip_prefix("password="))
            .map(str::to_owned);
    }

    let rebuilt_user = (!username.is_empty()).then(|| username.clone());
    let credentials = UriCredentials {
        username,
        domain: None,
        password: password.unwrap_or_default(),
    };
    (rebuilt_user, None, credentials)
}

pub fn sanitize_uri_credentials(
    input: &str,
) -> Result<(String, Option<UriCredentials>), LocationValidationError> {
    if let Some(device) = BracketedDeviceUri::parse(input) {
        let uri = glib::Uri::parse(&device.with_placeholder_host(), GIO_URI_PARSE_FLAGS)
            .map_err(|_| LocationValidationError::InvalidUri)?;
        return Ok((device.restore_authority(uri.to_str().to_string()), None));
    }
    let uri = glib::Uri::parse(input, GIO_URI_PARSE_FLAGS | glib::UriFlags::NON_DNS)
        .map_err(|_| LocationValidationError::InvalidUri)?;
    if !uri_contains_credentials(&uri) {
        return Ok((to_str_preserving_host(input, &uri), None));
    }

    let (rebuilt_user, rebuilt_auth_params, credentials) = extract_uri_credentials(&uri);
    let build_flags = if rebuilt_auth_params.is_some() {
        GIO_URI_BUILD_FLAGS | glib::UriFlags::HAS_AUTH_PARAMS | glib::UriFlags::NON_DNS
    } else {
        GIO_URI_BUILD_FLAGS | glib::UriFlags::NON_DNS
    };
    let rebuilt = glib::Uri::build_with_user(
        build_flags,
        &uri.scheme(),
        rebuilt_user.as_deref(),
        None,
        rebuilt_auth_params.as_deref(),
        uri.host().as_deref(),
        uri.port(),
        &uri.path(),
        uri.query().as_deref(),
        uri.fragment().as_deref(),
    );
    let sanitized = to_str_preserving_host(input, &rebuilt);
    Ok((sanitized, Some(credentials)))
}

/// Removes URI user-info, query and fragment from backend failure text before display or logging.
pub fn sanitize_failure_message(message: &str) -> String {
    message
        .split_inclusive(char::is_whitespace)
        .map(|token| match token.split_once("://") {
            Some((scheme, rest)) => redact_hierarchical_uri(scheme, rest),
            None => token.to_owned(),
        })
        .collect()
}

fn redact_hierarchical_uri(scheme: &str, rest: &str) -> String {
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let clean_rest = match rest[..authority_end].rfind('@') {
        Some(userinfo_end) => &rest[userinfo_end + 1..],
        None => rest,
    };
    let end = clean_rest.find(['?', '#']).unwrap_or(clean_rest.len());
    format!("{scheme}://{}", &clean_rest[..end])
}

fn is_rfc3986_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn is_uri_scheme_prefix(scheme: &str) -> bool {
    !scheme.contains('/') && !scheme.starts_with('.')
}

/// [`sanitize_failure_message`] for one whole target: its spaces belong to the path, so it is not
/// split on them. Control characters are dropped.
pub fn sanitize_diagnostic_target(target: &str) -> String {
    let clean: String = target.chars().filter(|ch| !ch.is_control()).collect();
    if let Some((scheme, rest)) = clean.split_once("://")
        && is_uri_scheme_prefix(scheme)
    {
        return redact_hierarchical_uri(scheme, rest);
    }
    if let Some((scheme, rest)) = clean.split_once(':')
        && is_rfc3986_scheme(scheme)
    {
        let end = rest.find(['?', '#']).unwrap_or(rest.len());
        return format!("{scheme}:{}", &rest[..end]);
    }
    clean
}

pub fn validate_uri_credentials(uri: &str) -> Result<String, LocationValidationError> {
    match sanitize_uri_credentials(uri)? {
        (_, Some(_)) => Err(LocationValidationError::EmbeddedCredential),
        (sanitized, None) => Ok(sanitized),
    }
}

#[derive(Clone, Debug)]
pub enum DirectoryChange {
    Upsert(FileEntry),
    Remove(Location),
    Move { from: Location, entry: FileEntry },
    Rescan,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum MountToken {
    Native(u64),
    Remote(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DirectoryStamp {
    pub modified: (i64, u32),
    pub changed: Option<(i64, u32)>,
    pub identity: Option<ItemIdentity>,
    pub mount: Option<MountToken>,
    pub outside_writers: bool,
    pub coarse_window: Option<Duration>,
    pub daemon_cache: Option<Duration>,
    pub read_at: SystemTime,
}

impl DirectoryStamp {
    pub fn moved_since(&self, baseline: &Self) -> bool {
        self.modified != baseline.modified
            || self.changed != baseline.changed
            || self.replaced(baseline)
    }

    pub fn replaced(&self, baseline: &Self) -> bool {
        match (&self.identity, &baseline.identity) {
            (Some(identity), Some(baseline)) => identity.proof(baseline) == Proof::Different,
            (None, None) => false,
            _ => true,
        }
    }

    fn settles_at(&self, window: Duration) -> Option<SystemTime> {
        let latest = self
            .changed
            .map_or(self.modified, |changed| changed.max(self.modified));
        u64::try_from(latest.0).ok().and_then(|seconds| {
            (SystemTime::UNIX_EPOCH + Duration::new(seconds, latest.1)).checked_add(window)
        })
    }

    pub fn may_hide_changes(&self) -> bool {
        let Some(window) = self.coarse_window else {
            return false;
        };
        self.settles_at(window)
            .is_none_or(|settled| self.read_at < settled)
    }

    pub fn confirm_after(&self) -> Option<Duration> {
        let whole_seconds =
            self.modified.1 == 0 && self.changed.is_none_or(|changed| changed.1 == 0);
        let window = self
            .coarse_window
            .filter(|_| whole_seconds && self.may_hide_changes())?;
        let settles = self.settles_at(window).map_or(window, |settled| {
            settled.duration_since(self.read_at).unwrap_or_default()
        });
        Some(settles.max(self.daemon_cache.unwrap_or_default()))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Responsiveness {
    #[default]
    Answering,
    Stalled,
    NotResponding,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Watching {
    Live,
    Unavailable,
}

/// GVfs network share URI schemes: mounts that can drop independently of local mountinfo.
pub const NETWORK_SHARE_SCHEMES: &[&str] =
    &["smb", "sftp", "ftp", "ftps", "dav", "davs", "afp", "nfs"];

pub fn is_network_share(location: &Location) -> bool {
    location.uri_value().is_some_and(|uri| {
        glib::Uri::parse_scheme(uri).is_some_and(|scheme| {
            NETWORK_SHARE_SCHEMES
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
        })
    })
}

/// SMB and AFP mount one share or volume at a time (`smb://host/share/`); the other network
/// schemes mount the host root.
pub fn remote_mount_root(location: &Location) -> Option<Location> {
    if !is_network_share(location) {
        return None;
    }
    let uri = location.uri_value()?;
    let parsed = glib::Uri::parse(uri, GIO_URI_PARSE_FLAGS | glib::UriFlags::NON_DNS).ok()?;
    let scheme = parsed.scheme();
    let root_path = if scheme.eq_ignore_ascii_case("smb") || scheme.eq_ignore_ascii_case("afp") {
        match parsed.path().split('/').find(|segment| !segment.is_empty()) {
            Some(share) => format!("/{share}/"),
            None => "/".to_owned(),
        }
    } else {
        "/".to_owned()
    };
    let build_flags = if parsed.auth_params().is_some() {
        GIO_URI_BUILD_FLAGS | glib::UriFlags::HAS_AUTH_PARAMS | glib::UriFlags::NON_DNS
    } else {
        GIO_URI_BUILD_FLAGS | glib::UriFlags::NON_DNS
    };
    let rebuilt = glib::Uri::build_with_user(
        build_flags,
        &scheme,
        parsed.user().as_deref(),
        None,
        parsed.auth_params().as_deref(),
        parsed.host().as_deref(),
        parsed.port(),
        &root_path,
        None,
        None,
    );
    Some(Location::uri(to_str_preserving_host(uri, &rebuilt)))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteMountEvent {
    Removed(Location),
    Added(Location),
}

#[derive(Clone, Debug)]
pub enum StampAnswer {
    Stamp(Box<DirectoryStamp>),
    Missing,
    Inaccessible,
    NotMounted,
    Unreachable,
    Unresponsive,
    Unsupported,
}

#[derive(Clone, Debug)]
pub enum DirectoryEvent {
    /// The load waited for a slow mount and only starts reading now.
    WaitEnded { request_id: RequestId },
    Stamp {
        request_id: RequestId,
        stamp: Box<DirectoryStamp>,
    },
    Batch {
        request_id: RequestId,
        entries: Vec<FileEntry>,
    },
    /// Whether the server lets the user change a remote folder; `None` when it does not say.
    Writable {
        request_id: RequestId,
        can_write: Option<bool>,
    },
    ListingDigest {
        request_id: RequestId,
        names_digest: u64,
    },
    Finished {
        request_id: RequestId,
        truncated: bool,
        can_trash: Option<bool>,
        can_delete: Option<bool>,
    },
    /// Consumers must not present these partial values as a completed sort.
    MetadataIncomplete { request_id: RequestId },
    Failed {
        request_id: RequestId,
        message: String,
        refused: bool,
        /// Permissions keep the user out of a native folder that exists.
        denied: bool,
        /// The enclosing remote mount is confirmed absent (`G_IO_ERROR_NOT_MOUNTED`).
        not_mounted: bool,
    },
    MetadataFilled {
        request_id: RequestId,
        updates: Vec<MetadataUpdate>,
    },
    MetadataFinished {
        request_id: RequestId,
        outcome: MetadataOutcome,
    },
}

/// Terminal outcome for a metadata fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetadataOutcome {
    Complete,
    /// The budget expired partway; emitted chunks still apply, the rest keep placeholders.
    Truncated,
    /// The provider cannot stat these entries; rows keep their placeholders.
    Unsupported,
    /// No trustworthy pass; rows keep placeholders and waiting sorts are abandoned.
    Failed,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct MetadataUpdate {
    pub location: Location,
    pub size: MetadataValue<u64>,
    pub modified_unix_seconds: MetadataValue<i64>,
    pub created_unix_seconds: MetadataValue<i64>,
    pub mode: MetadataValue<u32>,
    pub image_dimensions: MetadataValue<(u32, u32)>,
    pub child_count: MetadataValue<u64>,
    pub duration_seconds: MetadataValue<u64>,
    pub listable: MetadataValue<bool>,
}

#[derive(Clone, Debug)]
pub struct WatchRequest {
    pub location: Location,
    pub include_hidden: bool,
    /// The folder's identity from the load that asked for the watch.
    pub began_on: Option<ItemIdentity>,
    /// The mount that load found the folder on.
    pub mount: Option<MountToken>,
}

#[derive(Clone, Debug)]
pub struct MetadataRequest {
    /// Fills for a superseded load are dropped, never applied to a reloaded column.
    pub id: RequestId,
    pub entries: Vec<Location>,
    /// When true, stat the whole list (a sort's full pass); otherwise a viewport window.
    pub full: bool,
    /// Keep false for full sort passes to avoid probing off-screen media.
    pub include_icon_details: bool,
    pub time_budget: Duration,
}

pub trait FileSource {
    fn allows_navigation(&self, _location: &Location) -> bool {
        true
    }

    fn allows_entry(&self, _entry: &FileEntry) -> bool {
        true
    }

    /// Whether the files it lists can be selected, rather than shown for reference beside folders.
    fn selects_files(&self) -> bool {
        true
    }

    fn confined_to(&self) -> Option<&Path> {
        None
    }

    /// Whether a native folder the user can't read may be reopened through `admin://`.
    fn offers_administrator_access(&self) -> bool {
        false
    }

    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError>;

    fn validate_location_async(
        &self,
        location: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
        emit(self.validate_location(&location));
        LoadHandle::new(|| {})
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle;
    fn supports_metadata_fill(&self, _location: &Location) -> bool {
        false
    }

    fn fill_metadata(
        &self,
        request: MetadataRequest,
        emit: Rc<dyn Fn(DirectoryEvent)>,
    ) -> LoadHandle {
        emit(DirectoryEvent::MetadataFinished {
            request_id: request.id,
            outcome: MetadataOutcome::Unsupported,
        });
        LoadHandle::new(|| {})
    }

    fn watch(
        &self,
        _location: Location,
        _include_hidden: bool,
        _notify: Rc<dyn Fn(DirectoryChange)>,
    ) -> Option<LoadHandle> {
        None
    }

    fn start_watch(
        &self,
        request: WatchRequest,
        notify: Rc<dyn Fn(DirectoryChange)>,
        report: Rc<dyn Fn(Watching)>,
    ) -> LoadHandle {
        match self.watch(request.location, request.include_hidden, notify) {
            Some(watch) => {
                report(Watching::Live);
                watch
            }
            None => {
                report(Watching::Unavailable);
                LoadHandle::new(|| {})
            }
        }
    }

    fn probe_stamp(&self, _location: Location, emit: Rc<dyn Fn(StampAnswer)>) -> LoadHandle {
        emit(StampAnswer::Unsupported);
        LoadHandle::new(|| {})
    }

    fn responsiveness(&self, _location: &Location) -> Responsiveness {
        Responsiveness::Answering
    }

    fn follow_responsiveness(&self, _notify: Rc<dyn Fn()>) -> LoadHandle {
        LoadHandle::new(|| {})
    }

    fn follow_remote_mounts(&self, _notify: Rc<dyn Fn(RemoteMountEvent)>) -> LoadHandle {
        LoadHandle::new(|| {})
    }

    /// `locations` must share one mount: the check runs on the first one's lane.
    fn check_stamps(
        &self,
        locations: Vec<Location>,
        emit: Rc<dyn Fn(Location, StampAnswer)>,
    ) -> LoadHandle {
        for location in locations {
            emit(location, StampAnswer::Unsupported);
        }
        LoadHandle::new(|| {})
    }

    fn find_by_identity(
        &self,
        _departed: Location,
        _identity: ItemIdentity,
        emit: Rc<dyn Fn(Option<Location>)>,
    ) -> LoadHandle {
        emit(None);
        LoadHandle::new(|| {})
    }
}
