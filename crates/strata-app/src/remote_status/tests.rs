// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::{Key, KeyEvent};
use serde_json::Value;
use strata_components::thumbnails::ERROR_CHIP;
use strata_core::model::Location;
use strata_fs::{
    adapters::remote_mounts,
    services::{RemoteMountEvent, remote_mount_root},
};

use super::*;
use crate::{
    commands,
    host::offscreen::Offscreen,
    open_failed::{MountRunner, set_mount_runner},
    test_support::{
        PATIENCE, hosted_with_source,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        send_key,
        view::idle,
    },
};

const MODULE: &str = "remote_status::tests";

fn dialog_open(node: &Value) -> bool {
    if node["role"] == "dialog" {
        return true;
    }
    node["children"]
        .as_array()
        .is_some_and(|children| children.iter().any(dialog_open))
}

fn count_key(host: &Offscreen, key: &str) -> usize {
    host.elements()
        .iter()
        .filter(|el| !el.exiting && el.key.as_deref() == Some(key))
        .count()
}

fn has_key_suffix(host: &Offscreen, suffix: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref().is_some_and(|key| key.ends_with(suffix)))
}

#[test]
fn error_chip_tracks_unexpected_drops_isolates_smb_shares_and_ignores_intentional_disconnect() {
    reset_for_test();
    let sftp_root = Location::uri("sftp://box.test/");
    let sftp_pin = Location::uri("sftp://box.test/home/alice");
    let smb_a = Location::uri("smb://nas.test/share-a/docs");
    let smb_b = Location::uri("smb://nas.test/share-b/docs");

    assert_eq!(
        remote_mount_root(&sftp_pin),
        Some(Location::uri("sftp://box.test/"))
    );
    assert_eq!(
        remote_mount_root(&smb_a),
        Some(Location::uri("smb://nas.test/share-a/"))
    );

    // Unexpected mount removal marks pins under that root errored.
    handle_mount_event(RemoteMountEvent::Removed(sftp_root.clone()));
    assert!(is_errored(&sftp_pin));
    assert!(!is_errored(&smb_a));

    // Mount added clears the error chip.
    handle_mount_event(RemoteMountEvent::Added(sftp_root.clone()));
    assert!(!is_errored(&sftp_pin));

    // SMB share isolation: erroring share-a does not affect share-b.
    mark_error(&smb_a);
    assert!(is_errored(&smb_a));
    assert!(!is_errored(&smb_b));
    clear_error(&Location::uri("smb://nas.test/share-a/"));
    assert!(!is_errored(&smb_a));

    // Intentional sidebar Disconnect suppresses both mount-removed and trailing ColumnDisconnected
    // mark_error notifications while in flight and during the grace window, then re-arms on Added.
    begin_intentional_disconnect(&sftp_root);
    handle_mount_event(RemoteMountEvent::Removed(sftp_root.clone()));
    mark_error(&sftp_pin);
    assert!(!is_errored(&sftp_pin));
    finish_intentional_disconnect(&sftp_root, false);
    mark_error(&sftp_pin);
    assert!(!is_errored(&sftp_pin));
    // Starting an explicit reconnect clears the post-disconnect grace window so a failure marks errored.
    clear_intentional_disconnect(&sftp_pin);
    mark_error(&sftp_pin);
    assert!(is_errored(&sftp_pin));
    handle_mount_event(RemoteMountEvent::Added(sftp_root.clone()));
    assert!(!is_errored(&sftp_pin));
    handle_mount_event(RemoteMountEvent::Removed(sftp_root));
    assert!(is_errored(&sftp_pin));
    reset_for_test();
}

#[test]
fn disconnected_sftp_folder_dims_blocks_ops_shows_banner_and_chips_and_recovers_on_retry() {
    let source = RemoteFileSource::new();
    let root = Location::uri("sftp://drop.test/");
    let docs = Location::uri("sftp://drop.test/docs");
    let report = Location::uri("sftp://drop.test/docs/report.txt");
    source.mark_mounted("sftp://drop.test/docs");
    source.set_listing(
        "sftp://drop.test/docs",
        vec![remote_file_entry(report.clone(), "report.txt")],
    );
    source.mark_mounted("network:///");
    source.set_listing(
        "network:///",
        vec![remote_directory_entry("sftp://drop.test/", "drop.test")],
    );

    let source_for_factory = source.clone();
    hosted_with_source(
        MODULE,
        "disconnected_sftp_folder_dims_blocks_ops_shows_banner_and_chips_and_recovers_on_retry",
        move || Rc::new(source_for_factory),
        move |mut host| {
            reset_for_test();
            ensure_watching();

            // Pin the remote folder in the sidebar bookmarks and open it.
            let bm = strata_fs::adapters::bookmarks::pinned_places_path();
            std::fs::create_dir_all(bm.parent().unwrap()).unwrap();
            std::fs::write(&bm, "sftp://drop.test/docs drop docs\n").unwrap();
            let docs_pin = docs.clone();
            host.runtime().update(move |app, _| {
                crate::sidebar::relist_if_started(app);
                app.browser.navigate_location(docs_pin.clone(), true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&docs)
                    && h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 1)
            }));
            idle(&mut host);

            let report_id = shell::id_of(host.app(), &report);
            assert!(!with_marks(host.app(), 0, report_id, RowMarks::default()).disconnected);

            // Simulate the SFTP mount dropping unexpectedly.
            source.mark_unmounted("sftp://drop.test/docs");
            remote_mounts::emit_for_test(RemoteMountEvent::Removed(root.clone()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_disconnected(0) && has_key_suffix(h, "-disconnected")
            }));

            // Open entries are dimmed, remote status is errored, and file operations are blocked.
            assert!(with_marks(host.app(), 0, report_id, RowMarks::default()).disconnected);
            assert!(is_errored(&docs));

            // Switching views while disconnected must preserve the disconnected banner and dimming.
            host.runtime().update(|app, tx| {
                let _ = commands::run(app, "view-list", commands::On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| has_key_suffix(h, "-disconnected")));
            host.runtime().update(|app, tx| {
                let _ = commands::run(app, "view-columns", commands::On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| has_key_suffix(h, "-disconnected")));
            assert!(with_marks(host.app(), 0, report_id, RowMarks::default()).disconnected);
            assert!(!crate::clipboard::may_paste(host.app(), &docs));
            assert!(crate::new_item::focused_create_parent(host.app()).is_none());
            host.runtime().update(|app, tx| {
                let _ = commands::run(app, "copy", commands::On::Focus, tx);
                let _ = commands::run(app, "cut", commands::On::Focus, tx);
            });
            assert!(!crate::clipboard::has_files(host.app()));

            // Opening a dimmed entry is rejected with an error dialog (Enter, open-in-tab, open-in-window, open-with).
            host.runtime().update(|app, _| {
                app.browser.activate_in_place(0, 0);
            });
            assert!(host.run_until(PATIENCE, |h| dialog_open(&h.tree())));
            send_key(&mut host, KeyEvent::from(Key::Enter));
            assert!(host.run_until(PATIENCE, |h| !dialog_open(&h.tree())));

            for action in ["open-in-tab", "open-in-window", "open-with"] {
                host.runtime().update(move |app, tx| {
                    let _ = commands::run(app, action, commands::On::Focus, tx);
                });
                assert!(
                    host.run_until(PATIENCE, |h| dialog_open(&h.tree())),
                    "{action} should report disconnected error dialog"
                );
                send_key(&mut host, KeyEvent::from(Key::Enter));
                assert!(host.run_until(PATIENCE, |h| !dialog_open(&h.tree())));
            }

            // An empty open disconnected folder must still show the Disconnected banner.
            let empty_dir = Location::uri("sftp://drop.test/empty");
            source.mark_mounted("sftp://drop.test/empty");
            source.set_listing("sftp://drop.test/empty", Vec::new());
            let empty_nav = empty_dir.clone();
            host.runtime().update(move |app, _| {
                app.browser.navigate_location(empty_nav.clone(), true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&empty_dir)
                    && h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 0)
            }));
            source.mark_unmounted("sftp://drop.test/empty");
            remote_mounts::emit_for_test(RemoteMountEvent::Removed(root.clone()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_disconnected(0) && has_key_suffix(h, "-disconnected")
            }));

            // Navigate back to the non-empty folder (re-mark mounted briefly, then drop) for F5 tests.
            source.mark_mounted("sftp://drop.test/docs");
            let docs_back = docs.clone();
            host.runtime().update(move |app, _| {
                app.browser.navigate_location(docs_back.clone(), true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&docs)
                    && !h.app().browser().column_disconnected(0)
            }));
            source.mark_unmounted("sftp://drop.test/docs");
            remote_mounts::emit_for_test(RemoteMountEvent::Removed(root.clone()));
            assert!(host.run_until(PATIENCE, |h| h.app().browser().column_disconnected(0)));

            // F5 while server is still down attempts remount and reports an error, keeping error chip.
            let allow_remount = Rc::new(Cell::new(false));
            let allow = Rc::clone(&allow_remount);
            let src = source.clone();
            let runner: MountRunner = Rc::new(move |loc, _, _| {
                let allow = Rc::clone(&allow);
                let src = src.clone();
                Box::pin(async move {
                    if allow.get() {
                        src.mark_mounted(loc.uri_value().unwrap_or_default());
                        Ok(None)
                    } else {
                        Err(glib::Error::new(
                            gio::IOErrorEnum::HostUnreachable,
                            "Host unreachable",
                        ))
                    }
                })
            });
            host.runtime().update(move |app, _| {
                set_mount_runner(app, Some(runner));
            });
            host.runtime().update(|app, tx| {
                let _ = commands::run(app, "refresh", commands::On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| dialog_open(&h.tree())));
            assert!(is_errored(&docs));
            assert!(host.app().browser().column_disconnected(0));
            send_key(&mut host, KeyEvent::from(Key::Enter));
            assert!(host.run_until(PATIENCE, |h| !dialog_open(&h.tree())));

            // Network screen shows the error chip on the errored remote entry AND on the sidebar pin.
            host.runtime().update(|app, _| {
                app.browser
                    .navigate_location(Location::uri("network:///"), true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location() == Some(Location::uri("network:///"))
                    && count_key(h, ERROR_CHIP) >= 2
            }));
            let net_entry_id = shell::id_of(host.app(), &root);
            assert!(with_marks(host.app(), 0, net_entry_id, RowMarks::default()).error_chip);

            // Navigate back to disconnected docs? No — remounting via F5 recovers!
            // Re-open disconnected docs by marking mounted briefly, dropping, then recovering via F5.
            source.mark_mounted("sftp://drop.test/docs");
            let docs_again = docs.clone();
            host.runtime().update(move |app, _| {
                app.browser.navigate_location(docs_again.clone(), true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&docs)
                    && !h.app().browser().column_disconnected(0)
            }));
            source.mark_unmounted("sftp://drop.test/docs");
            remote_mounts::emit_for_test(RemoteMountEvent::Removed(root));
            assert!(host.run_until(PATIENCE, |h| h.app().browser().column_disconnected(0)));

            // Now server is back up: F5 remounts, clears disconnected + error chip, and restores ops.
            allow_remount.set(true);
            host.runtime().update(|app, tx| {
                let _ = commands::run(app, "refresh", commands::On::Focus, tx);
            });
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().browser().column_disconnected(0)
                    && !is_errored(&docs)
                    && !has_key_suffix(h, "-disconnected")
            }));
            reset_for_test();
        },
    );
}
