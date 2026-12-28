// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use gio::prelude::VfsExt;
use strata_core::{
    i18n::tr,
    model::{Location, authority_host_span},
};

use super::{
    file_source::{
        backend_unavailable_message, describes_busy_device, describes_refused_credentials,
        gio_backend_error_message, gio_error_message, sanitize_failure_message, system_error_text,
    },
    network_discovery::{is_network_root, network_failure_message},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MountStrategy {
    /// The location itself is accessible but sits on an unmounted volume.
    EnclosingVolume,
    /// The location is itself the mountable target (an SMB share, a
    /// "Connect to Server" bookmark, ...).
    Mountable,
}

impl MountStrategy {
    fn name(self) -> &'static str {
        match self {
            Self::EnclosingVolume => "enclosing-volume",
            Self::Mountable => "mountable",
        }
    }
}

pub fn log_mount_started(location: &Location, strategy: MountStrategy) {
    tracing::info!(
        backend = %location.backend_name(),
        strategy = strategy.name(),
        "mount requested"
    );
    tracing::debug!(location = %location.diagnostic_path(), "mount location");
}

pub fn log_mount_finished(location: &Location, result: &Result<(), glib::Error>) {
    match result {
        Ok(()) => tracing::info!(backend = %location.backend_name(), "mount finished"),
        Err(error) if mount_error_is_cancelled(error) => {
            tracing::info!(backend = %location.backend_name(), "mount cancelled");
        }
        Err(error) => tracing::info!(
            backend = %location.backend_name(),
            error_domain = ?error.domain(),
            error_code = error.code(),
            "mount failed"
        ),
    }
}

pub fn trust_question_result(
    result: Result<(), glib::Error>,
    user_declined: bool,
) -> Result<(), glib::Error> {
    if user_declined {
        Err(glib::Error::new(
            gio::IOErrorEnum::Cancelled,
            "Trust question dismissed",
        ))
    } else {
        result
    }
}

pub fn mount_result_is_ok(result: &Result<(), glib::Error>) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => error.matches(gio::IOErrorEnum::AlreadyMounted),
    }
}

pub fn mount_error_is_cancelled(error: &glib::Error) -> bool {
    error.matches(gio::IOErrorEnum::Cancelled) || error.matches(gio::IOErrorEnum::FailedHandled)
}

pub fn mount_error_is_authentication_failure(location: &Location, error: &glib::Error) -> bool {
    if location.uri_value().is_none() || location.is_administrator() {
        return false;
    }
    if mount_error_is_host_key_rejection(error) || TlsFailure::of(location, error).is_some() {
        return false;
    }
    error.matches(gio::IOErrorEnum::PermissionDenied)
        || describes_refused_credentials(error.message())
}

fn mount_error_is_host_key_rejection(error: &glib::Error) -> bool {
    let message = error.message().to_ascii_lowercase();
    [
        "host key",
        "host identification",
        "fingerprint",
        "known_hosts",
    ]
    .iter()
    .any(|reason| message.contains(reason))
}

/// GVfs reports a dismissed or refused polkit prompt for `admin://` as `PERMISSION_DENIED`.
fn mount_error_is_unauthorized(location: &Location, error: &glib::Error) -> bool {
    location.is_administrator() && error.matches(gio::IOErrorEnum::PermissionDenied)
}

fn mount_was_declined(location: &Location, error: &glib::Error) -> bool {
    mount_error_is_cancelled(error) || mount_error_is_unauthorized(location, error)
}

/// Decides what, if anything, to tell the user about a failed mount attempt.
/// A user-initiated cancel or dismissed polkit prompt quietly returns to the
/// prior state instead of surfacing an alarming error.
pub fn mount_failure_message(location: &Location, error: &glib::Error) -> Option<String> {
    if mount_was_declined(location, error) {
        return None;
    }
    if is_network_root(location) {
        return Some(network_failure_message(error));
    }
    if error.matches(gio::IOErrorEnum::NotSupported)
        && let Some(uri) = location.uri_value()
    {
        return Some(unsupported_message(location, uri, scheme_is_supported(uri)));
    }
    if mount_error_is_host_key_rejection(error) {
        return Some(tr(
            "The remote computer’s host key could not be verified. Confirm its fingerprint with the server administrator before trying again.",
        ));
    }
    if let Some(failure) = TlsFailure::of(location, error) {
        return Some(tr(failure.guidance()));
    }
    if let Some(message) = transport_failure_message(error) {
        return Some(message);
    }
    Some(if location.native_path().is_some() {
        sanitize_failure_message(&gio_error_message(error))
    } else {
        gio_backend_error_message(error)
    })
}

fn scheme_is_supported(uri: &str) -> bool {
    let scheme = uri.split("://").next().unwrap_or(uri);
    gio::Vfs::default()
        .supported_uri_schemes()
        .iter()
        .any(|supported| supported.eq_ignore_ascii_case(scheme))
}

/// `NOT_SUPPORTED` usually means the scheme has no backend. GVfs's FTP backend also reports a
/// server that refuses `AUTH TLS` that way.
fn unsupported_message(location: &Location, uri: &str, has_backend: bool) -> String {
    if has_backend && location.backend_name() == "ftps" {
        tr(TlsFailure::Handshake.guidance())
    } else {
        backend_unavailable_message(uri)
    }
}

/// GVfs's own wording can name the server and account, so none of it is shown.
pub fn share_disconnect_failure_message(error: &glib::Error) -> String {
    if error.matches(gio::IOErrorEnum::Failed) && describes_busy_device(error.message()) {
        return tr("The item is in use");
    }
    transport_failure_message(error).unwrap_or_else(|| gio_backend_error_message(error))
}

/// A TLS failure on `ftps://` or `davs://`. The backends never skip validation on their own,
/// so each one is reported rather than retried without it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TlsFailure {
    UntrustedCertificate,
    ClientCertificate,
    Handshake,
}

impl TlsFailure {
    fn of(location: &Location, error: &glib::Error) -> Option<Self> {
        Self::from_code(error).or_else(|| Self::from_backend_text(location, error))
    }

    fn from_code(error: &glib::Error) -> Option<Self> {
        use gio::TlsError;
        Some(match error.kind::<TlsError>()? {
            TlsError::BadCertificate => Self::UntrustedCertificate,
            TlsError::CertificateRequired => Self::ClientCertificate,
            _ => Self::Handshake,
        })
    }

    /// GVfs's WebDAV backend reports libsoup's TLS failures as `G_IO_ERROR_FAILED` text. Other
    /// failures quote the address, so a host named `tls.example.org` must not count as one.
    fn from_backend_text(location: &Location, error: &glib::Error) -> Option<Self> {
        if !matches!(location.backend_name().as_str(), "ftps" | "davs")
            || TransportFailure::from_code(error).is_some()
        {
            return None;
        }
        let uri = location.uri_value()?;
        let host = uri[authority_host_span(uri)?].to_ascii_lowercase();
        let message = error.message().to_ascii_lowercase().replace(&host, "");
        if message.contains("certificate") {
            Some(Self::UntrustedCertificate)
        } else if message
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == "tls")
        {
            Some(Self::Handshake)
        } else {
            None
        }
    }

    fn guidance(self) -> &'static str {
        match self {
            Self::UntrustedCertificate => {
                "The server’s certificate couldn’t be verified. Ask the server administrator for a valid certificate before trying again."
            }
            Self::ClientCertificate => {
                "The server requires a client certificate, which Strata can’t provide."
            }
            Self::Handshake => {
                "A secure connection couldn’t be established. Check that the server supports FTPS or HTTPS for WebDAV."
            }
        }
    }
}

fn transport_failure_message(error: &glib::Error) -> Option<String> {
    let failure =
        TransportFailure::from_code(error).or_else(|| TransportFailure::from_gvfs_text(error))?;
    Some(tr(failure.guidance()))
}

#[derive(Clone, Copy)]
enum TransportFailure {
    HostNotFound,
    Refused,
    TimedOut,
    Unreachable,
    Lost,
}

/// GVfs' SFTP backend reports an SSH session that ends during login as
/// `G_IO_ERROR_FAILED` with its own translation of this message.
const GVFS_LOST_CONNECTION: &str = "Connection failed";

/// GVfs' SMB backends fail a mount with `G_IO_ERROR_FAILED` and a trailing
/// `g_strerror` of the libsmbclient errno.
const GVFS_ERRNO_FAILURES: [(i32, &str, TransportFailure); 4] = [
    (
        libc::ECONNREFUSED,
        "Connection refused",
        TransportFailure::Refused,
    ),
    (
        libc::ETIMEDOUT,
        "Connection timed out",
        TransportFailure::TimedOut,
    ),
    (
        libc::EHOSTUNREACH,
        "No route to host",
        TransportFailure::Unreachable,
    ),
    (
        libc::ENETUNREACH,
        "Network is unreachable",
        TransportFailure::Unreachable,
    ),
];

impl TransportFailure {
    fn from_code(error: &glib::Error) -> Option<Self> {
        use gio::IOErrorEnum;
        if error.is::<gio::ResolverError>() {
            return Some(Self::HostNotFound);
        }
        Some(match error.kind::<IOErrorEnum>()? {
            IOErrorEnum::HostNotFound => Self::HostNotFound,
            IOErrorEnum::ConnectionRefused => Self::Refused,
            IOErrorEnum::TimedOut => Self::TimedOut,
            IOErrorEnum::HostUnreachable | IOErrorEnum::NetworkUnreachable => Self::Unreachable,
            _ => return None,
        })
    }

    fn from_gvfs_text(error: &glib::Error) -> Option<Self> {
        if !error.matches(gio::IOErrorEnum::Failed) {
            return None;
        }
        let message = error.message();
        let lost = message == GVFS_LOST_CONNECTION
            || message == glib::dgettext(Some("gvfs"), GVFS_LOST_CONNECTION);
        if lost {
            return Some(Self::Lost);
        }
        Self::from_gvfs_errno_text(message)
    }

    fn from_gvfs_errno_text(message: &str) -> Option<Self> {
        let (_, reason) = message.rsplit_once([':', '：'])?;
        let reason = reason.trim();
        GVFS_ERRNO_FAILURES
            .iter()
            .find(|(errno, english, _)| {
                reason == *english
                    || reason == system_error_text(&std::io::Error::from_raw_os_error(*errno))
            })
            .map(|&(_, _, failure)| failure)
    }

    fn guidance(self) -> &'static str {
        match self {
            Self::HostNotFound => {
                "That host couldn’t be found. Check the address and DNS settings."
            }
            Self::Refused => "The host refused the connection. Check the service and port.",
            Self::TimedOut => "The connection timed out. Check the host and firewall.",
            Self::Unreachable => "That host is unreachable. Check your network connection.",
            Self::Lost => {
                "The connection to the host failed. Check that the server is running, then try again."
            }
        }
    }
}
