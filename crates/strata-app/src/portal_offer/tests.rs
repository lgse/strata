// SPDX-License-Identifier: MIT

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::{i18n::tr, model::Location};
use strata_desktop::portal_setup::PortalInstallOutcome;
use strata_fs::adapters::RevealRequest;

use super::{Phase, arm_for_test, eligible_initial, setup_running, try_acquire_setup_lock};
use crate::{
    launch::Initial,
    settings_dialog::tests::{click, press},
    sidebar::unlock_argument::UnlockTarget,
    test_support::{PATIENCE, hosted, view},
};

const MODULE: &str = "portal_offer::tests";

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn prompt_marker_path() -> PathBuf {
    PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").expect("isolated XDG_CONFIG_HOME"))
        .join("strata/portal-opt-in-v1")
}

fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        while glib::MainContext::default().iteration(false) {}
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    predicate()
}

#[test]
fn eligible_initial_accepts_browser_launches_and_rejects_unlock_and_explicit() {
    let local = Location::local(PathBuf::from("/tmp"));
    let reveal = RevealRequest {
        directory: local.clone(),
        selection: Vec::new(),
        properties: false,
    };
    let unlock = UnlockTarget::parse("/dev/sdb1").expect("valid unlock target");

    assert!(eligible_initial(&Initial::Plain(None)));
    assert!(eligible_initial(&Initial::Present));
    assert!(eligible_initial(&Initial::Argument(local.clone())));
    assert!(eligible_initial(&Initial::Reveal(reveal)));
    assert!(!eligible_initial(&Initial::Unlock(unlock)));
    assert!(!eligible_initial(&Initial::Explicit(local)));
}

#[test]
fn first_run_offer_dismiss_persists_marker_and_never_reprompts() {
    hosted(
        MODULE,
        "first_run_offer_dismiss_persists_marker_and_never_reprompts",
        |mut host| {
            let marker = prompt_marker_path();
            assert!(!marker.exists());

            arm_for_test(host.app_mut());
            host.runtime().frame(1.0);
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());

            host.runtime().frame(1.5);
            assert!(host.run_until(PATIENCE, |h| h.app().portal_offer.phase.dialog_open()));
            assert!(marker.exists(), "portal-opt-in-v1 persisted on offer");

            let tree = host.tree();
            assert_eq!(
                view::text(
                    find_by_key(&tree, "portal-offer-dialog").expect("dialog"),
                    "name"
                ),
                tr("Use Strata as your file chooser?")
            );
            assert_eq!(
                view::text(
                    find_by_key(&tree, "portal-offer-secondary").expect("Not now"),
                    "name"
                ),
                tr("Not now")
            );
            assert_eq!(
                view::text(
                    find_by_key(&tree, "portal-offer-primary").expect("Use Strata"),
                    "name"
                ),
                tr("Use Strata")
            );

            click(&mut host, "portal-offer-secondary");
            assert!(!host.app().portal_offer.phase.dialog_open());
            let portals_conf = marker
                .parent()
                .expect("strata")
                .parent()
                .expect("config")
                .join("xdg-desktop-portal/portals.conf");
            assert!(!portals_conf.exists(), "dismiss must not modify portals");

            arm_for_test(host.app_mut());
            host.runtime().frame(2.5);
            assert!(host.run_until(PATIENCE, |h| matches!(
                h.app().portal_offer.phase,
                Phase::Done
            )));
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());
        },
    );
}

#[test]
fn first_run_offer_suppressed_in_chooser_package_and_already_installed_states() {
    hosted(
        MODULE,
        "first_run_offer_suppressed_in_chooser_package_and_already_installed_states",
        |mut host| {
            let marker = prompt_marker_path();

            host.app_mut().portal_offer.runtime_override = Some(false);
            arm_for_test(host.app_mut());
            host.runtime().frame(3.0);
            assert!(matches!(host.app().portal_offer.phase, Phase::Idle));
            assert!(!marker.exists());

            host.app_mut().portal_offer.runtime_override = Some(true);
            host.app().browser().set_chooser_mode(true);
            arm_for_test(host.app_mut());
            host.runtime().frame(3.0);
            assert!(matches!(host.app().portal_offer.phase, Phase::Idle));
            assert!(!marker.exists());
            host.app().browser().set_chooser_mode(false);

            let config_home = PathBuf::from(
                std::env::var_os("XDG_CONFIG_HOME").expect("isolated XDG_CONFIG_HOME"),
            );
            let data_home =
                PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("isolated XDG_DATA_HOME"));
            let portals_dir = config_home.join("xdg-desktop-portal");
            let meta_dir = data_home.join("xdg-desktop-portal/portals");
            let dbus_dir = data_home.join("dbus-1/services");
            fs::create_dir_all(&portals_dir).expect("portals dir");
            fs::create_dir_all(&meta_dir).expect("meta dir");
            fs::create_dir_all(&dbus_dir).expect("dbus dir");
            fs::write(
                portals_dir.join("portals.conf"),
                "[preferred]\norg.freedesktop.impl.portal.FileChooser=strata;gtk;\n",
            )
            .expect("portals.conf");
            fs::write(meta_dir.join("strata.portal"), "[portal]\n").expect("strata.portal");
            fs::write(
                dbus_dir.join("org.freedesktop.impl.portal.desktop.strata.service"),
                "[D-BUS Service]\n",
            )
            .expect("service");

            arm_for_test(host.app_mut());
            host.runtime().frame(2.5);
            assert!(host.run_until(PATIENCE, |h| matches!(
                h.app().portal_offer.phase,
                Phase::Done
            )));
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());
            assert!(marker.exists());
        },
    );
}

#[test]
fn first_run_offer_defers_for_modal_and_handles_busy_error_and_accept() {
    hosted(
        MODULE,
        "first_run_offer_defers_for_modal_and_handles_busy_error_and_accept",
        |mut host| {
            let install_outcome = Arc::new(Mutex::new(Err("portal restart failed".to_owned())));
            let install_calls = Arc::new(AtomicUsize::new(0));
            host.app_mut().portal_offer.check_hook = Some(Arc::new(|| Ok(true)));
            {
                let install_outcome = Arc::clone(&install_outcome);
                let install_calls = Arc::clone(&install_calls);
                host.app_mut().portal_offer.install_hook = Some(Arc::new(move || {
                    install_calls.fetch_add(1, Ordering::AcqRel);
                    install_outcome.lock().expect("outcome").clone()
                }));
            }

            click(&mut host, "header-settings");
            arm_for_test(host.app_mut());
            host.runtime().frame(2.5);
            assert!(matches!(host.app().portal_offer.phase, Phase::Armed { .. }));
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());

            press(&mut host, Key::Escape, Mods::default());
            host.runtime().frame(2.5);
            assert!(host.run_until(PATIENCE, |h| h.app().portal_offer.phase.dialog_open()));

            {
                let _lock = try_acquire_setup_lock().expect("hold lock");
                click(&mut host, "portal-offer-primary");
                assert_eq!(install_calls.load(Ordering::Acquire), 0);
                let busy_msg =
                    tr("Another integration change is running. Try again when it finishes.");
                assert!(
                    !view::all(&host.tree(), &|node| view::text(node, "name") == busy_msg)
                        .is_empty()
                );
            }

            click(&mut host, "portal-offer-primary");
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    &h.app().portal_offer.phase,
                    Phase::Prompt { error: Some(e) } if e == "portal restart failed"
                )
            }));
            assert_eq!(install_calls.load(Ordering::Acquire), 1);

            *install_outcome.lock().expect("outcome") = Ok(PortalInstallOutcome {
                config: PathBuf::from("/tmp/portals.conf"),
                restart_needed: false,
            });
            click(&mut host, "portal-offer-primary");
            assert!(host.run_until(PATIENCE, |h| {
                matches!(&h.app().portal_offer.phase, Phase::Succeeded { .. })
            }));
            assert_eq!(install_calls.load(Ordering::Acquire), 2);
            let tree = host.tree();
            let done = find_by_key(&tree, "portal-offer-primary").expect("Done button");
            assert_eq!(view::text(done, "name"), tr("Done"));

            click(&mut host, "portal-offer-primary");
            assert!(matches!(host.app().portal_offer.phase, Phase::Done));
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());
        },
    );
}

#[test]
fn portal_offer_completion_message_is_localized_in_non_english_locale() {
    hosted(
        MODULE,
        "portal_offer_completion_message_is_localized_in_non_english_locale",
        |mut host| {
            rust_i18n::set_locale("fr");
            host.app_mut().portal_offer.check_hook = Some(Arc::new(|| Ok(true)));
            host.app_mut().portal_offer.install_hook = Some(Arc::new(|| {
                Ok(PortalInstallOutcome {
                    config: PathBuf::from("/home/alice/.config/xdg-desktop-portal/portals.conf"),
                    restart_needed: true,
                })
            }));

            arm_for_test(host.app_mut());
            host.runtime().frame(2.5);
            assert!(host.run_until(PATIENCE, |h| h.app().portal_offer.phase.dialog_open()));

            click(&mut host, "portal-offer-primary");
            assert!(host.run_until(PATIENCE, |h| {
                matches!(&h.app().portal_offer.phase, Phase::Succeeded { .. })
            }));

            let Phase::Succeeded { message } = &host.app().portal_offer.phase else {
                panic!("expected Succeeded phase");
            };
            assert!(!message.contains("Installed Strata as the per-user file chooser."));
            assert!(!message.contains("Could not reload every portal service."));
            assert!(message.contains("sélecteur de fichiers"));
            assert!(message.contains("/home/alice/.config/xdg-desktop-portal/portals.conf"));
            assert!(message.contains("Impossible de recharger tous les services de portail."));
        },
    );
}

#[test]
fn finish_check_defers_to_pending_prompt_when_modal_opens_mid_check() {
    hosted(
        MODULE,
        "finish_check_defers_to_pending_prompt_when_modal_opens_mid_check",
        |mut host| {
            let check_calls = Arc::new(AtomicUsize::new(0));
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let release_rx = Arc::new(Mutex::new(release_rx));
            let calls = Arc::clone(&check_calls);

            host.app_mut().portal_offer.check_hook = Some(Arc::new(move || {
                calls.fetch_add(1, Ordering::AcqRel);
                let _ = entered_tx.send(());
                let _ = release_rx.lock().expect("rx").recv();
                Ok(true)
            }));

            arm_for_test(host.app_mut());
            host.runtime().frame(0.1);
            host.runtime().frame(2.5);
            assert!(
                host.run_until(PATIENCE, |_| entered_rx.try_recv().is_ok()),
                "check started on worker"
            );

            // User opens Settings while `take_prompt_offer` is in flight, then switches away
            // from General so no Settings poll timer is armed before `finish_check` runs.
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-theme");
            host.runtime().frame(0.05);
            let _ = release_tx.send(());
            assert!(wait_until(PATIENCE, || {
                let _ = host.runtime().update_if(crate::shell::settle);
                matches!(host.app().portal_offer.phase, Phase::PendingPrompt)
            }));
            assert!(
                host.runtime().wake_deadline().is_some(),
                "PendingPrompt must arm a wake timer from finish_check"
            );
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());

            // Closing Settings transitions PendingPrompt -> Prompt without re-running check.
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                matches!(h.app().portal_offer.phase, Phase::Prompt { error: None })
            }));
            assert_eq!(check_calls.load(Ordering::Acquire), 1);
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_some());
        },
    );
}

#[test]
fn setup_lock_stays_held_after_window_drop_until_install_finishes() {
    hosted(
        MODULE,
        "setup_lock_stays_held_after_window_drop_until_install_finishes",
        |mut host| {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let release_rx = Arc::new(Mutex::new(release_rx));

            host.app_mut().portal_offer.check_hook = Some(Arc::new(|| Ok(true)));
            host.app_mut().portal_offer.install_hook = Some(Arc::new(move || {
                let _ = entered_tx.send(());
                let _ = release_rx.lock().expect("rx").recv();
                Ok(PortalInstallOutcome {
                    config: PathBuf::from("/tmp/portals.conf"),
                    restart_needed: false,
                })
            }));

            arm_for_test(host.app_mut());
            host.runtime().frame(2.5);
            assert!(host.run_until(PATIENCE, |h| h.app().portal_offer.phase.dialog_open()));

            click(&mut host, "portal-offer-primary");
            assert!(
                host.run_until(PATIENCE, |_| entered_rx.try_recv().is_ok()),
                "install started on worker"
            );
            assert!(setup_running());

            // Closing the window mid-install must not release SETUP_RUNNING.
            drop(host);
            assert!(setup_running());
            assert!(try_acquire_setup_lock().is_none());

            let _ = release_tx.send(());
            assert!(wait_until(PATIENCE, || !setup_running()));
            assert!(try_acquire_setup_lock().is_some());
        },
    );
}
