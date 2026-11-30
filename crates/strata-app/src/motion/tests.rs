// SPDX-License-Identifier: MIT

use std::fs;
use std::path::Path;
use std::rc::Rc;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::motion::{BOUNCE, DURATION, LAYER, TRAVEL};
use strata_components::progress_dock::{IMMEDIATE_ITEMS, REVEAL_DELAY};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    services::{CancelledOperation, OperationEvent},
    test_support::operations::HeldOperations,
};

use super::*;
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of, hosted, hosted_with_source, remote::RemoteFileSource, send_key,
        view::idle,
    },
};

const MODULE: &str = "motion::tests";
const DT: f64 = 1.0 / 60.0;

fn open_folder(host: &mut Offscreen, names: &[&str]) -> tempfile::TempDir {
    let folder = folder_of(names);
    host.app().open(Location::local(folder.path()));
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().column_entry_counts(0).is_some()
        }),
        "folder listing loaded"
    );
    idle(host);
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        if let Some(view) = shell::view_focus(app).map(str::to_owned) {
            tx.focus(view, true);
        }
    });
    idle(host);
    folder
}

fn select_entry(host: &mut Offscreen, depth: usize, location: &Location) {
    let location = location.clone();
    host.runtime().update(move |app: &mut App, tx| {
        let id = shell::id_of(app, &location);
        let view = shell::shown_view(app).expect("shown view");
        (view.rows.select_only)(app, (depth, id), tx);
    });
    idle(host);
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

fn confirm_delete_dialog(host: &mut Offscreen) {
    assert!(
        host.run_until(PATIENCE, |h| has_element_prefix(h, "delete-confirm-")),
        "delete confirmation dialog opened"
    );
    send_key(
        host,
        KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        },
    );
    host.runtime().frame(DT);
    host.runtime().frame(DT);
}

fn step_until_idle(host: &mut Offscreen, max_secs: f64) -> f64 {
    let mut elapsed = 0.0;
    while host.app().motion.is_playing() && elapsed < max_secs {
        host.runtime().frame(DT);
        elapsed += DT;
    }
    host.runtime().frame(DT);
    elapsed
}

fn has_element_prefix(host: &Offscreen, prefix: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
}

fn has_element_key(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn install_held_ops(host: &mut Offscreen) -> Rc<HeldOperations> {
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    host.runtime().frame(DT);
    held
}

#[test]
fn permanent_delete_dissolve_plays_defers_empty_state_keeps_survivors_and_idles() {
    hosted(
        MODULE,
        "permanent_delete_dissolve_plays_defers_empty_state_keeps_survivors_and_idles",
        |mut host| {
            let folder = open_folder(&mut host, &["only.txt"]);
            let only = Location::local(folder.path().join("only.txt"));
            let held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &only);

            assert!(
                !has_element_key(&host, LAYER),
                "motion layer is omitted while idle"
            );

            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Delete, shift);
            confirm_delete_dialog(&mut host);

            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("permanent delete started");
            assert_eq!(host.app().motion.pending_count(), 1);
            assert!(
                defers_empty_state(host.app(), Some(0)),
                "empty state is deferred while dissolve is pending"
            );

            // Fast completion before the 350 ms progress card reveal starts the 560 ms dissolve.
            held.emit(
                req_id,
                OperationEvent::Deleted {
                    request_id: req_id,
                    locations: vec![only],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);

            assert!(
                host.app().motion.is_dissolving(),
                "dissolve started on fast completion"
            );
            assert!(
                defers_empty_state(host.app(), Some(0)),
                "empty state stays deferred while dissolve plays"
            );
            assert!(
                has_element_key(&host, LAYER),
                "motion layer mounts while dissolve plays"
            );
            assert!(
                has_element_prefix(&host, "c23-dissolve-"),
                "dissolve fragments mounted in motion overlay"
            );

            let elapsed = step_until_idle(&mut host, 1.5);
            assert!(
                elapsed >= DURATION - DT,
                "dissolve played for ~560 ms (elapsed {elapsed:.3}s)"
            );
            assert!(!host.app().motion.is_dissolving());
            assert!(!host.app().motion.is_playing());
            assert!(
                !defers_empty_state(host.app(), Some(0)),
                "empty state deferral clears when dissolve finishes"
            );
            assert!(
                !has_element_prefix(&host, "c23-dissolve-"),
                "dissolve fragments unmount cleanly"
            );
            assert!(
                !has_element_key(&host, LAYER),
                "motion layer unmounts once idle"
            );
        },
    );
}

#[test]
fn permanent_delete_keeps_surviving_rows_intact_across_views() {
    hosted(
        MODULE,
        "permanent_delete_keeps_surviving_rows_intact_across_views",
        |mut host| {
            for mode in ["columns", "list", "icons"] {
                host.runtime().update(move |app: &mut App, tx| {
                    shell::show_view(app, mode, tx);
                });
                idle(&mut host);
                let folder = open_folder(&mut host, &["alpha.txt", "survivor.txt"]);
                let alpha = Location::local(folder.path().join("alpha.txt"));
                let survivor = Location::local(folder.path().join("survivor.txt"));
                let held = install_held_ops(&mut host);
                select_entry(&mut host, 0, &alpha);

                let shift = Mods {
                    shift: true,
                    ..Mods::default()
                };
                press(&mut host, Key::Delete, shift);
                confirm_delete_dialog(&mut host);

                let req_id = host
                    .app()
                    .browser()
                    .last_started_operation()
                    .expect("permanent delete started");
                held.emit(
                    req_id,
                    OperationEvent::Deleted {
                        request_id: req_id,
                        locations: vec![alpha],
                    },
                );
                host.runtime().frame(DT);
                host.runtime().frame(DT);
                assert!(
                    host.app().motion.is_dissolving(),
                    "{mode}: dissolve started"
                );

                step_until_idle(&mut host, 1.5);
                assert!(!host.app().motion.is_playing(), "{mode}: returned to idle");
                assert_eq!(
                    host.app().browser().column_entry_counts(0).map(|c| c.total),
                    Some(1),
                    "{mode}: survivor remains listed"
                );
                let survivor_id = shell::id_of(host.app(), &survivor);
                let view = shell::shown_view(host.app()).expect("shown view");
                assert!(
                    (view.rows.position)(host.app(), (0, survivor_id)).is_some(),
                    "{mode}: surviving row stays addressable"
                );
            }
        },
    );
}

#[test]
fn deleting_currently_open_columns_folder_captures_dissolve_from_parent_column() {
    hosted(
        MODULE,
        "deleting_currently_open_columns_folder_captures_dissolve_from_parent_column",
        |mut host| {
            let folder = folder_of(&["keep.txt"]);
            let child_dir = folder.path().join("sub");
            std::fs::create_dir(&child_dir).expect("create subfolder");
            let child = Location::local(&child_dir);
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                let id = shell::id_of(h.app(), &child);
                h.app().columns.position(0, id).is_some()
            }));
            idle(&mut host);

            // Open `sub` into column 1 so active_depth == Some(1).
            let target = child.clone();
            host.runtime().update(move |app: &mut App, _| {
                let id = shell::id_of(app, &target);
                let pos = app.columns.position(0, id).expect("sub row in parent");
                app.browser.activate(0, pos);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(1).as_ref() == Some(&child)
            }));
            idle(&mut host);
            host.runtime().update(|app: &mut App, _| {
                app.browser.set_active_column(1);
            });
            idle(&mut host);
            assert_eq!(host.app().browser().active_depth(), Some(1));

            let held = install_held_ops(&mut host);
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Delete, shift);
            confirm_delete_dialog(&mut host);

            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("permanent delete started");
            held.emit(
                req_id,
                OperationEvent::Deleted {
                    request_id: req_id,
                    locations: vec![child],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);

            assert!(
                host.app().motion.is_dissolving(),
                "parent-column row dissolves when deleting open folder in Columns"
            );
            step_until_idle(&mut host, 1.5);
            assert!(!host.app().motion.is_playing());
        },
    );
}

#[test]
fn move_to_trash_flies_to_sidebar_trash_with_pulse_and_returns_idle() {
    hosted(
        MODULE,
        "move_to_trash_flies_to_sidebar_trash_with_pulse_and_returns_idle",
        |mut host| {
            let folder = open_folder(&mut host, &["a.txt", "b.txt"]);
            let a = Location::local(folder.path().join("a.txt"));
            let held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &a);

            press(&mut host, Key::Delete, Mods::default());
            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("move to trash started");
            assert_eq!(host.app().motion.pending_count(), 1);

            held.emit(
                req_id,
                OperationEvent::Deleted {
                    request_id: req_id,
                    locations: vec![a],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);

            assert!(
                host.app().motion.is_playing(),
                "inbound trash flight started"
            );
            assert!(
                has_element_prefix(&host, "c23-flyer-") || has_element_prefix(&host, "c23-launch-"),
                "flying icon mounted in motion overlay"
            );

            let elapsed = step_until_idle(&mut host, 1.5);
            assert!(
                elapsed >= TRAVEL + BOUNCE - 0.05,
                "flight + impact pulse ran to completion (elapsed {elapsed:.3}s)"
            );
            assert!(!host.app().motion.is_playing());
            assert!(
                has_element_prefix(&host, "c23-pulse-"),
                "sidebar Trash icon received impact pulse"
            );
        },
    );
}

#[test]
fn move_to_trash_with_hidden_sidebar_skips_flight_without_pulse_or_panic() {
    hosted(
        MODULE,
        "move_to_trash_with_hidden_sidebar_skips_flight_without_pulse_or_panic",
        |mut host| {
            let folder = open_folder(&mut host, &["a.txt", "b.txt"]);
            let a = Location::local(folder.path().join("a.txt"));
            host.runtime().update(|app: &mut App, tx| {
                shell::saved(app).change(|prefs| prefs.sidebar_expanded = false);
                crate::sidebar::sync_preferences(app, tx);
            });
            idle(&mut host);

            let held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &a);
            press(&mut host, Key::Delete, Mods::default());
            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("move to trash started");

            held.emit(
                req_id,
                OperationEvent::Deleted {
                    request_id: req_id,
                    locations: vec![a],
                },
            );
            for _ in 0..6 {
                host.runtime().frame(DT);
            }
            assert!(
                !host.app().motion.is_playing(),
                "flight finishes immediately when sidebar Trash button is hidden"
            );
            assert!(
                !has_element_prefix(&host, "c23-pulse-"),
                "no Trash pulse when sidebar is hidden"
            );
        },
    );
}

#[test]
fn undo_last_trash_plays_outbound_flight_and_unvanishes_restored_row() {
    hosted(
        MODULE,
        "undo_last_trash_plays_outbound_flight_and_unvanishes_restored_row",
        |mut host| {
            let folder = open_folder(&mut host, &["alpha.txt", "beta.txt"]);
            let alpha_path = folder.path().join("alpha.txt");
            let alpha = Location::local(&alpha_path);
            select_entry(&mut host, 0, &alpha);

            // Real local Move to Trash so the browser records a Trash undo entry.
            press(&mut host, Key::Delete, Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| !alpha_path.exists()),
                "alpha.txt moved to Trash"
            );
            step_until_idle(&mut host, 1.5);
            assert!(!host.app().motion.is_playing());

            // Undo Move to Trash -> outbound flight from sidebar Trash icon back to alpha.txt.
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('z'), ctrl);
            assert!(
                host.run_until(PATIENCE, |_| alpha_path.exists()),
                "alpha.txt restored to disk"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    let id = shell::id_of(h.app(), &alpha);
                    h.app().columns.position(0, id).is_some()
                }),
                "alpha.txt back in listing"
            );

            // Pump frames so the outbound flight plays and completes, leaving nothing vanished.
            let mut saw_playing = host.app().motion.is_playing();
            for _ in 0..80 {
                host.runtime().frame(DT);
                saw_playing |= host.app().motion.is_playing();
                if saw_playing && !host.app().motion.is_playing() {
                    break;
                }
            }
            assert!(saw_playing, "outbound flight played for Trash undo");
            assert!(!host.app().motion.is_playing());
            assert_eq!(
                host.app().motion.vanished_count(),
                0,
                "restored row is un-vanished after landing"
            );
        },
    );
}

#[test]
fn animations_disabled_suppresses_dissolve_and_flights_completely() {
    hosted(
        MODULE,
        "animations_disabled_suppresses_dissolve_and_flights_completely",
        |mut host| {
            let folder = open_folder(&mut host, &["one.txt", "two.txt"]);
            let one = Location::local(folder.path().join("one.txt"));
            let two = Location::local(folder.path().join("two.txt"));
            host.runtime().update(|app: &mut App, _| {
                app.look.animations = false;
            });
            idle(&mut host);

            let held = install_held_ops(&mut host);

            // Move to Trash suppressed.
            select_entry(&mut host, 0, &one);
            press(&mut host, Key::Delete, Mods::default());
            let req1 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("trash started");
            assert_eq!(host.app().motion.pending_count(), 0);
            held.emit(
                req1,
                OperationEvent::Deleted {
                    request_id: req1,
                    locations: vec![one],
                },
            );
            host.runtime().frame(DT);
            assert!(!host.app().motion.is_playing());

            // Permanent delete dissolve suppressed.
            select_entry(&mut host, 0, &two);
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Delete, shift);
            confirm_delete_dialog(&mut host);
            let req2 = host
                .app()
                .browser()
                .last_started_operation()
                .expect("delete started");
            assert_eq!(host.app().motion.pending_count(), 0);
            assert!(!defers_empty_state(host.app(), Some(0)));
            held.emit(
                req2,
                OperationEvent::Deleted {
                    request_id: req2,
                    locations: vec![two],
                },
            );
            host.runtime().frame(DT);
            assert!(!host.app().motion.is_playing());
            assert!(!host.app().motion.is_dissolving());
        },
    );
}

#[test]
fn sixteen_items_and_revealed_progress_card_suppress_pending_animations() {
    hosted(
        MODULE,
        "sixteen_items_and_revealed_progress_card_suppress_pending_animations",
        |mut host| {
            let names: Vec<String> = (0..IMMEDIATE_ITEMS)
                .map(|i| format!("file-{i:02}.txt"))
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let folder = open_folder(&mut host, &refs);
            let held = install_held_ops(&mut host);

            // 1) >= 16 items suppresses immediately.
            host.runtime().update(|app: &mut App, _| {
                let view = shell::shown_view(app).expect("shown view");
                (view.rows.select_all)(app, 0);
            });
            idle(&mut host);
            press(&mut host, Key::Delete, Mods::default());
            let req_large = host
                .app()
                .browser()
                .last_started_operation()
                .expect("16-item delete started");
            assert_eq!(
                host.app().motion.pending_count(),
                0,
                ">= 16 items must not prepare a Trash flight"
            );
            held.emit(
                req_large,
                OperationEvent::Deleted {
                    request_id: req_large,
                    locations: Vec::new(),
                },
            );
            host.runtime().frame(DT);
            assert!(!host.app().motion.is_playing());

            // 2) Slow 1-item permanent delete whose progress card reveals after 350 ms discards dissolve.
            let first = Location::local(folder.path().join(&names[0]));
            select_entry(&mut host, 0, &first);
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Delete, shift);
            confirm_delete_dialog(&mut host);
            let req_slow = host
                .app()
                .browser()
                .last_started_operation()
                .expect("slow delete started");
            assert_eq!(host.app().motion.pending_count(), 1);
            assert!(defers_empty_state(host.app(), Some(0)));

            // Advance past REVEAL_DELAY (350 ms) so the dock card reveals.
            host.step_virtual(REVEAL_DELAY + 0.05);
            assert_eq!(
                host.app().motion.pending_count(),
                0,
                "revealed progress card discards pending dissolve"
            );
            assert!(
                !defers_empty_state(host.app(), Some(0)),
                "empty-state deferral clears when progress card reveals"
            );

            held.emit(
                req_slow,
                OperationEvent::Deleted {
                    request_id: req_slow,
                    locations: vec![first],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);
            assert!(
                !host.app().motion.is_playing(),
                "no dissolve plays after progress card revealed"
            );
        },
    );
}

#[test]
fn failed_cancelled_and_partial_error_operations_discard_pending_animations() {
    hosted(
        MODULE,
        "failed_cancelled_and_partial_error_operations_discard_pending_animations",
        |mut host| {
            let folder = open_folder(&mut host, &["a.txt", "b.txt", "c.txt"]);
            let a = Location::local(folder.path().join("a.txt"));
            let b = Location::local(folder.path().join("b.txt"));
            let c = Location::local(folder.path().join("c.txt"));
            let held = install_held_ops(&mut host);

            // 1) Failure discards pending flight.
            select_entry(&mut host, 0, &a);
            press(&mut host, Key::Delete, Mods::default());
            let req_fail = host
                .app()
                .browser()
                .last_started_operation()
                .expect("fail delete started");
            assert_eq!(host.app().motion.pending_count(), 1);
            held.emit(
                req_fail,
                OperationEvent::Failed {
                    request_id: req_fail,
                    message: "permission denied".into(),
                    password_failure: None,
                },
            );
            host.runtime().frame(DT);
            assert_eq!(host.app().motion.pending_count(), 0);
            assert!(!host.app().motion.is_playing());
            press(&mut host, Key::Escape, Mods::default());

            // 2) Cancellation discards pending flight.
            select_entry(&mut host, 0, &b);
            press(&mut host, Key::Delete, Mods::default());
            let req_cancel = host
                .app()
                .browser()
                .last_started_operation()
                .expect("cancel delete started");
            assert_eq!(host.app().motion.pending_count(), 1);
            held.emit(
                req_cancel,
                OperationEvent::Cancelled {
                    request_id: req_cancel,
                    result: CancelledOperation {
                        completed: Vec::new(),
                        failed: Vec::new(),
                        not_attempted: vec![b],
                        affected_locations: Default::default(),
                    },
                },
            );
            host.runtime().frame(DT);
            assert_eq!(host.app().motion.pending_count(), 0);
            assert!(!host.app().motion.is_playing());
            press(&mut host, Key::Escape, Mods::default());

            // 3) Partial failure discards pending flight.
            select_entry(&mut host, 0, &c);
            press(&mut host, Key::Delete, Mods::default());
            let req_partial = host
                .app()
                .browser()
                .last_started_operation()
                .expect("partial delete started");
            assert_eq!(host.app().motion.pending_count(), 1);
            held.emit(
                req_partial,
                OperationEvent::CompletedWithErrors {
                    request_id: req_partial,
                    deleted_locations: Vec::new(),
                    retryable_locations: Vec::new(),
                    has_non_retryable_failures: true,
                    message: "partial failure".into(),
                    blocker: None,
                },
            );
            host.runtime().frame(DT);
            assert_eq!(host.app().motion.pending_count(), 0);
            assert!(!host.app().motion.is_playing());
        },
    );
}

#[test]
fn closing_tab_discards_its_pending_animation() {
    hosted(
        MODULE,
        "closing_tab_discards_its_pending_animation",
        |mut host| {
            let folder = open_folder(&mut host, &["a.txt", "b.txt"]);
            let a = Location::local(folder.path().join("a.txt"));

            // Open a second tab so it can be closed with a pending animation.
            let second_tab = {
                let mut key = None;
                let path = folder.path().to_path_buf();
                host.runtime().update(|app: &mut App, tx| {
                    key = Some(shell::tabs::open(
                        app,
                        Some(Location::local(path.clone())),
                        1,
                        tx,
                    ));
                });
                idle(&mut host);
                key.expect("second tab opened")
            };
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);

            let _held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &a);
            press(&mut host, Key::Delete, Mods::default());
            assert_eq!(host.app().motion.pending_count(), 1);

            host.runtime().update(move |app: &mut App, tx| {
                let _ = shell::tabs::close(app, second_tab, tx);
            });
            idle(&mut host);
            assert_eq!(
                host.app().motion.pending_count(),
                0,
                "closing tab discards its pending animations"
            );
        },
    );
}

fn trashed_fixture_entry(root: &Path, name: &str, original: &Path) -> FileEntry {
    let trash = root.join(format!(".Trash-{}", rustix::process::getuid().as_raw()));
    fs::create_dir_all(trash.join("files")).expect("trash files");
    fs::create_dir_all(trash.join("info")).expect("trash info");
    let physical = trash.join("files").join(name);
    fs::write(&physical, "payload").expect("trashed payload");
    let info = trash.join("info").join(format!("{name}.trashinfo"));
    fs::write(
        &info,
        format!("[Trash Info]\nPath={}\n", original.display()),
    )
    .expect("trashinfo");
    FileEntry {
        location: Location::uri(format!("trash:///{name}")),
        thumbnail_path: Some(physical),
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

#[test]
fn manual_restore_while_viewing_trash_plays_release_flight_and_shakes_trash_icon() {
    let fixture = tempfile::tempdir().expect("fixture");
    let dest = fixture.path().join("release-me.txt");
    let entry = trashed_fixture_entry(fixture.path(), "release-me.txt", &dest);
    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing("trash:///", vec![entry.clone()]);
    let file_source = source.clone();

    hosted_with_source(
        MODULE,
        "manual_restore_while_viewing_trash_plays_release_flight_and_shakes_trash_icon",
        move || Rc::new(file_source.clone()),
        move |mut host| {
            host.app().open(Location::uri("trash:///"));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 1)
                }),
                "Trash listing loaded"
            );
            idle(&mut host);

            let held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &entry.location);

            // Trigger manual Restore and confirm once destinations resolve.
            host.runtime().update(|app: &mut App, tx| {
                let _ = crate::commands::run(app, "restore", crate::commands::On::Focus, tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    has_element_prefix(h, "restore-confirm-")
                        && h.elements().iter().any(|e| {
                            !e.exiting && e.key.as_deref().is_some_and(|k| k.ends_with("-primary"))
                        })
                }),
                "restore confirmation dialog resolved"
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);

            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("restore started");
            assert_eq!(host.app().motion.pending_count(), 1);

            held.emit(
                req_id,
                OperationEvent::Restored {
                    request_id: req_id,
                    locations: vec![entry.location.clone()],
                    restored: vec![Location::local(&dest)],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);

            assert!(
                host.app().motion.is_playing(),
                "release flight started while viewing Trash"
            );
            step_until_idle(&mut host, 1.5);
            assert!(!host.app().motion.is_playing());
            assert!(
                has_element_prefix(&host, "c23-pulse-"),
                "sidebar Trash icon received shake pulse"
            );
        },
    );
}

#[test]
fn fast_docked_deletion_finish_reports_dirty_and_mounts_dissolve_without_row_splice() {
    hosted(
        MODULE,
        "fast_docked_deletion_finish_reports_dirty_and_mounts_dissolve_without_row_splice",
        |mut host| {
            let folder = open_folder(&mut host, &["solo.txt"]);
            let solo = Location::local(folder.path().join("solo.txt"));
            let held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &solo);

            // 1) Directly verify `dock::on_removal_finished` returns `true` for an unrevealed
            //    docked deletion when motion starts a dissolve (even though `dock.complete` is false).
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Delete, shift);
            confirm_delete_dialog(&mut host);
            let req_id = host
                .app()
                .browser()
                .last_started_operation()
                .expect("permanent delete started");
            assert_eq!(host.app().motion.pending_count(), 1);

            let tab = shell::tabs::shown_tab(host.app());
            let mut reported_dirty = false;
            host.runtime().update(|app: &mut App, tx| {
                reported_dirty =
                    crate::transfer::finish_removal_for_test(app, tab, Some(req_id), true, tx);
            });
            assert!(
                reported_dirty,
                "on_removal_finished must return true so shell::poll rebuilds view for MotionLayer"
            );
            assert!(host.app().motion.is_dissolving());
            host.runtime().frame(DT);
            assert!(
                has_element_prefix(&host, "c23-dissolve-"),
                "dissolve fragments mounted on next frame"
            );
            step_until_idle(&mut host, 1.5);
            assert!(!host.app().motion.is_playing());

            // 2) End-to-end: fast docked Move to Trash completing with `locations: []` (no
            //    `EntriesSpliced` dirtying the same poll) still mounts and plays its flight.
            select_entry(&mut host, 0, &solo);
            press(&mut host, Key::Delete, Mods::default());
            let req_trash = host
                .app()
                .browser()
                .last_started_operation()
                .expect("move to trash started");
            assert_eq!(host.app().motion.pending_count(), 1);

            held.emit(
                req_trash,
                OperationEvent::Deleted {
                    request_id: req_trash,
                    locations: Vec::new(),
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);
            assert!(
                host.app().motion.is_playing(),
                "flight stays active instead of aborting at ticks == 3"
            );
            assert!(
                has_element_prefix(&host, "c23-flyer-") || has_element_prefix(&host, "c23-launch-"),
                "flight icon mounted in MotionLayer without unrelated row splice"
            );
            step_until_idle(&mut host, 1.5);
            assert!(!host.app().motion.is_playing());
        },
    );
}

#[test]
fn unrelated_foreground_none_discard_preserves_concurrent_docked_trash_flight() {
    hosted(
        MODULE,
        "unrelated_foreground_none_discard_preserves_concurrent_docked_trash_flight",
        |mut host| {
            let folder = open_folder(&mut host, &["a.txt", "b.txt"]);
            let a = Location::local(folder.path().join("a.txt"));
            let held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &a);

            press(&mut host, Key::Delete, Mods::default());
            let req_trash = host
                .app()
                .browser()
                .last_started_operation()
                .expect("docked move to trash started");
            assert_eq!(host.app().motion.pending_count(), 1);

            // A foreground follow-up with `request_id: None` must NOT wipe the docked flight.
            let tab = shell::tabs::shown_tab(host.app());
            host.runtime().update(|app: &mut App, tx| {
                assert!(!discard_for_op(app, tab, None));
                assert!(!on_removal_finished(app, tab, None, false, false, tx));
            });
            assert_eq!(
                host.app().motion.pending_count(),
                1,
                "concurrent docked flight stays pending"
            );

            // Completing the docked Move to Trash still plays its flight cleanly.
            held.emit(
                req_trash,
                OperationEvent::Deleted {
                    request_id: req_trash,
                    locations: vec![a],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);
            assert!(
                host.app().motion.is_playing(),
                "docked trash flight still plays after unrelated foreground None event"
            );
            step_until_idle(&mut host, 1.5);
            assert!(!host.app().motion.is_playing());
        },
    );
}

#[test]
fn switching_view_modes_settles_active_effects_and_discards_stale_captured_animations() {
    hosted(
        MODULE,
        "switching_view_modes_settles_active_effects_and_discards_stale_captured_animations",
        |mut host| {
            let folder = open_folder(&mut host, &["only.txt"]);
            let only = Location::local(folder.path().join("only.txt"));
            let held = install_held_ops(&mut host);
            select_entry(&mut host, 0, &only);

            // 1) Active dissolve + empty-state deferral in Columns is settled on switch to List.
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Delete, shift);
            confirm_delete_dialog(&mut host);
            let req_dissolve = host
                .app()
                .browser()
                .last_started_operation()
                .expect("permanent delete started");
            held.emit(
                req_dissolve,
                OperationEvent::Deleted {
                    request_id: req_dissolve,
                    locations: vec![only],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);
            assert!(host.app().motion.is_dissolving());
            assert!(defers_empty_state(host.app(), Some(0)));

            host.runtime().update(|app: &mut App, tx| {
                shell::show_view(app, "list", tx);
            });
            idle(&mut host);
            assert!(
                !host.app().motion.is_playing(),
                "view switch settles active dissolve"
            );
            assert!(!host.app().motion.is_dissolving());
            assert!(
                !defers_empty_state(host.app(), Some(0)),
                "view switch clears empty-state deferral from old view"
            );

            // 2) Pending pre-captured flight in List is discarded on switch to Icons.
            let folder2 = open_folder(&mut host, &["stay.txt", "move.txt"]);
            let to_trash = Location::local(folder2.path().join("move.txt"));
            select_entry(&mut host, 0, &to_trash);
            press(&mut host, Key::Delete, Mods::default());
            let req_trash = host
                .app()
                .browser()
                .last_started_operation()
                .expect("move to trash started");
            assert_eq!(host.app().motion.pending_count(), 1);

            host.runtime().update(|app: &mut App, tx| {
                shell::show_view(app, "icons", tx);
            });
            idle(&mut host);
            assert_eq!(
                host.app().motion.pending_count(),
                0,
                "view switch discards pending pre-captured rects from old view"
            );

            held.emit(
                req_trash,
                OperationEvent::Deleted {
                    request_id: req_trash,
                    locations: vec![to_trash],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);
            assert!(
                !host.app().motion.is_playing(),
                "stale rects from List do not play after switching to Icons"
            );
        },
    );
}
