// SPDX-License-Identifier: MIT

use std::rc::Rc;

use PackageManager::{Apt, Dnf, Pacman, Zypper};
use strata_core::model::Location;

use super::*;
use crate::{
    clipboard::fallback_text,
    mount_prompts::tests::click_key,
    surface::tests::{shape_for, switch_mode},
    test_support::{
        PATIENCE, hosted_with_source,
        remote::RemoteFileSource,
        view::{idle, seen},
    },
};

const NETWORK: &str = "network:///";

#[test]
fn the_command_fits_the_cause_and_the_system() {
    use NetworkDiscovery::{BackendMissing, Searched, ServiceStopped};
    let on = |manager, systemd| System { manager, systemd };
    for (found, system, expected) in [
        (Searched, on(Some(Pacman), true), None),
        (
            BackendMissing,
            on(Some(Pacman), false),
            Some("sudo pacman -S --needed gvfs-dnssd"),
        ),
        (
            BackendMissing,
            on(Some(Apt), true),
            Some("sudo apt install gvfs-backends"),
        ),
        (
            BackendMissing,
            on(Some(Zypper), true),
            Some("sudo zypper install gvfs-backends"),
        ),
        (BackendMissing, on(Some(Dnf), true), None),
        (BackendMissing, on(None, true), None),
        (ServiceStopped, on(None, true), Some(START_AVAHI)),
        (ServiceStopped, on(Some(Pacman), false), None),
    ] {
        assert_eq!(
            system.command(found).as_deref(),
            expected,
            "{found:?} on {system:?}"
        );
    }
}

#[test]
fn the_card_copies_its_command_in_every_view() {
    let source = RemoteFileSource::new();
    source.mark_mounted(NETWORK);
    hosted_with_source(
        "network_page::discovery::tests",
        "the_card_copies_its_command_in_every_view",
        move || Rc::new(source),
        |mut host| {
            for (found, mode, command) in [
                (
                    NetworkDiscovery::BackendMissing,
                    "columns",
                    "sudo pacman -S --needed gvfs-dnssd",
                ),
                (NetworkDiscovery::ServiceStopped, "list", START_AVAHI),
                (
                    NetworkDiscovery::BackendMissing,
                    "icons",
                    "sudo pacman -S --needed gvfs-dnssd",
                ),
            ] {
                found.set_last_for_test();
                host.runtime().update(|app, _| {
                    app.discovery = Discovery::on_system(System {
                        manager: Some(Pacman),
                        systemd: true,
                    });
                });
                switch_mode(&mut host, mode);
                host.app().open(Location::uri(NETWORK));
                let shown = host.run_until(PATIENCE, |h| {
                    let texts = seen(h, shape_for(mode)).texts;
                    texts.iter().any(|text| text == command)
                });
                assert!(shown, "{mode}");
                click_key(&mut host, COPY);
                idle(&mut host);
                assert_eq!(fallback_text(host.app()), Some(command), "{mode}");
                assert!(host.tree().to_string().contains("Command copied"), "{mode}");
            }
        },
    );
}
