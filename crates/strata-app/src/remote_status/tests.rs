// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use rune::{Key, KeyEvent, PointerButton};
use serde_json::Value;
use strata_components::{collection::element::row_key, thumbnails::ERROR_CHIP};
use strata_core::model::Location;
use strata_fs::{
    adapters::remote_mounts,
    services::{RemoteMountEvent, remote_mount_root},
};

use super::*;
use crate::{
    commands::{self, Outcome},
    host::offscreen::Offscreen,
    open_failed::{MountRunner, set_mount_runner},
    shell::tabs::{shown_tab, tab_browser, tabs},
    test_support::{
        PATIENCE, hosted_with_source,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        send_key,
        view::{all, idle},
    },
};

const MODULE: &str = "remote_status::tests";
const ROOT_URI: &str = "sftp://drop.test/";
const DOCS_URI: &str = "sftp://drop.test/docs";
const REPORT_URI: &str = "sftp://drop.test/docs/report.txt";
const SUB_URI: &str = "sftp://drop.test/docs/sub";
const EMPTY_URI: &str = "sftp://drop.test/empty";
const NETWORK_URI: &str = "network:///";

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

fn entry_description(tree: &Value, key: &str, name: &str) -> Option<String> {
    let node = all(tree, &|node| {
        node["key"].as_str() == Some(key) && node["name"].as_str() == Some(name)
    })
    .into_iter()
    .next()?;
    Some(node["description"].as_str().unwrap_or_default().to_owned())
}

fn drop_source() -> RemoteFileSource {
    let source = RemoteFileSource::new();
    source.mark_mounted(DOCS_URI);
    source.set_listing(
        DOCS_URI,
        vec![remote_file_entry(Location::uri(REPORT_URI), "report.txt")],
    );
    source.mark_mounted(NETWORK_URI);
    source.set_listing(
        NETWORK_URI,
        vec![remote_directory_entry(ROOT_URI, "drop.test")],
    );
    source
}

fn with_source_host(
    name: &str,
    source: RemoteFileSource,
    run: impl FnOnce(Offscreen, RemoteFileSource),
) {
    let source_for_factory = source.clone();
    hosted_with_source(
        MODULE,
        name,
        move || Rc::new(source_for_factory),
        move |host| {
            let _reset = ResetGuard::new();
            ensure_watching();
            run(host, source);
        },
    );
}

fn with_drop_host(name: &str, run: impl FnOnce(Offscreen, RemoteFileSource)) {
    with_source_host(name, drop_source(), run);
}

fn pin_docs(host: &mut Offscreen) {
    let bm = strata_fs::adapters::bookmarks::pinned_places_path();
    std::fs::create_dir_all(bm.parent().unwrap()).unwrap();
    std::fs::write(&bm, "sftp://drop.test/docs drop docs\n").unwrap();
    host.runtime().update(|app, _| {
        crate::sidebar::relist_if_started(app);
    });
}

fn open_and_wait(host: &mut Offscreen, location: &Location, expected_total: usize) {
    let target = location.clone();
    host.runtime().update(move |app, _| {
        app.browser.navigate_location(target.clone(), true);
    });
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().active_location().as_ref() == Some(location)
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total == expected_total)
    }));
    idle(host);
}

fn drop_mount(host: &mut Offscreen, source: &RemoteFileSource, uri: &str) {
    source.mark_unmounted(uri);
    remote_mounts::emit_for_test(RemoteMountEvent::Removed(Location::uri(ROOT_URI)));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_disconnected(0) && has_key_suffix(h, "-disconnected")
    }));
}

fn run_command(host: &mut Offscreen, action: &'static str) -> Outcome {
    let out = Rc::new(Cell::new(None));
    let out_slot = Rc::clone(&out);
    host.runtime().update(move |app, tx| {
        out_slot.set(Some(commands::run(app, action, commands::On::Focus, tx)));
    });
    out.get().expect("command outcome")
}

fn dismiss_dialog(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| dialog_open(&h.tree())));
    send_key(host, KeyEvent::from(Key::Enter));
    assert!(host.run_until(PATIENCE, |h| !dialog_open(&h.tree())));
}

fn install_mount_runner(
    host: &mut Offscreen,
    source: &RemoteFileSource,
    allow_remount: &Rc<Cell<bool>>,
) {
    let allow = Rc::clone(allow_remount);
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
}

fn assert_share_isolation(scheme: &str, prefix: &str) {
    let host = Location::uri(format!("{scheme}://nas.test/"));
    let root_a = Location::uri(format!("{scheme}://nas.test/{prefix}-a/"));
    let dir_a = Location::uri(format!("{scheme}://nas.test/{prefix}-a/docs"));
    let dir_b = Location::uri(format!("{scheme}://nas.test/{prefix}-b/docs"));
    assert_eq!(remote_mount_root(&dir_a), Some(root_a.clone()));

    mark_error(&dir_a);
    assert!(is_errored(&dir_a) && !is_errored(&dir_b));
    clear_error(&host);
    assert!(is_errored(&dir_a));
    clear_error(&root_a);
    assert!(!is_errored(&dir_a));

    mark_error(&host);
    assert!(is_errored(&dir_a));
    clear_error(&root_a);
    assert!(!is_errored(&dir_a) && !is_errored(&host));
}

#[test]
fn error_chip_tracks_unexpected_drops_isolates_smb_shares_and_ignores_intentional_disconnect() {
    let _reset = ResetGuard::new();
    let sftp_root = Location::uri("sftp://box.test/");
    let sftp_pin = Location::uri("sftp://box.test/home/alice");
    let smb_a = Location::uri("smb://nas.test/share-a/docs");
    assert_eq!(remote_mount_root(&sftp_pin), Some(sftp_root.clone()));

    handle_mount_event(RemoteMountEvent::Removed(sftp_root.clone()));
    assert!(is_errored(&sftp_pin) && !is_errored(&smb_a));

    handle_mount_event(RemoteMountEvent::Added(sftp_root.clone()));
    assert!(!is_errored(&sftp_pin));

    assert_share_isolation("smb", "share");
    assert_share_isolation("afp", "vol");

    // Intentional disconnect suppresses mount-removed and trailing errors until explicit retry or Added.
    begin_intentional_disconnect(&sftp_root);
    handle_mount_event(RemoteMountEvent::Removed(sftp_root.clone()));
    mark_error(&sftp_pin);
    assert!(!is_errored(&sftp_pin));
    finish_intentional_disconnect(&sftp_root, false);
    mark_error(&sftp_pin);
    assert!(!is_errored(&sftp_pin));
    clear_intentional_disconnect(&sftp_pin);
    mark_error(&sftp_pin);
    assert!(is_errored(&sftp_pin));
    handle_mount_event(RemoteMountEvent::Added(sftp_root.clone()));
    assert!(!is_errored(&sftp_pin));
    handle_mount_event(RemoteMountEvent::Removed(sftp_root));
    assert!(is_errored(&sftp_pin));
}

#[test]
fn disconnected_sftp_folder_dims_preserves_banner_across_views_and_handles_empty_folder() {
    with_drop_host(
        "disconnected_sftp_folder_dims_preserves_banner_across_views_and_handles_empty_folder",
        |mut host, source| {
            let docs = Location::uri(DOCS_URI);
            let report = Location::uri(REPORT_URI);
            open_and_wait(&mut host, &docs, 1);

            let report_id = shell::id_of(host.app(), &report);
            assert!(!with_marks(host.app(), 0, report_id, RowMarks::default()).disconnected);

            drop_mount(&mut host, &source, DOCS_URI);
            assert!(with_marks(host.app(), 0, report_id, RowMarks::default()).disconnected);
            assert!(is_errored(&docs));

            run_command(&mut host, "view-list");
            assert!(host.run_until(PATIENCE, |h| has_key_suffix(h, "-disconnected")));
            run_command(&mut host, "view-columns");
            assert!(host.run_until(PATIENCE, |h| has_key_suffix(h, "-disconnected")));
            assert!(with_marks(host.app(), 0, report_id, RowMarks::default()).disconnected);

            let empty_dir = Location::uri(EMPTY_URI);
            source.mark_mounted(EMPTY_URI);
            source.set_listing(EMPTY_URI, Vec::new());
            open_and_wait(&mut host, &empty_dir, 0);
            drop_mount(&mut host, &source, EMPTY_URI);
        },
    );
}

#[test]
fn disconnected_sftp_folder_blocks_file_and_preview_operations() {
    with_drop_host(
        "disconnected_sftp_folder_blocks_file_and_preview_operations",
        |mut host, source| {
            let docs = Location::uri(DOCS_URI);
            open_and_wait(&mut host, &docs, 1);
            drop_mount(&mut host, &source, DOCS_URI);

            assert!(!crate::clipboard::may_paste(host.app(), &docs));
            assert!(crate::new_item::focused_create_parent(host.app()).is_none());
            run_command(&mut host, "copy");
            run_command(&mut host, "cut");
            assert!(!crate::clipboard::has_files(host.app()));

            host.runtime().update(|app, _| {
                app.browser.activate_in_place(0, 0);
            });
            dismiss_dialog(&mut host);

            for action in ["open-in-tab", "open-in-window", "open-with"] {
                run_command(&mut host, action);
                dismiss_dialog(&mut host);
            }

            assert_eq!(run_command(&mut host, "preview"), Outcome::Ran);
            dismiss_dialog(&mut host);
            assert!(!host.app().preview.is_enabled_for_test());

            assert_eq!(run_command(&mut host, "add-to-shelf"), Outcome::Ran);
            idle(&mut host);
            assert!(crate::shelf::counter(host.app()).is_none());
            host.runtime().update(|app, _| {
                assert!(!crate::shelf::empty(app));
            });

            assert_eq!(run_command(&mut host, "properties"), Outcome::Ran);
            idle(&mut host);
            assert!(crate::properties::shown_location(host.app()).is_none());
            assert!(!dialog_open(&host.tree()));
        },
    );
}

#[test]
fn middle_clicking_disconnected_subfolder_reports_error() {
    let source = RemoteFileSource::new();
    source.mark_mounted(DOCS_URI);
    source.set_listing(DOCS_URI, vec![remote_directory_entry(SUB_URI, "sub")]);
    with_source_host(
        "middle_clicking_disconnected_subfolder_reports_error",
        source,
        |mut host, source| {
            let docs = Location::uri(DOCS_URI);
            let sub = Location::uri(SUB_URI);
            open_and_wait(&mut host, &docs, 1);
            drop_mount(&mut host, &source, DOCS_URI);

            let sub_key = row_key(shell::id_of(host.app(), &sub));
            let [x, y, w, h] = host
                .runtime()
                .elements()
                .into_iter()
                .find(|el| !el.exiting && el.key.as_deref() == Some(sub_key.as_str()))
                .expect("sub row")
                .visible;
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            host.runtime().pointer_move(cx, cy);
            host.runtime().button_down(cx, cy, PointerButton::Middle);
            host.turn();
            host.runtime().button_up(cx, cy, PointerButton::Middle);
            host.turn();

            dismiss_dialog(&mut host);
            assert_eq!(tabs(host.app()).len(), 1);
        },
    );
}

#[test]
fn network_screen_shows_error_chip_and_accessible_description_until_recovered() {
    with_drop_host(
        "network_screen_shows_error_chip_and_accessible_description_until_recovered",
        |mut host, source| {
            let root = Location::uri(ROOT_URI);
            let docs = Location::uri(DOCS_URI);
            let network = Location::uri(NETWORK_URI);
            pin_docs(&mut host);
            open_and_wait(&mut host, &docs, 1);
            drop_mount(&mut host, &source, DOCS_URI);

            open_and_wait(&mut host, &network, 1);
            let net_entry_id = shell::id_of(host.app(), &root);
            let net_row_key = row_key(net_entry_id);
            assert!(host.run_until(PATIENCE, |h| {
                count_key(h, ERROR_CHIP) >= 2
                    && entry_description(&h.tree(), &net_row_key, "drop.test")
                        .is_some_and(|d| d.contains("Disconnected"))
            }));
            assert!(with_marks(host.app(), 0, net_entry_id, RowMarks::default()).error_chip);

            source.mark_mounted(DOCS_URI);
            remote_mounts::emit_for_test(RemoteMountEvent::Added(root));
            assert!(host.run_until(PATIENCE, |h| {
                !is_errored(&docs)
                    && count_key(h, ERROR_CHIP) == 0
                    && !with_marks(h.app(), 0, net_entry_id, RowMarks::default()).error_chip
                    && entry_description(&h.tree(), &net_row_key, "drop.test")
                        .is_some_and(|d| !d.contains("Disconnected"))
            }));
        },
    );
}

#[test]
fn columns_on_the_network_screen_mirror_shares_without_flagging_unmounted_ones() {
    const COLD_URI: &str = "sftp://cold.test/";
    let source = drop_source();
    source.set_listing(
        NETWORK_URI,
        vec![
            remote_directory_entry(ROOT_URI, "drop.test"),
            remote_directory_entry(COLD_URI, "cold.test"),
        ],
    );
    source.mark_mounted(ROOT_URI);
    source.set_listing(ROOT_URI, vec![remote_directory_entry(DOCS_URI, "docs")]);
    with_source_host(
        "columns_on_the_network_screen_mirror_shares_without_flagging_unmounted_ones",
        source,
        |mut host, _| {
            run_command(&mut host, "view-columns");
            open_and_wait(&mut host, &Location::uri(NETWORK_URI), 2);

            for (key, name, uri, listed) in [
                (Key::Down, "drop.test", ROOT_URI, true),
                (Key::Up, "cold.test", COLD_URI, false),
            ] {
                let share = Location::uri(uri);
                send_key(&mut host, KeyEvent::from(key));
                assert!(
                    host.run_until(PATIENCE, |h| {
                        let browser = h.app().browser();
                        browser.location_at(1).as_ref() == Some(&share)
                            && browser.column_snapshot(1).is_some_and(|child| {
                                !child.loading && child.error.is_none() == listed
                            })
                    }),
                    "{name} opens beside the Network screen"
                );
                idle(&mut host);
                assert!(!host.app().browser().column_disconnected(1));
                assert!(!is_errored(&share));
            }
            assert_eq!(count_key(&host, ERROR_CHIP), 0);
        },
    );
}

#[test]
fn refresh_on_disconnected_sftp_reports_failure_and_recovers_all_tabs() {
    with_drop_host(
        "refresh_on_disconnected_sftp_reports_failure_and_recovers_all_tabs",
        |mut host, source| {
            let root = Location::uri(ROOT_URI);
            let docs = Location::uri(DOCS_URI);
            open_and_wait(&mut host, &docs, 1);
            let first_tab = shown_tab(host.app());

            let docs_tab = docs.clone();
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, None, 1, tx);
                app.browser.navigate_location(docs_tab.clone(), true);
            });
            assert!(host.run_until(PATIENCE, |h| {
                tabs(h.app()).len() == 2
                    && shown_tab(h.app()) != first_tab
                    && h.app().browser().active_location().as_ref() == Some(&docs)
                    && h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 1)
            }));
            let second_tab = shown_tab(host.app());

            source.mark_unmounted(DOCS_URI);
            remote_mounts::emit_for_test(RemoteMountEvent::Removed(root));
            assert!(host.run_until(PATIENCE, |h| {
                has_key_suffix(h, "-disconnected")
                    && tab_browser(h.app(), first_tab).is_some_and(|b| b.column_disconnected(0))
                    && tab_browser(h.app(), second_tab).is_some_and(|b| b.column_disconnected(0))
            }));

            let allow_remount = Rc::new(Cell::new(false));
            install_mount_runner(&mut host, &source, &allow_remount);
            run_command(&mut host, "refresh");
            dismiss_dialog(&mut host);
            assert!(is_errored(&docs));
            assert!(tab_browser(host.app(), first_tab).is_some_and(|b| b.column_disconnected(0)));
            assert!(tab_browser(host.app(), second_tab).is_some_and(|b| b.column_disconnected(0)));

            allow_remount.set(true);
            run_command(&mut host, "refresh");
            assert!(host.run_until(PATIENCE, |h| {
                !is_errored(&docs)
                    && !has_key_suffix(h, "-disconnected")
                    && tab_browser(h.app(), first_tab).is_some_and(|b| !b.column_disconnected(0))
                    && tab_browser(h.app(), second_tab).is_some_and(|b| !b.column_disconnected(0))
            }));
        },
    );
}

#[test]
fn a_listing_kept_through_a_stall_leaves_the_share_flagged() {
    with_drop_host(
        "a_listing_kept_through_a_stall_leaves_the_share_flagged",
        |mut host, source| {
            let docs = Location::uri(DOCS_URI);
            open_and_wait(&mut host, &docs, 1);
            mark_error(&docs);

            source.set_stalled(true);
            run_command(&mut host, "refresh");
            idle(&mut host);
            let browser = host.app().browser();
            let shown = browser.column_snapshot(0).expect("the folder stays open");
            assert_eq!((shown.count, shown.loading), (1, false));
            assert!(shown.error.is_none() && !browser.column_disconnected(0));
            assert!(
                is_errored(&docs),
                "a folder nobody read again proves nothing"
            );

            source.set_stalled(false);
            run_command(&mut host, "refresh");
            assert!(host.run_until(PATIENCE, |_| !is_errored(&docs)));
        },
    );
}

#[test]
fn refresh_in_columns_remounts_a_dropped_share_from_its_first_column() {
    let source = drop_source();
    source.mark_mounted(SUB_URI);
    source.set_listing(DOCS_URI, vec![remote_directory_entry(SUB_URI, "sub")]);
    source.set_listing(
        SUB_URI,
        vec![remote_file_entry(Location::uri(REPORT_URI), "report.txt")],
    );
    with_source_host(
        "refresh_in_columns_remounts_a_dropped_share_from_its_first_column",
        source,
        |mut host, source| {
            run_command(&mut host, "view-columns");
            open_and_wait(&mut host, &Location::uri(DOCS_URI), 1);
            send_key(&mut host, KeyEvent::from(Key::Down));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(1)
                    .is_some_and(|child| child.total == 1)
            }));
            source.mark_unmounted(SUB_URI);
            drop_mount(&mut host, &source, DOCS_URI);
            assert!(host.app().browser().column_disconnected(1));

            let mounts = Rc::new(RefCell::new(Vec::new()));
            let (asked, mounted) = (Rc::clone(&mounts), source.clone());
            let runner: MountRunner = Rc::new(move |location, _, _| {
                asked.borrow_mut().push(location);
                mounted.mark_mounted(DOCS_URI);
                mounted.mark_mounted(SUB_URI);
                Box::pin(async { Ok(None) })
            });
            host.runtime()
                .update(move |app, _| set_mount_runner(app, Some(runner)));
            run_command(&mut host, "refresh");
            idle(&mut host);
            remote_mounts::emit_for_test(RemoteMountEvent::Added(Location::uri(ROOT_URI)));
            assert!(host.run_until(PATIENCE, |h| {
                let browser = h.app().browser();
                !browser.column_disconnected(0) && !browser.column_disconnected(1)
            }));
            assert_eq!(*mounts.borrow(), [Location::uri(DOCS_URI)]);
        },
    );
}
