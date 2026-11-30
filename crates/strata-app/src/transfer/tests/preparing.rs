// SPDX-License-Identifier: MIT

use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use strata_components::progress_dock::{OpId, Placement};
use strata_core::model::Location;
use strata_fs::{
    adapters::{FsOp, FsQuirks, Quirks},
    test_support::operations::HeldOperations,
};
use strata_kit::icons::IconName;

use super::super::{begin_transfer, dialog_open, send_to};
use crate::{
    conflict_dialog, error_dialog,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, hosted, in_own_process, send_key},
};

const MODULE: &str = "transfer::tests::preparing";

/// A destination whose first `Stat` on `notes.txt` blocks until `release` is called.
struct SlowDisk {
    _quirks: FsQuirks,
    release: Option<mpsc::Sender<()>>,
    answered: Arc<AtomicBool>,
    source: PathBuf,
    disk: PathBuf,
    _fixture: tempfile::TempDir,
}

impl SlowDisk {
    fn new(existing_conflict: bool) -> Self {
        let fixture = tempfile::tempdir().expect("slow fixture");
        let source = fixture.path().join("source/notes.txt");
        let disk = fixture.path().join("disk");
        std::fs::create_dir_all(&disk).expect("disk dir");
        std::fs::create_dir_all(fixture.path().join("source")).expect("source dir");
        std::fs::write(&source, b"notes").expect("source file");
        if existing_conflict {
            std::fs::write(disk.join("notes.txt"), b"existing").expect("existing file");
        }
        let (release, held) = mpsc::channel::<()>();
        let answered = Arc::new(AtomicBool::new(false));
        let looked_up = answered.clone();
        let quirks = FsQuirks::install(
            &disk,
            Quirks {
                before: vec![(
                    FsOp::Stat,
                    "notes.txt",
                    0,
                    Box::new(move || {
                        let _ = held.recv();
                        looked_up.store(true, Ordering::SeqCst);
                    }),
                )],
                ..Quirks::ext4()
            },
        );
        Self {
            _quirks: quirks,
            release: Some(release),
            answered,
            source,
            disk,
            _fixture: fixture,
        }
    }

    fn paste(&self, host: &mut Offscreen, moving: bool) {
        let dest = Location::local(&self.disk);
        let src = Location::local(&self.source);
        host.runtime().update(move |app, _| {
            begin_transfer(app, dest, vec![src], moving);
        });
    }

    fn release(&mut self) {
        if let Some(tx) = self.release.take() {
            let _ = tx.send(());
        }
    }

    fn wait_answered(&self, host: &mut Offscreen, what: &str) {
        let ok = host.run_until(PATIENCE, |_| self.answered.load(Ordering::SeqCst));
        assert!(ok, "timed out waiting for {what}");
        while host.turn() {}
    }

    fn wait_answered_glib(&self, what: &str) {
        let context = glib::MainContext::default();
        let deadline = Instant::now() + PATIENCE;
        while !self.answered.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..20 {
            context.iteration(false);
        }
    }

    fn untouched(&self) -> bool {
        !self.disk.join("notes.txt").exists() && self.source.exists()
    }

    fn transferred(&self, moving: bool) -> bool {
        std::fs::read(self.disk.join("notes.txt")).ok().as_deref() == Some(b"notes")
            && self.source.exists() != moving
    }
}

impl Drop for SlowDisk {
    fn drop(&mut self) {
        self.release();
    }
}

fn a11y_node_by_key(host: &Offscreen, key: &str) -> Option<(String, String, bool)> {
    let tree = host.runtime_ref().accessibility_tree();
    tree.nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .map(|(_, node)| {
            (
                node.label().unwrap_or_default().to_owned(),
                node.description().unwrap_or_default().to_owned(),
                node.is_busy(),
            )
        })
}

fn collect_buttons<'a>(node: &'a serde_json::Value, out: &mut Vec<&'a serde_json::Value>) {
    if matches!(node["role"].as_str(), Some("button" | "default-button")) {
        out.push(node);
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            collect_buttons(child, out);
        }
    }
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

fn click_button_named(host: &mut Offscreen, name: &str) {
    let tree = host.tree();
    let mut buttons = Vec::new();
    collect_buttons(&tree, &mut buttons);
    let key = buttons
        .iter()
        .find(|node| node["name"] == name)
        .unwrap_or_else(|| panic!("no button named {name:?} in {buttons:?}"))["key"]
        .as_str()
        .expect("button has key")
        .to_owned();
    click_key(host, &key);
}

fn assert_preparing_revealed(host: &Offscreen, op_id: OpId, moving: bool, disk: &SlowDisk) {
    let op = host
        .app()
        .progress_dock
        .ops
        .dock
        .op(op_id)
        .expect("preparing op in dock");
    assert!(op.revealed(), "preparing op revealed after delay");
    assert_eq!(op.shown.count, None, "no item count while preparing");
    assert_eq!(op.shown.fraction, None, "indeterminate bar while preparing");
    assert_eq!(&*op.live.meta.get(), "Preparing items…");
    assert_eq!(&*op.live.percent.get(), "…");
    let dest_path = Location::local(&disk.disk).display_path();
    let expected_label = format!("→ {dest_path}");
    let expected_desc = format!("Destination: {dest_path}");
    assert_eq!(
        op.spec.destination.as_deref(),
        Some(expected_label.as_str())
    );
    assert_eq!(
        op.spec.destination_description.as_deref(),
        Some(expected_desc.as_str())
    );
    if moving {
        assert_eq!(op.spec.placement, Placement::Dialog);
        assert_eq!(op.title(), "Moving items");
        assert_eq!(op.shown.icon, Some(IconName::Folder));
        assert_eq!(op.shown.items_line.as_deref(), Some("Preparing items…"));
        assert!(dialog_open(host.app()), "move preparing opens modal dialog");
    } else {
        assert_eq!(op.spec.placement, Placement::Dock);
        assert_eq!(op.title(), "Copying items");
        assert_eq!(op.shown.icon, Some(IconName::Copy));
        assert_eq!(op.shown.info, "notes.txt");
        assert!(!dialog_open(host.app()), "copy preparing stays docked");
        assert_eq!(
            a11y_node_by_key(host, &format!("dock-card-{op_id}")),
            Some(("Copying items".to_owned(), expected_desc, true))
        );
        assert!(a11y_node_by_key(host, &format!("dock-card-{op_id}-cancel")).is_some());
    }
}

fn cancel_preparing_ui(host: &mut Offscreen, op_id: OpId, moving: bool) {
    if moving {
        click_button_named(host, "Cancel");
    } else {
        click_key(host, &format!("dock-card-{op_id}-cancel"));
    }
}

#[test]
fn slow_destination_shows_preparing_ui_and_cancels_or_completes() {
    hosted(
        MODULE,
        "slow_destination_shows_preparing_ui_and_cancels_or_completes",
        |mut host| {
            for (moving, cancelled) in [(false, true), (true, true), (false, false), (true, false)]
            {
                let mut disk = SlowDisk::new(false);
                let ops_before = host.app().browser().last_started_operation();

                disk.paste(&mut host, moving);
                host.step_virtual(0.0);
                assert_eq!(host.app().transfer.preparing.len(), 1);
                let op_id = host.app().transfer.preparing[0].op_id;
                let cancellable = host.app().transfer.preparing[0].cancellable.clone();
                assert!(
                    shell::tabs::is_busy(host.app(), shell::tabs::shown_tab(host.app())),
                    "tab is busy while preparing"
                );
                assert!(
                    !host
                        .app()
                        .progress_dock
                        .ops
                        .dock
                        .op(op_id)
                        .is_some_and(|op| op.revealed()),
                    "preparing UI stays hidden before the reveal delay"
                );
                host.step_virtual(0.2);
                assert!(
                    !host
                        .app()
                        .progress_dock
                        .ops
                        .dock
                        .op(op_id)
                        .is_some_and(|op| op.revealed()),
                    "preparing UI still hidden at 200 ms"
                );

                // Step past the 350 ms reveal delay.
                host.step_virtual(0.2);
                assert_preparing_revealed(&host, op_id, moving, &disk);

                // Duplicate request while preparing is ignored.
                disk.paste(&mut host, moving);
                host.step_virtual(0.0);
                assert_eq!(host.app().transfer.preparing.len(), 1);
                assert_eq!(host.app().browser().last_started_operation(), ops_before);

                let started_req = if cancelled {
                    cancel_preparing_ui(&mut host, op_id, moving);
                    assert!(cancellable.is_cancelled(), "cancel triggers cancellable");
                    assert!(host.app().transfer.preparing.is_empty());
                    assert!(host.app().progress_dock.ops.dock.op(op_id).is_none());
                    assert!(!dialog_open(host.app()));
                    assert!(!shell::tabs::is_busy(
                        host.app(),
                        shell::tabs::shown_tab(host.app())
                    ));
                    assert!(!conflict_dialog::is_open(host.app()));
                    assert!(!error_dialog::shown_details(host.app()).is_some());

                    // Pasting the same item again immediately works even before the cancelled probe unblocks.
                    disk.paste(&mut host, moving);
                    let transferred = host.run_until(PATIENCE, |_| disk.transferred(moving));
                    assert!(transferred, "second paste after cancel completes");
                    let req = host.app().browser().last_started_operation();
                    assert_ne!(req, ops_before, "second paste started a transfer");
                    disk.release();
                    disk.wait_answered(&mut host, "cancelled probe to unblock");
                    req
                } else {
                    disk.release();
                    let transferred = host.run_until(PATIENCE, |_| disk.transferred(moving));
                    assert!(transferred, "slow paste completes after disk answers");
                    disk.wait_answered(&mut host, "slow disk to answer");
                    let req = host.app().browser().last_started_operation();
                    assert_ne!(req, ops_before, "slow paste started a transfer");
                    req
                };

                // Wait for the browser transfer and its progress dialog to finish before the next iteration.
                let settled = host.run_until(PATIENCE, |h| {
                    !shell::tabs::is_busy(h.app(), shell::tabs::shown_tab(h.app()))
                        && !dialog_open(h.app())
                });
                assert!(settled, "tab returns to idle after iteration");
                while host.turn() {}
                assert!(host.app().transfer.preparing.is_empty());
                assert!(!conflict_dialog::is_open(host.app()));
                assert!(!error_dialog::shown_details(host.app()).is_some());
                assert_eq!(
                    host.app().browser().last_started_operation(),
                    started_req,
                    "moving={moving} cancelled={cancelled}: no duplicate or cancelled transfer started"
                );
            }
        },
    );
}

#[test]
fn slow_preparation_hands_off_immediately_to_active_transfer() {
    hosted(
        MODULE,
        "slow_preparation_hands_off_immediately_to_active_transfer",
        |mut host| {
            for moving in [false, true] {
                let held = Rc::new(HeldOperations::default());
                host.app().browser().set_operation_provider(held.clone());
                host.step_virtual(0.0);

                let before_req = host.app().browser().last_started_operation();
                let mut disk = SlowDisk::new(false);
                disk.paste(&mut host, moving);
                host.step_virtual(0.0);
                let op_id = host.app().transfer.preparing[0].op_id;
                host.step_virtual(0.4);
                assert_preparing_revealed(&host, op_id, moving, &disk);

                // Release the probe and drive only GLib + zero-dt turns (no virtual clock advance).
                disk.release();
                let deadline = Instant::now() + PATIENCE;
                while host.app().browser().last_started_operation() == before_req {
                    assert!(Instant::now() < deadline, "timed out waiting for handoff");
                    host.turn_virtual_zero();
                    host.wait_glib(Duration::from_millis(5));
                }
                while host.turn_virtual_zero() {}

                let op = host
                    .app()
                    .progress_dock
                    .ops
                    .dock
                    .op(op_id)
                    .expect("active transfer reuses the preparing op id");
                assert!(
                    op.revealed(),
                    "moving={moving}: revealed preparing UI stays visible without re-delaying"
                );
                assert_eq!(op.shown.count.as_deref(), Some("0/1"));
                assert_eq!(dialog_open(host.app()), moving);
                assert!(host.app().transfer.preparing.is_empty());

                // Clean up the held operation before the next iteration.
                let req_id = host
                    .app()
                    .browser()
                    .last_started_operation()
                    .expect("active request");
                held.emit(
                    req_id,
                    strata_fs::services::OperationEvent::Pasted {
                        request_id: req_id,
                        locations: Vec::new(),
                    },
                );
                while host.turn_virtual_zero() {}
            }
        },
    );
}

#[test]
fn escape_cancels_slow_move_preparing_dialog() {
    hosted(
        MODULE,
        "escape_cancels_slow_move_preparing_dialog",
        |mut host| {
            let mut disk = SlowDisk::new(false);
            disk.paste(&mut host, true);
            host.step_virtual(0.0);
            let op_id = host.app().transfer.preparing[0].op_id;
            let cancellable = host.app().transfer.preparing[0].cancellable.clone();

            host.step_virtual(0.4);
            assert_preparing_revealed(&host, op_id, true, &disk);

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            host.step_virtual(0.0);
            assert!(cancellable.is_cancelled());
            assert!(host.app().transfer.preparing.is_empty());
            assert!(host.app().progress_dock.ops.dock.op(op_id).is_none());
            assert!(!dialog_open(host.app()));

            disk.release();
            disk.wait_answered(&mut host, "cancelled move probe to unblock");
            assert!(disk.untouched());
            assert!(!conflict_dialog::is_open(host.app()));
            assert!(!error_dialog::shown_details(host.app()).is_some());
        },
    );
}

#[test]
fn slow_destination_conflict_dismisses_preparing_ui_before_prompt() {
    hosted(
        MODULE,
        "slow_destination_conflict_dismisses_preparing_ui_before_prompt",
        |mut host| {
            for moving in [false, true] {
                let mut disk = SlowDisk::new(true);
                disk.paste(&mut host, moving);
                host.step_virtual(0.0);
                let op_id = host.app().transfer.preparing[0].op_id;

                host.step_virtual(0.4);
                assert_preparing_revealed(&host, op_id, moving, &disk);

                disk.release();
                let prompted = host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app()));
                assert!(
                    prompted,
                    "conflict prompt opens after slow destination answers"
                );
                while host.turn() {}

                assert!(
                    host.app().progress_dock.ops.dock.op(op_id).is_none(),
                    "preparing card/dialog is dismissed before conflict prompt"
                );
                assert!(!dialog_open(host.app()));
                assert!(host.app().transfer.preparing.is_empty());
                assert!(!error_dialog::shown_details(host.app()).is_some());

                // Dismiss the conflict dialog before the next iteration.
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Escape,
                        mods: Mods::default(),
                    },
                );
                while host.turn() {}
                assert!(!conflict_dialog::is_open(host.app()));
            }
        },
    );
}

#[test]
fn slow_destination_error_dismisses_preparing_ui_before_error_dialog() {
    hosted(
        MODULE,
        "slow_destination_error_dismisses_preparing_ui_before_error_dialog",
        |mut host| {
            let fixture = tempfile::tempdir().expect("fixture");
            let source = fixture.path().join("notes.txt");
            let missing_root = fixture.path().join("unmounted");
            std::fs::write(&source, b"notes").expect("source");
            let src_loc = Location::local(&source);
            let root_for_resolver = missing_root.clone();

            host.runtime().update(move |app, _| {
                send_to::send_to_removable_device_with_resolver(
                    app,
                    "volume:missing",
                    vec![src_loc],
                    move |_| Some(root_for_resolver),
                );
            });
            host.step_virtual(0.0);
            let op_id = host.app().transfer.preparing.first().map(|task| task.op_id);
            let failed =
                host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some());
            assert!(failed, "error dialog opens for unavailable destination");
            while host.turn() {}

            if let Some(op_id) = op_id {
                assert!(
                    host.app().progress_dock.ops.dock.op(op_id).is_none(),
                    "preparing card is dismissed before error dialog"
                );
            }
            assert!(host.app().transfer.preparing.is_empty());
        },
    );
}

#[test]
fn closing_tab_while_preparing_cancels_probe_and_copies_nothing() {
    hosted(
        MODULE,
        "closing_tab_while_preparing_cancels_probe_and_copies_nothing",
        |mut host| {
            for moving in [false, true] {
                let mut disk = SlowDisk::new(false);
                let tab1 = shell::tabs::shown_tab(host.app());
                let other = tempfile::tempdir().expect("other tab");
                let other_loc = Location::local(other.path());
                host.runtime().update(move |app, tx| {
                    let tab2 = shell::tabs::open(app, Some(other_loc), 1, tx);
                    assert_ne!(tab2, tab1);
                    shell::tabs::show(app, tab1, tx);
                });
                host.step_virtual(0.0);

                disk.paste(&mut host, moving);
                host.step_virtual(0.0);
                let op_id = host.app().transfer.preparing[0].op_id;
                let cancellable = host.app().transfer.preparing[0].cancellable.clone();

                host.step_virtual(0.4);
                assert_preparing_revealed(&host, op_id, moving, &disk);

                host.runtime().update(move |app, tx| {
                    assert!(shell::tabs::close(app, tab1, tx));
                });
                host.step_virtual(0.0);

                assert!(
                    cancellable.is_cancelled(),
                    "closing the tab cancels the in-flight preparation probe"
                );
                assert!(!dialog_open(host.app()));
                assert!(host.app().transfer.preparing.is_empty());

                disk.release();
                disk.wait_answered(&mut host, "tab-closed probe to unblock");
                assert!(
                    disk.untouched(),
                    "transfer whose tab closed while preparing copies nothing"
                );
                assert!(!conflict_dialog::is_open(host.app()));
                assert!(!error_dialog::shown_details(host.app()).is_some());
            }
        },
    );
}

#[test]
fn dropping_window_while_preparing_cancels_probe_and_copies_nothing() {
    in_own_process(
        &format!("{MODULE}::dropping_window_while_preparing_cancels_probe_and_copies_nothing"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            for moving in [false, true] {
                let mut host = Offscreen::new(ui, startup::load_settings());
                let mut disk = SlowDisk::new(false);
                disk.paste(&mut host, moving);
                host.step_virtual(0.0);
                let op_id = host.app().transfer.preparing[0].op_id;
                let cancellable = host.app().transfer.preparing[0].cancellable.clone();

                host.step_virtual(0.4);
                assert_preparing_revealed(&host, op_id, moving, &disk);

                drop(host);
                assert!(
                    cancellable.is_cancelled(),
                    "dropping the window cancels the in-flight preparation probe"
                );

                disk.release();
                disk.wait_answered_glib("window-closed probe to unblock");
                assert!(
                    disk.untouched(),
                    "transfer whose window closed while preparing copies nothing"
                );
            }
        },
    );
}
