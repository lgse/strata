// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    os::unix::fs::PermissionsExt,
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, KeyEvent};
use serde_json::Value;
use strata_core::model::Location;
use strata_fs::services::{LocationValidationError, MountStrategy};

use super::{MountRunner, has_pending_credentials, set_mount_runner, set_pending_credentials};
use crate::{
    App, commands,
    host::offscreen::Offscreen,
    mount_prompts::{
        operation::{MountPromptDetails, credentials_from_location_input, show_retry_prompt},
        tests::{click_key, wait_key},
    },
    shell,
    slots::TabKey,
    test_support::{
        PATIENCE, folder_of, hosted, hosted_with_source,
        remote::{RemoteFileSource, next_reply, remote_directory_entry, remote_file_entry},
        send_key,
        view::idle,
    },
};

const MODULE: &str = "open_failed::tests";

fn dialog(node: &Value) -> Option<(String, Vec<String>)> {
    if node["role"] == "dialog" {
        fn labels(n: &Value, out: &mut Vec<String>) {
            for c in n["children"].as_array().map_or(&[][..], Vec::as_slice) {
                if c["role"] == "label" {
                    out.push(c["name"].as_str().unwrap_or_default().to_owned());
                }
                labels(c, out);
            }
        }
        let mut out = Vec::new();
        labels(node, &mut out);
        return Some((node["name"].as_str().unwrap_or_default().to_owned(), out));
    }
    node["children"].as_array()?.iter().find_map(dialog)
}

#[track_caller]
fn shown(host: &mut Offscreen) -> (String, Vec<String>) {
    assert!(
        host.run_until(PATIENCE, |h| dialog(&h.tree()).is_some()),
        "no dialog"
    );
    dialog(&host.tree()).expect("dialog")
}

#[track_caller]
fn close_dialog(host: &mut Offscreen) {
    send_key(host, KeyEvent::from(Key::Enter));
    assert!(
        host.run_until(PATIENCE, |h| dialog(&h.tree()).is_none()),
        "dialog stayed"
    );
    idle(host);
}

fn navigate(host: &mut Offscreen, loc: Location) {
    host.runtime()
        .update(move |app, _| app.browser.navigate_location(loc, true));
}

fn wait_active(host: &mut Offscreen, expected: &Location) {
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(expected))
    );
}

fn failing_auth_runner() -> MountRunner {
    Rc::new(|_, _, _| {
        Box::pin(async {
            Err(glib::Error::new(
                gio::IOErrorEnum::PermissionDenied,
                "Authentication failed",
            ))
        })
    })
}

fn wait_pw(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| {
        h.app().mount_prompts.prompt.password_form().is_some()
    }));
}

fn open_auth_retry_prompt(host: &mut Offscreen, uri: &str) {
    host.runtime().update(|app, tx| {
        commands::run(app, "connect-to-server", commands::On::Focus, tx);
    });
    idle(host);
    send_key(host, KeyEvent::from(Key::Text(uri.to_owned())));
    idle(host);
    send_key(host, KeyEvent::from(Key::Enter));
    wait_pw(host);
}

#[test]
fn refused_locked_folder_and_missing_path_report_errors() {
    hosted(
        MODULE,
        "refused_locked_folder_and_missing_path_report_errors",
        |mut host| {
            let folder = folder_of(&["note.txt"]);
            let blocked = folder.path().join("blocked");
            std::fs::create_dir(&blocked).expect("blocked");
            std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000))
                .expect("chmod");
            host.app().open(Location::local(folder.path()));
            let locked = |h: &Offscreen| {
                h.app()
                    .browser()
                    .with_column_entries(0, |es| es.iter().position(|e| e.is_locked_folder()))
                    .flatten()
            };
            assert!(host.run_until(PATIENCE, |h| locked(h).is_some()));
            let pos = locked(&host).expect("locked");
            host.runtime()
                .update(move |app: &mut App, _| app.browser.activate(0, pos));
            let (title, labels) = shown(&mut host);
            assert!(
                title == "Unable to open directory"
                    && labels.iter().any(|l| l.contains("do not have permission"))
            );
            close_dialog(&mut host);

            let missing = folder.path().join("missing").display().to_string();
            host.runtime().update(move |app: &mut App, _| {
                assert!(
                    app.browser
                        .clone()
                        .navigate_input_located(&missing, None)
                        .is_ok()
                )
            });
            assert_eq!(shown(&mut host).0, "Unable to open location");
            close_dialog(&mut host);
            std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o755))
                .expect("unblock");
        },
    );
}

#[test]
fn mount_success_auth_retry_transport_error_and_navigate_away_cancellation() {
    let source = RemoteFileSource::new();
    let ts = source.clone();
    hosted_with_source(
        MODULE,
        "mount_success_auth_retry_transport_error_and_navigate_away_cancellation",
        move || Rc::new(source),
        move |host| run_mount_flows(host, ts),
    );
}

fn run_mount_flows(mut host: Offscreen, test_source: RemoteFileSource) {
    let folder = folder_of(&["note.txt"]);
    let start = Location::local(folder.path());
    host.app().open(start.clone());
    wait_active(&mut host, &start);

    // 1. EnclosingVolume & Mountable mount and open.
    let calls: Rc<RefCell<Vec<(String, MountStrategy)>>> = Rc::default();
    let (rec, ms) = (Rc::clone(&calls), test_source.clone());
    let runner: MountRunner = Rc::new(move |loc, strategy, _| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        rec.borrow_mut().push((uri.clone(), strategy));
        ms.mark_mounted(&uri);
        Box::pin(async { Ok(None) })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));

    let docs = Location::uri("smb://nas.example/docs");
    navigate(&mut host, docs.clone());
    wait_active(&mut host, &docs);
    assert!(dialog(&host.tree()).is_none());

    let media_uri = "smb://nas.example/media";
    let media = Location::uri(media_uri);
    test_source.mark_mounted("network:///");
    test_source.mark_mountable(media_uri);
    test_source.set_listing(
        "network:///",
        vec![remote_directory_entry(media_uri, "media")],
    );
    navigate(&mut host, Location::uri("network:///"));
    assert!(host.run_until(
        PATIENCE,
        |h| h.app().browser().with_column_entries(0, <[_]>::len) == Some(1)
    ));
    host.runtime().update(|app, _| app.browser.activate(0, 0));
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().location_at(1).as_ref()
            == Some(&media))
    );
    assert_eq!(
        calls.borrow().as_slice(),
        &[
            (
                "smb://nas.example/docs".into(),
                MountStrategy::EnclosingVolume
            ),
            (media_uri.into(), MountStrategy::Mountable)
        ]
    );

    // 2. Auth failure retries with prompted credentials; Escape cancel stays quiet.
    let received: Rc<RefCell<Option<(String, String)>>> = Rc::default();
    let (rec_auth, ms_auth, attempts) = (
        Rc::clone(&received),
        test_source.clone(),
        Rc::new(Cell::new(0usize)),
    );
    let auth_runner: MountRunner = Rc::new(move |loc, _, op| {
        let n = attempts.get() + 1;
        attempts.set(n);
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        let (src, rec) = (ms_auth.clone(), Rc::clone(&rec_auth));
        Box::pin(async move {
            if uri.ends_with("/cancel-me") || n == 1 {
                return Err(glib::Error::new(
                    gio::IOErrorEnum::PermissionDenied,
                    "Authentication failed",
                ));
            }
            let reply = next_reply(&op);
            let flags = gio::AskPasswordFlags::NEED_USERNAME | gio::AskPasswordFlags::NEED_PASSWORD;
            op.emit_by_name::<()>("ask-password", &[&"Enter credentials", &"", &"", &flags]);
            assert_eq!(reply.await, gio::MountOperationResult::Handled);
            rec.replace(Some((
                op.username().map(String::from).unwrap_or_default(),
                op.password().map(String::from).unwrap_or_default(),
            )));
            src.mark_mounted(&uri);
            Ok(None)
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(auth_runner)));

    let private = Location::uri("smb://nas.example/private");
    navigate(&mut host, private.clone());
    wait_pw(&mut host);
    host.runtime().update(|app, _| {
        let f = app.mount_prompts.prompt.password_form_mut().expect("form");
        f.user.text = "bob".into();
        f.secret.text = "pw123".into();
    });
    host.turn();
    send_key(&mut host, KeyEvent::from(Key::Enter));
    wait_active(&mut host, &private);
    assert_eq!(
        received.borrow().as_ref(),
        Some(&("bob".into(), "pw123".into()))
    );

    navigate(&mut host, Location::uri("smb://nas.example/cancel-me"));
    wait_pw(&mut host);
    send_key(&mut host, KeyEvent::from(Key::Escape));
    assert!(host.run_until(PATIENCE, |h| !h.app().mount_prompts.prompt.is_open()));
    idle(&mut host);
    assert!(dialog(&host.tree()).is_none());

    // 3. Transport failure shows error dialog.
    let err_runner: MountRunner = Rc::new(|_, _, _| {
        Box::pin(async {
            Err(glib::Error::new(
                gio::IOErrorEnum::HostNotFound,
                "Name or service not known",
            ))
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(err_runner)));
    navigate(&mut host, Location::uri("sftp://missing.invalid/home"));
    let (title, labels) = shown(&mut host);
    assert!(title == "Unable to connect" && labels.iter().any(|l| l.contains("couldn’t be found")));
    close_dialog(&mut host);

    // 4. Unencrypted FTP and WebDAV ask before mounting; declining mounts nothing and stays put,
    // accepting covers that endpoint for the session, and TLS schemes never ask.
    let mounted: Rc<RefCell<Vec<String>>> = Rc::default();
    let (rec, ms) = (Rc::clone(&mounted), test_source.clone());
    let plain_runner: MountRunner = Rc::new(move |loc, _, _| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        rec.borrow_mut().push(uri.clone());
        ms.mark_mounted(&uri);
        Box::pin(async { Ok(None) })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(plain_runner)));
    let before = host.app().browser().active_location();
    let plain = Location::uri("ftp://alice@plain.test/pub");
    for accept in [false, true] {
        navigate(&mut host, plain.clone());
        wait_key(&mut host, "mount-question-dialog", true);
        idle(&mut host);
        let (title, labels) = dialog(&host.tree()).expect("warning");
        assert_eq!(title, "Connect without encryption?");
        assert!(labels.iter().any(|l| l == "ftp://plain.test"));
        assert!(!labels.iter().any(|l| l.contains("alice")));
        assert!(mounted.borrow().is_empty());
        if accept {
            click_key(&mut host, "mount-question-primary");
            wait_active(&mut host, &plain);
        } else {
            send_key(&mut host, KeyEvent::from(Key::Escape));
            wait_key(&mut host, "mount-question-dialog", false);
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none() && mounted.borrow().is_empty());
            assert_eq!(host.app().browser().active_location(), before);
        }
    }
    for uri in [
        "ftp://plain.test:21/other",
        "ftps://plain.test/pub",
        "davs://plain.test/share",
    ] {
        let location = Location::uri(uri);
        navigate(&mut host, location.clone());
        wait_active(&mut host, &location);
        assert!(!host.app().mount_prompts.prompt.is_open());
    }
    assert_eq!(mounted.borrow().len(), 4);
    navigate(&mut host, Location::uri("dav://plain.test/share"));
    wait_key(&mut host, "mount-question-dialog", true);
    send_key(&mut host, KeyEvent::from(Key::Escape));
    wait_key(&mut host, "mount-question-dialog", false);

    // 5. Navigating away cancels in-flight mount and withdraws prompt.
    let dropped = Rc::new(Cell::new(false));
    let df = Rc::clone(&dropped);
    let hang_runner: MountRunner = Rc::new(move |_, _, op| {
        let flag = Rc::clone(&df);
        Box::pin(async move {
            struct Guard(Rc<Cell<bool>>);
            impl Drop for Guard {
                fn drop(&mut self) {
                    self.0.set(true);
                }
            }
            let _g = Guard(flag);
            op.emit_by_name::<()>(
                "ask-password",
                &[&"Password", &"", &"", &gio::AskPasswordFlags::NEED_PASSWORD],
            );
            std::future::pending::<()>().await;
            unreachable!()
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(hang_runner)));
    navigate(&mut host, Location::uri("sftp://hang.invalid/home"));
    wait_pw(&mut host);
    host.app().open(start.clone());
    assert!(host.run_until(PATIENCE, |h| {
        dropped.get()
            && !h.app().mount_prompts.prompt.is_open()
            && h.app().browser().active_location().as_ref() == Some(&start)
    }));
}

#[test]
fn a_share_mirrored_while_it_mounts_is_opened_again_once_mounted() {
    let source = RemoteFileSource::new();
    let ts = source.clone();
    hosted_with_source(
        MODULE,
        "a_share_mirrored_while_it_mounts_is_opened_again_once_mounted",
        move || Rc::new(source),
        move |host| run_mirrored_mounts(host, ts),
    );
}

/// Still being listed when it mounts.
const ASKED: &str = "network://smb-asked";
const LATE: &str = "network://smb-late";
/// Never mounts.
const STUCK: &str = "network://smb-stuck";

fn run_mirrored_mounts(mut host: Offscreen, source: RemoteFileSource) {
    // In listed order.
    let shares = [ASKED, LATE, STUCK];
    source.mark_mounted("network:///");
    source.set_listing(
        "network:///",
        shares.map(|uri| remote_directory_entry(uri, uri)).to_vec(),
    );
    for uri in shares {
        let notes = Location::uri(format!("{uri}/notes.txt"));
        source.set_listing(uri, vec![remote_file_entry(notes, "notes.txt")]);
        source.mark_mountable(uri);
    }
    let release = Rc::new(Cell::new(false));
    let (released, mounted) = (Rc::clone(&release), source.clone());
    let runner: MountRunner = Rc::new(move |location, _, _| {
        let (released, mounted) = (Rc::clone(&released), mounted.clone());
        Box::pin(async move {
            while !released.get() {
                glib::timeout_future(std::time::Duration::from_millis(1)).await;
            }
            let uri = location.uri_value().unwrap_or_default();
            if uri != STUCK {
                mounted.mark_mounted(uri);
            }
            Ok(None)
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));
    navigate(&mut host, Location::uri("network:///"));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().with_column_entries(0, <[_]>::len) == Some(shares.len())
    }));

    for (position, uri) in shares.into_iter().enumerate() {
        mount_mirrored(&mut host, &source, &release, (position, uri));
        if uri == STUCK {
            let (_, labels) = shown(&mut host);
            assert!(labels.iter().any(|label| label.contains("mounted first")));
            continue;
        }
        assert!(
            host.run_until(PATIENCE, |h| {
                h.app().browser().with_column_entries(1, <[_]>::len) == Some(1)
            }),
            "{uri} is mounted and still shows its failed column"
        );
    }
}

/// Activates the share, and lets its mount finish once Columns view shows it beside its folder.
fn mount_mirrored(
    host: &mut Offscreen,
    source: &RemoteFileSource,
    release: &Cell<bool>,
    (position, uri): (usize, &str),
) {
    let asked = uri == ASKED;
    release.set(false);
    source.hold_listings(asked);
    host.runtime()
        .update(move |app, _| app.browser.activate(0, position));
    let share = Location::uri(uri);
    assert!(
        host.run_until(PATIENCE, |h| {
            let browser = h.app().browser();
            let column = browser
                .column_snapshot(1)
                .filter(|_| browser.is_open_child(0, &share));
            column.is_some_and(|column| {
                if asked {
                    column.loading
                } else {
                    column.error.is_some()
                }
            })
        }),
        "{uri} was not mirrored while it mounted"
    );
    release.set(true);
    if asked {
        assert!(host.run_until(PATIENCE, |h| {
            let attempt = h.app().open_failed.mounted_attempt.as_ref();
            attempt.is_some_and(|attempt| attempt.locations.contains(&share))
        }));
        source.hold_listings(false);
    }
}

#[test]
fn mountable_redirects_remount_loop_guard_and_parked_reveal_credentials() {
    let share_uri = "smb://alice@nas.example/share";
    let vanish_uri = "smb://alice@nas.example/share/vanish.txt";
    let source = RemoteFileSource::new();
    source.mark_mounted(share_uri);
    source.set_listing(
        share_uri,
        vec![remote_file_entry(
            Location::uri(format!("{share_uri}/notes.txt")),
            "notes.txt",
        )],
    );
    source.set_validation_error(
        &Location::uri(vanish_uri),
        LocationValidationError::NotDirectory,
    );
    let ts = source.clone();
    hosted_with_source(
        MODULE,
        "mountable_redirects_remount_loop_guard_and_parked_reveal_credentials",
        move || Rc::new(source),
        move |host| run_redirects_and_reveal(host, ts, share_uri, vanish_uri),
    );
}

fn run_redirects_and_reveal(
    mut host: Offscreen,
    test_source: RemoteFileSource,
    share_uri: &str,
    vanish_uri: &str,
) {
    host.runtime().update(|app, _| app.look.animations = false);
    idle(&mut host);

    // 1. Mountable redirects, stuck remount loop guard, and unmount->remount recovery.
    let attempts: Rc<RefCell<Vec<String>>> = Rc::default();
    let (rec, ms) = (Rc::clone(&attempts), test_source.clone());
    let runner: MountRunner = Rc::new(move |loc, _, _| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        rec.borrow_mut().push(uri.clone());
        let resolved = (uri == "network://smb-nas-media").then(|| {
            ms.mark_mounted("smb://nas.example/media");
            Location::uri("smb://nas.example/media")
        });
        Box::pin(async move { Ok(resolved) })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));

    test_source.mark_mounted("network:///");
    test_source.mark_mountable("network://smb-nas-media");
    test_source.mark_mountable("network://smb-stuck");
    test_source.set_listing(
        "network:///",
        vec![
            remote_directory_entry("network://smb-nas-media", "media"),
            remote_directory_entry("network://smb-stuck", "stuck"),
        ],
    );
    navigate(&mut host, Location::uri("network:///"));
    assert!(host.run_until(
        PATIENCE,
        |h| h.app().browser().with_column_entries(0, <[_]>::len) == Some(2)
    ));

    let resolved_media = Location::uri("smb://nas.example/media");
    host.runtime().update(|app, _| app.browser.activate(0, 0));
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().location_at(1).as_ref()
            == Some(&resolved_media))
    );

    host.runtime().update(|app, _| app.browser.activate(0, 1));
    let (title, labels) = shown(&mut host);
    assert!(
        title == "Unable to open directory" && labels.iter().any(|l| l.contains("mounted first"))
    );
    close_dialog(&mut host);

    test_source.mark_unmounted("smb://nas.example/media");
    navigate(&mut host, Location::uri("network://smb-nas-media"));
    assert!(host.run_until(PATIENCE, |h| attempts.borrow().len() == 3
        && h.app().browser().active_location().as_ref() == Some(&resolved_media)));

    // 2. Parked tab queue outrun preserves reveal failure; pending credentials are location-scoped.
    let (d1, d2) = (folder_of(&["a.txt"]), folder_of(&["b.txt"]));
    let (l1, l2) = (Location::local(d1.path()), Location::local(d2.path()));
    host.app().open(l1.clone());
    wait_active(&mut host, &l1);
    let first_tab = shell::tabs::shown_tab(host.app());
    let l2o = l2.clone();
    host.runtime().update(move |app, tx| {
        shell::tabs::open(app, Some(l2o), 1, tx);
    });
    wait_active(&mut host, &l2);
    idle(&mut host);

    let v = vanish_uri.to_owned();
    host.runtime().update(move |app, _| {
        let parked = shell::tabs::tab_browser(app, first_tab)
            .expect("parked")
            .clone();
        assert!(parked.navigate_input_located(&v, None).is_ok());
        for _ in 0..(shell::tabs::HELD_EVENTS * 2) {
            parked.toggle_hidden();
        }
    });
    idle(&mut host);
    assert!(shell::tabs::parked_outran(host.app(), first_tab) && dialog(&host.tree()).is_none());

    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::show(app, first_tab, tx)));
    let (title, labels) = shown(&mut host);
    assert!(
        title == "Unable to select file"
            && labels
                .iter()
                .any(|l| l == &format!("{vanish_uri} is not available in the loaded folder."))
    );
    close_dialog(&mut host);
    assert_eq!(
        host.app().browser().active_location(),
        Some(Location::uri(share_uri))
    );

    let (_, m) = credentials_from_location_input("smb://alice:secret@nas.example/share/vanish.txt")
        .expect("m");
    let (_, u) =
        credentials_from_location_input("smb://bob:secret@other.example/vault").expect("u");
    for (loc, cred, keep) in [
        (Location::uri(vanish_uri), m, false),
        (Location::uri("smb://bob@other.example/vault"), u, true),
    ] {
        let v = vanish_uri.to_owned();
        host.runtime().update(move |app, _| {
            set_pending_credentials(app, loc, cred);
            assert!(app.browser.clone().navigate_input_located(&v, None).is_ok());
        });
        assert_eq!(shown(&mut host).0, "Unable to select file");
        assert_eq!(has_pending_credentials(host.app()), keep);
        close_dialog(&mut host);
    }
}

#[test]
fn auth_retry_withdrawal_and_header_connecting_activity() {
    let source = RemoteFileSource::new();
    let ts = source.clone();
    hosted_with_source(
        MODULE,
        "auth_retry_withdrawal_and_header_connecting_activity",
        move || Rc::new(source),
        move |host| run_withdrawal_and_activity(host, ts),
    );
}

fn run_withdrawal_and_activity(mut host: Offscreen, test_source: RemoteFileSource) {
    host.runtime().update(|app, _| app.look.animations = false);
    let (d1, d2) = (folder_of(&["a.txt"]), folder_of(&["b.txt"]));
    let (l1, l2) = (Location::local(d1.path()), Location::local(d2.path()));
    host.app().open(l1.clone());
    wait_active(&mut host, &l1);
    host.runtime()
        .update(|app, _| set_mount_runner(app, Some(failing_auth_runner())));

    // 1. Tab close (active/parked) withdraws owning prompt; unrelated tab prompt stays.
    let open_pair = |h: &mut Offscreen| -> (TabKey, TabKey) {
        let first = shell::tabs::shown_tab(h.app());
        let mut second = first;
        let l2c = l2.clone();
        h.runtime().update(|app, tx| {
            second = shell::tabs::open(app, Some(l2c), 1, tx);
            set_mount_runner(app, Some(failing_auth_runner()));
        });
        assert!(h.run_until(PATIENCE, |h| shell::tabs::shown_tab(h.app()) == second));
        h.runtime()
            .update(move |app, tx| assert!(shell::tabs::show(app, first, tx)));
        assert!(h.run_until(PATIENCE, |h| shell::tabs::shown_tab(h.app()) == first));
        idle(h);
        (first, second)
    };

    let (t1, t2) = open_pair(&mut host);
    open_auth_retry_prompt(&mut host, "smb://nas.example/close-tab");
    host.runtime().update(move |app, tx| {
        assert!(shell::tabs::show(app, t2, tx) && shell::tabs::close(app, t1, tx));
    });
    assert!(
        host.run_until(PATIENCE, |h| shell::tabs::shown_tab(h.app()) == t2
            && !h.app().mount_prompts.prompt.is_open())
    );
    idle(&mut host);

    let (t1, t2) = open_pair(&mut host);
    open_auth_retry_prompt(&mut host, "smb://nas.example/superseded");
    host.runtime().update(move |app, tx| {
        assert!(shell::tabs::show(app, t2, tx));
        let d = MountPromptDetails::fallback(&Location::uri("smb://nas.example/tab-two"));
        let _ = show_retry_prompt(app, &d, None, |_| {}, || {});
    });
    let has_text = |h: &Offscreen, needle: &str| {
        dialog(&h.tree()).is_some_and(|(_, ls)| ls.iter().any(|l| l.contains(needle)))
    };
    idle(&mut host);
    // Queueing preserves tab 1's active prompt until tab 1 closes and withdraws it.
    assert!(has_text(&host, "superseded"));
    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::close(app, t1, tx)));
    assert!(host.run_until(PATIENCE, |h| has_text(h, "tab-two")));
    assert_eq!(shell::tabs::shown_tab(host.app()), t2);
    send_key(&mut host, KeyEvent::from(Key::Escape));
    idle(&mut host);

    // 2. Header connecting spinner shows for non-dialog mounts, clears on finish/cancel, skips Connect to Server.
    type Gate = Rc<RefCell<(bool, Option<std::task::Waker>)>>;
    let active: Rc<RefCell<Option<Gate>>> = Rc::default();
    let (rg, ms) = (Rc::clone(&active), test_source);
    let runner: MountRunner = Rc::new(move |loc, _, _| {
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        let gate: Gate = Rc::default();
        *rg.borrow_mut() = Some(Rc::clone(&gate));
        let ms = ms.clone();
        Box::pin(async move {
            std::future::poll_fn(|cx| {
                let mut s = gate.borrow_mut();
                if s.0 {
                    std::task::Poll::Ready(())
                } else {
                    s.1 = Some(cx.waker().clone());
                    std::task::Poll::Pending
                }
            })
            .await;
            ms.mark_mounted(&uri);
            Ok(None)
        })
    });
    host.runtime()
        .update(move |app, _| set_mount_runner(app, Some(runner)));

    let spinner = |h: &Offscreen| {
        h.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(shell::ACTIVITY_KEY))
    };
    let finish = |g: &Rc<RefCell<Option<Gate>>>| {
        let cell = g.borrow_mut().take().expect("gate");
        let w = {
            let mut s = cell.borrow_mut();
            s.0 = true;
            s.1.take()
        };
        if let Some(w) = w {
            w.wake();
        }
    };

    let docs = Location::uri("smb://nas.example/docs");
    navigate(&mut host, docs.clone());
    assert!(host.run_until(PATIENCE, |h| spinner(h) && active.borrow().is_some()));
    finish(&active);
    assert!(host.run_until(PATIENCE, |h| !spinner(h)
        && h.app().browser().active_location().as_ref() == Some(&docs)));

    host.runtime().update(|app, tx| {
        commands::run(app, "connect-to-server", commands::On::Focus, tx);
    });
    idle(&mut host);
    send_key(
        &mut host,
        KeyEvent::from(Key::Text("smb://nas.example/dialog".into())),
    );
    idle(&mut host);
    send_key(&mut host, KeyEvent::from(Key::Enter));
    assert!(host.run_until(PATIENCE, |_| active.borrow().is_some()));
    idle(&mut host);
    assert!(!spinner(&host));
    finish(&active);
    wait_active(&mut host, &Location::uri("smb://nas.example/dialog"));
}

#[test]
fn columns_mirror_preserves_inflight_mount_and_explicit_descent_cancels_it() {
    let source = RemoteFileSource::new();
    let ts = source.clone();
    hosted_with_source(
        MODULE,
        "columns_mirror_preserves_inflight_mount_and_explicit_descent_cancels_it",
        move || Rc::new(source),
        move |mut host| {
            let root = folder_of(&["file.txt"]);
            let (sub1, sub2) = (root.path().join("sub1"), root.path().join("sub2"));
            std::fs::create_dir(&sub1).unwrap();
            std::fs::create_dir(&sub2).unwrap();
            let (start, loc1, loc2) = (
                Location::local(root.path()),
                Location::local(&sub1),
                Location::local(&sub2),
            );
            host.app().open(start.clone());
            wait_active(&mut host, &start);

            // 1. Moving cursor onto a folder in Columns (`show_child`) does not discard a finishing mount.
            type Gate = Rc<RefCell<(bool, Option<std::task::Waker>)>>;
            let gate: Gate = Rc::default();
            let (g_run, ms) = (Rc::clone(&gate), ts.clone());
            let runner: MountRunner = Rc::new(move |loc, _, _| {
                let uri = loc.uri_value().unwrap_or_default().to_owned();
                let (g, ms) = (Rc::clone(&g_run), ms.clone());
                Box::pin(async move {
                    std::future::poll_fn(|cx| {
                        let mut s = g.borrow_mut();
                        if s.0 {
                            std::task::Poll::Ready(())
                        } else {
                            s.1 = Some(cx.waker().clone());
                            std::task::Poll::Pending
                        }
                    })
                    .await;
                    ms.mark_mounted(&uri);
                    Ok(None)
                })
            });
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            let docs = Location::uri("smb://nas.example/docs");
            navigate(&mut host, docs.clone());
            assert!(host.run_until(PATIENCE, |_| gate.borrow().1.is_some()));

            let mirror_target = loc1.clone();
            host.runtime()
                .update(move |app, _| app.browser.show_child(0, mirror_target));
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().location_at(1).as_ref()
                    == Some(&loc1))
            );

            let waker = {
                let mut s = gate.borrow_mut();
                s.0 = true;
                s.1.take()
            };
            if let Some(w) = waker {
                w.wake();
            }
            wait_active(&mut host, &docs);

            // 2. Explicit `descend` supersedes an in-flight Navigate mount and withdraws its prompt.
            host.app().open(start.clone());
            wait_active(&mut host, &start);
            let dropped = Rc::new(Cell::new(false));
            let df = Rc::clone(&dropped);
            let hang_runner: MountRunner = Rc::new(move |_, _, op| {
                let flag = Rc::clone(&df);
                Box::pin(async move {
                    struct Guard(Rc<Cell<bool>>);
                    impl Drop for Guard {
                        fn drop(&mut self) {
                            self.0.set(true);
                        }
                    }
                    let _g = Guard(flag);
                    op.emit_by_name::<()>(
                        "ask-password",
                        &[&"Password", &"", &"", &gio::AskPasswordFlags::NEED_PASSWORD],
                    );
                    std::future::pending::<()>().await;
                    unreachable!()
                })
            });
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(hang_runner)));
            navigate(&mut host, Location::uri("sftp://hang.invalid/home"));
            wait_pw(&mut host);

            let descend_target = loc2.clone();
            host.runtime()
                .update(move |app, _| app.browser.descend(0, descend_target));
            assert!(host.run_until(PATIENCE, |h| {
                dropped.get()
                    && !h.app().mount_prompts.prompt.is_open()
                    && h.app().browser().active_location().as_ref() == Some(&loc2)
            }));
        },
    );
}

#[test]
fn a_network_folder_that_cannot_open_points_to_the_address_bar() {
    let source = RemoteFileSource::new();
    let network = Location::uri("network:///");
    let share = Location::uri("smb://nas.test/share");
    for location in [&network, &share] {
        source.set_validation_error(
            location,
            LocationValidationError::BackendUnavailable("Backend missing.".into()),
        );
    }
    hosted_with_source(
        MODULE,
        "a_network_folder_that_cannot_open_points_to_the_address_bar",
        move || Rc::new(source),
        move |mut host| {
            for (location, hinted) in [(network, true), (share, false)] {
                navigate(&mut host, location);
                let (title, labels) = shown(&mut host);
                assert_eq!(title, "Unable to open location");
                let said = labels.join("\n");
                assert!(said.contains("Backend missing."), "{said}");
                assert_eq!(said.contains("Ctrl+L"), hinted, "{said}");
                close_dialog(&mut host);
            }
        },
    );
}
