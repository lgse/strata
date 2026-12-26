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
use rune::{Key, KeyEvent};
use strata_components::progress_dock::{OpId, Placement};
use strata_core::model::Location;
use strata_fs::{
    adapters::{FsOp, FsQuirks, Quirks},
    services::{OperationEvent, PasteItem, TransferConflict},
    test_support::operations::HeldOperations,
};

use super::{
    super::{begin_transfer, dialog_open, send_to, transfer_to_chosen},
    a11y_node, click_key, dock_op, last_op, wait_listed,
};
use crate::{
    conflict_dialog, error_dialog,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, hosted, in_own_process, send_key},
};

const MODULE: &str = "transfer::tests::preparing";

struct SlowDisk {
    _quirks: FsQuirks,
    release: Option<mpsc::Sender<()>>,
    answered: Arc<AtomicBool>,
    source: PathBuf,
    disk: PathBuf,
    _fixture: tempfile::TempDir,
}

impl SlowDisk {
    fn new(conflict: bool) -> Self {
        let fixture = tempfile::tempdir().expect("fixture");
        let (source, disk) = (
            fixture.path().join("source/notes.txt"),
            fixture.path().join("disk"),
        );
        std::fs::create_dir_all(&disk).expect("disk");
        std::fs::create_dir_all(fixture.path().join("source")).expect("src");
        std::fs::write(&source, b"notes").expect("notes");
        if conflict {
            std::fs::write(disk.join("notes.txt"), b"existing").expect("existing");
        }
        let (release, held) = mpsc::channel();
        let answered = Arc::new(AtomicBool::new(false));
        let flag = answered.clone();
        let quirks = FsQuirks::install(
            &disk,
            Quirks {
                before: vec![(
                    FsOp::Stat,
                    "notes.txt",
                    0,
                    Box::new(move || {
                        let _ = held.recv();
                        flag.store(true, Ordering::SeqCst);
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
        let (dst, src) = (Location::local(&self.disk), Location::local(&self.source));
        host.runtime()
            .update(move |app, _| begin_transfer(app, dst, vec![src], moving));
    }
    fn release(&mut self) {
        if let Some(tx) = self.release.take() {
            let _ = tx.send(());
        }
    }
    fn wait_answered(&self, host: &mut Offscreen) {
        assert!(host.run_until(PATIENCE, |_| self.answered.load(Ordering::SeqCst)));
        while host.turn() {}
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

fn assert_revealed(host: &Offscreen, op_id: OpId, moving: bool) {
    let op = host.app().progress_dock.ops.dock.op(op_id).expect("op");
    assert!(
        op.revealed() && op.shown.count.is_none() && &*op.live.meta.get() == "Preparing items…"
    );
    assert!(op.spec.placement == Placement::Dock && !dialog_open(host.app()));
    assert_eq!(
        op.spec.cancel_label,
        if moving {
            "Cancel moving"
        } else {
            "Cancel copying"
        }
    );
}

#[test]
fn slow_preparing_ui_delay_dedup_cancel_complete_conflict_error_and_tabs() {
    hosted(
        MODULE,
        "slow_preparing_ui_delay_dedup_cancel_complete_conflict_error_and_tabs",
        run_preparing,
    );
}

fn run_preparing(mut host: Offscreen) {
    // 1. Copy and move: delayed reveal, deduplication, dock cancellation and retry.
    for moving in [false, true] {
        let mut disk = SlowDisk::new(false);
        disk.paste(&mut host, moving);
        host.step_virtual(0.0);
        assert_eq!(host.app().transfer.preparing.len(), 1);
        let op_id = host.app().transfer.preparing[0].op_id;
        let cancel = host.app().transfer.preparing[0].cancellable.clone();
        assert!(shell::tabs::is_busy(
            host.app(),
            shell::tabs::shown_tab(host.app())
        ));
        host.step_virtual(0.2);
        assert!(!dock_op(&host, op_id).is_some_and(|o| o.revealed()));
        host.step_virtual(0.2);
        assert_revealed(&host, op_id, moving);

        disk.paste(&mut host, moving);
        host.step_virtual(0.0);
        assert_eq!(host.app().transfer.preparing.len(), 1);

        click_key(&mut host, &format!("dock-card-{op_id}-cancel"));
        assert!(cancel.is_cancelled() && host.app().transfer.preparing.is_empty());
        if moving {
            disk.release();
            disk.wait_answered(&mut host);
            assert!(disk.untouched());
        } else {
            disk.paste(&mut host, false);
            assert!(host.run_until(PATIENCE, |_| disk.transferred(false)));
            disk.release();
            disk.wait_answered(&mut host);
        }
        assert!(host.run_until(PATIENCE, |h| !shell::tabs::is_busy(
            h.app(),
            shell::tabs::shown_tab(h.app())
        ) && !dialog_open(h.app())));
        while host.turn() {}
    }

    // 2. Conflict & destination error dismiss preparing UI before opening prompt/error dialog.
    let mut disk = SlowDisk::new(true);
    disk.paste(&mut host, true);
    host.step_virtual(0.0);
    let op_id = host.app().transfer.preparing[0].op_id;
    host.step_virtual(0.4);
    assert_revealed(&host, op_id, true);
    disk.release();
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}
    assert!(
        dock_op(&host, op_id).is_none()
            && !dialog_open(host.app())
            && host.app().transfer.preparing.is_empty()
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    while host.turn() {}

    let err_dir = tempfile::tempdir().expect("err");
    let err_src = err_dir.path().join("notes.txt");
    let missing = err_dir.path().join("unmounted");
    std::fs::write(&err_src, b"notes").expect("notes");
    let sl = Location::local(&err_src);
    host.runtime().update(move |app, _| {
        send_to::send_to_removable_device_with_resolver(
            app,
            "volume:missing",
            vec![sl],
            move |_| Some(missing),
        )
    });
    host.step_virtual(0.0);
    let err_op = host.app().transfer.preparing.first().map(|t| t.op_id);
    assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
    while host.turn() {}
    assert!(
        err_op.is_none_or(|id| dock_op(&host, id).is_none())
            && host.app().transfer.preparing.is_empty()
    );
    send_key(&mut host, KeyEvent::from(Key::Escape));
    while host.turn() {}

    // 3. Parked-tab cancel from another tab, and closing tab while preparing cancels probe.
    for close_tab in [false, true] {
        let mut disk = SlowDisk::new(false);
        let tab1 = shell::tabs::shown_tab(host.app());
        let other = tempfile::tempdir().expect("other");
        let ol = Location::local(other.path());
        let mut tab2 = tab1;
        host.runtime().update(|app, tx| {
            tab2 = shell::tabs::open(app, Some(ol), 1, tx);
            shell::tabs::show(app, tab1, tx);
        });
        host.step_virtual(0.0);
        disk.paste(&mut host, close_tab);
        host.step_virtual(0.0);
        let op_id = host.app().transfer.preparing[0].op_id;
        let cancel = host.app().transfer.preparing[0].cancellable.clone();
        host.step_virtual(0.4);
        assert_revealed(&host, op_id, close_tab);
        if close_tab {
            host.runtime()
                .update(move |app, tx| assert!(shell::tabs::close(app, tab1, tx)));
            host.step_virtual(0.0);
        } else {
            host.runtime().update(move |app, tx| {
                shell::tabs::show(app, tab2, tx);
            });
            host.step_virtual(0.0);
            assert!(
                a11y_node(&host, &format!("dock-card-{op_id}")).is_some()
                    && shell::tabs::is_busy(host.app(), tab1)
            );
            click_key(&mut host, &format!("dock-card-{op_id}-cancel"));
            host.runtime()
                .update(move |app, tx| assert!(shell::tabs::close(app, tab2, tx)));
            host.step_virtual(0.0);
        }
        assert!(
            cancel.is_cancelled()
                && !dialog_open(host.app())
                && host.app().transfer.preparing.is_empty()
        );
        disk.release();
        disk.wait_answered(&mut host);
        assert!(disk.untouched());
    }

    // 4. Handoff reuses preparing op_id immediately without re-delaying.
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    let before = host.app().browser().last_started_operation();
    let mut disk = SlowDisk::new(false);
    disk.paste(&mut host, false);
    host.step_virtual(0.0);
    let op_id = host.app().transfer.preparing[0].op_id;
    host.step_virtual(0.4);
    disk.release();
    let deadline = Instant::now() + PATIENCE;
    while host.app().browser().last_started_operation() == before {
        assert!(Instant::now() < deadline, "handoff timeout");
        host.turn_virtual_zero();
        host.wait_glib(Duration::from_millis(5));
    }
    while host.turn_virtual_zero() {}
    let op = dock_op(&host, op_id).expect("reused");
    assert!(op.revealed() && op.shown.count.as_deref() == Some("0/1"));
    let req = last_op(&host);
    held.emit(
        req,
        OperationEvent::Pasted {
            request_id: req,
            locations: Vec::new(),
        },
    );
    while host.turn_virtual_zero() {}
}

#[test]
fn dropping_window_while_preparing_cancels_probe() {
    in_own_process(
        &format!("{MODULE}::dropping_window_while_preparing_cancels_probe"),
        &[],
        run_drop_cancels,
    );
}

fn run_drop_cancels() {
    let ui = UiThread::claim().expect("UI");
    let mut host = Offscreen::new(ui, startup::load_settings());
    let mut disk = SlowDisk::new(false);
    disk.paste(&mut host, true);
    host.step_virtual(0.0);
    let cancel = host.app().transfer.preparing[0].cancellable.clone();
    host.step_virtual(0.4);
    drop(host);
    assert!(cancel.is_cancelled());
    disk.release();
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + PATIENCE;
    while !disk.answered.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline);
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(disk.untouched());
}

#[test]
fn copies_overlap_and_moves_queue_cancellable_transfers() {
    hosted(
        MODULE,
        "copies_overlap_and_moves_queue_cancellable_transfers",
        |mut host| {
            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());
            let root = tempfile::tempdir().unwrap();
            let dest = root.path().join("dest");
            std::fs::create_dir(&dest).unwrap();
            let submit = |host: &mut Offscreen, name: &str, moving| {
                let src = root.path().join(name);
                std::fs::write(&src, name).unwrap();
                let dst = Location::local(&dest);
                host.runtime().update(move |app, _| {
                    begin_transfer(app, dst, vec![Location::local(src)], moving)
                });
            };
            submit(&mut host, "first", false);
            assert!(host.run_until(PATIENCE, |h| h.app().browser().has_background_operations()));
            let first = last_op(&host);
            submit(&mut host, "second", false);
            assert!(host.run_until(PATIENCE, |h| last_op(h) != first
                && h.app().browser().is_background_operation(last_op(h))));
            let second = last_op(&host);
            assert!(host.app().browser().is_background_operation(first));
            let finish = |request_id| {
                held.emit(
                    request_id,
                    OperationEvent::Pasted {
                        request_id,
                        locations: Vec::new(),
                    },
                );
            };
            finish(first);
            finish(second);
            submit(&mut host, "move", true);
            assert!(host.run_until(PATIENCE, |h| h.app().browser().has_foreground_operation()));
            let moving = last_op(&host);
            host.step_virtual(0.0);
            host.step_virtual(0.4);
            assert!(!dialog_open(host.app()));
            submit(&mut host, "cancel", true);
            submit(&mut host, "later", false);
            let cancel = host.app().transfer.preparing[0].op_id;
            host.step_virtual(0.0);
            host.step_virtual(0.4);
            assert_revealed(&host, cancel, true);
            click_key(&mut host, &format!("dock-card-{cancel}-cancel"));
            assert!(!held.cancelled(moving) && last_op(&host) == moving);
            std::fs::write(dest.join("later"), "created during move").unwrap();
            finish(moving);
            assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
            assert_eq!(
                conflict_dialog::shown_name_of_open(host.app()),
                Some("later")
            );
            assert_eq!(last_op(&host), moving);
        },
    );
}

#[test]
fn a_finished_move_to_leaves_a_tab_that_browsed_away_where_it_is() {
    hosted(
        MODULE,
        "a_finished_move_to_leaves_a_tab_that_browsed_away_where_it_is",
        |mut host| {
            let root = tempfile::tempdir().unwrap();
            let folder = |name: &str| {
                let path = root.path().join(name);
                std::fs::create_dir(&path).unwrap();
                Location::local(path)
            };
            let (from, to, elsewhere) = (folder("from"), folder("to"), folder("elsewhere"));
            let source = Location::local(root.path().join("from/notes.txt"));
            std::fs::write(source.native_path().unwrap(), "notes").unwrap();
            host.app().open(from.clone());
            wait_listed(&mut host, &from);
            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());

            let (dst, moved) = (to, source.clone());
            host.runtime()
                .update(move |app, _| transfer_to_chosen(app, dst, vec![moved], true));
            assert!(host.run_until(PATIENCE, |h| h.app().browser().has_foreground_operation()));
            let request_id = last_op(&host);
            host.step_virtual(0.0);
            host.app().open(elsewhere.clone());
            wait_listed(&mut host, &elsewhere);
            held.emit(
                request_id,
                OperationEvent::Pasted {
                    request_id,
                    locations: vec![source],
                },
            );
            assert!(host.run_until(PATIENCE, |h| !h.app().browser().has_foreground_operation()));
            while host.turn() {}
            assert_eq!(host.app().browser().active_location(), Some(elsewhere));
        },
    );
}

#[test]
fn late_preparing_copy_does_not_cancel_running_move() {
    hosted(
        MODULE,
        "late_preparing_copy_does_not_cancel_running_move",
        run_late_preparing_move_guard,
    );
}

fn run_late_preparing_move_guard(mut host: Offscreen) {
    let held = Rc::new(HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    let mut disk = SlowDisk::new(false);
    let move_src = disk.source.with_file_name("other.txt");
    std::fs::write(&move_src, b"move-me").expect("move_src");

    // 1. Copy starts preparing on a slow disk.
    disk.paste(&mut host, false);
    host.step_virtual(0.0);
    let prep_op = host.app().transfer.preparing[0].op_id;
    host.step_virtual(0.4);
    assert_revealed(&host, prep_op, false);

    // 2. While the copy is preparing, a non-backgroundable foreground move starts in the same tab.
    let (dst_l, mv_l) = (Location::local(&disk.disk), Location::local(&move_src));
    host.runtime().update(move |app, _| {
        app.browser.transfer(
            dst_l,
            vec![PasteItem {
                source: mv_l,
                conflict: TransferConflict::FailIfExists,
                target_name: None,
            }],
            true,
            false,
        );
    });
    let mv_req = last_op(&host);
    host.step_virtual(0.0);
    assert!(host.app().browser().is_current_operation(mv_req));

    // 3. A late probe waits without blocking input or replacing the move.
    disk.release();
    assert!(host.run_until(PATIENCE, |h| !h.app().progress_dock.waiting.is_empty()));
    host.step_virtual(0.4);
    assert_revealed(&host, prep_op, false);
    assert!(error_dialog::shown_details(host.app()).is_none());
    assert!(!held.cancelled(mv_req) && host.app().browser().is_current_operation(mv_req));
    held.emit(
        mv_req,
        OperationEvent::Pasted {
            request_id: mv_req,
            locations: Vec::new(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| h.app().browser().has_background_operations()));
    let copy = last_op(&host);
    assert_ne!(copy, mv_req);
    assert!(host.app().transfer.preparing.is_empty());
    held.emit(
        copy,
        OperationEvent::Pasted {
            request_id: copy,
            locations: Vec::new(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| !h.app().browser().has_background_operations()));

    // 4. Pre-docking a backgroundable copy that finishes before TransferStarted drains leaves no stuck dialog.
    let tab = shell::tabs::shown_tab(host.app());
    let (dst_l2, cp_l) = (Location::local(&disk.disk), Location::local(&move_src));
    let held_finish = held.clone();
    host.runtime().update(move |app, _| {
        app.browser.transfer(
            dst_l2,
            vec![PasteItem {
                source: cp_l,
                conflict: TransferConflict::FailIfExists,
                target_name: None,
            }],
            false,
            false,
        );
        let cp_req = app.browser.last_started_operation().expect("cp_req");
        assert!(super::super::dock_foreground_if_backgroundable(app, tab));
        held_finish.emit(
            cp_req,
            OperationEvent::Pasted {
                request_id: cp_req,
                locations: Vec::new(),
            },
        );
    });
    host.step_virtual(0.0);
    host.step_virtual(0.4);
    assert!(
        !dialog_open(host.app())
            && host.app().progress_dock.ops.foreground_op_id(tab).is_none()
            && !host.app().browser().has_foreground_operation()
            && !host.app().browser().has_background_operations()
    );
}

#[test]
fn hidden_tab_conflict_prompt_survives_unrelated_tab_close_and_drops_on_origin_close() {
    hosted(
        MODULE,
        "hidden_tab_conflict_prompt_survives_unrelated_tab_close_and_drops_on_origin_close",
        run_hidden_tab_conflict_prompt,
    );
}

fn run_hidden_tab_conflict_prompt(mut host: Offscreen) {
    // 1. Hidden Tab 1 collision opens over Tab 2, survives closing Tab 2, and completes on Tab 1.
    let mut disk = SlowDisk::new(true);
    let tab1 = shell::tabs::shown_tab(host.app());
    disk.paste(&mut host, false);
    host.step_virtual(0.0);
    let other = tempfile::tempdir().expect("other");
    let ol = Location::local(other.path());
    let mut tab2 = tab1;
    host.runtime().update(|app, tx| {
        tab2 = shell::tabs::open(app, Some(ol.clone()), 1, tx);
    });
    host.step_virtual(0.0);
    assert_eq!(shell::tabs::shown_tab(host.app()), tab2);

    disk.release();
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}

    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::close(app, tab2, tx)));
    host.step_virtual(0.0);
    assert_eq!(shell::tabs::shown_tab(host.app()), tab1);
    assert!(conflict_dialog::is_open(host.app()));

    send_key(&mut host, KeyEvent::from(Key::Enter));
    assert!(host.run_until(PATIENCE, |_| disk.transferred(false)));
    assert!(host.run_until(PATIENCE, |h| !conflict_dialog::is_open(h.app())));

    // 2. Closing the origin tab itself dismisses its open conflict prompt.
    let mut disk2 = SlowDisk::new(true);
    let tab1 = shell::tabs::shown_tab(host.app());
    disk2.paste(&mut host, false);
    host.step_virtual(0.0);
    let other2 = tempfile::tempdir().expect("other2");
    let ol2 = Location::local(other2.path());
    let mut tab3 = tab1;
    host.runtime().update(|app, tx| {
        tab3 = shell::tabs::open(app, Some(ol2.clone()), 1, tx);
    });
    host.step_virtual(0.0);
    disk2.release();
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}

    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::close(app, tab1, tx)));
    host.step_virtual(0.0);
    assert_eq!(shell::tabs::shown_tab(host.app()), tab3);
    assert!(!conflict_dialog::is_open(host.app()));

    // 3. Closing the shown origin tab dismisses its modal before switching so focus restores to next tab.
    let other3 = tempfile::tempdir().expect("other3");
    let ol3 = Location::local(other3.path());
    let mut tab4 = tab3;
    host.runtime().update(|app, tx| {
        tab4 = shell::tabs::open(app, Some(ol3.clone()), 1, tx);
        shell::tabs::show(app, tab3, tx);
    });
    host.step_virtual(0.0);
    let mut disk3 = SlowDisk::new(true);
    disk3.paste(&mut host, false);
    host.step_virtual(0.0);
    disk3.release();
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}

    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::close(app, tab3, tx)));
    host.step_virtual(0.0);
    let mut focused_after = None;
    let mut expected_view = None;
    host.runtime().update(|app, tx| {
        focused_after = tx.focused().map(str::to_owned);
        expected_view = shell::view_focus(app).map(str::to_owned);
    });
    assert_eq!(shell::tabs::shown_tab(host.app()), tab4);
    assert!(!conflict_dialog::is_open(host.app()));
    assert_eq!(focused_after, expected_view);
}
