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
type MountReplies = Rc<RefCell<Vec<gio::MountOperationResult>>>;

fn find<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    if node["key"].as_str() == Some(key) {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|c| find(c, key))
}
fn status(host: &Offscreen) -> Option<Value> {
    find(&host.tree(), STATUS_KEY).cloned()
}
fn sel(host: &Offscreen) -> Vec<Location> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|e| e.location)
        .collect()
}
fn click_key(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
}

enum MockProbe {
    Stalling {
        replies: MountReplies,
        started: Rc<Cell<bool>>,
    },
    Unmounted {
        source: RemoteFileSource,
        parent: String,
        mounted: Rc<Cell<bool>>,
        queries: Rc<Cell<usize>>,
        mounts: Rc<Cell<usize>>,
        password: Option<Rc<RefCell<Option<String>>>>,
    },
    Failing(String),
}

impl ProbeOps for MockProbe {
    fn query_type(&self, _: &gio::File) -> BoxFuture<Result<gio::FileType, glib::Error>> {
        match self {
            Self::Stalling { .. } => Box::pin(async {
                Err(glib::Error::new(
                    gio::IOErrorEnum::NotMounted,
                    "Not mounted",
                ))
            }),
            Self::Unmounted {
                mounted, queries, ..
            } => {
                queries.set(queries.get() + 1);
                let ok = mounted.get();
                Box::pin(async move {
                    if ok {
                        Ok(gio::FileType::Regular)
                    } else {
                        Err(glib::Error::new(
                            gio::IOErrorEnum::NotMounted,
                            "Not mounted",
                        ))
                    }
                })
            }
            Self::Failing(msg) => {
                let m = msg.clone();
                Box::pin(
                    async move { Err(glib::Error::new(gio::IOErrorEnum::HostUnreachable, &m)) },
                )
            }
        }
    }
    fn is_symlink(&self, _: &gio::File) -> BoxFuture<bool> {
        Box::pin(async { false })
    }
    fn mount_enclosing_volume(
        &self,
        _: &gio::File,
        op: &gio::MountOperation,
    ) -> BoxFuture<Result<(), glib::Error>> {
        match self {
            Self::Stalling { replies, started } => {
                started.set(true);
                let sink = Rc::clone(replies);
                op.connect_reply(move |_, r| sink.borrow_mut().push(r));
                let reply = next_reply(op);
                Box::pin(async move {
                    let _ = reply.await;
                    std::future::pending().await
                })
            }
            Self::Unmounted {
                source,
                parent,
                mounted,
                mounts,
                password,
                ..
            } => {
                mounts.set(mounts.get() + 1);
                let Some(seen) = password else {
                    mounted.set(true);
                    source.mark_mounted(parent);
                    return Box::pin(async { Ok(()) });
                };
                let reply = next_reply(op);
                op.emit_by_name::<()>(
                    "ask-password",
                    &[
                        &"Enter password",
                        &"alice",
                        &"",
                        &gio::AskPasswordFlags::NEED_PASSWORD,
                    ],
                );
                let (op, src, p, m, s) = (
                    op.clone(),
                    source.clone(),
                    parent.clone(),
                    Rc::clone(mounted),
                    Rc::clone(seen),
                );
                Box::pin(async move {
                    match reply.await {
                        gio::MountOperationResult::Handled => {
                            s.replace(op.password().map(String::from));
                            m.set(true);
                            src.mark_mounted(&p);
                            Ok(())
                        }
                        _ => Err(glib::Error::new(gio::IOErrorEnum::FailedHandled, "Aborted")),
                    }
                })
            }
            Self::Failing(_) => Box::pin(async {
                Err(glib::Error::new(
                    gio::IOErrorEnum::HostUnreachable,
                    "unreachable",
                ))
            }),
        }
    }
}

fn start_slow(host: &mut Offscreen) -> (gio::Cancellable, MountReplies) {
    let (replies, started) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
    let probe = Rc::new(MockProbe::Stalling {
        replies: Rc::clone(&replies),
        started: Rc::clone(&started),
    });
    host.runtime().update(move |app, _| {
        set_connecting_delay(app, Some(Duration::from_millis(20)));
        set_probe(app, Some(probe));
    });
    host.start(Initial::Argument(Location::uri(
        "sftp://slow.example/share/item",
    )));
    assert!(host.run_until(PATIENCE, |h| started.get() && status(h).is_some()));
    (active_cancellable(host.app()).unwrap(), replies)
}
fn assert_aborted(host: &Offscreen, c: &gio::Cancellable, r: &MountReplies) {
    assert!(
        c.is_cancelled()
            && *r.borrow() == [gio::MountOperationResult::Aborted]
            && status(host).is_none()
    );
}

#[test]
fn slow_mount_overlay_cancel_tabs_retry_and_redacted_failures() {
    hosted(
        MODULE,
        "slow_mount_overlay_cancel_tabs_retry_and_redacted_failures",
        |mut host| {
            let (replies, started) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
            let probe = Rc::new(MockProbe::Stalling {
                replies: Rc::clone(&replies),
                started: Rc::clone(&started),
            });
            host.runtime()
                .update(move |app, _| set_probe(app, Some(probe)));
            host.start(Initial::Argument(Location::uri(
                "sftp://slow.example/share/file.txt",
            )));
            assert!(host.run_until(PATIENCE, |_| started.get()));
            let (c, gen0) = (
                active_cancellable(host.app()).unwrap(),
                host.app().browser().navigation_generation(),
            );

            host.run_until(Duration::from_millis(120), |_| false);
            assert!(
                status(&host).is_none()
                    && host.run_until(CONNECTING_DELAY + Duration::from_secs(2), |h| status(h)
                        .is_some())
            );
            let st = status(&host).unwrap();
            assert!(
                st["role"] == "status"
                    && st["name"] == "Connecting to location…"
                    && find(&st, CANCEL_KEY).is_some()
            );

            click_key(&mut host, CANCEL_KEY);
            let home = Location::local(crate::launch::home_directory());
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&home))
                    && host.app().browser().navigation_generation() > gen0
            );
            assert_aborted(&host, &c, &replies);

            let (fa, fb) = (folder_of(&["a.txt"]), folder_of(&["b.txt"]));
            let (la, lb) = (Location::local(fa.path()), Location::local(fb.path()));

            let (c, r) = start_slow(&mut host);
            let ta = la.clone();
            host.runtime()
                .update(move |app, _| app.browser.navigate_location(ta, true));
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&la)));
            assert_aborted(&host, &c, &r);

            let (c, r) = start_slow(&mut host);
            host.runtime().update(|app: &mut App, tx| {
                commands::run(app, "history-back", commands::On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&home)));
            assert_aborted(&host, &c, &r);

            let (c, r) = start_slow(&mut host);
            let (t0, tb) = (shell::tabs::shown_tab(host.app()), lb.clone());
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(tb), 1, tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&lb))
                    && !c.is_cancelled()
                    && status(&host).is_none()
            );
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, t0, tx);
            });
            host.step_virtual(0.0);
            assert!(status(&host).is_some());
            let closing = shell::tabs::shown_tab(host.app());
            host.runtime().update(move |app, tx| {
                shell::tabs::close(app, closing, tx);
            });
            host.step_virtual(0.0);
            assert_aborted(&host, &c, &r);

            host.runtime().update(|app, _| set_probe(app, None));
            let root = tempfile::tempdir().unwrap();
            let (missing, restored) = (
                root.path().join("restored-folder"),
                root.path().join("restored.txt"),
            );
            let (dir_loc, file_loc, parent_loc) = (
                Location::local(&missing),
                Location::local(&restored),
                Location::local(root.path()),
            );

            host.start(Initial::Argument(dir_loc.clone()));
            assert!(host.run_until(PATIENCE, |h| status(h).is_some()));
            std::fs::create_dir(&missing).unwrap();
            click_key(&mut host, RETRY_KEY);
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&dir_loc)
                    && status(h).is_none())
            );

            host.start(Initial::Argument(file_loc.clone()));
            assert!(host.run_until(PATIENCE, |h| status(h).is_some()));
            std::fs::write(&restored, b"restored").unwrap();
            click_key(&mut host, RETRY_KEY);
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&parent_loc)
                    && sel(h) == vec![file_loc.clone()]
                    && status(h).is_none())
            );

            let uri_str = "sftp://alice:s3cret@example.invalid/file?token=abc#frag";
            let probe = Rc::new(MockProbe::Failing(format!(
                "Could not connect to {uri_str}"
            )));
            host.runtime()
                .update(move |app, _| set_probe(app, Some(probe)));
            let logs = capture_logs(|| {
                host.start(Initial::Argument(Location::uri(uri_str)));
                assert!(host.run_until(PATIENCE, |h| status(h).is_some()));
            });
            let warn = captured_event(&logs, "target location unavailable");
            assert!(
                warn.split_whitespace().next() == Some("WARN")
                    && warn.contains("sftp://example.invalid/file")
            );
            assert!(
                ["alice", "s3cret", "token", "frag"]
                    .iter()
                    .all(|s| !logs.contains(s))
                    && !status(&host).unwrap()["name"]
                        .as_str()
                        .unwrap()
                        .contains("s3cret")
            );

            let (c, r) = start_slow(&mut host);
            drop(host);
            assert!(c.is_cancelled() && *r.borrow() == [gio::MountOperationResult::Aborted]);
        },
    );
}

#[test]
fn unresolvable_initial_target_shows_cancelable_overlay_without_retry() {
    hosted(
        MODULE,
        "unresolvable_initial_target_shows_cancelable_overlay_without_retry",
        |mut host| {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("a");
            std::fs::create_dir(&folder).unwrap();
            let (la, home) = (
                Location::local(&folder),
                Location::local(crate::launch::home_directory()),
            );

            host.start(Initial::Unavailable("smb://[usb:001,002]/share".into()));
            assert!(host.run_until(PATIENCE, |h| {
                status(h).is_some_and(|st| {
                    st["name"].as_str()
                        == Some("The requested location is unavailable\nsmb://[usb:001,002]/share")
                })
            }));
            let unres = status(&host).expect("unavailable overlay status");
            assert!(find(&unres, RETRY_KEY).is_none() && find(&unres, CANCEL_KEY).is_some());
            host.runtime().update(super::retry);
            host.step_virtual(0.0);
            assert_eq!(status(&host), Some(unres));
            click_key(&mut host, CANCEL_KEY);
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&home)
                    && status(h).is_none())
            );

            host.start(Initial::Unavailable("smb://[usb:001,002]/share".into()));
            assert!(host.run_until(PATIENCE, |h| status(h).is_some()));
            let ta = la.clone();
            host.runtime()
                .update(move |app, _| app.browser.navigate_location(ta, true));
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&la)
                && status(h).is_none()));
        },
    );
}

#[test]
fn unmounted_remote_mounts_and_authenticates_to_reveal_file() {
    let source = RemoteFileSource::new();
    let (pub_dir, pub_file, priv_dir, priv_file) = (
        "sftp://files.example/share",
        "sftp://files.example/share/report.txt",
        "sftp://files.example/private",
        "sftp://files.example/private/secret.txt",
    );
    let (pub_parent, pub_loc, priv_parent, priv_loc) = (
        Location::uri(pub_dir),
        Location::uri(pub_file),
        Location::uri(priv_dir),
        Location::uri(priv_file),
    );
    source.set_listing(
        pub_dir,
        vec![remote_file_entry(pub_loc.clone(), "report.txt")],
    );
    source.set_listing(
        priv_dir,
        vec![remote_file_entry(priv_loc.clone(), "secret.txt")],
    );

    let probe_src = source.clone();
    hosted_with_source(
        MODULE,
        "unmounted_remote_mounts_and_authenticates_to_reveal_file",
        move || Rc::new(source),
        move |mut host| {
            let (queries, mounts) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
            let probe = Rc::new(MockProbe::Unmounted {
                source: probe_src.clone(),
                parent: pub_dir.into(),
                mounted: Rc::new(Cell::new(false)),
                queries: Rc::clone(&queries),
                mounts: Rc::clone(&mounts),
                password: None,
            });
            host.runtime()
                .update(move |app, _| set_probe(app, Some(probe)));
            host.start(Initial::Argument(pub_loc.clone()));
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&pub_parent)
                    && sel(h) == vec![pub_loc.clone()])
                    && (mounts.get(), queries.get(), status(&host).is_none()) == (1, 2, true)
            );
            let recent = strata_core::storage::state_directory().join("recent-servers.toml");
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(&recent)
                    .is_ok_and(|saved| saved.contains(&format!("\"{pub_dir}\"")))
            }));

            let seen = Rc::new(RefCell::new(None));
            let auth = Rc::new(MockProbe::Unmounted {
                source: probe_src,
                parent: priv_dir.into(),
                mounted: Rc::new(Cell::new(false)),
                queries: Rc::new(Cell::new(0)),
                mounts: Rc::new(Cell::new(0)),
                password: Some(Rc::clone(&seen)),
            });
            host.runtime()
                .update(move |app, _| set_probe(app, Some(auth)));
            host.start(Initial::Argument(priv_loc.clone()));
            assert!(host.run_until(PATIENCE, |h| {
                find(&h.tree(), "mount-password-dialog").is_some()
            }));
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("hunter2".into()),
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
                host.run_until(PATIENCE, |h| h.app().location() == Some(&priv_parent)
                    && sel(h) == vec![priv_loc.clone()])
            );
            assert!(
                seen.borrow().as_deref() == Some("hunter2")
                    && status(&host).is_none()
                    && error_dialog::shown_details(host.app()).is_none()
            );
        },
    );
}
