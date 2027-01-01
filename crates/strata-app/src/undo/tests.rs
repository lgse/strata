// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::{
    adapters::{FsOp, FsQuirks, Quirks, TransferTargetCollision},
    services::{MoveRecord, PasteItem, TransferConflict, TypedPath},
};

use super::replay::{
    ReplayCollision, ReplayPromptOptions, replay_conflict_explanation, replay_prompt_options,
};
use crate::{
    App,
    commands::{On, Outcome, run},
    conflict_dialog, error_dialog,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, hosted, in_own_process, send_key},
};

const MODULE: &str = "undo::tests";

fn listed(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    folder
}

fn act(host: &mut Offscreen, f: impl FnOnce(&mut App)) {
    host.runtime().update(|app, _| f(app));
    while host.turn() {}
}

fn send_chord(host: &mut Offscreen, letter: char, shift: bool) {
    send_key(
        host,
        KeyEvent {
            key: Key::Command(letter),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift,
                ..Mods::default()
            },
        },
    );
}

fn chord(host: &mut Offscreen, letter: char, shift: bool) {
    send_chord(host, letter, shift);
    while host.turn() {}
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(host, KeyEvent::from(key));
    while host.turn() {}
}

fn wait_disk(host: &mut Offscreen, folder: &Path, name: &str, exists: bool) {
    let p = folder.join(name);
    assert!(
        host.run_until(PATIENCE, |h| {
            p.exists() == exists && !h.app().browser().has_foreground_operation()
        }),
        "{name} exists={exists}"
    );
}

fn entry(app: &App, name: &str) -> strata_core::model::FileEntry {
    app.browser
        .entries_named(&HashSet::from([name.into()]))
        .pop()
        .expect(name)
}

fn undo_now(host: &mut Offscreen) -> Option<Outcome> {
    let mut out = None;
    host.runtime()
        .update(|app, tx| out = Some(run(app, "undo", On::Focus, tx)));
    out
}

#[test]
fn paste_as_symlink_undoes_and_restores_replaced_file() {
    hosted(
        MODULE,
        "paste_as_symlink_undoes_and_restores_replaced_file",
        |mut host| {
            let folder = fixture();
            let src = folder.path().join("todo.txt");
            let links = folder.path().join("links");
            let replaced = folder.path().join("replaced");
            fs::create_dir(&links).unwrap();
            fs::create_dir(&replaced).unwrap();
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}

            let src_loc = Location::local(&src);
            act(&mut host, move |app| {
                crate::clipboard::write_test_files(app, &[src_loc]);
            });
            let paste_link = |h: &mut Offscreen, destination: &Path| {
                let destination = Location::local(destination);
                h.runtime().update(move |app, tx| {
                    assert_eq!(
                        run(app, "paste-as-symlink", On::Place(destination), tx),
                        Outcome::Ran
                    );
                });
                while h.turn() {}
            };

            let link = links.join("todo.txt");
            paste_link(&mut host, &links);
            assert!(
                host.run_until(PATIENCE, |h| {
                    fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink())
                        && h.app().browser().pending_undo_copy().is_some()
                }),
                "symlink was not created"
            );
            while host.turn() {}
            assert_eq!(fs::read_link(&link).unwrap(), src);
            chord(&mut host, 'z', false);
            assert!(
                host.run_until(PATIENCE, |h| {
                    fs::symlink_metadata(&link).is_err()
                        && !h.app().browser().has_foreground_operation()
                }),
                "undo did not remove the symlink"
            );
            while host.turn() {}
            assert!(src.exists());

            let existing = replaced.join("todo.txt");
            fs::write(&existing, "old").unwrap();
            paste_link(&mut host, &replaced);
            assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
            while host.turn() {}
            press(&mut host, Key::Enter);
            assert!(
                host.run_until(PATIENCE, |h| {
                    fs::symlink_metadata(&existing).is_ok_and(|m| m.file_type().is_symlink())
                        && h.app().browser().pending_undo_merge().is_some()
                }),
                "replace did not create the symlink"
            );
            while host.turn() {}
            assert_eq!(fs::read_link(&existing).unwrap(), src);
            chord(&mut host, 'z', false);
            assert!(
                host.run_until(PATIENCE, |h| {
                    fs::symlink_metadata(&existing).is_ok_and(|m| m.file_type().is_file())
                        && !h.app().browser().has_foreground_operation()
                }),
                "undo did not restore the replaced file"
            );
            while host.turn() {}
            assert_eq!(fs::read_to_string(&existing).unwrap(), "old");
            assert!(src.exists());
        },
    );
}

fn move_to_archive(host: &mut Offscreen, folder: &Path, name: &str) {
    let (dst, src) = (
        Location::local(folder.join("archive")),
        Location::local(folder.join(name)),
    );
    act(host, |app| {
        app.browser.transfer(
            dst,
            vec![PasteItem {
                source: src,
                conflict: TransferConflict::FailIfExists,
                target_name: None,
            }],
            true,
            false,
        );
    });
    wait_disk(host, folder, &format!("archive/{name}"), true);
    wait_disk(host, folder, name, false);
}

fn conflict_el(host: &mut Offscreen, suffix: &str, focused_only: bool) -> bool {
    host.runtime().elements().into_iter().any(|e| {
        !e.exiting
            && (!focused_only || e.focused)
            && e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("conflict-") && k.ends_with(suffix))
    })
}

struct SlowProbe {
    _quirks: FsQuirks,
    release: Option<mpsc::Sender<()>>,
    answered: Arc<AtomicBool>,
}

impl SlowProbe {
    fn on(dir: &Path, name: &'static str) -> Self {
        let (release, held) = mpsc::channel();
        let answered = Arc::new(AtomicBool::new(false));
        let flag = answered.clone();
        let quirks = FsQuirks::install(
            dir,
            Quirks {
                before: vec![(
                    FsOp::Stat,
                    name,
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
        }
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
}
impl Drop for SlowProbe {
    fn drop(&mut self) {
        self.release();
    }
}

fn preparing_shown(host: &Offscreen) -> bool {
    host.tree().to_string().contains("Preparing items…")
}

fn click_cancel(host: &mut Offscreen) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("dock-card-") && key.ends_with("-cancel"))
        })
        .expect("Cancel")
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
}

fn setup_slow_move(host: &mut Offscreen, redo: bool) -> (tempfile::TempDir, PathBuf) {
    let folder = listed(host);
    move_to_archive(host, folder.path(), "todo.txt");
    if redo {
        chord(host, 'z', false);
        wait_disk(host, folder.path(), "todo.txt", true);
        wait_disk(host, folder.path(), "archive/todo.txt", false);
    }
    let dir = if redo {
        folder.path().to_path_buf()
    } else {
        folder.path().join("archive")
    };
    (folder, dir)
}

#[test]
fn replay_prompt_options_and_explanations() {
    let mk = |name: &str, sd: bool, dd: bool| ReplayCollision {
        record: MoveRecord {
            original: Location::local(format!("/tmp/{name}")),
            current: Location::local(format!("/tmp/d/{name}")),
            renamed: Vec::new(),
            replaced: None,
        },
        kinds: TransferTargetCollision::between(sd, dd),
    };
    let (opp, repl) = (mk("dir", true, false), mk("file.txt", false, false));
    for (cur, rest, acc, w) in [
        (&opp, &[][..], 0, (false, false, false, true)),
        (
            &opp,
            std::slice::from_ref(&repl),
            0,
            (true, true, false, false),
        ),
        (&opp, &[][..], 1, (false, true, false, false)),
        (&repl, &[][..], 0, (false, false, true, false)),
    ] {
        assert_eq!(
            replay_prompt_options(cur, rest, acc),
            ReplayPromptOptions {
                apply_to_all: w.0,
                skip: w.1,
                replace: w.2,
                discard: w.3
            }
        );
    }
    assert!(replay_conflict_explanation(&opp, false, true).contains("undo history"));
    assert!(replay_conflict_explanation(&opp, true, true).contains("redo history"));
}

#[test]
fn rename_move_conflict_and_opposite_kind_undo_redo_lifecycle() {
    hosted(
        MODULE,
        "rename_move_conflict_and_opposite_kind_undo_redo_lifecycle",
        run_undo_redo,
    );
}

fn run_undo_redo(mut host: Offscreen) {
    let folder = listed(&mut host);
    assert_eq!(undo_now(&mut host), Some(Outcome::Declined));

    // 1. Rename undone by Ctrl+Z and redone by Ctrl+Shift+Z.
    act(&mut host, |app| {
        let t = entry(app, "todo.txt");
        app.browser.rename(t, "undo-target".into());
    });
    wait_disk(&mut host, folder.path(), "undo-target", true);
    chord(&mut host, 'z', false);
    wait_disk(&mut host, folder.path(), "todo.txt", true);
    chord(&mut host, 'z', true);
    wait_disk(&mut host, folder.path(), "undo-target", true);
    chord(&mut host, 'z', false);
    wait_disk(&mut host, folder.path(), "todo.txt", true);

    // 2. Move into created folder undoes and removes folder; colliding undo Escape preserves & Enter replaces.
    let parent = Location::local(folder.path());
    let move_notes = |h: &mut Offscreen| {
        assert!(h.run_until(PATIENCE, |h| {
            !h.app()
                .browser()
                .entries_named(&HashSet::from(["todo.txt".into()]))
                .is_empty()
        }));
        let p = parent.clone();
        act(h, |app| {
            let t = entry(app, "todo.txt");
            app.browser.place_entry(
                t,
                TypedPath::parse("notes/todo.txt", false, false)
                    .expect("p")
                    .within(&p),
                false,
            );
        });
        wait_disk(h, folder.path(), "notes/todo.txt", true);
    };
    move_notes(&mut host);
    chord(&mut host, 'z', false);
    wait_disk(&mut host, folder.path(), "todo.txt", true);
    wait_disk(&mut host, folder.path(), "notes", false);

    move_notes(&mut host);
    let in_way = folder.path().join("todo.txt");
    std::fs::write(&in_way, "in the way").expect("blocker");
    assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}
    press(&mut host, Key::Escape);
    assert!(
        !conflict_dialog::is_open(host.app())
            && host.app().browser().pending_undo_group().is_some()
    );
    assert_eq!(
        std::fs::read_to_string(&in_way).ok().as_deref(),
        Some("in the way")
    );

    assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}
    press(&mut host, Key::Enter);
    wait_disk(&mut host, folder.path(), "notes", false);
    assert_eq!(
        std::fs::read_to_string(&in_way).ok().as_deref(),
        Some("todo.txt")
    );

    // 3. Opposite-kind move undo & redo offer Discard and unblock older history.
    for redo in [false, true] {
        let folder = listed(&mut host);
        let do_rename = |h: &mut Offscreen| {
            act(h, |app| {
                let t = entry(app, "todo.txt");
                app.browser.rename(t, "older.txt".into());
            });
            wait_disk(h, folder.path(), "older.txt", true);
        };
        if redo {
            move_to_archive(&mut host, folder.path(), "pictures");
            do_rename(&mut host);
            chord(&mut host, 'z', false);
            wait_disk(&mut host, folder.path(), "todo.txt", true);
            chord(&mut host, 'z', false);
            wait_disk(&mut host, folder.path(), "pictures", true);
        } else {
            do_rename(&mut host);
            move_to_archive(&mut host, folder.path(), "pictures");
        }
        let blocker = folder
            .path()
            .join(if redo { "archive/pictures" } else { "pictures" });
        std::fs::write(&blocker, "blocker").expect("blocker");
        let trigger = |h: &mut Offscreen| {
            if redo {
                chord(h, 'y', false);
            } else {
                assert_eq!(undo_now(h), Some(Outcome::Ran));
            }
        };

        trigger(&mut host);
        assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
        while host.turn() {}
        assert!(
            conflict_el(&mut host, "-cancel", true)
                && conflict_el(&mut host, "-discard", false)
                && !conflict_el(&mut host, "-primary", false)
        );
        press(&mut host, Key::Escape);
        assert!(!conflict_dialog::is_open(host.app()));

        trigger(&mut host);
        assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
        while host.turn() {}
        press(&mut host, Key::Tab);
        assert!(conflict_el(&mut host, "-discard", true));
        press(&mut host, Key::Enter);
        assert!(host.run_until(PATIENCE, |h| !conflict_dialog::is_open(h.app())));
        while host.turn() {}
        assert_eq!(
            std::fs::read_to_string(&blocker).ok().as_deref(),
            Some("blocker")
        );
        chord(&mut host, if redo { 'y' } else { 'z' }, false);
        wait_disk(
            &mut host,
            folder.path(),
            if redo { "older.txt" } else { "todo.txt" },
            true,
        );
    }
}

#[test]
fn slow_undo_redo_preparing_cancel_conflict_tab_close_and_replaced_trash() {
    hosted(
        MODULE,
        "slow_undo_redo_preparing_cancel_conflict_tab_close_and_replaced_trash",
        run_slow_and_replaced,
    );
}

fn run_slow_and_replaced(mut host: Offscreen) {
    // 1. Slow undo & redo dock: 350ms reveal, dedup, cancel, retry; the window stays usable.
    for redo in [false, true] {
        let (folder, watched) = setup_slow_move(&mut host, redo);
        let mut probe = SlowProbe::on(&watched, "todo.txt");
        let tab = shell::tabs::shown_tab(host.app());

        send_chord(&mut host, 'z', redo);
        host.step_virtual(0.0);
        assert_eq!(host.app().undo.checking.len(), 1);
        let cancel = host.app().undo.checking[0].cancellable.clone();
        assert!(shell::tabs::is_busy(host.app(), tab) && !preparing_shown(&host));
        host.step_virtual(0.2);
        assert!(!preparing_shown(&host));
        host.step_virtual(0.2);
        assert!(preparing_shown(&host) && !shell::modal_open(host.app()));

        send_chord(&mut host, 'z', redo);
        host.step_virtual(0.0);
        assert_eq!(host.app().undo.checking.len(), 1);

        click_cancel(&mut host);
        assert!(
            cancel.is_cancelled()
                && host.app().undo.checking.is_empty()
                && !preparing_shown(&host)
                && !shell::tabs::is_busy(host.app(), tab)
        );
        let view = shell::view_focus(host.app()).expect("view");
        assert!(
            host.runtime()
                .elements()
                .iter()
                .any(|e| !e.exiting && e.focused && e.key.as_deref() == Some(view))
        );

        probe.release();
        probe.wait_answered(&mut host);
        assert_eq!(folder.path().join("todo.txt").exists(), redo);
        assert!(
            !conflict_dialog::is_open(host.app())
                && error_dialog::shown_details(host.app()).is_none()
        );

        chord(&mut host, 'z', redo);
        wait_disk(
            &mut host,
            folder.path(),
            if redo { "archive/todo.txt" } else { "todo.txt" },
            true,
        );
        assert!(
            host.run_until(PATIENCE, |h| !shell::tabs::is_busy(h.app(), tab)
                && !preparing_shown(h))
        );
    }

    // 2. A slow undo finishes in its own tab while another is shown.
    let (folder, watched) = setup_slow_move(&mut host, false);
    let origin = shell::tabs::shown_tab(host.app());
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    let mut probe = SlowProbe::on(&watched, "todo.txt");
    send_chord(&mut host, 'z', false);
    host.step_virtual(0.0);
    let location = Location::local(elsewhere.path());
    host.runtime().update(move |app, tx| {
        shell::tabs::open(app, Some(location), 1, tx);
    });
    host.step_virtual(0.0);
    let other = shell::tabs::shown_tab(host.app());
    assert_ne!(other, origin);
    probe.release();
    wait_disk(&mut host, folder.path(), "todo.txt", true);
    assert_eq!(shell::tabs::shown_tab(host.app()), other);
    assert!(host.run_until(PATIENCE, |h| !shell::tabs::is_busy(h.app(), origin)));
    host.runtime().update(move |app, tx| {
        shell::tabs::show(app, origin, tx);
        assert!(shell::tabs::close(app, other, tx));
    });
    host.step_virtual(0.0);

    // 3. Slow undo dismisses preparing before conflict; closing tab cancels probe.
    let (folder, watched) = setup_slow_move(&mut host, false);
    std::fs::write(folder.path().join("todo.txt"), "blocker").expect("blocker");
    let mut probe = SlowProbe::on(&watched, "todo.txt");
    send_chord(&mut host, 'z', false);
    host.step_virtual(0.0);
    host.step_virtual(0.4);
    assert!(preparing_shown(&host));
    probe.release();
    assert!(host.run_until(PATIENCE, |h| conflict_dialog::is_open(h.app())));
    while host.turn() {}
    assert!(!preparing_shown(&host) && host.app().undo.checking.is_empty());
    press(&mut host, Key::Escape);

    let (folder, watched) = setup_slow_move(&mut host, false);
    let tab1 = shell::tabs::shown_tab(host.app());
    let other = tempfile::tempdir().expect("other");
    let ol = Location::local(other.path());
    host.runtime().update(move |app, tx| {
        shell::tabs::open(app, Some(ol), 1, tx);
        shell::tabs::show(app, tab1, tx);
    });
    host.step_virtual(0.0);
    let mut probe = SlowProbe::on(&watched, "todo.txt");
    send_chord(&mut host, 'z', false);
    host.step_virtual(0.0);
    let cancel = host.app().undo.checking[0].cancellable.clone();
    host.step_virtual(0.4);
    host.runtime()
        .update(move |app, tx| assert!(shell::tabs::close(app, tab1, tx)));
    host.step_virtual(0.0);
    assert!(
        cancel.is_cancelled() && !preparing_shown(&host) && host.app().undo.checking.is_empty()
    );
    probe.release();
    probe.wait_answered(&mut host);
    assert!(
        folder.path().join("archive/todo.txt").exists() && !folder.path().join("todo.txt").exists()
    );

    // 4. Undoing a replacing move with gone item restores original from Trash, Escape unblocks, emptied Trash discards quietly.
    let folder = listed(&mut host);
    act(&mut host, |app| {
        let t = entry(app, "todo.txt");
        app.browser.rename(t, "older-rename.txt".into());
    });
    wait_disk(&mut host, folder.path(), "older-rename.txt", true);

    let replacing_move = |h: &mut Offscreen, name: &str, inc: &str, orig: &str| {
        let (sp, dp) = (
            folder.path().join(name),
            folder.path().join("archive").join(name),
        );
        std::fs::write(&sp, inc).expect("in");
        std::fs::write(&dp, orig).expect("orig");
        let (dst, src) = (
            Location::local(folder.path().join("archive")),
            Location::local(&sp),
        );
        act(h, |app| {
            app.browser.transfer(
                dst,
                vec![PasteItem {
                    source: src,
                    conflict: TransferConflict::ReplaceExisting,
                    target_name: None,
                }],
                true,
                false,
            )
        });
        wait_disk(h, folder.path(), name, false);
        assert!(h.run_until(PATIENCE, |h| {
            h.app()
                .browser()
                .pending_undo_move()
                .is_some_and(|(_, rs)| {
                    rs.iter()
                        .any(|r| r.current == Location::local(&dp) && r.replaced.is_some())
                })
        }));
        while h.turn() {}
    };

    replacing_move(&mut host, "dismissed.txt", "in-1", "orig-1");
    std::fs::remove_file(folder.path().join("archive/dismissed.txt")).expect("rm 1");
    replacing_move(&mut host, "restored.txt", "in-2", "orig-2");
    let restored_target = folder.path().join("archive/restored.txt");
    std::fs::remove_file(&restored_target).expect("rm 2");

    assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
    assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
    while host.turn() {}
    assert_eq!(
        error_dialog::shown_details(host.app()).expect("notice").2,
        "Replaced original is still in Trash"
    );
    press(&mut host, Key::Enter);
    wait_disk(&mut host, folder.path(), "archive/restored.txt", true);
    assert_eq!(
        std::fs::read_to_string(&restored_target).ok().as_deref(),
        Some("orig-2")
    );

    chord(&mut host, 'z', false);
    wait_disk(&mut host, folder.path(), "archive/restored.txt", false);
    assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
    assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
    while host.turn() {}
    press(&mut host, Key::Escape);
    assert!(
        error_dialog::shown_details(host.app()).is_none()
            && host.app().browser().pending_undo_rename().is_some()
    );
    chord(&mut host, 'z', false);
    wait_disk(&mut host, folder.path(), "todo.txt", true);

    replacing_move(&mut host, "emptied.txt", "in", "orig");
    let emptied_gen = host
        .app()
        .browser()
        .pending_undo_move()
        .expect("emptied move")
        .0;
    std::fs::remove_file(folder.path().join("archive/emptied.txt")).expect("rm 3");
    let trash = PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("XDG")).join("Trash");
    if trash.exists() {
        std::fs::remove_dir_all(&trash).expect("empty");
    }
    assert_eq!(undo_now(&mut host), Some(Outcome::Ran));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().undo.checking.is_empty()
            && h.app()
                .browser()
                .pending_undo_move()
                .is_none_or(|(g, _)| g != emptied_gen)
    }));
    while host.turn() {}
    assert!(error_dialog::shown_details(host.app()).is_none());
}

#[test]
fn dropping_window_while_checking_undo_cancels_probe() {
    in_own_process(
        &format!("{MODULE}::dropping_window_while_checking_undo_cancels_probe"),
        &[],
        run_drop_cancels_probe,
    );
}

fn run_drop_cancels_probe() {
    let ui = UiThread::claim().expect("UI");
    let mut host = Offscreen::new(ui, startup::load_settings());
    let (folder, watched) = setup_slow_move(&mut host, false);
    let mut probe = SlowProbe::on(&watched, "todo.txt");
    send_chord(&mut host, 'z', false);
    host.step_virtual(0.0);
    let cancel = host.app().undo.checking[0].cancellable.clone();
    host.step_virtual(0.4);
    assert!(preparing_shown(&host));
    drop(host);
    assert!(cancel.is_cancelled());
    probe.release();
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + PATIENCE;
    while !probe.answered.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline);
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        folder.path().join("archive/todo.txt").exists() && !folder.path().join("todo.txt").exists()
    );
}
