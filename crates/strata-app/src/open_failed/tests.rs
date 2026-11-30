// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    os::unix::fs::PermissionsExt,
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::model::Location;
use strata_fs::services::{LocationValidationError, MountStrategy};

use super::{MountRunner, has_pending_credentials, set_mount_runner, set_pending_credentials};
use crate::{
    App, commands, connect_server,
    host::offscreen::Offscreen,
    mount_prompts::operation::{
        MountPromptDetails, credentials_from_location_input, show_retry_prompt,
    },
    shell,
    test_support::{
        PATIENCE, folder_of, hosted, hosted_with_source,
        remote::{RemoteFileSource, next_reply, remote_directory_entry, remote_file_entry},
        send_key,
        view::idle,
    },
};

const MODULE: &str = "open_failed::tests";

/// The first dialog in the tree: its name, and the names of the labels in it.
fn dialog(node: &Value) -> Option<(String, Vec<String>)> {
    if node["role"] == "dialog" {
        let mut labels = Vec::new();
        collect_labels(node, &mut labels);
        return Some((node["name"].as_str().unwrap_or_default().to_owned(), labels));
    }
    let children = node["children"].as_array().map_or(&[][..], Vec::as_slice);
    children.iter().find_map(dialog)
}

fn collect_labels(node: &Value, labels: &mut Vec<String>) {
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if child["role"] == "label" {
            labels.push(child["name"].as_str().unwrap_or_default().to_owned());
        }
        collect_labels(child, labels);
    }
}

/// A folder holding `blocked`, which nobody may read, listed in the window.
fn with_blocked(host: &mut Offscreen) -> (tempfile::TempDir, Location) {
    let folder = folder_of(&["note.txt"]);
    let blocked = folder.path().join("blocked");
    std::fs::create_dir(&blocked).expect("the folder");
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    host.app().open(Location::local(folder.path()));
    let listed =
        |host: &Offscreen| host.app().browser().with_column_entries(0, <[_]>::len) == Some(2);
    assert!(host.run_until(PATIENCE, listed), "the folder's listing");
    while host.turn() {}
    (folder, Location::local(blocked))
}

fn shown(host: &mut Offscreen) -> (String, Vec<String>) {
    let opened = host.run_until(PATIENCE, |host| dialog(&host.tree()).is_some());
    assert!(opened, "no dialog");
    dialog(&host.tree()).expect("the dialog")
}

fn closes_on_return(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        },
    );
    let closed = host.run_until(PATIENCE, |host| dialog(&host.tree()).is_none());
    assert!(closed, "the dialog stayed");
}

fn unblock(blocked: &Location) {
    let path = blocked.native_path().expect("a path");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[test]
fn a_folder_refused_from_the_listing_and_a_path_refused_are_reported() {
    hosted(
        MODULE,
        "a_folder_refused_from_the_listing_and_a_path_refused_are_reported",
        |mut host| {
            let (folder, blocked) = with_blocked(&mut host);

            let locked = |host: &Offscreen| {
                let entries = host.app().browser().with_column_entries(0, |entries| {
                    entries.iter().position(|entry| entry.is_locked_folder())
                });
                entries.flatten()
            };
            assert!(
                host.run_until(PATIENCE, |host| locked(host).is_some()),
                "the fill"
            );
            let position = locked(&host).expect("the locked folder");
            host.runtime()
                .update(move |app: &mut App, _| app.browser.activate(0, position));
            let (title, labels) = shown(&mut host);
            assert_eq!(title, "Unable to open directory");
            assert!(
                labels
                    .iter()
                    .any(|label| label.contains("do not have permission")),
                "the browser's reason: {labels:?}"
            );
            closes_on_return(&mut host);

            // A path that names nothing is refused once the browser has looked.
            let missing = folder.path().join("missing").display().to_string();
            host.runtime().update(move |app: &mut App, _| {
                let opened = app.browser.clone().navigate_input_located(&missing, None);
                assert!(opened.is_ok(), "refused before it was looked at");
            });
            let (title, _) = shown(&mut host);
            assert_eq!(title, "Unable to open location");
            closes_on_return(&mut host);
            unblock(&blocked);
        },
    );
}

#[test]
fn unmounted_and_mountable_locations_mount_and_open_on_success() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "unmounted_and_mountable_locations_mount_and_open_on_success",
        move || Rc::new(source),
        move |mut host| {
            let calls: Rc<RefCell<Vec<(String, MountStrategy)>>> = Rc::default();
            let recorded = Rc::clone(&calls);
            let mount_source = test_source.clone();
            let runner: MountRunner = Rc::new(move |location, strategy, _op| {
                let uri = location.uri_value().unwrap_or_default().to_owned();
                recorded.borrow_mut().push((uri.clone(), strategy));
                mount_source.mark_mounted(&uri);
                Box::pin(async { Ok(None) })
            });
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            // Part 1: NotMounted navigated by path mounts with EnclosingVolume and opens.
            let docs = Location::uri("smb://nas.example/docs");
            host.runtime().update({
                let docs = docs.clone();
                move |app, _| app.browser.navigate_location(docs, true)
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&docs)
                }),
                "mounted smb share should open"
            );
            assert!(dialog(&host.tree()).is_none(), "no error dialog on success");

            // Part 2: Mountable descended from a listing mounts with Mountable and descends.
            let media_uri = "smb://nas.example/media";
            let media = Location::uri(media_uri);
            test_source.mark_mounted("network:///");
            test_source.mark_mountable(media_uri);
            test_source.set_listing(
                "network:///",
                vec![remote_directory_entry(media_uri, "media")],
            );
            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("network:///"), true)
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().with_column_entries(0, <[_]>::len) == Some(1)
            }));
            host.runtime().update(|app, _| app.browser.activate(0, 0));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(1).as_ref() == Some(&media)
                }),
                "mountable entry should mount and descend into column 1"
            );
            assert_eq!(
                calls.borrow().as_slice(),
                &[
                    (
                        "smb://nas.example/docs".to_owned(),
                        MountStrategy::EnclosingVolume
                    ),
                    (media_uri.to_owned(), MountStrategy::Mountable),
                ]
            );
        },
    );
}

fn auth_retry_runner(
    source: RemoteFileSource,
    received: Rc<RefCell<Option<(String, String)>>>,
) -> MountRunner {
    let attempts = Rc::new(Cell::new(0usize));
    Rc::new(move |location, _strategy, op| {
        let attempt = attempts.get() + 1;
        attempts.set(attempt);
        let uri = location.uri_value().unwrap_or_default().to_owned();
        let source = source.clone();
        let received = Rc::clone(&received);
        Box::pin(async move {
            if uri.ends_with("/cancel-me") || attempt == 1 {
                return Err(glib::Error::new(
                    gio::IOErrorEnum::PermissionDenied,
                    "Authentication failed",
                ));
            }
            let reply = next_reply(&op);
            let flags = gio::AskPasswordFlags::NEED_USERNAME | gio::AskPasswordFlags::NEED_PASSWORD;
            op.emit_by_name::<()>("ask-password", &[&"Enter credentials", &"", &"", &flags]);
            assert_eq!(reply.await, gio::MountOperationResult::Handled);
            received.replace(Some((
                op.username().map(String::from).unwrap_or_default(),
                op.password().map(String::from).unwrap_or_default(),
            )));
            source.mark_mounted(&uri);
            Ok(None)
        })
    })
}

#[test]
fn mount_auth_failure_retries_with_prompted_credentials_and_cancel_stays_quiet() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "mount_auth_failure_retries_with_prompted_credentials_and_cancel_stays_quiet",
        move || Rc::new(source),
        move |mut host| {
            let folder = folder_of(&["note.txt"]);
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));

            let received: Rc<RefCell<Option<(String, String)>>> = Rc::default();
            let runner = auth_retry_runner(test_source, Rc::clone(&received));
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            let private = Location::uri("smb://nas.example/private");
            host.runtime().update({
                let private = private.clone();
                move |app, _| app.browser.navigate_location(private, true)
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.password_form().is_some()
            }));
            host.runtime().update(|app, _| {
                let form = app
                    .mount_prompts
                    .prompt
                    .password_form_mut()
                    .expect("password form");
                form.user.text = "bob".into();
                form.secret.text = "pw123".into();
            });
            host.turn();
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&private)
            }));
            assert_eq!(
                received.borrow().as_ref(),
                Some(&("bob".to_owned(), "pw123".to_owned()))
            );

            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("smb://nas.example/cancel-me"), true)
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.password_form().is_some()
            }));
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            assert!(host.run_until(PATIENCE, |h| !h.app().mount_prompts.prompt.is_open()));
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none());
        },
    );
}

#[test]
fn mount_transport_failure_shows_error_dialog_and_cancel_is_quiet() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "mount_transport_failure_shows_error_dialog_and_cancel_is_quiet",
        move || Rc::new(source),
        move |mut host| {
            let folder = folder_of(&["note.txt"]);
            let start = Location::local(folder.path());
            host.app().open(start.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&start)
            }));

            let runner: MountRunner = Rc::new(|location, _strategy, _op| {
                let uri = location.uri_value().unwrap_or_default().to_owned();
                Box::pin(async move {
                    if uri.contains("cancelled") {
                        Err(glib::Error::new(gio::IOErrorEnum::Cancelled, "Cancelled"))
                    } else {
                        Err(glib::Error::new(
                            gio::IOErrorEnum::HostNotFound,
                            "Name or service not known",
                        ))
                    }
                })
            });
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("sftp://missing.invalid/home"), true)
            });
            let (title, labels) = shown(&mut host);
            assert_eq!(title, "Unable to connect");
            assert!(
                labels.iter().any(|l| l.contains("couldn’t be found")),
                "transport guidance: {labels:?}"
            );
            closes_on_return(&mut host);

            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("sftp://cancelled.invalid/home"), true)
            });
            idle(&mut host);
            assert!(
                dialog(&host.tree()).is_none(),
                "cancel must not open dialog"
            );
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&start)
            );
        },
    );
}

fn redirect_or_stuck_runner(
    source: RemoteFileSource,
    attempts: Rc<RefCell<Vec<String>>>,
) -> MountRunner {
    Rc::new(move |location, _strategy, _op| {
        let uri = location.uri_value().unwrap_or_default().to_owned();
        attempts.borrow_mut().push(uri.clone());
        let resolved = match uri.as_str() {
            "network://smb-nas-media" => {
                source.mark_mounted("smb://nas.example/media");
                Some(Location::uri("smb://nas.example/media"))
            }
            "network://smb-nas-docs" => {
                source.mark_mounted("smb://nas.example/docs");
                Some(Location::uri("smb://nas.example/docs"))
            }
            _ => None,
        };
        Box::pin(async move { Ok(resolved) })
    })
}

fn setup_network_listing(host: &mut Offscreen, source: &RemoteFileSource) {
    source.mark_mounted("network:///");
    source.mark_mountable("network://smb-nas-media");
    source.mark_mountable("network://smb-nas-docs");
    source.mark_mountable("network://smb-stuck");
    source.set_listing(
        "network:///",
        vec![
            remote_directory_entry("network://smb-nas-media", "media"),
            remote_directory_entry("network://smb-stuck", "stuck"),
        ],
    );
    host.runtime().update(|app, _| {
        app.browser
            .navigate_location(Location::uri("network:///"), true)
    });
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().with_column_entries(0, <[_]>::len) == Some(2)
    }));
}

#[test]
fn mountable_redirects_to_resolved_target_and_guards_against_remount_loops() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "mountable_redirects_to_resolved_target_and_guards_against_remount_loops",
        move || Rc::new(source),
        move |mut host| {
            let attempts: Rc<RefCell<Vec<String>>> = Rc::default();
            let runner = redirect_or_stuck_runner(test_source.clone(), Rc::clone(&attempts));
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));
            setup_network_listing(&mut host, &test_source);

            host.runtime().update(|app, _| app.browser.activate(0, 0));
            let resolved_media = Location::uri("smb://nas.example/media");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(1).as_ref() == Some(&resolved_media)
            }));

            host.runtime().update(|app, _| app.browser.activate(0, 1));
            let (title, labels) = shown(&mut host);
            assert_eq!(title, "Unable to open directory");
            assert!(labels.iter().any(|l| l.contains("mounted first")));
            closes_on_return(&mut host);

            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("network://smb-nas-docs"), true)
            });
            let resolved_docs = Location::uri("smb://nas.example/docs");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&resolved_docs)
            }));

            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("smb://nas.example/stuck"), true)
            });
            let (title, labels) = shown(&mut host);
            assert_eq!(title, "Unable to open location");
            assert!(labels.iter().any(|l| l.contains("not mounted")));
            closes_on_return(&mut host);

            // A later user retry after unmounting gets a new generation and mounts again.
            test_source.mark_unmounted("smb://nas.example/docs");
            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("network://smb-nas-docs"), true)
            });
            assert!(host.run_until(PATIENCE, |h| {
                attempts.borrow().len() == 5
                    && h.app().browser().active_location().as_ref() == Some(&resolved_docs)
            }));

            assert_eq!(
                attempts.borrow().as_slice(),
                &[
                    "network://smb-nas-media",
                    "network://smb-stuck",
                    "network://smb-nas-docs",
                    "smb://nas.example/stuck",
                    "network://smb-nas-docs",
                ]
            );
        },
    );
}

fn hanging_prompt_runner(dropped_flag: Rc<Cell<bool>>) -> MountRunner {
    Rc::new(move |_location, _strategy, op| {
        let flag = Rc::clone(&dropped_flag);
        Box::pin(async move {
            struct DropFlag(Rc<Cell<bool>>);
            impl Drop for DropFlag {
                fn drop(&mut self) {
                    self.0.set(true);
                }
            }
            let _guard = DropFlag(flag);
            let flags = gio::AskPasswordFlags::NEED_PASSWORD;
            op.emit_by_name::<()>("ask-password", &[&"Password required", &"", &"", &flags]);
            std::future::pending::<()>().await;
            unreachable!()
        })
    })
}

fn failing_auth_runner() -> MountRunner {
    Rc::new(|_location, _strategy, _op| {
        Box::pin(async {
            Err(glib::Error::new(
                gio::IOErrorEnum::PermissionDenied,
                "Authentication failed",
            ))
        })
    })
}

#[test]
fn navigating_away_cancels_in_flight_non_connect_mount_and_withdraws_prompt() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "navigating_away_cancels_in_flight_non_connect_mount_and_withdraws_prompt",
        move || Rc::new(source),
        move |mut host| {
            let folder = folder_of(&["note.txt"]);
            let local = Location::local(folder.path());
            let dropped = Rc::new(Cell::new(false));
            let runner = hanging_prompt_runner(Rc::clone(&dropped));
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("sftp://hang.invalid/home"), true)
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.password_form().is_some()
            }));

            host.app().open(local.clone());
            assert!(host.run_until(PATIENCE, |h| {
                dropped.get()
                    && !h.app().mount_prompts.prompt.is_open()
                    && h.app().browser().active_location().as_ref() == Some(&local)
            }));
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none());

            // Navigating away while a post-failure auth-retry prompt is open withdraws it too.
            let retry_runner = failing_auth_runner();
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(retry_runner)));
            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("smb://nas.example/private"), true)
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.password_form().is_some()
            }));
            let other = folder_of(&["other.txt"]);
            let other_loc = Location::local(other.path());
            host.app().open(other_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().mount_prompts.prompt.is_open()
                    && h.app().browser().active_location().as_ref() == Some(&other_loc)
            }));
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none());
        },
    );
}

fn missing_reveal_source(share_uri: &str, missing_uri: &str) -> RemoteFileSource {
    let source = RemoteFileSource::new();
    let notes_uri = format!("{share_uri}/notes.txt");
    source.mark_mounted(share_uri);
    source.set_listing(
        share_uri,
        vec![remote_file_entry(Location::uri(&notes_uri), "notes.txt")],
    );
    source.set_validation_error(
        &Location::uri(missing_uri),
        LocationValidationError::NotDirectory,
    );
    source
}

fn assert_reveal_failed_shown(host: &mut Offscreen, expected_uri: &str) {
    let (title, labels) = shown(host);
    assert_eq!(title, "Unable to select file");
    let expected = format!("{expected_uri} is not available in the loaded folder.");
    assert!(
        labels.iter().any(|label| label == &expected),
        "reveal failure detail: {labels:?}"
    );
}

#[test]
fn location_reveal_failed_on_parked_tab_survives_queue_outrun_until_shown() {
    let share_uri = "smb://nas.example/share";
    let vanish_uri = "smb://nas.example/share/vanish.txt";
    let source = missing_reveal_source(share_uri, vanish_uri);

    hosted_with_source(
        MODULE,
        "location_reveal_failed_on_parked_tab_survives_queue_outrun_until_shown",
        move || Rc::new(source),
        move |mut host| {
            let first_dir = folder_of(&["a.txt"]);
            let second_dir = folder_of(&["b.txt"]);
            let first_loc = Location::local(first_dir.path());
            let second_loc = Location::local(second_dir.path());
            host.app().open(first_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&first_loc)
            }));
            idle(&mut host);

            let first_tab = shell::tabs::shown_tab(host.app());
            let second_tab_loc = second_loc.clone();
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(second_tab_loc), 1, tx);
            });
            assert!(host.run_until(PATIENCE, |h| {
                shell::tabs::shown_tab(h.app()) != first_tab
                    && h.app().browser().active_location().as_ref() == Some(&second_loc)
            }));
            idle(&mut host);

            // Queue a reveal failure on the parked first tab, then outrun its event queue.
            host.runtime().update(move |app, _| {
                let parked = shell::tabs::tab_browser(app, first_tab)
                    .expect("parked tab browser")
                    .clone();
                assert!(parked.navigate_input_located(vanish_uri, None).is_ok());
                for _ in 0..(shell::tabs::HELD_EVENTS * 2) {
                    parked.toggle_hidden();
                }
            });
            idle(&mut host);
            assert!(
                shell::tabs::parked_outran(host.app(), first_tab),
                "parked tab event queue must outrun to verify Source::Outcome retention"
            );
            assert!(
                dialog(&host.tree()).is_none(),
                "active tab must not show a parked tab's reveal failure dialog"
            );

            // Switching back to the first tab still replays the held reveal failure dialog.
            host.runtime().update(move |app, tx| {
                assert!(shell::tabs::show(app, first_tab, tx));
            });
            assert_reveal_failed_shown(&mut host, vanish_uri);
            closes_on_return(&mut host);
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&Location::uri(share_uri))
            );
            assert_eq!(
                host.app().browser().with_column_entries(0, <[_]>::len),
                Some(1)
            );
        },
    );
}

#[test]
fn location_reveal_failed_clears_matching_credentials_and_preserves_unrelated_ones() {
    let share_uri = "smb://alice@nas.example/share";
    let vanish_uri = "smb://alice@nas.example/share/vanish.txt";
    let source = missing_reveal_source(share_uri, vanish_uri);

    hosted_with_source(
        MODULE,
        "location_reveal_failed_clears_matching_credentials_and_preserves_unrelated_ones",
        move || Rc::new(source),
        move |mut host| {
            let share = Location::uri(share_uri);
            host.app().open(share.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&share)
            }));
            idle(&mut host);

            let (_, matching_creds) =
                credentials_from_location_input("smb://alice:secret@nas.example/share/vanish.txt")
                    .expect("matching credentials");
            let (_, unrelated_creds) =
                credentials_from_location_input("smb://bob:secret@other.example/vault")
                    .expect("unrelated credentials");
            assert!(matching_creds.is_some() && unrelated_creds.is_some());

            // In-place reveal failure clears pending credentials matching the failed target.
            host.runtime().update(move |app, _| {
                set_pending_credentials(app, Location::uri(vanish_uri), matching_creds);
                assert!(
                    app.browser
                        .clone()
                        .navigate_input_located(vanish_uri, None)
                        .is_ok()
                );
            });
            assert_reveal_failed_shown(&mut host, vanish_uri);
            assert!(!has_pending_credentials(host.app()));
            closes_on_return(&mut host);

            // In-place reveal failure preserves pending credentials for an unrelated target.
            let unrelated_target = Location::uri("smb://bob@other.example/vault");
            host.runtime().update(move |app, _| {
                set_pending_credentials(app, unrelated_target, unrelated_creds);
                assert!(
                    app.browser
                        .clone()
                        .navigate_input_located(vanish_uri, None)
                        .is_ok()
                );
            });
            assert_reveal_failed_shown(&mut host, vanish_uri);
            assert!(has_pending_credentials(host.app()));
            closes_on_return(&mut host);
        },
    );
}

fn open_connect_server_auth_retry_prompt(host: &mut Offscreen, uri: &str) {
    host.runtime().update(|app, tx| {
        commands::run(app, "connect-to-server", commands::On::Focus, tx);
    });
    assert!(host.app().connect_server.is_open());
    idle(host);
    send_key(
        host,
        KeyEvent {
            key: Key::Text(uri.to_owned()),
            mods: Mods::default(),
        },
    );
    idle(host);
    send_key(
        host,
        KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        },
    );
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().mount_prompts.prompt.password_form().is_some()
        }),
        "auth retry prompt should open for {uri}"
    );
}

#[test]
fn connect_to_server_auth_retry_prompt_withdraws_on_cancel_waiting_and_reset() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "connect_to_server_auth_retry_prompt_withdraws_on_cancel_waiting_and_reset",
        move || Rc::new(source),
        move |mut host| {
            let start_dir = folder_of(&["start.txt"]);
            let start_loc = Location::local(start_dir.path());
            host.app().open(start_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&start_loc)
            }));
            let runner = failing_auth_runner();
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            // Cancelling the Connect-to-Server attempt withdraws its open auth-retry prompt.
            open_connect_server_auth_retry_prompt(&mut host, "smb://nas.example/private");
            host.runtime()
                .update(|app, _| connect_server::cancel_waiting(app));
            assert!(host.run_until(PATIENCE, |h| !h.app().mount_prompts.prompt.is_open()));
            host.runtime().update(|app, _| connect_server::cancel(app));
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none());

            // A navigation reset while the auth-retry prompt is open withdraws it too.
            open_connect_server_auth_retry_prompt(&mut host, "smb://nas.example/private");
            let other_dir = folder_of(&["other.txt"]);
            let other_loc = Location::local(other_dir.path());
            host.app().open(other_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().mount_prompts.prompt.is_open()
                    && h.app().browser().active_location().as_ref() == Some(&other_loc)
            }));
            host.runtime().update(|app, _| connect_server::cancel(app));
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none());
        },
    );
}

fn open_tab_with_runner(
    host: &mut Offscreen,
    location: Location,
    at: usize,
) -> crate::slots::TabKey {
    let key = Rc::new(Cell::new(None));
    let capture = Rc::clone(&key);
    let expected = location.clone();
    host.runtime().update(move |app, tx| {
        let tab = shell::tabs::open(app, Some(location), at, tx);
        set_mount_runner(app, Some(failing_auth_runner()));
        capture.set(Some(tab));
    });
    let tab = key.get().expect("opened tab key");
    assert!(host.run_until(PATIENCE, |h| {
        shell::tabs::shown_tab(h.app()) == tab
            && h.app().browser().active_location().as_ref() == Some(&expected)
    }));
    idle(host);
    tab
}

fn has_prompt_for(host: &Offscreen, needle: &str) -> bool {
    dialog(&host.tree())
        .is_some_and(|(_, labels)| labels.iter().any(|label| label.contains(needle)))
}

fn setup_two_tabs_on_first(
    host: &mut Offscreen,
    first_loc: &Location,
    second_loc: &Location,
) -> (crate::slots::TabKey, crate::slots::TabKey) {
    host.runtime().update(|app, _| app.look.animations = false);
    host.app().open(first_loc.clone());
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(first_loc)
    }));
    host.runtime()
        .update(|app, _| set_mount_runner(app, Some(failing_auth_runner())));
    let first_tab = shell::tabs::shown_tab(host.app());
    let second_tab = open_tab_with_runner(host, second_loc.clone(), 1);
    host.runtime().update(move |app, tx| {
        assert!(shell::tabs::show(app, first_tab, tx));
    });
    assert!(host.run_until(PATIENCE, |h| shell::tabs::shown_tab(h.app()) == first_tab));
    idle(host);
    (first_tab, second_tab)
}

#[test]
fn connect_to_server_auth_retry_prompt_withdraws_on_active_tab_close() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "connect_to_server_auth_retry_prompt_withdraws_on_active_tab_close",
        move || Rc::new(source),
        move |mut host| {
            let first_dir = folder_of(&["a.txt"]);
            let second_dir = folder_of(&["b.txt"]);
            let first_loc = Location::local(first_dir.path());
            let second_loc = Location::local(second_dir.path());
            let (first_tab, second_tab) =
                setup_two_tabs_on_first(&mut host, &first_loc, &second_loc);

            open_connect_server_auth_retry_prompt(&mut host, "smb://nas.example/active-close");
            host.runtime().update(move |app, tx| {
                assert!(shell::tabs::close(app, first_tab, tx));
            });
            assert!(host.run_until(PATIENCE, |h| {
                shell::tabs::shown_tab(h.app()) == second_tab
                    && !h.app().mount_prompts.prompt.is_open()
                    && h.app().browser().active_location().as_ref() == Some(&second_loc)
            }));
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none());
        },
    );
}

#[test]
fn connect_to_server_auth_retry_prompt_withdraws_on_parked_tab_close() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "connect_to_server_auth_retry_prompt_withdraws_on_parked_tab_close",
        move || Rc::new(source),
        move |mut host| {
            let first_dir = folder_of(&["a.txt"]);
            let second_dir = folder_of(&["b.txt"]);
            let first_loc = Location::local(first_dir.path());
            let second_loc = Location::local(second_dir.path());
            let (first_tab, second_tab) =
                setup_two_tabs_on_first(&mut host, &first_loc, &second_loc);

            open_connect_server_auth_retry_prompt(&mut host, "smb://nas.example/parked-close");
            host.runtime().update(move |app, tx| {
                assert!(shell::tabs::show(app, second_tab, tx));
                assert!(shell::tabs::close(app, first_tab, tx));
            });
            assert!(host.run_until(PATIENCE, |h| {
                shell::tabs::shown_tab(h.app()) == second_tab
                    && !h.app().mount_prompts.prompt.is_open()
                    && h.app().browser().active_location().as_ref() == Some(&second_loc)
            }));
            idle(&mut host);
            assert!(dialog(&host.tree()).is_none());
        },
    );
}

#[test]
fn closing_parked_tab_does_not_withdraw_unrelated_tabs_active_prompt() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "closing_parked_tab_does_not_withdraw_unrelated_tabs_active_prompt",
        move || Rc::new(source),
        move |mut host| {
            let first_dir = folder_of(&["a.txt"]);
            let second_dir = folder_of(&["b.txt"]);
            let first_loc = Location::local(first_dir.path());
            let second_loc = Location::local(second_dir.path());
            let (first_tab, second_tab) =
                setup_two_tabs_on_first(&mut host, &first_loc, &second_loc);

            open_connect_server_auth_retry_prompt(&mut host, "smb://nas.example/superseded");
            host.runtime().update(move |app, tx| {
                assert!(shell::tabs::show(app, second_tab, tx));
                let details =
                    MountPromptDetails::fallback(&Location::uri("smb://nas.example/tab-two"));
                show_retry_prompt(app, &details, None, |_| {}, || {});
            });
            assert!(host.run_until(PATIENCE, |h| has_prompt_for(h, "tab-two")));
            host.runtime().update(move |app, tx| {
                assert!(shell::tabs::close(app, first_tab, tx));
            });
            idle(&mut host);
            assert!(has_prompt_for(&host, "tab-two"));
            assert_eq!(shell::tabs::shown_tab(host.app()), second_tab);
        },
    );
}

type MountResult = Result<Option<Location>, glib::Error>;
type MountGateState = (Option<MountResult>, Option<std::task::Waker>);

struct MountGate {
    inner: Rc<RefCell<MountGateState>>,
}

impl Clone for MountGate {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl Default for MountGate {
    fn default() -> Self {
        Self {
            inner: Rc::new(RefCell::new((None, None))),
        }
    }
}

impl MountGate {
    fn complete(&self, value: Result<Option<Location>, glib::Error>) {
        let waker = {
            let mut state = self.inner.borrow_mut();
            state.0 = Some(value);
            state.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    async fn wait(self) -> Result<Option<Location>, glib::Error> {
        std::future::poll_fn(|cx| {
            let mut state = self.inner.borrow_mut();
            if let Some(value) = state.0.take() {
                std::task::Poll::Ready(value)
            } else {
                state.1 = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        })
        .await
    }
}

fn find_key<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    if node["key"] == key {
        return Some(node);
    }
    let children = node["children"].as_array().map_or(&[][..], Vec::as_slice);
    children.iter().find_map(|child| find_key(child, key))
}

fn header_activity(tree: &Value) -> Option<&Value> {
    let header = find_key(tree, "header")?;
    find_key(header, shell::ACTIVITY_KEY)
}

#[test]
fn non_dialog_remote_mounts_show_connecting_header_activity_and_clear_on_finish_error_and_cancel() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "non_dialog_remote_mounts_show_connecting_header_activity_and_clear_on_finish_error_and_cancel",
        move || Rc::new(source),
        move |mut host| {
            let active_gate: Rc<RefCell<Option<MountGate>>> = Rc::default();
            let runner_gate = Rc::clone(&active_gate);
            let mount_source = test_source.clone();
            let runner: MountRunner = Rc::new(move |location, _strategy, _op| {
                let uri = location.uri_value().unwrap_or_default().to_owned();
                let gate = MountGate::default();
                *runner_gate.borrow_mut() = Some(gate.clone());
                let mount_source = mount_source.clone();
                Box::pin(async move {
                    let result = gate.wait().await;
                    if result.is_ok() {
                        mount_source.mark_mounted(&uri);
                    }
                    result
                })
            });
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            // Case 1: completion clears the header spinner and opens the location.
            let docs = Location::uri("smb://nas.example/docs");
            test_source.set_listing(
                "smb://nas.example/docs",
                vec![remote_file_entry(
                    Location::uri("smb://nas.example/docs/readme.txt"),
                    "readme.txt",
                )],
            );
            host.runtime().update({
                let docs = docs.clone();
                move |app, _| app.browser.navigate_location(docs, true)
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    header_activity(&h.tree()).is_some() && active_gate.borrow().is_some()
                }),
                "header spinner should appear while non-dialog mount is pending"
            );
            let tree = host.tree();
            let spinner = header_activity(&tree).expect("header activity");
            assert_eq!(spinner["role"], "progress-indicator");
            assert_eq!(spinner["name"], "Connecting…");
            assert_eq!(spinner["description"], "Connecting…");
            active_gate
                .borrow_mut()
                .take()
                .expect("pending gate")
                .complete(Ok(None));
            assert!(
                host.run_until(PATIENCE, |h| {
                    header_activity(&h.tree()).is_none()
                        && h.app().browser().active_location().as_ref() == Some(&docs)
                }),
                "header spinner should clear on mount success"
            );

            // Case 2: failure clears the header spinner and reports the error.
            let broken = Location::uri("smb://nas.example/broken");
            host.runtime().update(move |app, _| {
                app.browser.navigate_location(broken, true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                header_activity(&h.tree()).is_some() && active_gate.borrow().is_some()
            }));
            active_gate
                .borrow_mut()
                .take()
                .expect("pending gate")
                .complete(Err(glib::Error::new(
                    gio::IOErrorEnum::HostUnreachable,
                    "Host unreachable",
                )));
            assert!(
                host.run_until(PATIENCE, |h| {
                    header_activity(&h.tree()).is_none() && dialog(&h.tree()).is_some()
                }),
                "header spinner should clear on mount error"
            );
            closes_on_return(&mut host);

            // Case 3: cancellation clears the header spinner.
            let slow = Location::uri("smb://nas.example/slow");
            host.runtime().update(move |app, _| {
                app.browser.navigate_location(slow, true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                header_activity(&h.tree()).is_some() && active_gate.borrow().is_some()
            }));
            host.runtime().update(|app, _| {
                let _ = super::cancel_active_mount(app);
            });
            assert!(
                host.run_until(PATIENCE, |h| header_activity(&h.tree()).is_none()),
                "header spinner should clear on mount cancel"
            );
        },
    );
}

#[test]
fn connect_to_server_mount_does_not_show_duplicate_header_activity() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "connect_to_server_mount_does_not_show_duplicate_header_activity",
        move || Rc::new(source),
        move |mut host| {
            let start_dir = folder_of(&["start.txt"]);
            let start_loc = Location::local(start_dir.path());
            host.app().open(start_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&start_loc)
            }));
            idle(&mut host);

            let active_gate: Rc<RefCell<Option<MountGate>>> = Rc::default();
            let runner_gate = Rc::clone(&active_gate);
            let mount_source = test_source.clone();
            let runner: MountRunner = Rc::new(move |location, _strategy, _op| {
                let uri = location.uri_value().unwrap_or_default().to_owned();
                let gate = MountGate::default();
                *runner_gate.borrow_mut() = Some(gate.clone());
                let mount_source = mount_source.clone();
                Box::pin(async move {
                    let result = gate.wait().await;
                    if result.is_ok() {
                        mount_source.mark_mounted(&uri);
                    }
                    result
                })
            });
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));

            host.runtime().update(|app, tx| {
                commands::run(app, "connect-to-server", commands::On::Focus, tx);
            });
            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("smb://nas.example/dialog".to_owned()),
                    mods: Mods::default(),
                },
            );
            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            assert!(
                host.run_until(PATIENCE, |_| active_gate.borrow().is_some()),
                "Connect to Server mount runner should be in flight"
            );
            idle(&mut host);
            assert!(
                header_activity(&host.tree()).is_none(),
                "Connect to Server owns its own Connecting… indicator and must not show the header spinner"
            );
            active_gate
                .borrow_mut()
                .take()
                .expect("pending gate")
                .complete(Ok(None));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location()
                    == Some(Location::uri("smb://nas.example/dialog"))
            }));
        },
    );
}
