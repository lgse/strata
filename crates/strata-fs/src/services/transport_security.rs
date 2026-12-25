// SPDX-License-Identifier: MIT

//! Which remote schemes send credentials and content unencrypted, and which of those endpoints
//! the user agreed to reach anyway. Agreements last only for this run of Strata, so no remote
//! address is written to disk on their behalf.

#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex, PoisonError},
};

use strata_core::model::Location;

static ACKNOWLEDGED: LazyLock<Mutex<HashSet<PlaintextEndpoint>>> = LazyLock::new(Mutex::default);

/// An unencrypted endpoint: its scheme, host and non-default port, without credentials or path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PlaintextEndpoint(String);

impl PlaintextEndpoint {
    /// The endpoint `location` reaches when its scheme has no transport encryption.
    /// `ftps://` and `davs://` never qualify, so agreeing to plaintext never touches TLS.
    pub fn of(location: &Location) -> Option<Self> {
        let (scheme, rest) = location.uri_value()?.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "ftp" => "21",
            "dav" => "80",
            _ => return None,
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host_port = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        let (host, port) = match host_port.rsplit_once(':') {
            Some((host, port)) if !port.contains(']') => (host, Some(port)),
            _ => (host_port, None),
        };
        if host.is_empty() {
            return None;
        }
        let host = host.to_ascii_lowercase();
        Some(Self(match port.filter(|port| *port != default_port) {
            Some(port) => format!("{scheme}://{host}:{port}"),
            None => format!("{scheme}://{host}"),
        }))
    }

    /// Safe to show: it never carries a username, password, path or query.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_acknowledged(&self) -> bool {
        ACKNOWLEDGED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(self)
    }

    pub fn acknowledge(&self) {
        ACKNOWLEDGED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(self.clone());
    }
}

/// Whether connecting to `location` needs the user to accept an unencrypted connection first.
pub fn plaintext_endpoint_to_confirm(location: &Location) -> Option<PlaintextEndpoint> {
    PlaintextEndpoint::of(location).filter(|endpoint| !endpoint.is_acknowledged())
}
