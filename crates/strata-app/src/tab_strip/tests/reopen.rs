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
    node["children"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .find_map(|c| find_by_key(c, key))
}
pub(super) fn status_node(host: &Offscreen) -> Option<Value> {
    find_by_key(&host.tree(), STATUS_KEY).cloned()
}
fn wait_action(host: &mut Offscreen, key: &str) {
    assert!(
        host.run_until(PATIENCE, |h| status_node(h)
            .as_ref()
            .and_then(|n| find_by_key(n, key))
            .is_some()),
        "missing {key}"
    );
}
fn assert_named(host: &Offscreen, expected: &str) {
    assert!(
        host.app().title() == format!("{expected} — Strata")
            && named(host.app()).iter().any(|t| t.name == expected)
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
        if file.uri().trim_end_matches('/') != self.target_uri.trim_end_matches('/') {
            let file = file.clone();
            return Box::pin(async move {
                file.query_info_future(
                    "standard::type",
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::DEFAULT,
                )
                .await
                .map(|i| i.file_type())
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
        let (delay, mounted, src, uri) = (
            self.mount_delay,
            Rc::clone(&self.mounted),
            self.source.clone(),
            self.target_uri.clone(),
        );
        Box::pin(async move {
            if !delay.is_zero() {
                glib::timeout_future(delay).await;
            }
            mounted.set(true);
            src.mark_mounted(&uri);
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
                "Not mounted",
            ))
        })
    }
    fn is_symlink(&self, _: &gio::File) -> BoxFuture<bool> {
        Box::pin(async { false })
    }
    fn mount_enclosing_volume(
        &self,
        _: &gio::File,
        op: &gio::MountOperation,
    ) -> BoxFuture<Result<(), glib::Error>> {
        self.mount_started.set(true);
        let replies = Rc::clone(&self.replies);
        op.connect_reply(move |_, r| replies.borrow_mut().push(r));
        let reply = next_reply(op);
        Box::pin(async move {
            let _ = reply.await;
            std::future::pending().await
        })
    }
}

#[test]
fn reopen_missing_and_background_tab_overlays_isolate_and_abort_cleanly() {
    hosted(
        MODULE,
        "reopen_missing_and_background_tab_overlays_isolate_and_abort_cleanly",
        |mut host| {
            let root = fixture();
            let dest_path = root.path().join("destination");
            std::fs::create_dir(&dest_path).unwrap();
            let (dest, docs, missing) = (
                Location::local(&dest_path),
                Location::local(root.path().join("documents")),
                Location::local(root.path().join("missing-bg")),
            );
            opened(&mut host, root.path());
            let (first, first_title, view) = (
                shown_tab(host.app()),
                host.app().title().to_owned(),
                shell::view_focus(host.app()).unwrap(),
            );
            act(&mut host, |_, tx| tx.focus(view, true));

            // Deleted directory closed -> reopen shows Retry overlay without error dialog; Retry recovers.
            act(&mut host, |app, tx| open_in_new_tab(app, dest.clone(), tx));
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                    == Some(&dest))
            );
            idle(&mut host);
            assert_eq!(
                act(&mut host, |app, tx| run(app, "tab-close", On::Focus, tx)),
                Outcome::Ran
            );
            std::fs::remove_dir(&dest_path).unwrap();
            assert_eq!(
                act(&mut host, |app, tx| run(app, "tab-reopen", On::Focus, tx)),
                Outcome::Ran
            );
            wait_action(&mut host, RETRY_KEY);
            assert_named(&host, "destination");
            assert_eq!(error_dialog::shown_details(host.app()), None);
            std::fs::create_dir(&dest_path).unwrap();
            click_key(&mut host, RETRY_KEY);
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                    == Some(&dest)
                    && status_node(h).is_none())
            );
            assert_eq!(
                act(&mut host, |app, tx| run(app, "tab-close", On::Focus, tx)),
                Outcome::Ran
            );
            assert_eq!(shown_tab(host.app()), first);

            // Valid & missing background tabs load/overlay without clobbering active tab or focus.
            act(&mut host, |app, tx| {
                open_in_background_tab(app, docs.clone(), tabs(app).len(), tx);
                open_in_background_tab(app, missing.clone(), tabs(app).len(), tx);
            });
            let (bg_valid, bg_missing) = (tabs(host.app())[1], tabs(host.app())[2]);
            assert!(host.run_until(PATIENCE, |h| {
                tab_browser(h.app(), bg_valid).and_then(|b| b.active_location())
                    == Some(docs.clone())
            }));
            host.run_until(Duration::from_millis(80), |_| false);
            assert!(
                shown_tab(host.app()) == first
                    && host.app().title() == first_title
                    && status_node(&host).is_none()
                    && keyboard(&mut host).as_deref() == Some(view)
            );

            assert!(act(&mut host, |app, tx| select(app, bg_missing, tx)));
            wait_action(&mut host, RETRY_KEY);
            assert_named(&host, "missing-bg");
            assert!(
                act(&mut host, |app, tx| select(app, first, tx)) && status_node(&host).is_none()
            );

            // Stalling remote mount in background shows Connecting only on its own tab and aborts on close.
            let (replies, started) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
            let probe = Rc::new(StallingRemoteProbe {
                replies: Rc::clone(&replies),
                mount_started: Rc::clone(&started),
            });
            act(&mut host, |app, tx| {
                set_window_connecting_delay(app, Some(Duration::from_millis(15)));
                set_window_probe(app, Some(probe));
                open_in_background_tab(
                    app,
                    Location::uri("sftp://slow.example/bg-share"),
                    tabs(app).len(),
                    tx,
                );
            });
            let bg_slow = tabs(host.app())[3];
            assert!(host.run_until(PATIENCE, |_| started.get()));
            host.run_until(Duration::from_millis(60), |_| false);
            assert!(shown_tab(host.app()) == first && status_node(&host).is_none());

            let cancel = act(&mut host, |app, _| active_cancellable_for(app, bg_slow)).unwrap();
            assert!(act(&mut host, |app, tx| select(app, bg_slow, tx)));
            wait_action(&mut host, CANCEL_KEY);
            assert_named(&host, "bg-share");
            assert!(act(&mut host, |app, tx| select(app, first, tx)));
            assert!(act(&mut host, |app, tx| close(app, bg_slow, tx)));
            assert!(
                cancel.is_cancelled()
                    && *replies.borrow() == vec![gio::MountOperationResult::Aborted]
            );
        },
    );
}

#[test]
fn middle_clicking_an_unmounted_remote_pin_mounts_and_opens_the_remote_folder() {
    let source = RemoteFileSource::new();
    let (share_uri, share_loc) = (
        "sftp://files.example/share",
        Location::uri("sftp://files.example/share"),
    );
    source.set_listing(
        share_uri,
        vec![remote_file_entry(
            Location::uri("sftp://files.example/share/report.txt"),
            "report.txt",
        )],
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
                bookmarks::update(move |_| Some(pin_line.clone().into_bytes()))
                    .await
                    .unwrap();
            });
            let pin_key = crate::sidebar::pin_key(&share_loc);
            assert!(host.run_until(PATIENCE, |h| find_by_key(&h.tree(), &pin_key).is_some()));
            idle(&mut host);

            let mount_calls = Rc::new(Cell::new(0));
            let probe = Rc::new(DelayedRemoteDirProbe {
                source: probe_source,
                target_uri: share_uri.into(),
                mounted: Rc::new(Cell::new(false)),
                mount_calls: Rc::clone(&mount_calls),
                mount_delay: Duration::from_millis(60),
            });
            act(&mut host, |app, _| {
                set_window_connecting_delay(app, Some(Duration::from_millis(10)));
                set_window_probe(app, Some(probe));
            });

            let [x, y, w, h] = host
                .runtime()
                .elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(pin_key.as_str()))
                .unwrap()
                .visible;
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            host.runtime().pointer_move(cx, cy);
            host.runtime().button_down(cx, cy, PointerButton::Middle);
            host.step_virtual(0.0);
            host.runtime().button_up(cx, cy, PointerButton::Middle);
            host.step_virtual(0.0);

            wait_action(&mut host, CANCEL_KEY);
            assert!(tabs(host.app()).len() == 2);
            assert_named(&host, "share");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&share_loc)
                    && h.app()
                        .browser()
                        .entry_at(0, 0)
                        .is_some_and(|e| e.display_name == "report.txt")
            }));
            assert!(
                mount_calls.get() == 1
                    && status_node(&host).is_none()
                    && error_dialog::shown_details(host.app()).is_none()
            );
        },
    );
}
