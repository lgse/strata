// SPDX-License-Identifier: MIT

use std::{fs, path::Path, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{
    motion::LAYER,
    progress_dock::{IMMEDIATE_ITEMS, REVEAL_DELAY},
};
use strata_core::model::{FileEntry, Location};
use strata_fs::{
    services::{CancelledOperation, OperationEvent, OperationRequestId},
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
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(host);
    host.runtime().update(|a: &mut App, tx: &mut Tx| {
        if let Some(v) = shell::view_focus(a).map(str::to_owned) {
            tx.focus(v, true);
        }
    });
    idle(host);
    folder
}
fn select(host: &mut Offscreen, depth: usize, loc: &Location) {
    let loc = loc.clone();
    host.runtime().update(move |a: &mut App, tx| {
        let id = shell::id_of(a, &loc);
        (shell::shown_view(a).expect("v").rows.select_only)(a, (depth, id), tx);
    });
    idle(host);
}
fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}
fn start_trash(host: &mut Offscreen) -> OperationRequestId {
    press(host, Key::Delete, Mods::default());
    host.app()
        .browser()
        .last_started_operation()
        .expect("trash")
}
fn start_perm(host: &mut Offscreen) -> OperationRequestId {
    press(
        host,
        Key::Delete,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert!(host.run_until(PATIENCE, |h| has_el(h, "delete-confirm-", true)));
    send_key(
        host,
        KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        },
    );
    host.runtime().frame(DT);
    host.runtime().frame(DT);
    host.app().browser().last_started_operation().expect("perm")
}
fn emit_del(
    host: &mut Offscreen,
    held: &HeldOperations,
    id: OperationRequestId,
    locs: Vec<Location>,
) {
    held.emit(
        id,
        OperationEvent::Deleted {
            request_id: id,
            locations: locs,
        },
    );
    host.runtime().frame(DT);
    host.runtime().frame(DT);
}
fn finish(host: &mut Offscreen) {
    let mut t = 0.0;
    while host.app().motion.is_playing() && t < 1.5 {
        host.runtime().frame(DT);
        t += DT;
    }
    host.runtime().frame(DT);
}
fn has_el(host: &Offscreen, key: &str, prefix: bool) -> bool {
    host.elements().iter().any(|e| {
        !e.exiting
            && e.key
                .as_deref()
                .is_some_and(|k| if prefix { k.starts_with(key) } else { k == key })
    })
}
fn held_ops(host: &mut Offscreen) -> Rc<HeldOperations> {
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    host.runtime().frame(DT);
    held
}
fn show_view(host: &mut Offscreen, mode: &'static str) {
    host.runtime().update(move |a: &mut App, tx| {
        shell::show_view(a, mode, tx);
    });
    idle(host);
}

#[test]
fn dissolve_trash_flight_undo_suppression_and_cancellation() {
    hosted(
        MODULE,
        "dissolve_trash_flight_undo_suppression_and_cancellation",
        |mut host| {
            // 1) Undo plays the outbound flight and clears vanished state.
            let udir = open_folder(&mut host, &["alpha.txt", "beta.txt"]);
            let ap = udir.path().join("alpha.txt");
            let alpha = Location::local(&ap);
            let held = held_ops(&mut host);
            select(&mut host, 0, &alpha);
            let trash = start_trash(&mut host);
            fs::remove_file(&ap).expect("trash alpha");
            emit_del(&mut host, &held, trash, vec![alpha.clone()]);
            finish(&mut host);
            let alpha_id = shell::id_of(host.app(), &alpha);
            assert!(host.app().columns.position(0, alpha_id).is_none());
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('z'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            host.step_virtual(0.0);
            let restore = host.app().browser().last_started_operation().expect("undo");
            assert_ne!(restore, trash);
            fs::write(&ap, b"alpha").expect("restore alpha");
            assert_eq!(host.app().motion.pending_count(), 1);
            held.emit(
                restore,
                OperationEvent::Restored {
                    request_id: restore,
                    locations: vec![alpha.clone()],
                    restored: vec![alpha],
                },
            );
            // Let the monitor deliver the row without spending the animation's time budget.
            let deadline = std::time::Instant::now() + PATIENCE;
            while std::time::Instant::now() < deadline
                && host.app().columns.position(0, alpha_id).is_none()
            {
                host.step_virtual(0.0);
                host.wait_glib(std::time::Duration::from_millis(5));
            }
            assert!(host.app().columns.position(0, alpha_id).is_some());
            let mut saw = host.app().motion.is_playing();
            for _ in 0..80 {
                host.runtime().frame(DT);
                saw |= host.app().motion.is_playing();
                if saw && !host.app().motion.is_playing() {
                    break;
                }
            }
            assert!(saw, "motion never played");
            assert!(!host.app().motion.is_playing(), "motion still playing");
            assert_eq!(host.app().motion.vanished_count(), 0);

            // 2) Dissolve layer + empty-state deferral + surviving row in List + parent-column delete.
            let folder = open_folder(&mut host, &["only.txt"]);
            let only = Location::local(folder.path().join("only.txt"));
            let held = held_ops(&mut host);
            select(&mut host, 0, &only);
            let req = start_perm(&mut host);
            assert!(
                host.app().motion.pending_count() == 1 && defers_empty_state(host.app(), Some(0))
            );
            emit_del(&mut host, &held, req, vec![only]);
            assert!(
                host.app().motion.is_dissolving()
                    && defers_empty_state(host.app(), Some(0))
                    && has_el(&host, LAYER, false)
                    && has_el(&host, "c23-dissolve-", true)
            );
            finish(&mut host);
            assert!(
                !host.app().motion.is_playing()
                    && !defers_empty_state(host.app(), Some(0))
                    && !has_el(&host, LAYER, false)
            );

            show_view(&mut host, "list");
            let dir = open_folder(&mut host, &["alpha.txt", "survivor.txt", "zulu.txt"]);
            let (alpha, surv) = (
                Location::local(dir.path().join("alpha.txt")),
                Location::local(dir.path().join("survivor.txt")),
            );
            let held = held_ops(&mut host);
            select(&mut host, 0, &alpha);
            let req = start_perm(&mut host);
            emit_del(&mut host, &held, req, vec![alpha]);
            assert!(host.app().motion.is_dissolving());
            // A row picked under the fragments is the row the browser acts on.
            select(&mut host, 0, &surv);
            let picked = host.app().browser().selected_entries();
            assert!(picked.len() == 1 && picked[0].location == surv);
            finish(&mut host);
            let sid = shell::id_of(host.app(), &surv);
            assert!(
                host.app().browser().column_entry_counts(0).map(|c| c.total) == Some(2)
                    && (shell::shown_view(host.app()).expect("v").rows.position)(
                        host.app(),
                        (0, sid)
                    )
                    .is_some()
            );

            show_view(&mut host, "columns");
            let dir = folder_of(&["keep.txt"]);
            let sub = dir.path().join("sub");
            fs::create_dir(&sub).expect("sub");
            let child = Location::local(&sub);
            host.app().open(Location::local(dir.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .columns
                    .position(0, shell::id_of(h.app(), &child))
                    .is_some()
            }));
            idle(&mut host);
            let t = child.clone();
            host.runtime().update(move |a: &mut App, _| {
                let p = a.columns.position(0, shell::id_of(a, &t)).unwrap();
                a.browser.activate(0, p);
            });
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().location_at(1).as_ref()
                    == Some(&child))
            );
            host.runtime()
                .update(|a: &mut App, _| a.browser.set_active_column(1));
            idle(&mut host);
            let held = held_ops(&mut host);
            let req = start_perm(&mut host);
            emit_del(&mut host, &held, req, vec![child]);
            assert!(host.app().motion.is_dissolving());
            finish(&mut host);

            // 3) Inbound flight + pulse + hidden sidebar skip.
            let dir = open_folder(&mut host, &["a.txt", "b.txt"]);
            let (a, b) = (
                Location::local(dir.path().join("a.txt")),
                Location::local(dir.path().join("b.txt")),
            );
            let held = held_ops(&mut host);
            select(&mut host, 0, &a);
            let req = start_trash(&mut host);
            emit_del(&mut host, &held, req, vec![a]);
            assert!(host.app().motion.is_playing());
            finish(&mut host);
            assert!(has_el(&host, "c23-pulse-", true));

            host.runtime().update(|a: &mut App, tx| {
                shell::saved(a).change(|p| p.sidebar_expanded = false);
                crate::sidebar::sync_preferences(a, tx);
            });
            idle(&mut host);
            select(&mut host, 0, &b);
            let r_hid = start_trash(&mut host);
            emit_del(&mut host, &held, r_hid, vec![b]);
            for _ in 0..4 {
                host.runtime().frame(DT);
            }
            assert!(!host.app().motion.is_playing() && !has_el(&host, "c23-pulse-", true));
            host.runtime().update(|a: &mut App, tx| {
                shell::saved(a).change(|p| p.sidebar_expanded = true);
                crate::sidebar::sync_preferences(a, tx);
            });
            idle(&mut host);

            // 4) Reduced motion, >= IMMEDIATE_ITEMS, REVEAL_DELAY, op errors, tab close, view switch.
            let names: Vec<String> = (0..IMMEDIATE_ITEMS + 2)
                .map(|i| format!("f-{i:02}.txt"))
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let big = open_folder(&mut host, &refs);
            let (f0, f1) = (
                Location::local(big.path().join(&names[0])),
                Location::local(big.path().join(&names[1])),
            );
            let held = held_ops(&mut host);

            host.runtime()
                .update(|a: &mut App, _| a.look.animations = false);
            idle(&mut host);
            select(&mut host, 0, &f0);
            let r1 = start_perm(&mut host);
            assert!(!defers_empty_state(host.app(), Some(0)));
            emit_del(&mut host, &held, r1, vec![f0.clone()]);
            assert!(!host.app().motion.is_playing() && !host.app().motion.is_dissolving());
            host.runtime()
                .update(|a: &mut App, _| a.look.animations = true);
            idle(&mut host);

            host.runtime()
                .update(|a: &mut App, _| (shell::shown_view(a).expect("v").rows.select_all)(a, 0));
            idle(&mut host);
            let r_big = start_trash(&mut host);
            assert_eq!(host.app().motion.pending_count(), 0);
            emit_del(&mut host, &held, r_big, Vec::new());
            assert!(!host.app().motion.is_playing());

            select(&mut host, 0, &f0);
            let r_slow = start_perm(&mut host);
            host.step_virtual(REVEAL_DELAY + 0.05);
            assert!(
                host.app().motion.pending_count() == 0 && !defers_empty_state(host.app(), Some(0))
            );
            emit_del(&mut host, &held, r_slow, vec![f0.clone()]);
            assert!(!host.app().motion.is_playing());

            for failed in [true, false] {
                select(&mut host, 0, &f1);
                let req = start_trash(&mut host);
                let ev = if failed {
                    OperationEvent::Failed {
                        request_id: req,
                        message: "denied".into(),
                        password_failure: None,
                    }
                } else {
                    OperationEvent::Cancelled {
                        request_id: req,
                        result: CancelledOperation {
                            completed: vec![],
                            failed: vec![],
                            not_attempted: vec![f1.clone()],
                            affected_locations: Default::default(),
                        },
                    }
                };
                held.emit(req, ev);
                host.runtime().frame(DT);
                assert!(host.app().motion.pending_count() == 0 && !host.app().motion.is_playing());
                press(&mut host, Key::Escape, Mods::default());
            }

            let path = big.path().to_path_buf();
            let mut t2 = None;
            host.runtime().update(|a: &mut App, tx| {
                t2 = Some(shell::tabs::open(
                    a,
                    Some(Location::local(path.clone())),
                    1,
                    tx,
                ))
            });
            idle(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            let _h2 = held_ops(&mut host);
            select(&mut host, 0, &f0);
            let _ = start_trash(&mut host);
            let key = t2.expect("t2");
            host.runtime().update(move |a: &mut App, tx| {
                let _ = shell::tabs::close(a, key, tx);
            });
            idle(&mut host);
            assert_eq!(host.app().motion.pending_count(), 0);

            let solo = open_folder(&mut host, &["only.txt"]);
            let only = Location::local(solo.path().join("only.txt"));
            let held3 = held_ops(&mut host);

            // Fast docked deletion: finish_removal returns dirty & mounts dissolve without row splice;
            // docked trash with empty locations plays flight; unrelated None discard keeps pending flight.
            select(&mut host, 0, &only);
            let r_fast = start_perm(&mut host);
            let tab = shell::tabs::shown_tab(host.app());
            let mut dirty = false;
            host.runtime().update(|a: &mut App, tx| {
                dirty = crate::transfer::finish_removal_for_test(a, tab, Some(r_fast), true, tx);
            });
            assert!(dirty && host.app().motion.is_dissolving());
            host.runtime().frame(DT);
            assert!(has_el(&host, "c23-dissolve-", true));
            finish(&mut host);

            select(&mut host, 0, &only);
            let r_tr = start_trash(&mut host);
            host.runtime().update(|a: &mut App, tx| {
                assert!(!discard_for_op(a, tab, None));
                assert!(!on_removal_finished(a, tab, None, false, false, tx));
            });
            assert_eq!(host.app().motion.pending_count(), 1);
            emit_del(&mut host, &held3, r_tr, Vec::new());
            assert!(
                host.app().motion.is_playing()
                    && (has_el(&host, "c23-flyer-", true) || has_el(&host, "c23-launch-", true))
            );
            finish(&mut host);

            select(&mut host, 0, &only);
            let r_dis = start_perm(&mut host);
            emit_del(&mut host, &held3, r_dis, vec![only]);
            assert!(host.app().motion.is_dissolving());
            show_view(&mut host, "list");
            assert!(!host.app().motion.is_playing() && !defers_empty_state(host.app(), Some(0)));
        },
    );
}

fn trashed_entry(root: &Path, name: &str, original: &Path) -> FileEntry {
    let trash = root.join(format!(".Trash-{}", rustix::process::getuid().as_raw()));
    fs::create_dir_all(trash.join("files")).expect("files");
    fs::create_dir_all(trash.join("info")).expect("info");
    let physical = trash.join("files").join(name);
    fs::write(&physical, "payload").expect("payload");
    fs::write(
        trash.join("info").join(format!("{name}.trashinfo")),
        format!("[Trash Info]\nPath={}\n", original.display()),
    )
    .expect("info");
    FileEntry {
        thumbnail_path: Some(physical),
        ..crate::test_support::remote::remote_file_entry(
            Location::uri(format!("trash:///{name}")),
            name,
        )
    }
}

#[test]
fn manual_restore_from_trash_plays_release_flight_and_shakes_trash() {
    let fixture = tempfile::tempdir().expect("fixture");
    let dest = fixture.path().join("release-me.txt");
    let entry = trashed_entry(fixture.path(), "release-me.txt", &dest);
    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing("trash:///", vec![entry.clone()]);
    let fs_src = source.clone();

    hosted_with_source(
        MODULE,
        "manual_restore_from_trash_plays_release_flight_and_shakes_trash",
        move || Rc::new(fs_src.clone()),
        move |mut host| {
            host.app().open(Location::uri("trash:///"));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 1)
            }));
            idle(&mut host);
            let held = held_ops(&mut host);
            select(&mut host, 0, &entry.location);
            host.runtime().update(|a: &mut App, tx| {
                let _ = crate::commands::run(a, "restore", crate::commands::On::Focus, tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| has_el(h, "restore-confirm-", true)
                    && h.elements()
                        .iter()
                        .any(|e| !e.exiting
                            && e.key.as_deref().is_some_and(|k| k.ends_with("-primary"))))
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
            let req = host
                .app()
                .browser()
                .last_started_operation()
                .expect("restore");
            held.emit(
                req,
                OperationEvent::Restored {
                    request_id: req,
                    locations: vec![entry.location.clone()],
                    restored: vec![Location::local(&dest)],
                },
            );
            host.runtime().frame(DT);
            host.runtime().frame(DT);
            assert!(host.app().motion.is_playing());
            finish(&mut host);
            assert!(!host.app().motion.is_playing() && has_el(&host, "c23-pulse-", true));
        },
    );
}
