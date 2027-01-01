// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;
use strata_fs::{
    adapters::bookmarks::{parse_pinned_places, pinned_places_path},
    services::LocationValidationError,
};

use super::{recent, view};
use crate::{
    App,
    host::offscreen::Offscreen,
    open_failed::{MountRunner, set_mount_runner},
    shell,
    test_support::{
        PATIENCE, fixture, hosted, hosted_with_source,
        remote::{RemoteFileSource, next_reply, remote_file_entry},
        send_key,
        view::idle,
    },
};

mod recent_list;

const MODULE: &str = "connect_server::tests";
type Supplied = (Option<String>, Option<String>, gio::PasswordSave);

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

fn center_of(host: &mut Offscreen, key: &str) -> (f32, f32) {
    assert!(host.run_until(PATIENCE, |h| {
        h.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }));
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click_at(host: &mut Offscreen, x: f32, y: f32) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    click_at(host, x, y);
}

fn a11y_center(n: &serde_json::Value, role: &str, name: &str) -> Option<(f32, f32)> {
    if n["role"].as_str() == Some(role) && n["name"].as_str() == Some(name) {
        let [x, y, w, h] = n["bounds"].as_array()?.as_slice() else {
            return None;
        };
        return Some((
            (x.as_f64()? + w.as_f64()? / 2.0) as f32,
            (y.as_f64()? + h.as_f64()? / 2.0) as f32,
        ));
    }
    n["children"]
        .as_array()?
        .iter()
        .find_map(|c| a11y_center(c, role, name))
}

fn has_a11y(n: &serde_json::Value, role: &str, name: &str) -> bool {
    (n["role"].as_str() == Some(role) && n["name"].as_str() == Some(name))
        || n["children"]
            .as_array()
            .is_some_and(|cs| cs.iter().any(|c| has_a11y(c, role, name)))
}

fn focused_key(host: &Offscreen) -> Option<String> {
    host.elements()
        .iter()
        .find(|e| e.focused)
        .and_then(|e| e.key.clone())
}

fn form_gen(host: &Offscreen) -> u64 {
    host.app()
        .connect_server
        .form
        .as_ref()
        .expect("form")
        .generation
}

fn form_error(host: &Offscreen) -> Option<&str> {
    host.app()
        .connect_server
        .form
        .as_ref()
        .and_then(|f| f.error.as_deref())
}

fn form_connecting(host: &Offscreen) -> bool {
    host.app()
        .connect_server
        .form
        .as_ref()
        .is_some_and(|f| f.connecting)
}

fn open_fixture(host: &mut Offscreen, path: &Path) {
    host.runtime().update(|app, _| app.look.animations = false);
    let root = Location::local(path);
    host.app().open(root.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(&root)
            && h.app().browser().column_entry_counts(0).is_some()
            && h.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("sidebar-place-network"))
    }));
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        app.browser
            .select_entries_by_name_at(0, &[String::from("readme.md")]);
        shell::settle(app, tx);
        tx.focus(crate::columns::VIEW, true);
    });
    idle(host);
}

fn open_menu(host: &mut Offscreen) {
    let (x, y) = center_of(host, "sidebar-place-network");
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.turn();
    host.runtime().secondary_up(x, y);
    idle(host);
    let (mx, my) = a11y_center(&host.tree(), "menu-item", "Connect to server…").expect("row");
    click_at(host, mx, my);
    assert!(host.app().connect_server.open);
}

fn set_address(host: &mut Offscreen, value: &str) {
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

fn submit_address(host: &mut Offscreen, value: &str) {
    set_address(host, value);
    press(host, Key::Enter, Mods::default());
}

fn is_pinned(loc: &Location) -> bool {
    let raw = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
    parse_pinned_places(raw.as_bytes())
        .iter()
        .any(|(l, _)| l == loc)
}

#[test]
fn dialog_validation_backdrop_focus_return_cancel_and_local_pinning() {
    hosted(
        MODULE,
        "dialog_validation_backdrop_focus_return_cancel_and_local_pinning",
        run_local_dialog,
    );
}

fn run_local_dialog(mut host: Offscreen) {
    let folder = fixture();
    open_fixture(&mut host, folder.path());

    // Empty backdrop dismisses & returns focus; dirty backdrop stays; Escape wipes address.
    open_menu(&mut host);
    assert_eq!(
        focused_key(&host).as_deref(),
        Some("connect-server-1-address")
    );
    click_at(&mut host, 5.0, 5.0);
    assert!(
        !host.app().connect_server.open
            && focused_key(&host).as_deref() == Some("sidebar-place-network")
    );

    open_menu(&mut host);
    set_address(&mut host, "sftp://user:secret@example/share");
    click_at(&mut host, 5.0, 5.0);
    assert!(host.app().connect_server.open);
    press(&mut host, Key::Escape, Mods::default());
    assert!(
        !host.app().connect_server.open
            && host
                .app()
                .connect_server
                .form
                .as_ref()
                .expect("f")
                .address
                .text
                .is_empty()
    );

    // Validation clears on edit; mid-connect cancel bumps generation; same-folder transfers focus.
    open_menu(&mut host);
    submit_address(&mut host, "user@host:path");
    assert!(host.app().connect_server.open && form_error(&host).is_some());
    set_address(&mut host, "smb://unreachable.invalid/share");
    assert!(form_error(&host).is_none());
    let gen_before = host.app().browser().navigation_generation();
    press(&mut host, Key::Enter, Mods::default());
    assert!(form_connecting(&host));
    press(&mut host, Key::Escape, Mods::default());
    assert!(
        !host.app().connect_server.open
            && host.app().browser().navigation_generation() > gen_before
    );

    // Unreachable fails inline without pinning; retry connects & pins.
    open_menu(&mut host);
    let g = form_gen(&host);
    set_address(&mut host, "smb://unreachable.invalid/share");
    click(&mut host, &view::pin_key(g));
    let pins_before = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();
    click(&mut host, &view::primary_key(g));
    assert!(host.run_until(PATIENCE, |h| !form_connecting(h) && form_error(h).is_some()));
    assert!(!has_a11y(&host.tree(), "dialog", "Unable to open location"));
    assert_eq!(
        std::fs::read_to_string(pinned_places_path()).unwrap_or_default(),
        pins_before
    );

    let target = tempfile::tempdir().expect("target");
    let opened = Location::local(target.path());
    submit_address(&mut host, &target.path().to_string_lossy());
    assert!(host.run_until(PATIENCE, |h| {
        !h.app().connect_server.open
            && h.app().browser().active_location().as_ref() == Some(&opened)
            && is_pinned(&opened)
            && h.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(crate::sidebar::pin_key(&opened).as_str()))
    }));
    assert!(
        focused_key(&host)
            .as_deref()
            .is_some_and(|k| k.starts_with(crate::columns::VIEW))
    );
}

#[test]
fn remote_credentials_scrubbing_host_key_errors_cancel_and_pin_failure() {
    let source = RemoteFileSource::new();
    let ts = source.clone();
    hosted_with_source(
        MODULE,
        "remote_credentials_scrubbing_host_key_errors_cancel_and_pin_failure",
        move || Rc::new(source),
        move |host| run_remote_connect(host, ts),
    );
}

fn run_remote_connect(mut host: Offscreen, test_source: RemoteFileSource) {
    let folder = fixture();
    open_fixture(&mut host, folder.path());

    // 1. Failing/hanging mount: inline error, immediate URI password scrubbing, cancel drops future.
    let dropped = Rc::new(Cell::new(false));
    let flag = Rc::clone(&dropped);
    let runner: MountRunner = Rc::new(move |loc, _, _| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        let flag = Rc::clone(&flag);
        Box::pin(async move {
            if uri.contains("hang.invalid") {
                struct G(Rc<Cell<bool>>);
                impl Drop for G {
                    fn drop(&mut self) {
                        self.0.set(true);
                    }
                }
                let _g = G(flag);
                std::future::pending::<()>().await;
                unreachable!()
            }
            Err(glib::Error::new(
                gio::IOErrorEnum::HostNotFound,
                "Name or service not known",
            ))
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));

    open_menu(&mut host);
    submit_address(&mut host, "sftp://missing.invalid/home");
    assert!(host.run_until(PATIENCE, |h| !form_connecting(h)
        && form_error(h).is_some_and(|m| m.contains("couldn’t be found"))));
    assert!(!has_a11y(&host.tree(), "dialog", "Unable to connect"));

    submit_address(&mut host, "smb://alice:topsecret@hang.invalid/share");
    assert!(form_connecting(&host));
    assert_eq!(
        host.app()
            .connect_server
            .form
            .as_ref()
            .expect("f")
            .address
            .text,
        "smb://alice@hang.invalid/share"
    );
    assert!(!host.tree().to_string().contains("topsecret"));
    press(&mut host, Key::Escape, Mods::default());
    assert!(!host.app().connect_server.open && host.run_until(PATIENCE, |_| dropped.get()));

    // 2. SFTP host-key prompt: Escape returns to dialog; Accept connects.
    let hk_src = test_source.clone();
    let hk_runner: MountRunner = Rc::new(move |loc, _, op| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        let src = hk_src.clone();
        Box::pin(async move {
            let reply = next_reply(&op);
            let choices = glib::StrV::from(["Log In Anyway", "Cancel"]);
            op.emit_by_name::<()>(
                "ask-question",
                &[&"The identity of dev.example is unknown.", &choices],
            );
            match reply.await {
                gio::MountOperationResult::Handled if op.choice() == 0 => {
                    src.mark_mounted(&uri);
                    Ok(None)
                }
                _ => Err(glib::Error::new(
                    gio::IOErrorEnum::Failed,
                    "Login cancelled",
                )),
            }
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(hk_runner)));
    open_menu(&mut host);
    let g = form_gen(&host);
    submit_address(&mut host, "sftp://dev.example/srv");
    let wait_hk = |h: &mut Offscreen| {
        assert!(h.run_until(PATIENCE, |h| has_a11y(
            &h.tree(),
            "dialog",
            "Verify server identity"
        )));
    };
    wait_hk(&mut host);
    press(&mut host, Key::Escape, Mods::default());
    assert!(host.run_until(PATIENCE, |h| h.app().connect_server.open
        && !form_connecting(h)
        && form_error(h).is_none()));
    assert_eq!(
        focused_key(&host).as_deref(),
        Some(view::address_key(g).as_str())
    );
    press(&mut host, Key::Enter, Mods::default());
    wait_hk(&mut host);
    click(&mut host, "mount-question-primary");
    let dev_loc = Location::uri("sftp://dev.example/srv");
    assert!(host.run_until(PATIENCE, |h| !h.app().connect_server.open
        && h.app().browser().active_location().as_ref() == Some(&dev_loc)));

    // 3. One-shot credentials open & pin sanitized without password; bookmark save failure reports error.
    let supplied: Rc<RefCell<Option<Supplied>>> = Rc::default();
    let (sc, src_c) = (Rc::clone(&supplied), test_source);
    let cred_runner: MountRunner = Rc::new(move |loc, _, op| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        let (sc, src) = (Rc::clone(&sc), src_c.clone());
        Box::pin(async move {
            let reply = next_reply(&op);
            let flags = gio::AskPasswordFlags::NEED_USERNAME
                | gio::AskPasswordFlags::NEED_PASSWORD
                | gio::AskPasswordFlags::SAVING_SUPPORTED;
            op.emit_by_name::<()>("ask-password", &[&"Password required", &"", &"", &flags]);
            assert_eq!(reply.await, gio::MountOperationResult::Handled);
            sc.replace(Some((
                op.username().map(String::from),
                op.password().map(String::from),
                op.password_save(),
            )));
            src.mark_mounted(&uri);
            Ok(None)
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(cred_runner)));
    open_menu(&mut host);
    let g = form_gen(&host);
    set_address(&mut host, "smb://alice:topsecret@nas.example/share");
    click(&mut host, &view::pin_key(g));
    click(&mut host, &view::primary_key(g));
    let expected = Location::uri("smb://alice@nas.example/share");
    assert!(host.run_until(PATIENCE, |h| !h.app().connect_server.open
        && h.app().browser().active_location().as_ref() == Some(&expected)));
    assert_eq!(
        supplied.borrow().as_ref(),
        Some(&(
            Some("alice".into()),
            Some("topsecret".into()),
            gio::PasswordSave::Never
        ))
    );
    assert!(host.run_until(PATIENCE, |_| {
        !std::fs::read_to_string(pinned_places_path())
            .unwrap_or_default()
            .contains("topsecret")
            && is_pinned(&expected)
    }));
    assert!(host.run_until(PATIENCE, |h| {
        crate::sidebar::visible_pins(h.app()).contains(&expected)
    }));

    let file = pinned_places_path();
    let _ = std::fs::remove_file(&file);
    std::fs::create_dir_all(file.parent().expect("gtk-3.0")).expect("dir");
    std::os::unix::fs::symlink("/nonexistent/strata-missing-bookmarks-target", &file)
        .expect("symlink");
    let pins_before = crate::sidebar::visible_pins(host.app()).len();
    open_menu(&mut host);
    let g = form_gen(&host);
    set_address(&mut host, "smb://alice:topsecret@nas.example/other");
    click(&mut host, &view::pin_key(g));
    click(&mut host, &view::primary_key(g));
    assert!(host.run_until(PATIENCE, |h| has_a11y(
        &h.tree(),
        "dialog",
        "Unable to update pinned folders"
    )));
    assert_eq!(crate::sidebar::visible_pins(host.app()).len(), pins_before);
}

#[test]
fn post_mount_validation_file_reveal_and_redirect() {
    let source = RemoteFileSource::new();
    let ts = source.clone();
    hosted_with_source(
        MODULE,
        "post_mount_validation_file_reveal_and_redirect",
        move || Rc::new(source),
        move |host| run_post_mount(host, ts),
    );
}

fn run_post_mount(mut host: Offscreen, test_source: RemoteFileSource) {
    let folder = fixture();
    open_fixture(&mut host, folder.path());

    let rs = test_source.clone();
    let runner: MountRunner = Rc::new(move |loc, _, _| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        let src = rs.clone();
        Box::pin(async move {
            if uri.ends_with("/missing") {
                src.set_validation_error(&loc, LocationValidationError::Missing);
            } else if uri == "network://smb-nas-share" {
                src.mark_mounted("smb://nas.example/share");
                return Ok(Some(Location::uri("smb://nas.example/share")));
            } else if uri.ends_with("/report.pdf") {
                src.mark_mounted("smb://nas.example/share");
                src.set_listing(
                    "smb://nas.example/share",
                    vec![remote_file_entry(loc.clone(), "report.pdf")],
                );
                src.set_validation_error(&loc, LocationValidationError::NotDirectory);
            }
            Ok(None)
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));

    let parent = Location::uri("smb://nas.example/share");
    let file = Location::uri("smb://nas.example/share/report.pdf");
    let pins_before = std::fs::read_to_string(pinned_places_path()).unwrap_or_default();

    open_menu(&mut host);
    let g = form_gen(&host);
    set_address(&mut host, "smb://nas.example/share/missing");
    click(&mut host, &view::pin_key(g));
    click(&mut host, &view::primary_key(g));
    assert!(host.run_until(PATIENCE, |h| h.app().connect_server.open
        && !form_connecting(h)
        && form_error(h).is_some_and(|m| m.contains("does not exist"))));
    assert_eq!(
        std::fs::read_to_string(pinned_places_path()).unwrap_or_default(),
        pins_before
    );

    submit_address(&mut host, "smb://nas.example/share/report.pdf");
    assert!(host.run_until(PATIENCE, |h| {
        !h.app().connect_server.open
            && h.app().browser().active_location().as_ref() == Some(&parent)
            && h.app()
                .browser()
                .focused_entry()
                .is_some_and(|e| e.location == file)
    }));
    assert!(host.run_until(PATIENCE, |_| is_pinned(&parent) && !is_pinned(&file)));

    test_source.mark_mountable("network://smb-nas-share");
    open_menu(&mut host);
    let g = form_gen(&host);
    set_address(&mut host, "network://smb-nas-share");
    click(&mut host, &view::primary_key(g));
    assert!(host.run_until(PATIENCE, |h| !h.app().connect_server.open));
}
