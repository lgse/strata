// SPDX-License-Identifier: MIT
//! Why `network:///` lists nothing. GVfs reports a missing discovery backend or a stopped
//! discovery service as an empty folder, the same as a network without devices.

use std::{cell::Cell, time::Duration};

use gio::prelude::*;
use strata_core::{i18n::tr, model::Location};

#[cfg(test)]
mod tests;

const NETWORK_SCHEME: &str = "network";
const DNS_SD_SCHEME: &str = "dns-sd";
const WS_DISCOVERY_SCHEME: &str = "wsdd";
const AVAHI_BUS_NAME: &str = "org.freedesktop.Avahi";
const PROBE_TIMEOUT: Duration = Duration::from_secs(1);

/// What GVfs could search when the Network folder was last found empty.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NetworkDiscovery {
    /// Discovery works as far as Strata can tell, so nothing is advertised.
    #[default]
    Searched,
    /// Neither backend for self-advertising devices is installed. `gvfs-smb` alone finds only
    /// SMB1 workgroups.
    BackendMissing,
    /// The DNS-SD backend is installed, but the Avahi service it asks is not running.
    ServiceStopped,
}

thread_local! {
    static LAST: Cell<NetworkDiscovery> = const { Cell::new(NetworkDiscovery::Searched) };
}

impl NetworkDiscovery {
    /// `avahi_running` is `None` when the system bus did not say.
    fn classify<S: AsRef<str>>(schemes: &[S], avahi_running: Option<bool>) -> Self {
        let supports = |scheme| schemes.iter().any(|known| known.as_ref() == scheme);
        match (supports(DNS_SD_SCHEME), supports(WS_DISCOVERY_SCHEME)) {
            (false, false) => Self::BackendMissing,
            (true, _) if avahi_running == Some(false) => Self::ServiceStopped,
            _ => Self::Searched,
        }
    }

    /// What the last read of the Network folder on this thread found.
    pub fn last() -> Self {
        LAST.get()
    }

    pub(crate) fn remember(self) {
        LAST.set(self);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_last_for_test(self) {
        self.remember();
    }

    pub fn title(self) -> String {
        match self {
            Self::Searched | Self::BackendMissing => tr("No devices found"),
            Self::ServiceStopped => tr("Network discovery is off"),
        }
    }

    /// Why nothing was found and what to do about it. `package` holds the missing backend. GVfs
    /// looks for backends when it starts, hence the new login.
    pub fn explanation(self, package: &str) -> String {
        match self {
            Self::Searched => {
                tr("Some servers don’t advertise themselves, and a firewall can hide others.")
            }
            Self::BackendMissing => rust_i18n::t!(
                "Finding devices that advertise themselves needs a GVfs backend that isn’t installed. Install %{package}, then log out and back in.",
                package = package
            )
            .into_owned(),
            Self::ServiceStopped => rust_i18n::t!(
                "The Avahi service isn’t running. Start %{service}, then try again.",
                service = "avahi-daemon"
            )
            .into_owned(),
        }
    }
}

pub fn is_network_root(location: &Location) -> bool {
    location
        .uri_value()
        .is_some_and(|uri| uri.trim_end_matches('/') == "network:")
}

pub(super) fn is_network_scheme(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case(NETWORK_SCHEME)
}

/// GVfs cannot open `network:///` at all: its backend or its daemon is missing.
pub(super) fn unavailable_message() -> String {
    rust_i18n::t!(
        "Network discovery isn’t available because GVfs’s network backend isn’t installed or running. It is commonly packaged as %{package} or %{alternative}.",
        package = "gvfs",
        alternative = "gvfs-backends"
    )
    .into_owned()
}

pub fn network_failure_message(error: &glib::Error) -> String {
    if error.matches(gio::IOErrorEnum::NotSupported) {
        unavailable_message()
    } else {
        network_blocked_message()
    }
}

pub fn network_blocked_message() -> String {
    tr(
        "Network discovery failed or was blocked. Check your network connection and firewall, then try again.",
    )
}

pub(crate) async fn examine() -> NetworkDiscovery {
    let schemes = gio::Vfs::default().supported_uri_schemes();
    let mut found = NetworkDiscovery::classify(&schemes, None);
    if found == NetworkDiscovery::Searched {
        found = NetworkDiscovery::classify(&schemes, avahi_running().await);
    }
    tracing::debug!(state = ?found, "network folder is empty");
    found
}

/// Asks the bus rather than Avahi, so a service the user stopped is not started.
async fn avahi_running() -> Option<bool> {
    let ask = async {
        let bus = gio::bus_get_future(gio::BusType::System).await.ok()?;
        let reply = bus
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameHasOwner",
                Some(&(AVAHI_BUS_NAME,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                PROBE_TIMEOUT.as_millis() as i32,
            )
            .await
            .ok()?;
        reply.get::<(bool,)>().map(|(owned,)| owned)
    };
    glib::future_with_timeout(PROBE_TIMEOUT, ask)
        .await
        .ok()
        .flatten()
}
