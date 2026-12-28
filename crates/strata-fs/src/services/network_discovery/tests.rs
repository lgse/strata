// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{backend_unavailable_message, mount_failure_message};

#[test]
fn an_empty_network_is_told_apart_from_missing_or_stopped_discovery() {
    use NetworkDiscovery::{BackendMissing, Searched, ServiceStopped};
    for (schemes, avahi, expected) in [
        (&["network", "sftp"][..], Some(true), BackendMissing),
        (&["network", "smb"], None, BackendMissing),
        (&["network", "dns-sd"], Some(true), Searched),
        (&["network", "dns-sd", "wsdd"], Some(false), ServiceStopped),
        // A sandbox that hides the system bus says nothing about Avahi.
        (&["network", "dns-sd"], None, Searched),
        (&["network", "wsdd"], Some(false), Searched),
    ] {
        assert_eq!(
            NetworkDiscovery::classify(schemes, avahi),
            expected,
            "{schemes:?} {avahi:?}"
        );
    }
}

#[test]
fn network_failures_say_what_is_missing_or_blocked() {
    let network = Location::uri("network:///");
    let unsupported = glib::Error::new(gio::IOErrorEnum::NotSupported, "Operation not supported");
    let missing = backend_unavailable_message("network:///");
    assert!(missing.contains("gvfs-backends"), "{missing}");
    assert_eq!(network_failure_message(&unsupported), missing);
    assert_eq!(
        mount_failure_message(&network, &unsupported),
        Some(missing.clone())
    );

    let timed_out = glib::Error::new(gio::IOErrorEnum::TimedOut, "raw backend text");
    let blocked = network_failure_message(&timed_out);
    assert!(blocked.contains("firewall") && blocked != missing);
    assert_eq!(mount_failure_message(&network, &timed_out), Some(blocked));
    let cancelled = glib::Error::new(gio::IOErrorEnum::Cancelled, "cancelled");
    assert_eq!(mount_failure_message(&network, &cancelled), None);

    assert!(is_network_root(&network) && !is_network_root(&Location::uri("network:///nas")));
}
