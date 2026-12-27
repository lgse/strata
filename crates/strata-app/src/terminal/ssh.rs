// SPDX-License-Identifier: MIT

use std::{
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStringExt,
};

use strata_core::model::{GIO_URI_PARSE_FLAGS, Location};

pub(super) const SSH: &str = "ssh";

/// Where an `sftp://` location opens a shell: the destination and remote
/// directory only. A password in the URI is never kept, so it cannot reach the
/// command line; authentication is left to keys, the agent, `~/.ssh/config`
/// or a prompt inside the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RemoteShell {
    destination: String,
    port: Option<u16>,
    directory: Vec<u8>,
}

impl RemoteShell {
    pub(super) fn of(location: &Location) -> Option<Self> {
        let uri = gio::glib::Uri::parse(location.uri_value()?, GIO_URI_PARSE_FLAGS).ok()?;
        if !uri.scheme().eq_ignore_ascii_case("sftp") {
            return None;
        }
        let host = uri.host().filter(|host| is_plain_word(host))?;
        let destination = match uri.user() {
            Some(user) if is_plain_word(&user) && !user.contains(':') => format!("{user}@{host}"),
            Some(_) => return None,
            None => host.to_string(),
        };
        let port = match uri.port() {
            -1 => None,
            port => Some(u16::try_from(port).ok().filter(|port| *port > 0)?),
        };
        let directory = gio::glib::Uri::unescape_bytes(uri.path().as_str(), None).ok()?;
        let directory = directory.as_ref();
        if directory.iter().any(u8::is_ascii_control) {
            return None;
        }
        Some(Self {
            destination,
            port,
            directory: directory.to_vec(),
        })
    }

    /// `ssh -t [-p PORT] -- DESTINATION COMMAND`. The remote command is read by
    /// the user's login shell, so it avoids POSIX-only expansions that fish and
    /// csh reject; sshd always sets `$SHELL`.
    pub(super) fn argv(&self, ssh: &OsStr) -> Vec<OsString> {
        let mut argv = vec![ssh.to_owned(), "-t".into()];
        if let Some(port) = self.port {
            argv.extend(["-p".into(), port.to_string().into()]);
        }
        argv.extend(["--".into(), self.destination.clone().into()]);
        let mut command = Vec::new();
        if !self.directory.is_empty() {
            command.extend_from_slice(b"cd ");
            command.extend(single_quoted(&self.directory));
            command.extend_from_slice(b" && ");
        }
        command.extend_from_slice(br#"exec "$SHELL" -l"#);
        argv.push(OsString::from_vec(command));
        argv
    }
}

/// A user or host that `ssh` cannot read as an option or as a second
/// destination part.
fn is_plain_word(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && !text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '@' | '/'))
}

/// Backslashes leave the quotes too: fish reads `\'` and `\\` as escapes inside them, so a
/// folder name could otherwise end the quoting and run as commands.
fn single_quoted(bytes: &[u8]) -> Vec<u8> {
    let mut quoted = vec![b'\''];
    for &byte in bytes {
        if matches!(byte, b'\'' | b'\\') {
            quoted.extend([b'\'', b'\\', byte, b'\'']);
        } else {
            quoted.push(byte);
        }
    }
    quoted.push(b'\'');
    quoted
}
