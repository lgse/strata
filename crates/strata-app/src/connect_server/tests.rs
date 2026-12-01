// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::Instant,
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;
use strata_fs::{
    adapters::bookmarks::{parse_pinned_places, pinned_places_path, serialize_pinned_places},
    services::LocationValidationError,
};

use super::{ConnectServer, MIN_CONNECTING, normalized_location, pin_label, view};
use crate::{
    App,
    commands::Holds,
    host::offscreen::Offscreen,
    open_failed::{MountRunner, set_mount_runner},
    shell,
    slots::Part,
    test_support::{
        PATIENCE, fixture, hosted, hosted_with_source,
        remote::{RemoteFileSource, next_reply, remote_file_entry},
        send_key,
        view::idle,
    },
};

const MODULE: &str = "connect_server::tests";

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

fn center_of(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let mounted = |host: &Offscreen| {
        host.elements()
            .iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))
    };
    assert!(host.run_until(PATIENCE, mounted), "{key} is mounted");
    let elements = host.runtime().elements();
    let el = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .expect("mounted element");
    let [x, y, w, h] = el.visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    click_at(host, x, y);
}

fn click_at(host: &mut Offscreen, x: f32, y: f32) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn right_click(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.turn();
    host.runtime().secondary_up(x, y);
    idle(host);
}

fn node_bounds_center(node: &serde_json::Value) -> Option<(f32, f32)> {
    let [x, y, w, h] = node["bounds"].as_array()?.as_slice() else {
        return None;
    };
    Some((
        (x.as_f64()? + w.as_f64()? / 2.0) as f32,
        (y.as_f64()? + h.as_f64()? / 2.0) as f32,
    ))
}

fn a11y_center(node: &serde_json::Value, role: &str, name: &str) -> Option<(f32, f32)> {
    if node["role"].as_str() == Some(role) && node["name"].as_str() == Some(name) {
        return node_bounds_center(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| a11y_center(child, role, name))
}

fn node_matches(node: &serde_json::Value, role: &str, name: &str, state: Option<&str>) -> bool {
    node["role"].as_str() == Some(role)
        && node["name"].as_str() == Some(name)
        && state.is_none_or(|want| {
            node["states"]
                .as_array()
                .is_some_and(|states| states.iter().any(|s| s.as_str() == Some(want)))
        })
}

fn has_a11y_node(node: &serde_json::Value, role: &str, name: &str, state: Option<&str>) -> bool {
    node_matches(node, role, name, state)
        || node["children"]
            .as_array()
            .is_some_and(|children| children.iter().any(|c| has_a11y_node(c, role, name, state)))
}

fn focused_key(host: &Offscreen) -> Option<String> {
    host.elements()
        .iter()
        .find(|el| el.focused)
        .and_then(|el| el.key.clone())
}

fn open_fixture(host: &mut Offscreen, path: &Path) {
    host.runtime().update(|app, _| app.look.animations = false);
    let root = Location::local(path);
    host.app().open(root.clone());
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(&root)
                && h.app().browser().column_entry_counts(0).is_some()
                && h.elements()
                    .iter()
                    .any(|el| el.key.as_deref() == Some("sidebar-place-network"))
        }),
        "fixture and Network sidebar row ready"
    );
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        app.browser
            .select_entries_by_name_at(0, &[String::from("readme.md")]);
        shell::settle(app, tx);
        tx.focus(crate::columns::VIEW, true);
    });
    idle(host);
}

fn open_via_network_menu(host: &mut Offscreen) {
    right_click(host, "sidebar-place-network");
    let (mx, my) = a11y_center(&host.tree(), "menu-item", "Connect to server…")
        .expect("Connect to server… row in Network menu");
    click_at(host, mx, my);
    assert!(host.app().connect_server.open);
}

fn select_all_and_type(host: &mut Offscreen, value: &str) {
    press(
        host,
        Key::Command('a'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    press(host, Key::Text(value.to_owned()), Mods::default());
}

#[test]
fn pinned_network_locations_survive_the_bookmark_round_trip() {
    for uri in [
        "smb://host/share",
        "smb://host/share/",
        "sftp://host/home/me",
        "davs://host/files",
    ] {
        let pinned = normalized_location(Location::uri(uri));
        let place = (pinned.clone(), pin_label(&pinned));
        let reloaded =
            parse_pinned_places(serialize_pinned_places(std::slice::from_ref(&place)).as_bytes());
        assert_eq!(reloaded, vec![place], "{uri}");
    }
}

#[test]
fn network_menu_opens_dialog_with_named_controls_keyboard_hold_and_escape_focus_return() {
    hosted(
        MODULE,
        "network_menu_opens_dialog_with_named_controls_keyboard_hold_and_escape_focus_return",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            open_via_network_menu(&mut host);
            let tree = host.tree();
            for (role, name, state) in [
                ("dialog", "Connect to server", None),
                ("text-input", "Server address", Some("focused")),
                ("check-box", "Pin to sidebar", Some("unchecked")),
                ("default-button", "Connect", None),
                ("button", "Cancel", None),
                ("button", "Close dialog", None),
            ] {
                assert!(
                    has_a11y_node(&tree, role, name, state),
                    "{role} {name:?} {state:?}"
                );
            }
            assert_eq!(
                focused_key(&host).as_deref(),
                Some("connect-server-1-address")
            );
            assert_eq!(
                ConnectServer::keyboard(host.app()),
                Some(Holds::Modal { field: true })
            );

            // Empty form dismisses on backdrop click and returns focus to the sidebar Network row.
            click_at(&mut host, 5.0, 5.0);
            assert!(!host.app().connect_server.open);
            assert_eq!(focused_key(&host).as_deref(), Some("sidebar-place-network"));

            // Dirty form blocks backdrop click, while Escape closes and wipes the address.
            open_via_network_menu(&mut host);
            select_all_and_type(&mut host, "sftp://user:secret@example/share");
            click_at(&mut host, 5.0, 5.0);
            assert!(host.app().connect_server.open);

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().connect_server.open);
            assert_eq!(
                host.app()
                    .connect_server
                    .form
                    .as_ref()
                    .expect("form")
                    .address
                    .text,
                ""
            );
            assert_eq!(focused_key(&host).as_deref(), Some("sidebar-place-network"));
        },
    );
}

fn form_error(host: &Offscreen) -> Option<&str> {
    host.app()
        .connect_server
        .form
        .as_ref()
        .and_then(|form| form.error.as_deref())
}

fn open_from_focused_network_row(host: &mut Offscreen) {
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| tx.focus("sidebar-place-network", true));
    idle(host);
    press(host, Key::ContextMenu, Mods::default());
    let (mx, my) = a11y_center(&host.tree(), "menu-item", "Connect to server…")
        .expect("Connect to server… row");
    click_at(host, mx, my);
    assert!(host.app().connect_server.open);
}

#[test]
fn inline_validation_clears_on_edit_and_cancel_or_reopen_transfers_focus() {
    hosted(
        MODULE,
        "inline_validation_clears_on_edit_and_cancel_or_reopen_transfers_focus",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            // Opening via the Menu key on focused Network row returns focus to Network on Escape.
            open_from_focused_network_row(&mut host);
            select_all_and_type(&mut host, "user@host:path");
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.app().connect_server.open);
            assert!(form_error(&host).is_some());

            select_all_and_type(&mut host, "smb://unreachable.invalid/share");
            assert!(form_error(&host).is_none());

            // Cancelling mid-connect bumps the browser generation and restores Network row focus.
            let generation_before = host.app().browser().navigation_generation();
            press(&mut host, Key::Enter, Mods::default());
            assert!(
                host.app()
                    .connect_server
                    .form
                    .as_ref()
                    .is_some_and(|form| form.connecting)
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().connect_server.open);
            assert!(host.app().browser().navigation_generation() > generation_before);
            assert_eq!(focused_key(&host).as_deref(), Some("sidebar-place-network"));

            // Submitting the already-active folder from Network row transfers focus to the view.
            open_from_focused_network_row(&mut host);
            select_all_and_type(&mut host, &folder.path().to_string_lossy());
            press(&mut host, Key::Enter, Mods::default());
            assert!(!host.app().connect_server.open);
            assert!(
                focused_key(&host)
                    .as_deref()
                    .is_some_and(|key| key.starts_with(crate::columns::VIEW))
            );
        },
    );
}

fn assert_unreachable_attempt_fails_inline(
    host: &mut Offscreen,
    generation: u64,
    pins_before: &str,
) {
    let clicked = Instant::now();
    click(host, &view::primary_key(generation));
    assert!(
        host.app()
            .connect_server
            .form
            .as_ref()
            .is_some_and(|form| form.connecting)
    );
    let failed = host.run_until(PATIENCE, |h| {
        h.app()
            .connect_server
            .form
            .as_ref()
            .is_some_and(|form| !form.connecting && form.error.is_some())
    });
    assert!(failed, "failed connection shows inline error");
    assert!(clicked.elapsed() >= MIN_CONNECTING);
    assert!(!has_a11y_node(
        &host.tree(),
        "dialog",
        "Unable to open location",
        None
    ));
    assert_eq!(
        std::fs::read_to_string(pinned_places_path()).unwrap_or_default(),
        pins_before
    );
    assert_eq!(
        focused_key(host).as_deref(),
        Some(view::address_key(generation).as_str())
    );
}

fn assert_retry_connects_and_pins(host: &mut Offscreen, target: &Path) {
    let opened = Location::local(target);
    select_all_and_type(host, &target.to_string_lossy());
    press(host, Key::Enter, Mods::default());

    let connected = host.run_until(PATIENCE, |h| {
        let bookmarks = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
        !h.app().connect_server.open
            && h.app().browser().active_location().as_ref() == Some(&opened)
            && parse_pinned_places(bookmarks.as_bytes())
                .iter()
                .any(|(loc, _)| *loc == opened)
            && h.elements()
                .iter()
                .any(|el| el.key.as_deref() == Some(crate::sidebar::pin_key(&opened).as_str()))
    });
    assert!(connected, "connected folder opens and is pinned to sidebar");
    assert!(
        focused_key(host)
            .as_deref()
            .is_some_and(|key| key.starts_with(crate::columns::VIEW))
    );
}

#[test]
fn connecting_holds_spinner_shows_inline_error_and_pins_only_on_success() {
    hosted(
        MODULE,
        "connecting_holds_spinner_shows_inline_error_and_pins_only_on_success",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            select_all_and_type(&mut host, "smb://unreachable.invalid/share");
            click(&mut host, &view::pin_key(generation));
            let pins_before = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
            assert_unreachable_attempt_fails_inline(&mut host, generation, &pins_before);

            let target = tempfile::tempdir().expect("target folder");
            assert_retry_connects_and_pins(&mut host, target.path());
        },
    );
}

type SuppliedRecord = (Option<String>, Option<String>, gio::PasswordSave);

fn credentials_runner(
    source: RemoteFileSource,
    supplied: Rc<RefCell<Option<SuppliedRecord>>>,
) -> MountRunner {
    Rc::new(move |location, _strategy, op| {
        let uri = location.uri_value().unwrap_or_default().to_owned();
        let supplied = Rc::clone(&supplied);
        let source = source.clone();
        Box::pin(async move {
            let reply = next_reply(&op);
            let flags = gio::AskPasswordFlags::NEED_USERNAME
                | gio::AskPasswordFlags::NEED_PASSWORD
                | gio::AskPasswordFlags::SAVING_SUPPORTED;
            op.emit_by_name::<()>(
                "ask-password",
                &[&"Password required for share", &"", &"", &flags],
            );
            assert_eq!(reply.await, gio::MountOperationResult::Handled);
            supplied.replace(Some((
                op.username().map(String::from),
                op.password().map(String::from),
                op.password_save(),
            )));
            source.mark_mounted(&uri);
            Ok(None)
        })
    })
}

fn host_key_runner(source: RemoteFileSource) -> MountRunner {
    Rc::new(move |location, _strategy, op| {
        let uri = location.uri_value().unwrap_or_default().to_owned();
        let source = source.clone();
        Box::pin(async move {
            let reply = next_reply(&op);
            let choices = glib::StrV::from(["Log In Anyway", "Cancel"]);
            op.emit_by_name::<()>(
                "ask-question",
                &[
                    &"The identity of dev.example (SHA256:abc) is unknown.",
                    &choices,
                ],
            );
            match reply.await {
                gio::MountOperationResult::Handled if op.choice() == 0 => {
                    source.mark_mounted(&uri);
                    Ok(None)
                }
                _ => Err(glib::Error::new(
                    gio::IOErrorEnum::Failed,
                    "Login cancelled",
                )),
            }
        })
    })
}

fn failing_or_hanging_runner(dropped_flag: Rc<Cell<bool>>) -> MountRunner {
    Rc::new(move |location, _strategy, _op| {
        let uri = location.uri_value().unwrap_or_default().to_owned();
        let flag = Rc::clone(&dropped_flag);
        Box::pin(async move {
            if uri.contains("hang.invalid") {
                struct DropFlag(Rc<Cell<bool>>);
                impl Drop for DropFlag {
                    fn drop(&mut self) {
                        self.0.set(true);
                    }
                }
                let _guard = DropFlag(flag);
                std::future::pending::<()>().await;
                unreachable!()
            }
            Err(glib::Error::new(
                gio::IOErrorEnum::HostNotFound,
                "Name or service not known",
            ))
        })
    })
}

#[test]
fn connect_to_server_preserves_uri_credentials_and_opens_sanitized_share() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "connect_to_server_preserves_uri_credentials_and_opens_sanitized_share",
        move || Rc::new(source),
        move |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let supplied: Rc<RefCell<Option<SuppliedRecord>>> = Rc::default();
            let runner = credentials_runner(test_source, Rc::clone(&supplied));
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            select_all_and_type(&mut host, "smb://alice:topsecret@nas.example/share");
            click(&mut host, &view::pin_key(generation));
            click(&mut host, &view::primary_key(generation));

            let expected = Location::uri("smb://alice@nas.example/share");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().connect_server.open
                    && h.app().browser().active_location().as_ref() == Some(&expected)
            }));
            assert_eq!(
                supplied.borrow().as_ref(),
                Some(&(
                    Some("alice".to_owned()),
                    Some("topsecret".to_owned()),
                    gio::PasswordSave::Never,
                ))
            );
            assert!(host.run_until(PATIENCE, |_| {
                let bookmarks = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
                !bookmarks.contains("topsecret")
                    && parse_pinned_places(bookmarks.as_bytes())
                        .iter()
                        .any(|(loc, _)| *loc == expected)
            }));
        },
    );
}

#[test]
fn connect_to_server_sftp_reaches_host_key_prompt_and_handles_decline_or_accept() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "connect_to_server_sftp_reaches_host_key_prompt_and_handles_decline_or_accept",
        move || Rc::new(source),
        move |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let runner = host_key_runner(test_source);
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            select_all_and_type(&mut host, "sftp://dev.example/srv");
            press(&mut host, Key::Enter, Mods::default());

            assert!(host.run_until(PATIENCE, |h| {
                has_a11y_node(&h.tree(), "dialog", "Verify server identity", None)
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().connect_server.open
                    && h.app()
                        .connect_server
                        .form
                        .as_ref()
                        .is_some_and(|form| !form.connecting && form.error.is_none())
            }));
            assert_eq!(
                focused_key(&host).as_deref(),
                Some(view::address_key(generation).as_str())
            );

            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                has_a11y_node(&h.tree(), "dialog", "Verify server identity", None)
            }));
            click(&mut host, "mount-question-primary");
            let expected = Location::uri("sftp://dev.example/srv");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().connect_server.open
                    && h.app().browser().active_location().as_ref() == Some(&expected)
            }));
        },
    );
}

#[test]
fn connect_to_server_reports_mount_failure_inline_and_cancel_stops_pending_mount() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "connect_to_server_reports_mount_failure_inline_and_cancel_stops_pending_mount",
        move || Rc::new(source),
        move |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let dropped_cancelled = Rc::new(Cell::new(false));
            let runner = failing_or_hanging_runner(Rc::clone(&dropped_cancelled));
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            open_via_network_menu(&mut host);
            select_all_and_type(&mut host, "sftp://missing.invalid/home");
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .connect_server
                    .form
                    .as_ref()
                    .is_some_and(|form| !form.connecting && form.error.is_some())
            }));
            assert!(form_error(&host).is_some_and(|msg| msg.contains("couldn’t be found")));
            assert!(!has_a11y_node(
                &host.tree(),
                "dialog",
                "Unable to connect",
                None
            ));

            select_all_and_type(&mut host, "sftp://hang.invalid/home");
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .connect_server
                    .form
                    .as_ref()
                    .is_some_and(|form| form.connecting)
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().connect_server.open);
            assert!(host.run_until(PATIENCE, |_| dropped_cancelled.get()));
        },
    );
}

fn post_mount_validation_runner(source: RemoteFileSource) -> MountRunner {
    Rc::new(move |location, _strategy, _op| {
        let uri = location.uri_value().unwrap_or_default().to_owned();
        let source = source.clone();
        Box::pin(async move {
            if uri.ends_with("/missing") {
                source.set_validation_error(&location, LocationValidationError::Missing);
            } else if uri.ends_with("/hang") {
                std::future::pending::<()>().await;
                unreachable!()
            } else if uri == "network://smb-nas-share" {
                source.mark_mounted("smb://nas.example/share");
                return Ok(Some(Location::uri("smb://nas.example/share")));
            } else if uri.ends_with("/report.pdf") {
                source.mark_mounted("smb://nas.example/share");
                source.set_listing(
                    "smb://nas.example/share",
                    vec![remote_file_entry(location.clone(), "report.pdf")],
                );
                source.set_validation_error(&location, LocationValidationError::NotDirectory);
            }
            Ok(None)
        })
    })
}

fn assert_unrelated_parent_open_does_not_settle_pending_mount(
    host: &mut Offscreen,
    source: &RemoteFileSource,
    generation: u64,
    pins_before: &str,
) {
    source.mark_mounted("smb://nas.example/share");
    select_all_and_type(host, "smb://nas.example/share/hang");
    click(host, &view::pin_key(generation));
    click(host, &view::primary_key(generation));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .connect_server
            .form
            .as_ref()
            .is_some_and(|form| form.connecting)
    }));

    let parent = Location::uri("smb://nas.example/share");
    host.app().open(parent.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&parent)
    }));
    idle(host);
    assert!(host.app().connect_server.open);
    assert!(
        host.app()
            .connect_server
            .form
            .as_ref()
            .is_some_and(|form| form.connecting)
    );
    assert_eq!(
        std::fs::read_to_string(pinned_places_path()).unwrap_or_default(),
        pins_before
    );
    press(host, Key::Escape, Mods::default());
    assert!(!host.app().connect_server.open);
}

#[test]
fn connect_to_server_ignores_unrelated_parent_open_and_settles_already_open_reveal_or_redirect() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "connect_to_server_ignores_unrelated_parent_open_and_settles_already_open_reveal_or_redirect",
        move || Rc::new(source),
        move |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());
            let runner = post_mount_validation_runner(test_source.clone());
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            let pins_before = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
            assert_unrelated_parent_open_does_not_settle_pending_mount(
                &mut host,
                &test_source,
                generation,
                &pins_before,
            );

            // Already-open parent directory still settles Connect to Server for a file URI reveal.
            let parent = Location::uri("smb://nas.example/share");
            let file = Location::uri("smb://nas.example/share/report.pdf");
            test_source.set_listing(
                "smb://nas.example/share",
                vec![remote_file_entry(file.clone(), "report.pdf")],
            );
            test_source.set_validation_error(&file, LocationValidationError::NotDirectory);
            open_via_network_menu(&mut host);
            select_all_and_type(&mut host, "smb://nas.example/share/report.pdf");
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().connect_server.open
                    && h.app().browser().active_location().as_ref() == Some(&parent)
                    && h.app()
                        .browser()
                        .focused_entry()
                        .is_some_and(|entry| entry.location == file)
            }));

            // Mountable redirect onto the already-active location closes and pins instead of hanging.
            test_source.mark_mountable("network://smb-nas-share");
            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            select_all_and_type(&mut host, "network://smb-nas-share");
            click(&mut host, &view::pin_key(generation));
            click(&mut host, &view::primary_key(generation));
            assert!(host.run_until(PATIENCE, |h| !h.app().connect_server.open));
            assert!(host.run_until(PATIENCE, |_| {
                let bookmarks = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
                parse_pinned_places(bookmarks.as_bytes())
                    .iter()
                    .any(|(loc, _)| *loc == parent)
            }));
        },
    );
}

#[test]
fn connect_to_server_defers_close_and_pin_until_post_mount_validation_and_handles_file_reveal() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "connect_to_server_defers_close_and_pin_until_post_mount_validation_and_handles_file_reveal",
        move || Rc::new(source),
        move |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());
            let runner = post_mount_validation_runner(test_source);
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            let pins_before = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
            select_all_and_type(&mut host, "smb://nas.example/share/missing");
            click(&mut host, &view::pin_key(generation));
            click(&mut host, &view::primary_key(generation));

            assert!(host.run_until(PATIENCE, |h| {
                h.app().connect_server.open
                    && h.app()
                        .connect_server
                        .form
                        .as_ref()
                        .is_some_and(|form| !form.connecting && form.error.is_some())
            }));
            assert!(form_error(&host).is_some_and(|msg| msg.contains("does not exist")));
            assert_eq!(
                std::fs::read_to_string(pinned_places_path()).unwrap_or_default(),
                pins_before
            );

            // Unmounted file URI mounts, opens its parent folder, reveals the file, and pins the parent.
            select_all_and_type(&mut host, "smb://nas.example/share/report.pdf");
            press(&mut host, Key::Enter, Mods::default());
            let parent = Location::uri("smb://nas.example/share");
            let file = Location::uri("smb://nas.example/share/report.pdf");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().connect_server.open
                    && h.app().browser().active_location().as_ref() == Some(&parent)
                    && h.app()
                        .browser()
                        .focused_entry()
                        .is_some_and(|entry| entry.location == file)
            }));
            assert!(host.run_until(PATIENCE, |_| {
                let bookmarks = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
                let pinned = parse_pinned_places(bookmarks.as_bytes());
                pinned.iter().any(|(loc, _)| *loc == parent)
                    && !pinned.iter().any(|(loc, _)| *loc == file)
            }));
        },
    );
}

#[test]
fn connect_to_server_scrubs_uri_password_from_address_input_immediately_on_submit() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "connect_to_server_scrubs_uri_password_from_address_input_immediately_on_submit",
        move || Rc::new(source),
        move |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let dropped = Rc::new(Cell::new(false));
            let runner = failing_or_hanging_runner(Rc::clone(&dropped));
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            open_via_network_menu(&mut host);
            select_all_and_type(&mut host, "http://alice:topsecret@example.com/files");
            press(&mut host, Key::Enter, Mods::default());
            assert!(form_error(&host).is_some());
            assert_eq!(
                host.app()
                    .connect_server
                    .form
                    .as_ref()
                    .expect("form")
                    .address
                    .text,
                "http://alice@example.com/files"
            );
            assert!(!host.tree().to_string().contains("topsecret"));

            select_all_and_type(&mut host, "smb://alice:topsecret@hang.invalid/share");
            press(&mut host, Key::Enter, Mods::default());
            let form = host.app().connect_server.form.as_ref().expect("form");
            assert!(form.connecting);
            assert_eq!(form.address.text, "smb://alice@hang.invalid/share");
            assert!(!host.tree().to_string().contains("topsecret"));
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |_| dropped.get()));
        },
    );
}

#[test]
fn connect_to_server_pin_shows_error_dialog_when_bookmarks_cannot_be_saved() {
    use std::os::unix::fs::symlink;

    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "connect_to_server_pin_shows_error_dialog_when_bookmarks_cannot_be_saved",
        move || Rc::new(source),
        move |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let file = pinned_places_path();
            std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("gtk-3.0 dir");
            symlink("/nonexistent/strata-missing-bookmarks-target", &file)
                .expect("dangling bookmarks symlink");

            let supplied: Rc<RefCell<Option<SuppliedRecord>>> = Rc::default();
            let runner = credentials_runner(test_source, Rc::clone(&supplied));
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            select_all_and_type(&mut host, "smb://alice:topsecret@nas.example/share");
            click(&mut host, &view::pin_key(generation));
            click(&mut host, &view::primary_key(generation));

            let expected = Location::uri("smb://alice@nas.example/share");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().connect_server.open
                    && h.app().browser().active_location().as_ref() == Some(&expected)
            }));
            assert!(
                host.run_until(PATIENCE, |h| {
                    has_a11y_node(&h.tree(), "dialog", "Unable to update pinned folders", None)
                }),
                "Connect to Server pin failure must show Unable to update pinned folders dialog"
            );
            assert!(
                host.app().sidebar.visible_pins().is_empty(),
                "displayed pins must stay unchanged when Connect to Server pin fails to save"
            );
        },
    );
}

#[test]
fn connect_dialog_scales_buttons_at_large_text_and_keeps_checkbox_border_contrast() {
    hosted(
        MODULE,
        "connect_dialog_scales_buttons_at_large_text_and_keeps_checkbox_border_contrast",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            host.runtime().update(|app, tx| {
                shell::saved(app)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(24));
                shell::follow_look_tx(app, tx);
            });
            idle(&mut host);

            open_via_network_menu(&mut host);
            let generation = host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("form")
                .generation;
            let look = host.app().look.clone();
            let line = strata_kit::typography::line_of(look.kit.ty.ui_medium);

            let elements = host.elements();
            for key in [
                format!("{}-secondary", view::dialog_key(generation)),
                view::primary_key(generation),
            ] {
                let btn = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
                    .unwrap_or_else(|| panic!("expected button {key}"));
                assert!(
                    btn.rect[3] > line + 8.0,
                    "{key} height {:.1} must exceed ui_medium line {line:.1} + 8.0 at text_size=24",
                    btn.rect[3]
                );
            }

            let border = strata_kit::theme::Rgba8::from_color(look.kit.c.border_weak);
            let surface = strata_kit::theme::Rgba8::from_color(look.kit.c.layer_01);
            let ratio = strata_kit::theme::contrast(border, surface);
            assert!(
                ratio >= 3.0,
                "unchecked checkbox border {border} over dialog surface {surface} contrast {ratio:.2} < 3.0"
            );

            // Both the checkbox and scaled Cancel button remain interactive at text_size=24.
            click(&mut host, &view::pin_key(generation));
            assert!(host.app().connect_server.form.as_ref().expect("form").pin);
            click(
                &mut host,
                &format!("{}-secondary", view::dialog_key(generation)),
            );
            assert!(!host.app().connect_server.open);
        },
    );
}
