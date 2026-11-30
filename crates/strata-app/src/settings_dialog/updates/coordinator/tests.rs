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

fn install_hook(method: UpdateMethod) -> CheckCalls {
    let calls: CheckCalls = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&calls);
    set_test_method_override(Some(method));
    set_test_check_hook(Some(Rc::new(move |channel, version, method, force| {
        let (tx, rx) = mpsc::channel();
        captured
            .borrow_mut()
            .push((channel, version, method, force, tx));
        rx
    })));
    calls
}

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn sample_release(version: &str, kind: BuildKind) -> (ReleaseMetadata, InstallRequest) {
    let tag = format!("v{version}");
    let release = ReleaseMetadata {
        version: version.to_owned(),
        url: format!("https://github.com/lgse/strata/releases/tag/{tag}"),
        notes: "- Automatic update checks".to_owned(),
        note_blocks: Vec::new(),
        kind,
        tag: tag.clone(),
        published_at: None,
        commit: None,
    };
    let install = InstallRequest {
        tag,
        asset_name: format!("strata-{version}-x86_64.tar.gz"),
        advertised_url: format!(
            "https://github.com/lgse/strata/releases/download/v{version}/strata-{version}-x86_64.tar.gz"
        ),
    };
    (release, install)
}

fn pump_briefly(host: &mut Offscreen, duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if !host.turn() {
            host.wait(Duration::from_millis(10));
        }
    }
}

#[test]
fn due_check_respects_24h_ttl_and_forces_first_session_check() {
    let start = Instant::now();
    let due = start + UPDATE_DUE_INTERVAL;
    assert!(update_check_due(None, start));
    assert!(!update_check_due(Some(due), start));
    assert!(!update_check_due(Some(due), due - Duration::from_secs(1)));
    assert!(update_check_due(Some(due), due));

    assert!(force_due_update_check(None));
    assert!(!force_due_update_check(Some(start)));
}

#[test]
fn startup_check_runs_before_settings_opens_and_surfaces_sidebar_notice() {
    in_own_process(
        &format!("{MODULE}::startup_check_runs_before_settings_opens_and_surfaces_sidebar_notice"),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            host.start(Initial::Plain(None));

            assert!(!host.app().settings_dialog.is_open());
            assert!(
                host.run_until(PATIENCE, |_| calls.borrow().len() == 1),
                "startup check should fire before Settings opens"
            );
            assert_eq!(calls.borrow()[0].0, Channel::Stable);
            assert_eq!(calls.borrow()[0].2, UpdateMethod::InPlace);
            assert!(
                calls.borrow()[0].3,
                "first startup check in session should force past 6h cache"
            );

            let (release, install) = sample_release("9.5.0", BuildKind::Stable);
            calls.borrow()[0]
                .4
                .send(UpdateCheck::Available { release, install })
                .unwrap();

            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), update_notice::KEY).is_some()
                }),
                "sidebar update notice should appear without opening Settings"
            );
            let tree = host.tree();
            let notice = find_by_key(&tree, update_notice::KEY).expect("notice");
            assert_eq!(view::text(notice, "name"), tr("Update available"));
            assert!(
                view::text(notice, "description").contains("9.5.0"),
                "notice description should name the available version"
            );

            // Switching the sidebar to rail mode keeps the update notice accessible.
            click(&mut host, "header-sidebar-toggle");
            assert!(shell::preferences(host.app()).sidebar_compact);
            assert!(find_by_key(&host.tree(), update_notice::KEY).is_some());

            // Clicking the sidebar notice opens the standalone Update Dialog without opening Settings.
            click(&mut host, update_notice::KEY);
            assert!(!host.app().settings_dialog.is_open());
            assert!(host.app().settings_dialog.updates.dialog_open());
            let tree = host.tree();
            assert_eq!(
                view::text(
                    find_by_key(&tree, super::super::dialog::PRIMARY_KEY).expect("primary"),
                    "name"
                ),
                tr("Download update")
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.updates.dialog_open());

            // Opening Settings -> Updates within 24h still reuses the completed startup check.
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(host.app().settings_dialog.page, PageId::Updates);
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Available { .. }
            ));
            let tree = host.tree();
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_TITLE_KEY).expect("title"), "name"),
                tr("An update is available")
            );
            assert_eq!(
                view::text(find_by_key(&tree, ACTION_BUTTON_KEY).expect("btn"), "name"),
                tr("Install update")
            );
            assert_eq!(
                calls.borrow().len(),
                1,
                "opening Updates page within 24h must reuse the completed startup check"
            );
        },
    );
}

#[test]
fn startup_check_does_not_run_when_auto_updates_disabled() {
    hosted_after(
        MODULE,
        "startup_check_does_not_run_when_auto_updates_disabled",
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(&path, "check_for_updates = false\n").expect("write settings");
        },
        |mut host| {
            let calls = install_hook(UpdateMethod::InPlace);
            assert!(!shell::preferences(host.app()).check_for_updates);
            host.start(Initial::Plain(None));
            pump_briefly(&mut host, Duration::from_millis(80));
            assert!(
                calls.borrow().is_empty(),
                "no startup check may run when check_for_updates is false"
            );
        },
    );
}

#[test]
fn startup_check_does_not_run_when_updater_disabled() {
    in_own_process(
        &format!("{MODULE}::startup_check_does_not_run_when_updater_disabled"),
        &[],
        || {
            disable_updater_for_test();
            let calls = install_hook(UpdateMethod::InPlace);
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            host.start(Initial::Plain(None));
            pump_briefly(&mut host, Duration::from_millis(80));
            assert!(
                calls.borrow().is_empty(),
                "no startup check may run when STRATA_UPDATER=disabled"
            );
            assert!(available_update(host.app()).is_none());
        },
    );
}

#[test]
fn chooser_mode_never_runs_auto_check_or_shows_sidebar_notice() {
    in_own_process(
        &format!("{MODULE}::chooser_mode_never_runs_auto_check_or_shows_sidebar_notice"),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let root = fixture();
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let request = ChooserRequest {
                token: "chooser-updates-test".to_owned(),
                kind: ChooserKind::Open {
                    multiple: false,
                    directory: false,
                },
                title: "Open".to_owned(),
                accept_label: "Open".to_owned(),
                initial_directory: root.path().to_path_buf(),
                filters: Vec::new(),
                current_filter: None,
                choices: Vec::new(),
                parent: None,
                modal: true,
                parent_size_hint: None,
            };
            let chooser_app = App::new_chooser(
                &ui,
                settings.share(),
                (
                    request,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let mut chooser = Offscreen::from_app(ui, chooser_app, (1440.0, 900.0));
            chooser.runtime().update(|app, _| {
                schedule_startup_check(app);
                maybe_run_due_check(app);
            });
            pump_briefly(&mut chooser, Duration::from_millis(80));
            assert!(
                calls.borrow().is_empty(),
                "chooser windows must not run automatic update checks"
            );

            // Even once a normal browser window discovers an update, the chooser hides the notice.
            let mut browser = Offscreen::new(ui, settings);
            browser.start(Initial::Plain(None));
            assert!(browser.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            let (release, install) = sample_release("9.6.0", BuildKind::Stable);
            calls.borrow()[0]
                .4
                .send(UpdateCheck::Available { release, install })
                .unwrap();
            assert!(browser.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));
            chooser.turn();
            assert!(available_update(chooser.app()).is_none());
            assert!(
                find_by_key(&chooser.tree(), update_notice::KEY).is_none(),
                "chooser sidebar must never show the update notice"
            );
        },
    );
}

#[test]
fn multiple_windows_share_ttl_and_sync_notices_live() {
    in_own_process(
        &format!("{MODULE}::multiple_windows_share_ttl_and_sync_notices_live"),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            first.start(Initial::Plain(None));
            second.start(Initial::Plain(None));
            assert!(first.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            pump_briefly(&mut second, Duration::from_millis(60));
            assert_eq!(
                calls.borrow().len(),
                1,
                "opening multiple windows must not duplicate the in-flight startup check"
            );

            let (release, install) = sample_release("9.7.0", BuildKind::Stable);
            calls.borrow()[0]
                .4
                .send(UpdateCheck::Available { release, install })
                .unwrap();

            assert!(first.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));
            assert!(second.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));

            // A third window opened within 24h sees the notice immediately with no new check.
            let mut third = Offscreen::new(ui, shell::share_settings(first.app()));
            third.start(Initial::Plain(None));
            assert!(third.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));
            pump_briefly(&mut third, Duration::from_millis(60));
            assert_eq!(calls.borrow().len(), 1);

            // Disabling auto-updates in window 1 hides the notice across all open windows.
            click(&mut first, "header-settings");
            click(&mut first, "settings-nav-updates");
            click(&mut first, "settings-switch-auto-updates");
            assert!(!shell::preferences(first.app()).check_for_updates);
            assert!(first.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_none()
            }));
            assert!(second.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_none()
            }));
            assert!(third.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_none()
            }));

            // Re-enabling auto-updates in Settings runs an immediate non-forced check.
            click(&mut first, "settings-switch-auto-updates");
            assert!(first.run_until(PATIENCE, |_| calls.borrow().len() == 2));
            assert!(
                !calls.borrow()[1].3,
                "re-enabling auto-updates does not force"
            );
        },
    );
}

#[test]
fn daily_timer_runs_new_check_only_after_24h_elapsed() {
    in_own_process(
        &format!("{MODULE}::daily_timer_runs_new_check_only_after_24h_elapsed"),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            set_test_daily_interval(Some(Duration::from_millis(20)));
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            host.start(Initial::Plain(None));

            assert!(host.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            calls.borrow()[0].4.send(UpdateCheck::UpToDate).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(h.app().settings_dialog.updates.phase, UpdatePhase::UpToDate)
            }));

            // Timer ticks before 24h have elapsed must not start another check.
            pump_briefly(&mut host, Duration::from_millis(80));
            assert_eq!(calls.borrow().len(), 1);

            // Once 24h have elapsed, the daily timer fires a non-forced background check.
            advance_test_clock(UPDATE_DUE_INTERVAL);
            assert!(
                host.run_until(PATIENCE, |_| calls.borrow().len() == 2),
                "daily timer should run a due check after 24h"
            );
            assert!(
                !calls.borrow()[1].3,
                "subsequent daily check uses force = false"
            );

            let (release, install) = sample_release("9.8.0", BuildKind::Stable);
            calls.borrow()[1]
                .4
                .send(UpdateCheck::Available { release, install })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));
        },
    );
}

#[test]
fn disabling_auto_updates_discards_in_flight_check_and_channel_change_clears_ineligible_notice() {
    in_own_process(
        &format!(
            "{MODULE}::disabling_auto_updates_discards_in_flight_check_and_channel_change_clears_ineligible_notice"
        ),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            host.start(Initial::Plain(None));

            assert!(host.run_until(PATIENCE, |_| calls.borrow().len() == 1));

            // Turn auto-updates off externally (without opening Settings) while check #1 is in flight.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.check_for_updates = false);
            });
            host.turn();
            let (release, install) = sample_release("9.9.0", BuildKind::Stable);
            let _ = calls.borrow()[0]
                .4
                .send(UpdateCheck::Available { release, install });
            pump_briefly(&mut host, Duration::from_millis(80));
            assert!(
                find_by_key(&host.tree(), update_notice::KEY).is_none(),
                "disabling auto-updates must discard an in-flight startup check"
            );

            // Re-enable on Preview and surface an RC offer, then revert channel to Stable externally.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    s.check_for_updates = true;
                    let _ = s.set_release_channel(Channel::Preview);
                });
                maybe_run_due_check(app);
            });
            assert!(host.run_until(PATIENCE, |_| calls.borrow().len() == 2));
            assert_eq!(calls.borrow()[1].0, Channel::Preview);
            let (rc_release, rc_install) = sample_release("9.9.1-rc.1", BuildKind::Rc);
            calls.borrow()[1]
                .4
                .send(UpdateCheck::Available {
                    release: rc_release,
                    install: rc_install,
                })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));

            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    let _ = s.set_release_channel(Channel::Stable);
                });
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), update_notice::KEY).is_none()
                }),
                "reverting channel to Stable must clear an ineligible RC sidebar notice"
            );
        },
    );
}

fn pump_glib_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while context.iteration(false) {}
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    while context.iteration(false) {}
    predicate()
}

fn send_available(tx: &mpsc::Sender<UpdateCheck>, version: &str, kind: BuildKind) {
    let (release, install) = sample_release(version, kind);
    tx.send(UpdateCheck::Available { release, install })
        .unwrap();
}

fn start_paired_windows() -> (UiThread, Offscreen, Offscreen) {
    let settings = startup::load_settings();
    let ui = UiThread::claim().expect("the UI thread");
    let mut first = Offscreen::new(ui, settings);
    let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
    first.start(Initial::Plain(None));
    second.start(Initial::Plain(None));
    (ui, first, second)
}

fn assert_shutdown_clears_coordinator() {
    shutdown();
    assert!(!daily_timer_active());
    assert!(!is_check_in_flight());
}

#[test]
fn daily_timer_reschedules_from_completion_without_skipping_tick_after_startup_latency() {
    in_own_process(
        &format!(
            "{MODULE}::daily_timer_reschedules_from_completion_without_skipping_tick_after_startup_latency"
        ),
        &[],
        || {
            let interval = Duration::from_millis(250);
            let calls = install_hook(UpdateMethod::InPlace);
            set_test_due_interval(Some(interval));
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            host.start(Initial::Plain(None));

            assert!(host.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            // Startup latency shifts completion past the first t=0 period without masking a 2x skip.
            pump_briefly(&mut host, Duration::from_millis(30));
            let sent_at = Instant::now();
            calls.borrow()[0].4.send(UpdateCheck::UpToDate).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(h.app().settings_dialog.updates.phase, UpdatePhase::UpToDate)
            }));
            assert!(daily_timer_active());

            // Must fire after ~1x interval (250ms), well before a skipped 2x repeating tick (~470ms).
            let second_fired =
                host.run_until(Duration::from_millis(370), |_| calls.borrow().len() == 2);
            let elapsed = sent_at.elapsed();
            assert!(
                second_fired,
                "second check should fire after one interval from completion, not skip to 2x"
            );
            assert!(
                elapsed >= Duration::from_millis(230),
                "second check must not fire prematurely before the due interval elapsed"
            );

            // An external channel change while an overdue check is in flight must re-arm the timer.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    let _ = s.set_release_channel(Channel::Preview);
                });
            });
            assert!(
                host.run_until(PATIENCE, |_| calls.borrow().len() == 3),
                "cancelling an overdue check on channel change must keep the timer firing for the new channel"
            );
            assert_eq!(calls.borrow()[2].0, Channel::Preview);
            assert_shutdown_clears_coordinator();
        },
    );
}

#[test]
fn closing_target_window_during_due_check_does_not_wedge_or_drop_completion() {
    in_own_process(
        &format!(
            "{MODULE}::closing_target_window_during_due_check_does_not_wedge_or_drop_completion"
        ),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let (ui, mut first, mut second) = start_paired_windows();
            assert!(first.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            assert!(is_check_in_flight());

            // Drop the window that started the due check before the network result lands.
            drop(first);
            let (release, install) = sample_release("9.8.5", BuildKind::Stable);
            calls.borrow()[0]
                .4
                .send(UpdateCheck::Available { release, install })
                .unwrap();

            assert!(
                second.run_until(PATIENCE, |h| {
                    !is_check_in_flight() && find_by_key(&h.tree(), update_notice::KEY).is_some()
                }),
                "surviving window should receive completion and check_in_flight must clear"
            );

            // Start a second due check, then drop the last remaining window while it is in flight.
            let shared = shell::share_settings(second.app());
            advance_test_clock(UPDATE_DUE_INTERVAL);
            second.runtime().update(|app, _| maybe_run_due_check(app));
            assert!(second.run_until(PATIENCE, |_| calls.borrow().len() == 2));
            assert!(is_check_in_flight());

            drop(second);
            calls.borrow()[1].4.send(UpdateCheck::UpToDate).unwrap();
            assert!(
                pump_glib_until(PATIENCE, || !is_check_in_flight()),
                "closing all windows during an in-flight due check must not wedge check_in_flight"
            );
            assert!(
                !daily_timer_active(),
                "no daily timer may remain armed after all windows close"
            );

            // A later window can run subsequent due checks once the interval elapses.
            advance_test_clock(UPDATE_DUE_INTERVAL);
            let mut third = Offscreen::new(ui, shared);
            third.start(Initial::Plain(None));
            assert!(
                third.run_until(PATIENCE, |_| calls.borrow().len() == 3),
                "subsequent checks must run once check_in_flight is clear"
            );
            calls.borrow()[2].4.send(UpdateCheck::UpToDate).unwrap();
            assert!(third.run_until(PATIENCE, |_| !is_check_in_flight()));

            // Dropping the last window while Settings is running a manual check (after the
            // daily timer fired while busy) must clear check_in_flight without re-arming mid-drop.
            click(&mut third, "header-settings");
            click(&mut third, "settings-nav-updates");
            click(&mut third, ACTION_BUTTON_KEY);
            super::on_daily_timer_tick();
            assert_eq!(calls.borrow().len(), 4);
            assert!(is_check_in_flight());
            assert!(!daily_timer_active());
            drop(third);
            assert!(!is_check_in_flight());
            assert!(
                !pump_glib_until(Duration::from_millis(60), daily_timer_active),
                "dropping the last window during a manual check must not re-arm the daily timer"
            );
        },
    );
}

#[test]
fn cross_window_sync_does_not_cancel_manual_check_after_disabling_auto_updates() {
    in_own_process(
        &format!(
            "{MODULE}::cross_window_sync_does_not_cancel_manual_check_after_disabling_auto_updates"
        ),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let (ui, mut first, mut second) = start_paired_windows();
            let mut third = Offscreen::new(ui, shell::share_settings(first.app()));
            third.start(Initial::Plain(None));

            assert!(first.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            send_available(&calls.borrow()[0].4, "9.7.0", BuildKind::Stable);
            for host in [&mut first, &mut second, &mut third] {
                assert!(host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), update_notice::KEY).is_some()
                }));
            }

            // Window 1 disables auto-updates and immediately starts a manual check before siblings poll.
            click(&mut first, "header-settings");
            click(&mut first, "settings-nav-updates");
            click(&mut first, "settings-switch-auto-updates");
            assert!(!shell::preferences(first.app()).check_for_updates);
            click(&mut first, ACTION_BUTTON_KEY);
            assert_eq!(calls.borrow().len(), 2);
            assert!(calls.borrow()[1].3, "manual Check now should force");

            // Even if Window 2 runs a due-check callback before following Window 1's settings
            // change, it must read the live store and NOT cancel Window 1's manual check.
            second.runtime().update(|app, _| maybe_run_due_check(app));
            pump_briefly(&mut second, Duration::from_millis(60));
            first.turn();
            assert!(
                matches!(
                    first.app().settings_dialog.updates.phase,
                    UpdatePhase::Checking { .. }
                ),
                "sibling window polling must not cancel Window 1's in-flight manual check"
            );
            assert!(is_check_in_flight());

            // Complete Window 1's manual check BEFORE Window 3 has polled.
            send_available(&calls.borrow()[1].4, "9.9.5", BuildKind::Stable);
            assert!(first.run_until(PATIENCE, |h| {
                available_update(h.app()).is_some_and(|update| update.release.version == "9.9.5")
            }));

            // Window 3 finally polls and observes check_for_updates = false; it must preserve 9.9.5.
            pump_briefly(&mut third, Duration::from_millis(60));
            first.turn();
            second.turn();
            assert!(matches!(
                &first.app().settings_dialog.updates.phase,
                UpdatePhase::Available { release, .. } if release.version == "9.9.5"
            ));
            press(&mut first, Key::Escape, Mods::default());
            for host in [&mut first, &mut second, &mut third] {
                assert!(host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), update_notice::KEY)
                        .is_some_and(|node| view::text(node, "description").contains("9.9.5"))
                }));
            }
        },
    );
}

#[test]
fn sync_from_coordinator_applies_deferred_snapshot_after_install_ends() {
    in_own_process(
        &format!("{MODULE}::sync_from_coordinator_applies_deferred_snapshot_after_install_ends"),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            let (_ui, mut first, mut second) = start_paired_windows();
            assert!(first.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            let (v1_release, v1_install) = sample_release("9.1.0", BuildKind::Stable);
            calls.borrow()[0]
                .4
                .send(UpdateCheck::Available {
                    release: v1_release,
                    install: v1_install,
                })
                .unwrap();
            assert!(first.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));

            // Window 1 begins installing v9.1.0.
            let install_senders: Rc<RefCell<Vec<mpsc::Sender<UpdateInstall>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let captured_installs = Rc::clone(&install_senders);
            first.app_mut().settings_dialog.updates.install_hook = Some(Rc::new(move |_, _| {
                let (tx, rx) = mpsc::channel();
                captured_installs.borrow_mut().push(tx);
                rx
            }));
            click(&mut first, "header-settings");
            click(&mut first, "settings-nav-updates");
            click(&mut first, ACTION_BUTTON_KEY);
            assert!(matches!(
                first.app().settings_dialog.updates.phase,
                UpdatePhase::Installing { .. }
            ));

            // While Window 1 is installing, Window 2 triggers a newer check resolving to v9.2.0.
            click(&mut second, "header-settings");
            click(&mut second, "settings-nav-updates");
            click(&mut second, "settings-switch-auto-updates");
            click(&mut second, ACTION_BUTTON_KEY);
            assert_eq!(calls.borrow().len(), 2);
            let (v2_release, v2_install) = sample_release("9.2.0", BuildKind::Stable);
            calls.borrow()[1]
                .4
                .send(UpdateCheck::Available {
                    release: v2_release,
                    install: v2_install,
                })
                .unwrap();
            assert!(second.run_until(PATIENCE, |h| {
                available_update(h.app()).is_some_and(|u| u.release.version == "9.2.0")
            }));

            // Window 1 polls during install: stays Installing without consuming the new revision.
            pump_briefly(&mut first, Duration::from_millis(60));
            assert!(matches!(
                first.app().settings_dialog.updates.phase,
                UpdatePhase::Installing { .. }
            ));

            // Once Window 1's install is cancelled, it must pick up the deferred v9.2.0 snapshot.
            install_senders.borrow()[0]
                .send(UpdateInstall::Cancelled)
                .unwrap();
            assert!(
                first.run_until(PATIENCE, |h| {
                    matches!(
                        &h.app().settings_dialog.updates.phase,
                        UpdatePhase::Available { release, .. } if release.version == "9.2.0"
                    )
                }),
                "cancelled install must apply coordinator snapshot received during install"
            );
        },
    );
}

#[test]
fn failed_startup_check_retries_after_backoff_without_tight_loop() {
    in_own_process(
        &format!("{MODULE}::failed_startup_check_retries_after_backoff_without_tight_loop"),
        &[],
        || {
            let calls = install_hook(UpdateMethod::InPlace);
            set_test_daily_interval(Some(Duration::from_millis(20)));
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            host.start(Initial::Plain(None));

            assert!(host.run_until(PATIENCE, |_| calls.borrow().len() == 1));
            calls.borrow()[0]
                .4
                .send(UpdateCheck::Failed("offline".to_owned()))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::CheckFailed { .. }
                )
            }));

            // Opening Updates or letting timer ticks fire before the retry backoff must not loop.
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            pump_briefly(&mut host, Duration::from_millis(80));
            assert_eq!(calls.borrow().len(), 1);

            advance_test_clock(UPDATE_RETRY_INTERVAL - Duration::from_secs(60));
            pump_briefly(&mut host, Duration::from_millis(60));
            assert_eq!(calls.borrow().len(), 1);

            // Reaching the 1h retry backoff runs a retry well before the 24h TTL.
            advance_test_clock(Duration::from_secs(60));
            assert!(
                host.run_until(PATIENCE, |_| calls.borrow().len() == 2),
                "failed startup check should retry after retry backoff rather than 24h"
            );
            calls.borrow()[1].4.send(UpdateCheck::UpToDate).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(h.app().settings_dialog.updates.phase, UpdatePhase::UpToDate)
            }));

            // After a check succeeds, the full 24h interval applies again.
            advance_test_clock(UPDATE_RETRY_INTERVAL);
            pump_briefly(&mut host, Duration::from_millis(60));
            assert_eq!(calls.borrow().len(), 2);

            advance_test_clock(UPDATE_DUE_INTERVAL);
            assert!(host.run_until(PATIENCE, |_| calls.borrow().len() == 3));
            assert!(!calls.borrow()[2].3);
        },
    );
}

#[cfg(feature = "qa")]
#[test]
fn qa_mode_suppresses_startup_check_and_daily_timer() {
    in_own_process(
        &format!("{MODULE}::qa_mode_suppresses_startup_check_and_daily_timer"),
        &[],
        || {
            crate::qa::set_active_for_test(true);
            let calls = install_hook(UpdateMethod::InPlace);
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);
            host.start(Initial::Plain(None));
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            pump_briefly(&mut host, Duration::from_millis(80));
            assert!(
                calls.borrow().is_empty(),
                "QA mode must not trigger automatic update checks"
            );
            assert!(
                !daily_timer_active(),
                "QA mode must not arm the automatic daily update timer"
            );
        },
    );
}
