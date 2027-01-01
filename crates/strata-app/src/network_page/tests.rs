// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use rune::{Key, KeyEvent, Mods};

use super::*;
use crate::{
    connect_server::recent::Opened,
    host::offscreen::Offscreen,
    mount_prompts::tests::click_key,
    open_failed::{MountRunner, set_mount_runner},
    surface::tests::{shape_for, switch_mode},
    test_support::{
        PATIENCE, hosted_with_source,
        remote::{RemoteFileSource, remote_directory_entry},
        send_key,
        view::{idle, seen},
    },
};

const MODULE: &str = "network_page::tests";
const NETWORK: &str = "network:///";
const MEDIA: &str = "sftp://ann@nas.example/srv/media";
const MEDIA_MOUNT: &str = "sftp://ann@nas.example/";
const PROJECTS: &str = "smb://office.example/projects";
const MIRROR: &str = "ftp://mirror.example/";

fn has(host: &Offscreen, key: &str) -> bool {
    let elements = host.elements();
    elements
        .iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(key))
}

fn focused(host: &Offscreen) -> Option<String> {
    let elements = host.elements();
    elements.iter().find(|e| e.focused)?.key.clone()
}

fn open_network(host: &mut Offscreen) {
    host.app().open(Location::uri(NETWORK));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == Some(Location::uri(NETWORK))
            && h.app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|column| !column.loading)
    }));
    idle(host);
}

fn arrived(host: &mut Offscreen, uri: &str) -> bool {
    let target = Location::uri(uri);
    host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&target)
    })
}

fn press_enter_on(host: &mut Offscreen, key: String) {
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    idle(host);
    send_key(
        host,
        KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        },
    );
    idle(host);
}

fn mount_everything(host: &mut Offscreen, source: RemoteFileSource) {
    let runner: MountRunner = Rc::new(move |location, _, _| {
        source.mark_mounted(location.uri_value().unwrap_or_default());
        Box::pin(async { Ok(None) })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));
}

#[test]
fn network_lists_connected_and_recent_servers_above_the_devices() {
    let source = RemoteFileSource::new();
    source.mark_mounted(NETWORK);
    source.mark_mounted(MEDIA);
    source.set_listing(
        NETWORK,
        vec![remote_directory_entry("smb://printer.test/", "printer")],
    );
    let mounts = source.clone();
    hosted_with_source(
        MODULE,
        "network_lists_connected_and_recent_servers_above_the_devices",
        move || Rc::new(source),
        move |host| run_lists(host, mounts),
    );
}

fn run_lists(mut host: Offscreen, source: RemoteFileSource) {
    mount_everything(&mut host, source);
    let [media, projects, mirror] = [MEDIA, PROJECTS, MIRROR].map(Location::uri);
    let share_key = format!("{PANEL}-share-{MEDIA_MOUNT}");
    open_network(&mut host);
    assert!(!has(&host, PANEL));

    // The page follows the list and the mounts while it is open.
    for server in [&mirror, &projects, &media] {
        recent::record(server, Opened::FromDialog);
    }
    assert!(host.run_until(PATIENCE, |h| has(h, &recent_key(&media))));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seeded = Rc::clone(&events);
    host.runtime().update(move |app: &mut App, _| {
        sidebar::seed_shares_for_test(app, &[MEDIA_MOUNT], &seeded);
    });
    idle(&mut host);

    for mode in ["columns", "list", "icons"] {
        switch_mode(&mut host, mode);
        idle(&mut host);
        assert!(has(&host, &share_key), "{mode}");
        assert!(!has(&host, &recent_key(&media)), "{mode}");
        assert!(has(&host, &recent_key(&projects)), "{mode}");
        assert_eq!(seen(&host, shape_for(mode)).names(), ["printer"]);
        let tree = host.tree().to_string();
        for name in ["media on nas.example", "projects on office.example", MEDIA] {
            assert!(tree.contains(name), "{mode}: {name}");
        }
    }

    click_key(&mut host, &format!("{share_key}-disconnect"));
    assert_eq!(*events.borrow(), [(MEDIA_MOUNT.to_owned(), "disconnect")]);
    click_key(&mut host, &share_key);
    assert!(arrived(&mut host, MEDIA));

    open_network(&mut host);
    click_key(&mut host, &recent_key(&projects));
    assert!(arrived(&mut host, PROJECTS));
}

#[test]
fn recent_servers_are_removed_and_cleared_on_the_network_page() {
    let source = RemoteFileSource::new();
    source.mark_mounted(NETWORK);
    hosted_with_source(
        MODULE,
        "recent_servers_are_removed_and_cleared_on_the_network_page",
        move || Rc::new(source),
        run_removes,
    );
}

fn run_removes(mut host: Offscreen) {
    let [media, projects, mirror] = [MEDIA, PROJECTS, MIRROR].map(Location::uri);
    for server in [&mirror, &projects, &media] {
        recent::record(server, Opened::FromDialog);
    }
    switch_mode(&mut host, "list");
    open_network(&mut host);
    assert!(host.run_until(PATIENCE, |h| has(h, &recent_key(&media))));
    // No device was found, which leaves the servers in place.
    assert!(has(&host, "surface-retry-0"));

    press_enter_on(&mut host, remove_key(&projects));
    assert_eq!(focused(&host), Some(remove_key(&mirror)));
    assert!(!has(&host, &recent_key(&projects)));

    press_enter_on(&mut host, CLEAR.to_owned());
    assert!(!has(&host, PANEL));
    assert_eq!(focused(&host).as_deref(), Some(crate::list::VIEW));
    assert!(arrived(&mut host, NETWORK));
}
