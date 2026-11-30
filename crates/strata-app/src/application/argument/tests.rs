// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::model::Location;
use strata_test_support::{capture_logs, captured_event};

use super::{
    BoxFuture, CONNECTING_DELAY, ProbeOps, active_cancellable, set_connecting_delay, set_probe,
    view::{CANCEL_KEY, RETRY_KEY, STATUS_KEY},
};
use crate::{
    App, commands, error_dialog,
    host::offscreen::Offscreen,
    launch::Initial,
    shell,
    test_support::{
        PATIENCE, folder_of, hosted, hosted_with_source,
        remote::{RemoteFileSource, next_reply, remote_file_entry},
        send_key,
    },
};

const MODULE: &str = "application::argument::tests";

fn find_by_key<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    if node["key"].as_str() == Some(key) {
        return Some(node);
    }
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if let Some(found) = find_by_key(child, key) {
            return Some(found);
        }
    }
    None
}

fn status_node(host: &Offscreen) -> Option<Value> {
    let tree = host.tree();
    find_by_key(&tree, STATUS_KEY).cloned()
}

fn click_key(host: &mut Offscreen, key: &str) {
    let elements = host.runtime().elements();
    let drawn = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key} is drawn"));
    let [x, y, w, h] = drawn.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
}

fn selected(host: &Offscreen) -> Vec<Location> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|entry| entry.location)
        .collect()
}

type MountReplies = Rc<RefCell<Vec<gio::MountOperationResult>>>;

struct StallingMountProbe {
    replies: MountReplies,
    mount_started: Rc<Cell<bool>>,
}

impl StallingMountProbe {
    fn new() -> (Rc<Self>, MountReplies, Rc<Cell<bool>>) {
        let replies = Rc::new(RefCell::new(Vec::new()));
        let mount_started = Rc::new(Cell::new(false));
        let probe = Rc::new(Self {
            replies: Rc::clone(&replies),
            mount_started: Rc::clone(&mount_started),
        });
        (probe, replies, mount_started)
    }
}

impl ProbeOps for StallingMountProbe {
    fn query_type(&self, _: &gio::File) -> BoxFuture<Result<gio::FileType, glib::Error>> {
        Box::pin(async {
            Err(glib::Error::new(
                gio::IOErrorEnum::NotMounted,
                "Location is not mounted",
            ))
        })
    }

    fn is_symlink(&self, _: &gio::File) -> BoxFuture<bool> {
        Box::pin(async { false })
    }

    fn mount_enclosing_volume(
        &self,
        _: &gio::File,
        operation: &gio::MountOperation,
    ) -> BoxFuture<Result<(), glib::Error>> {
        self.mount_started.set(true);
        let replies = Rc::clone(&self.replies);
        operation.connect_reply(move |_, reply| replies.borrow_mut().push(reply));
        let reply = next_reply(operation);
        Box::pin(async move {
            let _ = reply.await;
            std::future::pending().await
        })
    }
}

struct UnmountedRemoteFileProbe {
    source: RemoteFileSource,
    parent_uri: String,
    mounted: Rc<Cell<bool>>,
    query_calls: Rc<Cell<usize>>,
    mount_calls: Rc<Cell<usize>>,
}

impl ProbeOps for UnmountedRemoteFileProbe {
    fn query_type(&self, _: &gio::File) -> BoxFuture<Result<gio::FileType, glib::Error>> {
        self.query_calls.set(self.query_calls.get() + 1);
        let mounted = self.mounted.get();
        Box::pin(async move {
            if mounted {
                Ok(gio::FileType::Regular)
            } else {
                Err(glib::Error::new(
                    gio::IOErrorEnum::NotMounted,
                    "Not mounted",
                ))
            }
        })
    }

    fn is_symlink(&self, _: &gio::File) -> BoxFuture<bool> {
        Box::pin(async { false })
    }

    fn mount_enclosing_volume(
        &self,
        _: &gio::File,
        _: &gio::MountOperation,
    ) -> BoxFuture<Result<(), glib::Error>> {
        self.mount_calls.set(self.mount_calls.get() + 1);
        self.mounted.set(true);
        self.source.mark_mounted(&self.parent_uri);
        Box::pin(async { Ok(()) })
    }
}

struct AuthenticatingRemoteProbe {
    source: RemoteFileSource,
    parent_uri: String,
    mounted: Rc<Cell<bool>>,
    seen_password: Rc<RefCell<Option<String>>>,
}

impl ProbeOps for AuthenticatingRemoteProbe {
    fn query_type(&self, _: &gio::File) -> BoxFuture<Result<gio::FileType, glib::Error>> {
        let mounted = self.mounted.get();
        Box::pin(async move {
            if mounted {
                Ok(gio::FileType::Regular)
            } else {
                Err(glib::Error::new(
                    gio::IOErrorEnum::NotMounted,
                    "Not mounted",
                ))
            }
        })
    }

    fn is_symlink(&self, _: &gio::File) -> BoxFuture<bool> {
        Box::pin(async { false })
    }

    fn mount_enclosing_volume(
        &self,
        _: &gio::File,
        operation: &gio::MountOperation,
    ) -> BoxFuture<Result<(), glib::Error>> {
        let reply = next_reply(operation);
        let flags = gio::AskPasswordFlags::NEED_PASSWORD;
        operation.emit_by_name::<()>(
            "ask-password",
            &[&"Enter password for files.example", &"alice", &"", &flags],
        );
        let op = operation.clone();
        let source = self.source.clone();
        let parent_uri = self.parent_uri.clone();
        let mounted = Rc::clone(&self.mounted);
        let seen_password = Rc::clone(&self.seen_password);
        Box::pin(async move {
            match reply.await {
                gio::MountOperationResult::Handled => {
                    seen_password.replace(op.password().map(String::from));
                    mounted.set(true);
                    source.mark_mounted(&parent_uri);
                    Ok(())
                }
                _ => Err(glib::Error::new(gio::IOErrorEnum::FailedHandled, "Aborted")),
            }
        })
    }
}

struct FailingProbe {
    message: String,
}

impl ProbeOps for FailingProbe {
    fn query_type(&self, _: &gio::File) -> BoxFuture<Result<gio::FileType, glib::Error>> {
        let message = self.message.clone();
        Box::pin(async move {
            Err(glib::Error::new(
                gio::IOErrorEnum::HostUnreachable,
                &message,
            ))
        })
    }

    fn is_symlink(&self, _: &gio::File) -> BoxFuture<bool> {
        Box::pin(async { false })
    }

    fn mount_enclosing_volume(
        &self,
        _: &gio::File,
        _: &gio::MountOperation,
    ) -> BoxFuture<Result<(), glib::Error>> {
        Box::pin(async {
            Err(glib::Error::new(
                gio::IOErrorEnum::HostUnreachable,
                "unreachable",
            ))
        })
    }
}

#[test]
fn slow_mount_shows_connecting_overlay_and_cancel_navigates_to_home() {
    hosted(
        MODULE,
        "slow_mount_shows_connecting_overlay_and_cancel_navigates_to_home",
        |mut host| {
            let (probe, replies, mount_started) = StallingMountProbe::new();
            host.runtime()
                .update(move |app, _| set_probe(app, Some(probe)));

            host.start(Initial::Argument(Location::uri(
                "sftp://slow.example/share/file.txt",
            )));
            assert!(
                host.run_until(PATIENCE, |_| mount_started.get()),
                "mount attempt started"
            );
            let cancellable = active_cancellable(host.app()).expect("active cancellable");
            let generation = host.app().browser().navigation_generation();

            host.run_until(Duration::from_millis(120), |_| false);
            assert!(
                status_node(&host).is_none(),
                "connecting overlay stays hidden before CONNECTING_DELAY"
            );

            assert!(
                host.run_until(CONNECTING_DELAY + Duration::from_secs(2), |h| {
                    status_node(h).is_some()
                }),
                "connecting overlay appeared after CONNECTING_DELAY"
            );
            let status = status_node(&host).expect("connecting status");
            assert_eq!(status["role"].as_str(), Some("status"));
            assert_eq!(status["name"].as_str(), Some("Connecting to location…"));
            let cancel = find_by_key(&status, CANCEL_KEY).expect("Cancel button");
            assert_eq!(cancel["role"].as_str(), Some("button"));
            assert_eq!(cancel["name"].as_str(), Some("Cancel"));

            click_key(&mut host, CANCEL_KEY);

            let home = Location::local(crate::launch::home_directory());
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&home)),
                "Cancel navigated to Home, got {:?}",
                host.app().location()
            );
            assert!(cancellable.is_cancelled(), "Cancel aborted the cancellable");
            assert_eq!(
                *replies.borrow(),
                vec![gio::MountOperationResult::Aborted],
                "Cancel aborted the mount operation"
            );
            assert!(host.app().browser().navigation_generation() > generation);
            assert!(status_node(&host).is_none(), "connecting overlay cleared");
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn missing_directory_shows_inline_unavailable_overlay_and_retry_opens_it_after_creation() {
    hosted(
        MODULE,
        "missing_directory_shows_inline_unavailable_overlay_and_retry_opens_it_after_creation",
        |mut host| {
            let root = tempfile::tempdir().expect("fixture");
            let missing = root.path().join("restored-folder");
            let location = Location::local(&missing);

            host.start(Initial::Argument(location.clone()));
            assert!(
                host.run_until(PATIENCE, |h| status_node(h).is_some()),
                "inline unavailable overlay appeared"
            );

            let expected_label = format!(
                "The requested location is unavailable\n{}",
                location.display_path()
            );
            let status = status_node(&host).expect("unavailable status");
            assert_eq!(status["role"].as_str(), Some("status"));
            assert_eq!(status["name"].as_str(), Some(expected_label.as_str()));
            let retry = find_by_key(&status, RETRY_KEY).expect("Retry button");
            assert_eq!(retry["role"].as_str(), Some("button"));
            assert_eq!(retry["name"].as_str(), Some("Retry"));
            assert_eq!(
                error_dialog::shown_details(host.app()),
                None,
                "no modal error dialog for unavailable startup argument"
            );

            // Fast failure must stay on Retry past CONNECTING_DELAY (no connecting spinner).
            host.run_until(CONNECTING_DELAY + Duration::from_millis(150), |_| false);
            let after_delay = status_node(&host).expect("still unavailable");
            assert!(find_by_key(&after_delay, RETRY_KEY).is_some());
            assert!(find_by_key(&after_delay, CANCEL_KEY).is_none());

            std::fs::create_dir(&missing).expect("create missing directory");
            click_key(&mut host, RETRY_KEY);

            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&location)),
                "Retry opened restored directory, got {:?}",
                host.app().location()
            );
            assert!(status_node(&host).is_none(), "overlay cleared after Retry");
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn missing_file_retry_reveals_restored_file_in_parent() {
    hosted(
        MODULE,
        "missing_file_retry_reveals_restored_file_in_parent",
        |mut host| {
            let root = tempfile::tempdir().expect("fixture");
            let restored = root.path().join("restored.txt");
            let file_location = Location::local(&restored);
            let parent_location = Location::local(root.path());

            host.start(Initial::Argument(file_location.clone()));
            assert!(
                host.run_until(PATIENCE, |h| status_node(h).is_some()),
                "inline unavailable overlay appeared"
            );

            std::fs::write(&restored, b"restored").expect("create file");
            click_key(&mut host, RETRY_KEY);

            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().location() == Some(&parent_location)
                        && selected(h) == vec![file_location.clone()]
                }),
                "Retry revealed restored file in parent, got {:?} selected {:?}",
                host.app().location(),
                selected(&host)
            );
            assert!(status_node(&host).is_none());
        },
    );
}

#[test]
fn unmounted_remote_file_uri_mounts_enclosing_volume_and_reveals_file_in_parent() {
    let source = RemoteFileSource::new();
    let parent_uri = "sftp://files.example/share";
    let file_uri = "sftp://files.example/share/report.txt";
    let parent_location = Location::uri(parent_uri);
    let file_location = Location::uri(file_uri);
    source.set_listing(
        parent_uri,
        vec![remote_file_entry(file_location.clone(), "report.txt")],
    );

    let probe_source = source.clone();
    hosted_with_source(
        MODULE,
        "unmounted_remote_file_uri_mounts_enclosing_volume_and_reveals_file_in_parent",
        move || Rc::new(source),
        move |mut host| {
            let query_calls = Rc::new(Cell::new(0));
            let mount_calls = Rc::new(Cell::new(0));
            let probe = Rc::new(UnmountedRemoteFileProbe {
                source: probe_source,
                parent_uri: parent_uri.to_owned(),
                mounted: Rc::new(Cell::new(false)),
                query_calls: Rc::clone(&query_calls),
                mount_calls: Rc::clone(&mount_calls),
            });
            host.runtime()
                .update(move |app, _| set_probe(app, Some(probe)));

            host.start(Initial::Argument(file_location.clone()));

            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().location() == Some(&parent_location)
                        && selected(h) == vec![file_location.clone()]
                }),
                "unmounted remote file revealed in parent, got {:?} selected {:?}",
                host.app().location(),
                selected(&host)
            );
            assert_eq!(mount_calls.get(), 1, "enclosing volume mounted once");
            assert_eq!(query_calls.get(), 2, "probe retried after mount");
            assert!(status_node(&host).is_none());
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn unavailable_remote_target_redacts_credentials_in_logs_and_overlay() {
    hosted(
        MODULE,
        "unavailable_remote_target_redacts_credentials_in_logs_and_overlay",
        |mut host| {
            let probe = Rc::new(FailingProbe {
                message:
                    "Could not connect to sftp://alice:s3cret@example.invalid/file?token=abc#frag"
                        .to_owned(),
            });
            host.runtime()
                .update(move |app, _| set_probe(app, Some(probe)));

            let location = Location::uri("sftp://alice:s3cret@example.invalid/file?token=abc#frag");
            let logs = capture_logs(|| {
                host.start(Initial::Argument(location));
                assert!(
                    host.run_until(PATIENCE, |h| status_node(h).is_some()),
                    "unavailable overlay appeared"
                );
            });

            let warning = captured_event(&logs, "target location unavailable");
            assert_eq!(warning.split_whitespace().next(), Some("WARN"));
            assert!(
                warning.contains("sftp://example.invalid/file"),
                "diagnostic path missing: {warning}"
            );
            for secret in ["alice", "s3cret", "token", "frag"] {
                assert!(!logs.contains(secret), "{secret} leaked in logs:\n{logs}");
            }

            let status = status_node(&host).expect("unavailable status");
            let label = status["name"].as_str().expect("status label");
            assert!(label.starts_with("The requested location is unavailable\n"));
            assert!(!label.contains("s3cret"), "password leaked in UI: {label}");
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn navigating_away_cancels_in_flight_request_and_clears_overlay() {
    hosted(
        MODULE,
        "navigating_away_cancels_in_flight_request_and_clears_overlay",
        |mut host| {
            let folder_a = folder_of(&["alpha.txt"]);
            let folder_b = folder_of(&["beta.txt"]);
            let folder_c = folder_of(&["gamma.txt"]);
            let loc_a = Location::local(folder_a.path());
            let loc_b = Location::local(folder_b.path());
            let loc_c = Location::local(folder_c.path());

            let start_slow = |host: &mut Offscreen| {
                let (probe, replies, started) = StallingMountProbe::new();
                host.runtime().update(move |app, _| {
                    set_connecting_delay(app, Some(Duration::from_millis(20)));
                    set_probe(app, Some(probe));
                });
                host.start(Initial::Argument(Location::uri(
                    "sftp://slow.example/share/item",
                )));
                assert!(
                    host.run_until(PATIENCE, |h| started.get() && status_node(h).is_some()),
                    "connecting overlay shown"
                );
                let cancellable = active_cancellable(host.app()).expect("active cancellable");
                (cancellable, replies)
            };

            // 1. Direct / sidebar-style navigation cancels in-flight request and clears overlay.
            let (cancellable, replies) = start_slow(&mut host);
            let target_a = loc_a.clone();
            host.runtime()
                .update(move |app, _| app.browser.navigate_location(target_a, true));
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&loc_a)));
            assert!(cancellable.is_cancelled());
            assert_eq!(*replies.borrow(), vec![gio::MountOperationResult::Aborted]);
            assert!(status_node(&host).is_none());

            // 2. Location bar submission cancels in-flight request and clears overlay.
            let (cancellable, replies) = start_slow(&mut host);
            host.runtime().update(|app: &mut App, tx| {
                commands::run(app, "location", commands::On::Focus, tx);
            });
            host.step_virtual(0.0);
            for ch in folder_b.path().to_string_lossy().chars() {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(ch.to_string()),
                        mods: Mods::default(),
                    },
                );
            }
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&loc_b)));
            assert!(cancellable.is_cancelled());
            assert_eq!(*replies.borrow(), vec![gio::MountOperationResult::Aborted]);
            assert!(status_node(&host).is_none());

            // 3. History back cancels in-flight request and clears overlay.
            let (cancellable, replies) = start_slow(&mut host);
            host.runtime().update(|app: &mut App, tx| {
                commands::run(app, "history-back", commands::On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&loc_a)));
            assert!(cancellable.is_cancelled());
            assert_eq!(*replies.borrow(), vec![gio::MountOperationResult::Aborted]);
            assert!(status_node(&host).is_none());

            // 4. Switching tabs isolates the connecting overlay to its own tab while keeping
            //    the parked tab's request alive; returning to the tab restores its overlay.
            let (cancellable, replies) = start_slow(&mut host);
            let first_tab = shell::tabs::shown_tab(host.app());
            let target_c = loc_c.clone();
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(target_c), 1, tx);
            });
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&loc_c)));
            assert!(
                !cancellable.is_cancelled(),
                "parking a tab keeps its in-flight request alive"
            );
            assert!(replies.borrow().is_empty());
            assert!(
                status_node(&host).is_none(),
                "the newly shown tab does not show the parked tab's connecting overlay"
            );

            // Switching back to the original tab shows its connecting overlay again.
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, first_tab, tx);
            });
            host.step_virtual(0.0);
            assert!(
                status_node(&host).is_some(),
                "returning to the original tab restores its connecting overlay"
            );

            // 5. Closing a tab with an in-flight request aborts it cleanly.
            let closing_tab = shell::tabs::shown_tab(host.app());
            host.runtime().update(move |app, tx| {
                shell::tabs::close(app, closing_tab, tx);
            });
            host.step_virtual(0.0);
            assert!(cancellable.is_cancelled());
            assert_eq!(*replies.borrow(), vec![gio::MountOperationResult::Aborted]);
            assert!(status_node(&host).is_none());

            // 6. Navigating away also clears an inline unavailable overlay.
            host.runtime().update(|app, _| set_probe(app, None));
            let missing = folder_a.path().join("does-not-exist");
            host.start(Initial::Argument(Location::local(&missing)));
            assert!(host.run_until(PATIENCE, |h| status_node(h).is_some()));
            let target_b = loc_b.clone();
            host.runtime()
                .update(move |app, _| app.browser.navigate_location(target_b, true));
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&loc_b)));
            assert!(status_node(&host).is_none());
        },
    );
}

#[test]
fn unmounted_remote_mount_uses_mount_prompts_to_authenticate_and_reveal() {
    let source = RemoteFileSource::new();
    let parent_uri = "sftp://files.example/private";
    let file_uri = "sftp://files.example/private/secret.txt";
    let parent_location = Location::uri(parent_uri);
    let file_location = Location::uri(file_uri);
    source.set_listing(
        parent_uri,
        vec![remote_file_entry(file_location.clone(), "secret.txt")],
    );

    let probe_source = source.clone();
    hosted_with_source(
        MODULE,
        "unmounted_remote_mount_uses_mount_prompts_to_authenticate_and_reveal",
        move || Rc::new(source),
        move |mut host| {
            let seen_password = Rc::new(RefCell::new(None));
            let probe = Rc::new(AuthenticatingRemoteProbe {
                source: probe_source,
                parent_uri: parent_uri.to_owned(),
                mounted: Rc::new(Cell::new(false)),
                seen_password: Rc::clone(&seen_password),
            });
            host.runtime()
                .update(move |app, _| set_probe(app, Some(probe)));

            host.start(Initial::Argument(file_location.clone()));

            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), "mount-password-dialog").is_some()
                }),
                "mount password prompt opened"
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("hunter2".to_owned()),
                    mods: Mods::default(),
                },
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );

            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().location() == Some(&parent_location)
                        && selected(h) == vec![file_location.clone()]
                }),
                "authenticated mount revealed remote file in parent"
            );
            assert_eq!(seen_password.borrow().as_deref(), Some("hunter2"));
            assert!(status_node(&host).is_none());
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn window_close_aborts_pending_request() {
    hosted(MODULE, "window_close_aborts_pending_request", |mut host| {
        let (probe, replies, started) = StallingMountProbe::new();
        host.runtime()
            .update(move |app, _| set_probe(app, Some(probe)));
        host.start(Initial::Argument(Location::uri(
            "sftp://slow.example/share/item",
        )));
        assert!(host.run_until(PATIENCE, |_| started.get()));
        let cancellable = active_cancellable(host.app()).expect("active cancellable");

        drop(host);

        assert!(cancellable.is_cancelled());
        assert_eq!(*replies.borrow(), vec![gio::MountOperationResult::Aborted]);
    });
}
