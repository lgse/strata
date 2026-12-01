// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, KeyEvent, Mods};
use strata_components::dialog::BACKDROP_KEY;
use strata_core::model::Location;
use strata_fs::app::BrowserEvent;

use super::{
    confirmed, dialog_open, is_running, observed_progress, progress_status, set_test_empty_delay,
    set_test_measure_delay, shown, use_test_root,
};
use crate::{
    App,
    commands::{On, Outcome, run},
    error_dialog,
    host::offscreen::Offscreen,
    shell::{
        self,
        close_guard::{self, Refusal},
        tabs,
    },
    startup::{self, UiThread},
    test_support::{PATIENCE, hosted_after, in_own_process, send_key},
    transfer,
    trash::tests::{click_role_named, dialog_info, file_entry, wait_dialog_title, wait_no_dialog},
};

const MODULE: &str = "trash::empty::tests";

struct DelayGuard(fn(Option<Duration>));
impl DelayGuard {
    fn hold(set: fn(Option<Duration>)) -> Self {
        set(Some(Duration::from_secs(30)));
        Self(set)
    }
}
impl Drop for DelayGuard {
    fn drop(&mut self) {
        (self.0)(None);
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME"))
}

fn seed_trash(trash: &Path, files: usize) {
    fs::create_dir_all(trash).expect("trash");
    for i in 0..files {
        fs::write(trash.join(format!("item-{i}.txt")), "payload").expect("file");
    }
    use_test_root(trash);
}

fn remaining(trash: &Path) -> usize {
    fs::read_dir(trash).map_or(0, Iterator::count)
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
    host.turn();
}

fn trigger(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx| {
        assert_eq!(run(app, "empty-trash", On::Focus, tx), Outcome::Ran)
    });
    host.turn();
}

fn click_backdrop(host: &mut Offscreen) {
    let backdrop = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(BACKDROP_KEY))
        .expect("backdrop");
    let (x, y) = (backdrop.visible[0] + 4.0, backdrop.visible[1] + 4.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    host.turn();
}

#[test]
fn empty_trash_progress_empty_unreadable_partial_and_cancel_refresh() {
    hosted_after(
        MODULE,
        "empty_trash_progress_empty_unreadable_partial_and_cancel_refresh",
        || seed_trash(&home().join("seeded-trash"), 150),
        run_progress_and_errors,
    );
}

fn run_progress_and_errors(mut host: Offscreen) {
    let trash = home().join("seeded-trash");
    let tab = tabs::shown_tab(host.app());

    // 1. Confirming during measuring or after Escape does nothing; Enter runs live progress batches.
    host.runtime().update(|app: &mut App, tx| {
        run(app, "empty-trash", On::Focus, tx);
        confirmed(app);
        assert_eq!(shown(app), Some((true, "measuring")));
    });
    assert_eq!(
        wait_dialog_title(&mut host, "Empty Trash?")
            .focused
            .as_deref(),
        Some("Empty Trash")
    );
    press(&mut host, Key::Escape);
    wait_no_dialog(&mut host);
    host.runtime().update(|app: &mut App, _| confirmed(app));
    host.run_until(Duration::from_millis(120), |_| false);
    assert_eq!(remaining(&trash), 150);

    trigger(&mut host);
    wait_dialog_title(&mut host, "Empty Trash?");
    send_key(&mut host, KeyEvent::from(Key::Enter));
    let saw_progress = Cell::new(false);
    assert!(host.run_until(PATIENCE, |h| {
        if dialog_info(h).is_some_and(|d| d.title == "Emptying Trash") {
            saw_progress.set(true);
        }
        remaining(&trash) == 0 && !is_running(h.app())
    }));
    assert!(saw_progress.get() && trash.exists());
    assert_eq!(
        observed_progress(host.app()),
        ["64 items deleted", "128 items deleted", "150 items deleted"]
    );
    wait_no_dialog(&mut host);
    assert!(
        !dialog_open(host.app())
            && !tabs::is_busy(host.app(), tab)
            && close_guard::refusal(host.app(), true).is_none()
    );

    // 2. Empty Trash closes measuring without asking; unreadable Trash shows error.
    trigger(&mut host);
    assert!(host.run_until(PATIENCE, |h| shown(h.app()) == Some((false, "measuring"))));
    use_test_root(&home().join("no-such-trash"));
    trigger(&mut host);
    wait_dialog_title(&mut host, "Unable to read Trash");
    press(&mut host, Key::Escape);
    wait_no_dialog(&mut host);

    // 3. Partial failure reports Completed with errors and removes deletable siblings.
    seed_trash(&trash, 2);
    let stuck = trash.join("stuck-folder");
    fs::create_dir_all(&stuck).expect("stuck");
    fs::write(stuck.join("nested.txt"), "keep").expect("nested");
    trigger(&mut host);
    wait_dialog_title(&mut host, "Empty Trash?");
    press(&mut host, Key::Enter);
    let d = wait_dialog_title(&mut host, "Completed with errors");
    assert!(
        d.texts
            .iter()
            .any(|t| t.contains("Some items could not be processed"))
    );
    assert!(
        d.texts
            .iter()
            .any(|t| t.contains("1 item could not be deleted.") && t.contains("stuck-folder"))
    );
    assert!(
        !is_running(host.app())
            && !tabs::is_busy(host.app(), tab)
            && remaining(&trash) == 1
            && stuck.join("nested.txt").exists()
    );
    press(&mut host, Key::Escape);
    wait_no_dialog(&mut host);
    fs::remove_dir_all(&stuck).expect("clean");

    // 4. Cancelling Empty Trash immediately refreshes an open Trash column.
    seed_trash(&trash, 4);
    host.app().open(Location::local(&trash));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == 4)
    }));
    while host.turn() {}
    let (started, finished) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
    let (s_cb, f_cb) = (started.clone(), finished.clone());
    host.app().browser().observe(move |ev| match ev {
        BrowserEvent::ColumnReloading { depth: 0 } => s_cb.set(s_cb.get() + 1),
        BrowserEvent::LoadFinished { depth: 0, .. } => f_cb.set(f_cb.get() + 1),
        _ => {}
    });
    let _hold = DelayGuard::hold(set_test_empty_delay);
    trigger(&mut host);
    wait_dialog_title(&mut host, "Empty Trash?");
    press(&mut host, Key::Enter);
    wait_dialog_title(&mut host, "Emptying Trash");
    started.set(0);
    finished.set(0);
    fs::remove_file(trash.join("item-0.txt")).expect("rm");
    press(&mut host, Key::Escape);
    assert!(host.run_until(PATIENCE, |h| {
        !is_running(h.app())
            && started.get() > 0
            && finished.get() > 0
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total == 3)
    }));
    wait_no_dialog(&mut host);
}

#[test]
fn empty_trash_measuring_backdrop_tenxer_hl_reentry_and_cancel_guards() {
    hosted_after(
        MODULE,
        "empty_trash_measuring_backdrop_tenxer_hl_reentry_and_cancel_guards",
        || seed_trash(&home().join("seeded-trash"), 3),
        run_guards_and_modals,
    );
}

fn run_guards_and_modals(mut host: Offscreen) {
    let trash = home().join("seeded-trash");
    let tab = tabs::shown_tab(host.app());

    // 1. Measuring blocks backdrop clicks while Cancel and Escape dismiss; confirm dismisses on backdrop.
    {
        let _hold = DelayGuard::hold(set_test_measure_delay);
        trigger(&mut host);
        wait_dialog_title(&mut host, "Measuring Trash…");
        click_backdrop(&mut host);
        while host.turn() {}
        assert_eq!(shown(host.app()), Some((true, "measuring")));
        click_role_named(&mut host, &["button", "default-button"], "Cancel");
        wait_no_dialog(&mut host);

        trigger(&mut host);
        wait_dialog_title(&mut host, "Measuring Trash…");
        press(&mut host, Key::Escape);
        wait_no_dialog(&mut host);
    }
    trigger(&mut host);
    wait_dialog_title(&mut host, "Empty Trash?");
    click_backdrop(&mut host);
    wait_no_dialog(&mut host);
    assert_eq!(remaining(&trash), 3);

    // 2. 10xer mode h/l moves focus ring between Cancel and Empty Trash; h + Enter cancels.
    host.runtime()
        .update(|app: &mut App, _| shell::saved(app).change(|s| s.tenxer_mode = true));
    while host.turn() {}
    let btn = |h: &mut Offscreen, suf: &str| {
        h.runtime()
            .elements()
            .into_iter()
            .find(|e| {
                !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("empty-trash-") && k.ends_with(suf))
            })
            .expect(suf)
    };
    trigger(&mut host);
    assert_eq!(
        wait_dialog_title(&mut host, "Empty Trash?")
            .focused
            .as_deref(),
        Some("Empty Trash")
    );
    press(&mut host, Key::Text("h".into()));
    assert!(btn(&mut host, "-secondary").focused && btn(&mut host, "-secondary").focus_visible);
    press(&mut host, Key::Text("l".into()));
    assert!(btn(&mut host, "-primary").focused && btn(&mut host, "-primary").focus_visible);
    press(&mut host, Key::Text("h".into()));
    press(&mut host, Key::Enter);
    wait_no_dialog(&mut host);
    assert_eq!(remaining(&trash), 3);

    // 3. Running Empty Trash guards close, blocks stacking, cancels via Escape (releasing queued delete).
    let _hold = DelayGuard::hold(set_test_empty_delay);
    let local_file = home().join("keep-local.txt");
    fs::write(&local_file, "local").expect("local");
    trigger(&mut host);
    wait_dialog_title(&mut host, "Empty Trash?");
    press(&mut host, Key::Enter);
    let d = wait_dialog_title(&mut host, "Emptying Trash");
    assert_eq!(d.focused.as_deref(), Some("Cancel"));
    assert_eq!(
        progress_status(host.app()).as_deref(),
        Some("0 items deleted")
    );
    assert!(
        is_running(host.app())
            && dialog_open(host.app())
            && transfer::dialog_open(host.app())
            && tabs::is_busy(host.app(), tab)
    );
    assert_eq!(
        close_guard::refusal(host.app(), false),
        Some(Refusal::Operations)
    );
    assert_eq!(
        close_guard::refusal(host.app(), true),
        Some(Refusal::Operations)
    );

    let trash_item = file_entry("item-0.txt", Location::uri("trash:///item-0.txt"), None);
    let local_entry = file_entry("keep-local.txt", Location::local(&local_file), None);
    host.runtime().update(move |app: &mut App, tx| {
        assert_eq!(run(app, "empty-trash", On::Focus, tx), Outcome::Ran);
        crate::trash::request_restore(app, vec![trash_item]);
        crate::trash::show(
            app,
            vec![local_entry],
            crate::trash::dialog::Kind::Permanent,
        );
    });
    host.turn();
    let d = dialog_info(&host).expect("progress");
    assert_eq!(
        (
            d.title.as_str(),
            d.count,
            shown(host.app()),
            crate::trash::restore::shown(host.app())
        ),
        ("Emptying Trash", 1, None, None)
    );

    press(&mut host, Key::Escape);
    assert!(host.run_until(PATIENCE, |h| !is_running(h.app())));
    assert!(
        !dialog_open(host.app())
            && !tabs::is_busy(host.app(), tab)
            && close_guard::refusal(host.app(), false).is_none()
            && error_dialog::shown_details(host.app()).is_none()
            && remaining(&trash) == 3
    );
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    press(&mut host, Key::Escape);
    wait_no_dialog(&mut host);
}

#[test]
fn sibling_window_refuses_application_restart_while_emptying_trash() {
    in_own_process(
        &format!("{MODULE}::sibling_window_refuses_application_restart_while_emptying_trash"),
        &[],
        run_sibling_restart_guard,
    );
}

fn run_sibling_restart_guard() {
    seed_trash(&home().join("seeded-trash"), 2);
    let _hold = DelayGuard::hold(set_test_empty_delay);
    let ui = UiThread::claim().expect("UI");
    let first = Offscreen::new(ui, startup::load_settings());
    let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
    second.turn();
    assert_eq!(close_guard::application_refusal(first.app()), None);

    trigger(&mut second);
    wait_dialog_title(&mut second, "Empty Trash?");
    press(&mut second, Key::Enter);
    wait_dialog_title(&mut second, "Emptying Trash");
    assert_eq!(
        close_guard::application_refusal(first.app()),
        Some(Refusal::Operations)
    );
    press(&mut second, Key::Escape);
    wait_no_dialog(&mut second);
    assert_eq!(close_guard::application_refusal(first.app()), None);
}
