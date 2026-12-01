// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gio::prelude::*;
use rune::PointerButton;
use serde_json::Value;
use strata_core::model::Location;
use strata_fs::adapters::bookmarks;

use super::{act, click_key, keyboard, opened, select};
use crate::{
    application::argument::{
        BoxFuture, CANCEL_KEY, ProbeOps, RETRY_KEY, STATUS_KEY, active_cancellable_for,
        set_window_connecting_delay, set_window_probe,
    },
    commands::{On, Outcome, run},
    error_dialog,
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{close, shown_tab, tab_browser, tabs},
    },
    tab_strip::{named, open_in_background_tab, open_in_new_tab},
    test_support::{
        PATIENCE, fixture, hosted, hosted_with_source,
        remote::{RemoteFileSource, next_reply, remote_file_entry},
        view::idle,
    },
};

const MODULE: &str = "tab_strip::tests::reopen";

pub(super) fn find_by_key<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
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

pub(super) fn status_node(host: &Offscreen) -> Option<Value> {
    let tree = host.tree();
    find_by_key(&tree, STATUS_KEY).cloned()
}

fn middle_click_key(host: &mut Offscreen, key: &str) {
    let elements = host.runtime().elements();
    let drawn = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key} is drawn"));
    let [x, y, w, h] = drawn.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().button_down(cx, cy, PointerButton::Middle);
    host.step_virtual(0.0);
    host.runtime().button_up(cx, cy, PointerButton::Middle);
    host.step_virtual(0.0);
}

fn assert_names_awaited_tab(host: &Offscreen, expected_name: &str) {
    assert_eq!(
        host.app().title(),
        format!("{expected_name} — Strata"),
        "window title names awaited tab"
    );
    let labels: Vec<String> = named(host.app())
        .into_iter()
        .map(|tab| tab.name.into_owned())
        .collect();
    assert!(
        labels.iter().any(|name| name == expected_name),
        "tab strip names tab {expected_name:?}, got {labels:?}"
    );
}

pub(super) struct DelayedRemoteDirProbe {
    pub(super) source: RemoteFileSource,
    pub(super) target_uri: String,
    pub(super) mounted: Rc<Cell<bool>>,
    pub(super) mount_calls: Rc<Cell<usize>>,
    pub(super) mount_delay: Duration,
}

impl ProbeOps for DelayedRemoteDirProbe {
    fn query_type(&self, file: &gio::File) -> BoxFuture<Result<gio::FileType, glib::Error>> {
        let uri = file.uri().to_string();
        if uri.trim_end_matches('/') != self.target_uri.trim_end_matches('/') {
            let file = file.clone();
            return Box::pin(async move {
                file.query_info_future(
                    "standard::type",
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::DEFAULT,
                )
                .await
                .map(|info| info.file_type())
            });
        }
        let mounted = self.mounted.get();
        Box::pin(async move {
            if mounted {
                Ok(gio::FileType::Directory)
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
        let delay = self.mount_delay;
        let mounted = Rc::clone(&self.mounted);
        let source = self.source.clone();
        let target_uri = self.target_uri.clone();
        Box::pin(async move {
            if !delay.is_zero() {
                glib::timeout_future(delay).await;
            }
            mounted.set(true);
            source.mark_mounted(&target_uri);
            Ok(())
        })
    }
}

struct StallingRemoteProbe {
    replies: Rc<RefCell<Vec<gio::MountOperationResult>>>,
    mount_started: Rc<Cell<bool>>,
}

impl ProbeOps for StallingRemoteProbe {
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

#[test]
fn reopening_a_deleted_directory_keeps_a_retryable_tab() {
    hosted(
        MODULE,
        "reopening_a_deleted_directory_keeps_a_retryable_tab",
        |mut host| {
            let root = tempfile::tempdir().expect("reopen fixture");
            let destination_path = root.path().join("destination");
            std::fs::create_dir(&destination_path).expect("destination directory");
            let destination = Location::local(&destination_path);
            opened(&mut host, root.path());

            act(&mut host, |app, tx| {
                open_in_new_tab(app, destination.clone(), tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&destination)
                }),
                "second tab opened destination"
            );
            idle(&mut host);

            assert_eq!(
                act(&mut host, |app, tx| run(app, "tab-close", On::Focus, tx)),
                Outcome::Ran
            );
            assert_eq!(tabs(host.app()).len(), 1);

            std::fs::remove_dir(&destination_path).expect("remove closed directory");
            assert_eq!(
                act(&mut host, |app, tx| run(app, "tab-reopen", On::Focus, tx)),
                Outcome::Ran
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    status_node(h)
                        .as_ref()
                        .and_then(|node| find_by_key(node, RETRY_KEY))
                        .is_some()
                }),
                "reopening deleted directory shows Retry overlay"
            );
            assert_eq!(tabs(host.app()).len(), 2);
            assert_names_awaited_tab(&host, "destination");
            assert_eq!(error_dialog::shown_details(host.app()), None);

            // Closing the unavailable tab pushes its awaited location onto the closed-tab stack.
            assert_eq!(
                act(&mut host, |app, tx| run(app, "tab-close", On::Focus, tx)),
                Outcome::Ran
            );
            assert_eq!(tabs(host.app()).len(), 1);
            assert!(status_node(&host).is_none());

            assert_eq!(
                act(&mut host, |app, tx| run(app, "tab-reopen", On::Focus, tx)),
                Outcome::Ran
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    status_node(h)
                        .as_ref()
                        .and_then(|node| find_by_key(node, RETRY_KEY))
                        .is_some()
                }),
                "closing and reopening an unavailable tab keeps its awaited target"
            );
            assert_names_awaited_tab(&host, "destination");

            std::fs::create_dir(&destination_path).expect("restore directory");
            click_key(&mut host, RETRY_KEY);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&destination)
                }),
                "Retry opens the restored directory"
            );
            assert!(status_node(&host).is_none(), "overlay cleared after Retry");
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn open_in_new_tab_reuses_the_unavailable_overlay_for_a_missing_target() {
    hosted(
        MODULE,
        "open_in_new_tab_reuses_the_unavailable_overlay_for_a_missing_target",
        |mut host| {
            let root = tempfile::tempdir().expect("missing target fixture");
            let missing = root.path().join("missing");
            let missing_loc = Location::local(&missing);
            opened(&mut host, root.path());

            act(&mut host, |app, tx| {
                open_in_new_tab(app, missing_loc.clone(), tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    status_node(h)
                        .as_ref()
                        .and_then(|node| find_by_key(node, RETRY_KEY))
                        .is_some()
                }),
                "a missing target shows the inline Retry overlay"
            );
            let status = status_node(&host).expect("unavailable overlay");
            assert_eq!(
                status["name"].as_str(),
                Some(
                    format!(
                        "The requested location is unavailable\n{}",
                        missing_loc.display_path()
                    )
                    .as_str()
                )
            );
            assert_names_awaited_tab(&host, "missing");
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn middle_clicking_an_unmounted_remote_pin_mounts_and_opens_the_remote_folder() {
    let source = RemoteFileSource::new();
    let share_uri = "sftp://files.example/share";
    let file_uri = "sftp://files.example/share/report.txt";
    let share_location = Location::uri(share_uri);
    source.set_listing(
        share_uri,
        vec![remote_file_entry(Location::uri(file_uri), "report.txt")],
    );

    let probe_source = source.clone();
    hosted_with_source(
        MODULE,
        "middle_clicking_an_unmounted_remote_pin_mounts_and_opens_the_remote_folder",
        move || Rc::new(source),
        move |mut host| {
            let root = fixture();
            opened(&mut host, root.path());

            let pin_line = format!("{share_uri} Remote Share\n");
            glib::MainContext::default().spawn_local(async move {
                let written = bookmarks::update(move |_| Some(pin_line.clone().into_bytes())).await;
                written.expect("bookmarks file written");
            });
            let pin_key = crate::sidebar::pin_key(&share_location);
            assert!(
                host.run_until(PATIENCE, |h| { find_by_key(&h.tree(), &pin_key).is_some() }),
                "remote pin appeared in sidebar"
            );
            idle(&mut host);

            let mount_calls = Rc::new(Cell::new(0));
            let probe = Rc::new(DelayedRemoteDirProbe {
                source: probe_source,
                target_uri: share_uri.to_owned(),
                mounted: Rc::new(Cell::new(false)),
                mount_calls: Rc::clone(&mount_calls),
                mount_delay: Duration::from_millis(60),
            });
            act(&mut host, |app, _| {
                set_window_connecting_delay(app, Some(Duration::from_millis(10)));
                set_window_probe(app, Some(probe));
            });

            middle_click_key(&mut host, &pin_key);
            assert!(
                host.run_until(PATIENCE, |h| {
                    tabs(h.app()).len() == 2
                        && status_node(h)
                            .as_ref()
                            .and_then(|node| find_by_key(node, CANCEL_KEY))
                            .is_some()
                }),
                "middle-clicking unmounted remote pin shows Connecting overlay while mounting"
            );
            assert_names_awaited_tab(&host, "share");

            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&share_location)
                        && h.app()
                            .browser()
                            .entry_at(0, 0)
                            .is_some_and(|entry| entry.display_name == "report.txt")
                }),
                "remote pin mounted and listed its entries in the new tab"
            );
            assert_eq!(mount_calls.get(), 1, "enclosing volume mounted once");
            assert!(status_node(&host).is_none(), "connecting overlay cleared");
            assert_eq!(error_dialog::shown_details(host.app()), None);
        },
    );
}

#[test]
fn background_tab_open_loads_and_overlays_without_clobbering_active_tab() {
    hosted(
        MODULE,
        "background_tab_open_loads_and_overlays_without_clobbering_active_tab",
        |mut host| {
            let folder = fixture();
            let root = folder.path();
            let docs = Location::local(root.join("documents"));
            let missing = Location::local(root.join("missing-bg"));
            opened(&mut host, root);

            let first = shown_tab(host.app());
            let first_title = host.app().title().to_owned();
            let view = shell::view_focus(host.app()).expect("view focus key");
            act(&mut host, |_, tx| tx.focus(view, true));
            assert_eq!(keyboard(&mut host).as_deref(), Some(view));

            // 1. Valid background tab loads without touching active tab's overlay, title, or focus.
            act(&mut host, |app, tx| {
                open_in_background_tab(app, docs.clone(), tabs(app).len(), tx);
            });
            let bg_valid = tabs(host.app())[1];
            assert!(
                host.run_until(PATIENCE, |h| {
                    tab_browser(h.app(), bg_valid).and_then(|b| b.active_location())
                        == Some(docs.clone())
                }),
                "background tab loaded its valid folder"
            );
            assert_eq!(shown_tab(host.app()), first);
            assert_eq!(host.app().title(), first_title);
            assert!(status_node(&host).is_none());
            assert_eq!(keyboard(&mut host).as_deref(), Some(view));

            assert!(act(&mut host, |app, tx| select(app, bg_valid, tx)));
            assert_eq!(host.app().browser().active_location(), Some(docs));
            assert_eq!(host.app().title(), "documents — Strata");
            assert!(status_node(&host).is_none());

            assert!(act(&mut host, |app, tx| select(app, first, tx)));
            assert_eq!(keyboard(&mut host).as_deref(), Some(view));

            // 2. Missing background tab enters Unavailable while parked, never leaking onto active tab.
            act(&mut host, |app, tx| {
                open_in_background_tab(app, missing.clone(), tabs(app).len(), tx);
            });
            let bg_missing = tabs(host.app())[2];
            host.run_until(Duration::from_millis(120), |_| false);
            assert_eq!(shown_tab(host.app()), first);
            assert_eq!(host.app().title(), first_title);
            assert!(
                status_node(&host).is_none(),
                "active tab has no overlay while parked tab is unavailable"
            );
            assert_eq!(keyboard(&mut host).as_deref(), Some(view));

            assert!(act(&mut host, |app, tx| select(app, bg_missing, tx)));
            assert!(
                host.run_until(PATIENCE, |h| {
                    status_node(h)
                        .as_ref()
                        .and_then(|node| find_by_key(node, RETRY_KEY))
                        .is_some()
                }),
                "switching to the parked missing tab shows its inline Retry overlay"
            );
            assert_names_awaited_tab(&host, "missing-bg");

            assert!(act(&mut host, |app, tx| select(app, first, tx)));
            assert!(status_node(&host).is_none());

            // 3. Stalling remote mount in background shows Connecting only on its own tab,
            //    and closing that parked tab aborts its mount cleanly.
            let replies = Rc::new(RefCell::new(Vec::new()));
            let mount_started = Rc::new(Cell::new(false));
            let probe = Rc::new(StallingRemoteProbe {
                replies: Rc::clone(&replies),
                mount_started: Rc::clone(&mount_started),
            });
            act(&mut host, |app, _| {
                set_window_connecting_delay(app, Some(Duration::from_millis(15)));
                set_window_probe(app, Some(probe));
            });

            act(&mut host, |app, tx| {
                open_in_background_tab(
                    app,
                    Location::uri("sftp://slow.example/bg-share"),
                    tabs(app).len(),
                    tx,
                );
            });
            let bg_slow = tabs(host.app())[3];
            assert!(
                host.run_until(PATIENCE, |_| mount_started.get()),
                "background mount started"
            );
            host.run_until(Duration::from_millis(60), |_| false);
            assert_eq!(shown_tab(host.app()), first);
            assert_eq!(host.app().title(), first_title);
            assert!(
                status_node(&host).is_none(),
                "parked connecting overlay does not appear on active tab"
            );

            let cancellable =
                act(&mut host, |app, _| active_cancellable_for(app, bg_slow)).expect("cancellable");
            assert!(!cancellable.is_cancelled());

            assert!(act(&mut host, |app, tx| select(app, bg_slow, tx)));
            assert!(
                host.run_until(PATIENCE, |h| {
                    status_node(h)
                        .as_ref()
                        .and_then(|node| find_by_key(node, CANCEL_KEY))
                        .is_some()
                }),
                "switching to the parked slow tab displays its Connecting overlay"
            );
            assert_names_awaited_tab(&host, "bg-share");

            assert!(act(&mut host, |app, tx| select(app, first, tx)));
            assert!(status_node(&host).is_none());

            assert!(act(&mut host, |app, tx| close(app, bg_slow, tx)));
            assert!(cancellable.is_cancelled());
            assert_eq!(*replies.borrow(), vec![gio::MountOperationResult::Aborted]);
        },
    );
}
