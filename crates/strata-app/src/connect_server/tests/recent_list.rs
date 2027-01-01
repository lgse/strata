// SPDX-License-Identifier: MIT

use super::*;
use crate::connect_server::recent_list as list;

const MODULE: &str = "connect_server::tests::recent_list";

fn saved() -> String {
    let path = strata_core::storage::state_directory().join("recent-servers.toml");
    std::fs::read_to_string(path).unwrap_or_default()
}

fn listed(host: &Offscreen) -> Vec<String> {
    let form = host.app().connect_server.form.as_ref().expect("form");
    form.recent.iter().map(Location::display_path).collect()
}

fn open_with_recent(host: &mut Offscreen, expected: &[&str]) -> u64 {
    open_menu(host);
    assert!(
        host.run_until(PATIENCE, |h| listed(h) == expected),
        "{:?}",
        listed(host)
    );
    form_gen(host)
}

fn mount_known_hosts(host: &mut Offscreen, source: RemoteFileSource) {
    let runner: MountRunner = Rc::new(move |location, _, _| {
        let source = source.clone();
        Box::pin(async move {
            let uri = location.uri_value().unwrap_or_default();
            if uri.ends_with("/no-such-folder") {
                source.set_validation_error(&location, LocationValidationError::Missing);
                return Ok(None);
            }
            if uri.contains("missing") {
                return Err(glib::Error::new(
                    gio::IOErrorEnum::HostNotFound,
                    "Name or service not known",
                ));
            }
            source.mark_mounted(uri);
            Ok(None)
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));
}

fn arrived(host: &mut Offscreen, uri: &str) -> bool {
    let target = Location::uri(uri);
    host.run_until(PATIENCE, |h| {
        !h.app().connect_server.open
            && h.app().browser().active_location().as_ref() == Some(&target)
    })
}

#[test]
fn servers_that_connected_are_offered_again_and_reconnect() {
    let source = RemoteFileSource::new();
    let mounts = source.clone();
    hosted_with_source(
        MODULE,
        "servers_that_connected_are_offered_again_and_reconnect",
        move || Rc::new(source),
        move |host| run_reconnect(host, mounts),
    );
}

fn run_reconnect(mut host: Offscreen, source: RemoteFileSource) {
    let folder = fixture();
    open_fixture(&mut host, folder.path());
    mount_known_hosts(&mut host, source);

    open_with_recent(&mut host, &[]);
    assert!(!has_a11y(&host.tree(), "group", "Recent servers"));
    submit_address(&mut host, "sftp://missing.example/home");
    assert!(host.run_until(PATIENCE, |h| form_error(h).is_some()));
    submit_address(&mut host, "sftp://other.example/no-such-folder");
    assert!(host.run_until(PATIENCE, |h| !form_connecting(h)
        && form_error(h).is_some_and(|m| m.contains("does not exist"))));
    submit_address(&mut host, "sftp://ann:topsecret@dev.example/srv");
    assert!(arrived(&mut host, "sftp://ann@dev.example/srv"));

    // A server opened without the dialog joins the list.
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        app.browser
            .navigate_location(Location::uri("smb://nas.example/media/films"), true);
        shell::settle(app, tx);
    });
    assert!(arrived(&mut host, "smb://nas.example/media/films"));
    assert!(host.run_until(PATIENCE, |_| saved().contains("nas.example")));
    let written = saved();
    for left_out in ["topsecret", "missing", "other.example"] {
        assert!(!written.contains(left_out), "{written}");
    }

    let servers = [
        "smb://nas.example/media/films",
        "sftp://ann@dev.example/srv",
    ];
    let generation = open_with_recent(&mut host, &servers);
    assert!(has_a11y(&host.tree(), "group", "Recent servers"));
    let dev = Location::uri(servers[1]);
    click(&mut host, &list::server_key(generation, &dev));
    assert!(arrived(&mut host, servers[1]));
    open_with_recent(&mut host, &[servers[1], servers[0]]);
}

#[test]
fn listed_servers_can_be_removed_and_cleared_from_the_keyboard() {
    hosted(
        MODULE,
        "listed_servers_can_be_removed_and_cleared_from_the_keyboard",
        run_remove,
    );
}

fn focus(host: &mut Offscreen, key: String) {
    host.runtime()
        .update(move |_: &mut App, tx: &mut Tx| tx.focus(key, true));
    idle(host);
}

fn run_remove(mut host: Offscreen) {
    let servers = [
        "sftp://a.example/",
        "sftp://b.example/",
        "sftp://c.example/",
    ];
    let [a, b, c] = servers.map(Location::uri);
    for server in [&c, &b, &a] {
        recent::record(server, recent::Opened::FromDialog);
    }
    let folder = fixture();
    open_fixture(&mut host, folder.path());
    let generation = open_with_recent(&mut host, &servers);
    let remove_key = |server| list::remove_key(generation, server);

    focus(&mut host, list::server_key(generation, &a));
    press(&mut host, Key::Down, Mods::default());
    assert_eq!(focused_key(&host), Some(list::server_key(generation, &b)));

    // Focus stays in the list, on the row that took the removed one's place.
    for (removed, next) in [(&b, &c), (&c, &a)] {
        focus(&mut host, remove_key(removed));
        press(&mut host, Key::Enter, Mods::default());
        assert_eq!(focused_key(&host), Some(remove_key(next)));
    }
    assert!(host.app().connect_server.open);
    assert!(host.run_until(PATIENCE, |_| {
        let written = saved();
        written.contains("a.example")
            && !written.contains("b.example")
            && !written.contains("c.example")
    }));

    focus(&mut host, list::clear_key(generation));
    press(&mut host, Key::Enter, Mods::default());
    assert_eq!(focused_key(&host), Some(view::address_key(generation)));
    assert!(!has_a11y(&host.tree(), "group", "Recent servers"));
    assert!(host.run_until(PATIENCE, |_| !saved().contains("example")));
}
