// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::disable_updater_for_test,
    services::{
        BuildKind, Channel, InstallRequest, ReleaseMetadata, UpdateCheck, UpdateInstall,
        UpdateMethod, Version,
    },
    settings::settings_path,
};

use super::{
    UPDATE_DUE_INTERVAL, UPDATE_RETRY_INTERVAL, advance_test_clock, available_update,
    daily_timer_active, force_due_update_check, is_check_in_flight, maybe_run_due_check,
    schedule_startup_check, set_test_check_hook, set_test_daily_interval, set_test_due_interval,
    set_test_method_override, shutdown, update_check_due,
};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    launch::Initial,
    portal::{ChooserKind, ChooserRequest},
    settings_dialog::{
        PageId,
        tests::{click, press},
        updates::{
            UpdatePhase,
            view::{ACTION_BUTTON_KEY, STATUS_TITLE_KEY},
        },
    },
    shell,
    sidebar::update_notice,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, hosted_after, in_own_process, view},
};

const MODULE: &str = "settings_dialog::updates::coordinator::tests";

type CheckCall = (
    Channel,
    Version,
    UpdateMethod,
    bool,
    mpsc::Sender<UpdateCheck>,
);
type CheckCalls = Rc<RefCell<Vec<CheckCall>>>;

fn in_proc(name: &str, f: impl FnOnce()) {
    in_own_process(&format!("{MODULE}::{name}"), &[], f);
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn install_hook(method: UpdateMethod) -> CheckCalls {
    let calls: CheckCalls = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&calls);
    set_test_method_override(Some(method));
    set_test_check_hook(Some(Rc::new(move |ch, ver, m, force| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((ch, ver, m, force, tx));
        rx
    })));
    calls
}

fn find<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

fn has_notice(h: &Offscreen) -> bool {
    find(&h.tree(), update_notice::KEY).is_some()
}

fn send_avail(tx: &mpsc::Sender<UpdateCheck>, version: &str, kind: BuildKind) {
    let tag = format!("v{version}");
    let _ = tx.send(UpdateCheck::Available {
        release: ReleaseMetadata {
            version: version.into(),
            url: format!("https://github.com/lgse/strata/releases/tag/{tag}"),
            notes: "- Auto".into(),
            note_blocks: Vec::new(),
            kind,
            tag: tag.clone(),
            published_at: None,
            commit: None,
        },
        install: InstallRequest {
            tag,
            asset_name: format!("strata-{version}-x86_64.tar.gz"),
            advertised_url: format!("https://example.test/{version}.tar.gz"),
        },
    });
}

fn pump(h: &mut Offscreen, ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < deadline {
        if !h.turn() {
            h.wait(Duration::from_millis(10));
        }
    }
}

fn pump_glib_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while ctx.iteration(false) {}
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    while ctx.iteration(false) {}
    pred()
}

fn paired_windows() -> (UiThread, Offscreen, Offscreen) {
    let ui = UiThread::claim().unwrap();
    let mut a = Offscreen::new(ui, startup::load_settings());
    let mut b = Offscreen::new(ui, shell::share_settings(a.app()));
    a.start(Initial::Plain(None));
    b.start(Initial::Plain(None));
    (ui, a, b)
}

#[test]
fn due_check_respects_24h_ttl_and_forces_first_session_check() {
    let s = Instant::now();
    let due = s + UPDATE_DUE_INTERVAL;
    assert!(update_check_due(None, s) && !update_check_due(Some(due), s));
    assert!(
        !update_check_due(Some(due), due - Duration::from_secs(1))
            && update_check_due(Some(due), due)
    );
    assert!(force_due_update_check(None) && !force_due_update_check(Some(s)));
}

#[test]
fn startup_check_surfaces_sidebar_notice_and_reuses_result_in_settings() {
    in_proc(
        "startup_check_surfaces_sidebar_notice_and_reuses_result_in_settings",
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            host.start(Initial::Plain(None));

            assert!(!host.app().settings_dialog.is_open());
            wait(&mut host, |_| calls.borrow().len() == 1);
            assert_eq!(
                (
                    calls.borrow()[0].0,
                    calls.borrow()[0].2,
                    calls.borrow()[0].3
                ),
                (Channel::Stable, UpdateMethod::InPlace, true)
            );

            send_avail(&calls.borrow()[0].4, "9.5.0", BuildKind::Stable);
            wait(&mut host, has_notice);
            let tree = host.tree();
            let n = find(&tree, update_notice::KEY).unwrap();
            assert_eq!(view::text(n, "name"), tr("Update available"));
            assert!(view::text(n, "description").contains("9.5.0"));

            click(&mut host, "header-sidebar-toggle");
            assert!(shell::preferences(host.app()).sidebar_compact && has_notice(&host));
            click(&mut host, update_notice::KEY);
            assert!(
                !host.app().settings_dialog.is_open()
                    && host.app().settings_dialog.updates.dialog_open()
            );
            press(&mut host, Key::Escape, Mods::default());

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            assert_eq!(host.app().settings_dialog.page, PageId::Updates);
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Available { .. }
            ));
            let tree = host.tree();
            assert_eq!(
                view::text(find(&tree, STATUS_TITLE_KEY).unwrap(), "name"),
                tr("An update is available")
            );
            assert_eq!(
                view::text(find(&tree, ACTION_BUTTON_KEY).unwrap(), "name"),
                tr("Install update")
            );
            assert_eq!(calls.borrow().len(), 1);
        },
    );
}

#[test]
fn disabled_auto_updates_and_chooser_suppress_checks_and_notices() {
    hosted_after(
        MODULE,
        "disabled_auto_updates_and_chooser_suppress_checks_and_notices",
        || {
            let p = settings_path();
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "check_for_updates = false\n").unwrap();
        },
        |mut host| {
            let calls = install_hook(UpdateMethod::InPlace);
            host.start(Initial::Plain(None));
            pump(&mut host, 80);
            assert!(calls.borrow().is_empty());

            let root = fixture();
            let ui = UiThread::claim().unwrap();
            let req = ChooserRequest {
                token: "chooser-upd".into(),
                kind: ChooserKind::Open {
                    multiple: false,
                    directory: false,
                },
                title: "Open".into(),
                accept_label: "Open".into(),
                initial_directory: root.path().to_path_buf(),
                filters: Vec::new(),
                current_filter: None,
                choices: Vec::new(),
                parent: None,
                modal: true,
                parent_size_hint: None,
            };
            let app = App::new_chooser(
                &ui,
                shell::share_settings(host.app()),
                (req, ChooserFileSource::new(None), None, Box::new(|_| {})),
            );
            let mut chooser = Offscreen::from_app(ui, app, (1440.0, 900.0));
            chooser.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.check_for_updates = true);
                schedule_startup_check(a);
                maybe_run_due_check(a);
            });
            pump(&mut chooser, 80);
            assert!(calls.borrow().is_empty());

            host.runtime().update(|a, _| maybe_run_due_check(a));
            wait(&mut host, |_| calls.borrow().len() == 1);
            send_avail(&calls.borrow()[0].4, "9.6.0", BuildKind::Stable);
            wait(&mut host, has_notice);
            chooser.turn();
            assert!(available_update(chooser.app()).is_none() && !has_notice(&chooser));
        },
    );
}

#[test]
fn updater_disabled_suppresses_startup_check() {
    in_proc("updater_disabled_suppresses_startup_check", || {
        disable_updater_for_test();
        let calls = install_hook(UpdateMethod::InPlace);
        let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
        host.start(Initial::Plain(None));
        pump(&mut host, 80);
        assert!(calls.borrow().is_empty() && available_update(host.app()).is_none());
    });
}

#[cfg(feature = "qa")]
#[test]
fn qa_mode_suppresses_startup_check_and_daily_timer() {
    in_proc("qa_mode_suppresses_startup_check_and_daily_timer", || {
        crate::qa::set_active_for_test(true);
        let calls = install_hook(UpdateMethod::InPlace);
        let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
        host.start(Initial::Plain(None));
        click(&mut host, "header-settings");
        click(&mut host, "settings-nav-updates");
        pump(&mut host, 80);
        assert!(calls.borrow().is_empty() && !daily_timer_active());
    });
}

#[test]
fn multiple_windows_share_ttl_sync_notices_discard_in_flight_and_preserve_manual_check() {
    in_proc(
        "multiple_windows_share_ttl_sync_notices_discard_in_flight_and_preserve_manual_check",
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let (ui, mut first, mut second) = paired_windows();
            wait(&mut first, |_| calls.borrow().len() == 1);
            pump(&mut second, 60);
            assert_eq!(calls.borrow().len(), 1);

            // Disabling auto-updates externally discards in-flight startup check.
            first
                .runtime()
                .update(|a, _| shell::saved(a).change(|s| s.check_for_updates = false));
            first.turn();
            send_avail(&calls.borrow()[0].4, "9.9.0", BuildKind::Stable);
            pump(&mut first, 80);
            assert!(!has_notice(&first));

            // Preview RC offer syncs across windows; reverting to Stable clears ineligible notice.
            first.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.check_for_updates = true;
                    let _ = s.set_release_channel(Channel::Preview);
                });
                maybe_run_due_check(a);
            });
            wait(&mut first, |_| calls.borrow().len() == 2);
            send_avail(&calls.borrow()[1].4, "9.9.1-rc.1", BuildKind::Rc);
            for h in [&mut first, &mut second] {
                wait(h, has_notice);
            }
            first.runtime().update(|a, _| {
                shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Stable))
            });
            wait(&mut first, |h| !has_notice(h));

            // Stable offer syncs to 3rd window within 24h; manual check survives sibling polls.
            let mut third = Offscreen::new(ui, shell::share_settings(first.app()));
            third.start(Initial::Plain(None));
            advance_test_clock(UPDATE_DUE_INTERVAL);
            first.runtime().update(|a, _| maybe_run_due_check(a));
            wait(&mut first, |_| calls.borrow().len() == 3);
            send_avail(&calls.borrow()[2].4, "9.7.0", BuildKind::Stable);
            for h in [&mut first, &mut second, &mut third] {
                wait(h, has_notice);
            }

            click(&mut first, "header-settings");
            click(&mut first, "settings-nav-updates");
            click(&mut first, "settings-switch-auto-updates");
            click(&mut first, ACTION_BUTTON_KEY);
            assert_eq!((calls.borrow().len(), calls.borrow()[3].3), (4, true));

            second.runtime().update(|a, _| maybe_run_due_check(a));
            pump(&mut second, 60);
            first.turn();
            assert!(
                matches!(
                    first.app().settings_dialog.updates.phase,
                    UpdatePhase::Checking { .. }
                ) && is_check_in_flight()
            );

            send_avail(&calls.borrow()[3].4, "9.9.5", BuildKind::Stable);
            wait(&mut first, |h| {
                available_update(h.app()).is_some_and(|u| u.release.version == "9.9.5")
            });
            pump(&mut third, 60);
            first.turn();
            second.turn();
            press(&mut first, Key::Escape, Mods::default());
            for h in [&mut first, &mut second, &mut third] {
                wait(h, |h| {
                    find(&h.tree(), update_notice::KEY)
                        .is_some_and(|n| view::text(n, "description").contains("9.9.5"))
                });
            }
        },
    );
}

#[test]
fn daily_timer_backoff_retry_and_reschedule_without_skip() {
    in_proc(
        "daily_timer_backoff_retry_and_reschedule_without_skip",
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            set_test_daily_interval(Some(Duration::from_millis(20)));
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            host.start(Initial::Plain(None));

            // Failed startup check waits for 1h retry backoff without looping, then recovers to 24h TTL.
            wait(&mut host, |_| calls.borrow().len() == 1);
            calls.borrow()[0]
                .4
                .send(UpdateCheck::Failed("offline".into()))
                .unwrap();
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::CheckFailed { .. }
                )
            });

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            advance_test_clock(UPDATE_RETRY_INTERVAL - Duration::from_secs(60));
            pump(&mut host, 50);
            assert_eq!(calls.borrow().len(), 1);

            advance_test_clock(Duration::from_secs(60));
            wait(&mut host, |_| calls.borrow().len() == 2);
            calls.borrow()[1].4.send(UpdateCheck::UpToDate).unwrap();
            wait(&mut host, |h| {
                matches!(h.app().settings_dialog.updates.phase, UpdatePhase::UpToDate)
            });

            advance_test_clock(UPDATE_RETRY_INTERVAL);
            pump(&mut host, 50);
            assert_eq!(calls.borrow().len(), 2);
            advance_test_clock(UPDATE_DUE_INTERVAL);
            wait(&mut host, |_| calls.borrow().len() == 3);
            assert!(!calls.borrow()[2].3);

            // Reschedules from completion without skipping a tick; channel change re-arms overdue timer.
            set_test_daily_interval(None);
            set_test_due_interval(Some(Duration::from_millis(250)));
            pump(&mut host, 30);
            let sent_at = Instant::now();
            calls.borrow()[2].4.send(UpdateCheck::UpToDate).unwrap();
            wait(&mut host, |_| daily_timer_active());
            assert!(host.run_until(Duration::from_millis(370), |_| calls.borrow().len() == 4));
            assert!(sent_at.elapsed() >= Duration::from_millis(230));

            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Preview))
            });
            wait(&mut host, |_| calls.borrow().len() == 5);
            assert_eq!(calls.borrow()[4].0, Channel::Preview);
            shutdown();
            assert!(!daily_timer_active() && !is_check_in_flight());
        },
    );
}

#[test]
fn closing_windows_and_deferred_snapshot_during_install_stay_consistent() {
    in_proc(
        "closing_windows_and_deferred_snapshot_during_install_stay_consistent",
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let (ui, mut first, mut second) = paired_windows();
            wait(&mut first, |_| calls.borrow().len() == 1);
            drop(first);
            send_avail(&calls.borrow()[0].4, "9.1.0", BuildKind::Stable);
            wait(&mut second, |h| !is_check_in_flight() && has_notice(h));

            // Window A installs v9.1.0 while Window B resolves v9.2.0; cancel applies deferred snapshot.
            let mut win_a = Offscreen::new(ui, shell::share_settings(second.app()));
            win_a.start(Initial::Plain(None));
            let txs: Rc<RefCell<Vec<mpsc::Sender<UpdateInstall>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let cap = Rc::clone(&txs);
            win_a.app_mut().settings_dialog.updates.install_hook = Some(Rc::new(move |_, _| {
                let (tx, rx) = mpsc::channel();
                cap.borrow_mut().push(tx);
                rx
            }));
            click(&mut win_a, "header-settings");
            click(&mut win_a, "settings-nav-updates");
            click(&mut win_a, ACTION_BUTTON_KEY);
            assert!(matches!(
                win_a.app().settings_dialog.updates.phase,
                UpdatePhase::Installing { .. }
            ));

            click(&mut second, "header-settings");
            click(&mut second, "settings-nav-updates");
            click(&mut second, "settings-switch-auto-updates");
            click(&mut second, ACTION_BUTTON_KEY);
            send_avail(&calls.borrow()[1].4, "9.2.0", BuildKind::Stable);
            wait(&mut second, |h| {
                available_update(h.app()).is_some_and(|u| u.release.version == "9.2.0")
            });
            pump(&mut win_a, 50);
            assert!(matches!(
                win_a.app().settings_dialog.updates.phase,
                UpdatePhase::Installing { .. }
            ));
            txs.borrow()[0].send(UpdateInstall::Cancelled).unwrap();
            wait(
                &mut win_a,
                |h| matches!(&h.app().settings_dialog.updates.phase, UpdatePhase::Available { release, .. } if release.version == "9.2.0"),
            );

            // Dropping last window during in-flight due check or manual check clears state & timer.
            let shared = shell::share_settings(win_a.app());
            drop(second);
            win_a
                .runtime()
                .update(|a, _| shell::saved(a).change(|s| s.check_for_updates = true));
            advance_test_clock(UPDATE_DUE_INTERVAL);
            win_a.runtime().update(|a, _| maybe_run_due_check(a));
            wait(&mut win_a, |_| calls.borrow().len() == 3);
            drop(win_a);
            calls.borrow()[2].4.send(UpdateCheck::UpToDate).unwrap();
            assert!(pump_glib_until(PATIENCE, || !is_check_in_flight()) && !daily_timer_active());

            advance_test_clock(UPDATE_DUE_INTERVAL);
            let mut last = Offscreen::new(ui, shared);
            last.start(Initial::Plain(None));
            wait(&mut last, |_| calls.borrow().len() == 4);
            calls.borrow()[3].4.send(UpdateCheck::UpToDate).unwrap();
            wait(&mut last, |_| !is_check_in_flight());
            click(&mut last, "header-settings");
            click(&mut last, "settings-nav-updates");
            click(&mut last, ACTION_BUTTON_KEY);
            super::on_daily_timer_tick();
            assert!(is_check_in_flight() && !daily_timer_active());
            drop(last);
            assert!(
                !is_check_in_flight()
                    && !pump_glib_until(Duration::from_millis(60), daily_timer_active)
            );
        },
    );
}
