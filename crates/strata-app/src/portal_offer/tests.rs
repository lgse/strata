// SPDX-License-Identifier: MIT

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::{i18n::tr, model::Location};
use strata_fs::adapters::RevealRequest;

use super::{Phase, arm_for_test, eligible_initial, try_acquire_setup_lock};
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
            // Before 2s: dialog has not opened yet.
            host.runtime().frame(1.0);
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());

            // Past 2s: real `take_prompt_offer()` runs, writes marker, and opens the dialog.
            host.runtime().frame(1.5);
            assert!(
                host.run_until(PATIENCE, |h| h.app().portal_offer.phase.dialog_open()),
                "first-run portal offer dialog opens"
            );
            assert!(marker.exists(), "portal-opt-in-v1 persisted on offer");

            let tree = host.tree();
            let dialog = find_by_key(&tree, "portal-offer-dialog").expect("offer dialog");
            assert_eq!(
                view::text(dialog, "name"),
                tr("Use Strata as your file chooser?")
            );
            let cancel = find_by_key(&tree, "portal-offer-secondary").expect("Not now");
            assert_eq!(view::text(cancel, "name"), tr("Not now"));
            let accept = find_by_key(&tree, "portal-offer-primary").expect("Use Strata");
            assert_eq!(view::text(accept, "name"), tr("Use Strata"));

            // Dismissing via "Not now" closes without writing portals.conf.
            click(&mut host, "portal-offer-secondary");
            assert!(!host.app().portal_offer.phase.dialog_open());
            let portals_conf = marker
                .parent()
                .expect("strata")
                .parent()
                .expect("config")
                .join("xdg-desktop-portal/portals.conf");
            assert!(!portals_conf.exists(), "dismiss must not modify portals");

            // Re-arming in a later launch must never re-prompt now that the marker exists.
            arm_for_test(host.app_mut());
            host.runtime().frame(2.5);
            assert!(
                host.run_until(PATIENCE, |h| matches!(
                    h.app().portal_offer.phase,
                    Phase::Done
                )),
                "dismissed offer resolves to Done without reopening"
            );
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

            // Package-provided builds never arm and never touch portal-opt-in-v1.
            host.app_mut().portal_offer.runtime_override = Some(false);
            arm_for_test(host.app_mut());
            host.runtime().frame(3.0);
            assert!(matches!(host.app().portal_offer.phase, Phase::Idle));
            assert!(!marker.exists());

            // Chooser windows never arm.
            host.app_mut().portal_offer.runtime_override = Some(true);
            host.app().browser().set_chooser_mode(true);
            arm_for_test(host.app_mut());
            host.runtime().frame(3.0);
            assert!(matches!(host.app().portal_offer.phase, Phase::Idle));
            assert!(!marker.exists());
            host.app().browser().set_chooser_mode(false);

            // Already-configured portal files suppress the offer and persist the marker.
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
            assert!(
                host.run_until(PATIENCE, |h| matches!(
                    h.app().portal_offer.phase,
                    Phase::Done
                )),
                "already-configured portal finishes without prompting"
            );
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
            let install_outcome = Rc::new(RefCell::new(Err("portal restart failed".to_owned())));
            let install_calls = Rc::new(RefCell::new(0usize));
            host.app_mut().portal_offer.check_hook = Some(Rc::new(|| Ok(true)));
            {
                let install_outcome = Rc::clone(&install_outcome);
                let install_calls = Rc::clone(&install_calls);
                host.app_mut().portal_offer.install_hook = Some(Rc::new(move || {
                    *install_calls.borrow_mut() += 1;
                    install_outcome.borrow().clone()
                }));
            }

            // While Settings modal is open, the offer defers instead of stacking on top.
            click(&mut host, "header-settings");
            arm_for_test(host.app_mut());
            host.runtime().frame(2.5);
            assert!(matches!(host.app().portal_offer.phase, Phase::Armed { .. }));
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());

            // Closing Settings lets the offer open on the next scheduled tick.
            press(&mut host, Key::Escape, Mods::default());
            host.runtime().frame(2.5);
            assert!(host.run_until(PATIENCE, |h| h.app().portal_offer.phase.dialog_open()));

            // Busy lock refuses accept cleanly without running install.
            {
                let _lock = try_acquire_setup_lock().expect("hold lock");
                click(&mut host, "portal-offer-primary");
                assert_eq!(*install_calls.borrow(), 0);
                let busy_msg =
                    tr("Another integration change is running. Try again when it finishes.");
                assert!(
                    !view::all(&host.tree(), &|node| view::text(node, "name") == busy_msg)
                        .is_empty(),
                    "busy refusal error is shown"
                );
            }

            // Failed install surfaces the error and leaves the dialog open for retry.
            click(&mut host, "portal-offer-primary");
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    &h.app().portal_offer.phase,
                    Phase::Prompt { error: Some(e) } if e == "portal restart failed"
                )
            }));
            assert_eq!(*install_calls.borrow(), 1);

            // Successful install shows the completion message and Done closes the dialog.
            *install_outcome.borrow_mut() =
                Ok("Installed Strata as the per-user file chooser.".to_owned());
            click(&mut host, "portal-offer-primary");
            assert!(host.run_until(PATIENCE, |h| {
                matches!(&h.app().portal_offer.phase, Phase::Succeeded { .. })
            }));
            assert_eq!(*install_calls.borrow(), 2);
            let tree = host.tree();
            let done = find_by_key(&tree, "portal-offer-primary").expect("Done button");
            assert_eq!(view::text(done, "name"), tr("Done"));

            click(&mut host, "portal-offer-primary");
            assert!(matches!(host.app().portal_offer.phase, Phase::Done));
            assert!(find_by_key(&host.tree(), "portal-offer-dialog").is_none());
        },
    );
}
