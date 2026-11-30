// SPDX-License-Identifier: MIT

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::portal_setup::{
    FileManagerStatus, PORTAL_RESTART_WARNING, PortalStatus,
    udiskie::{UdiskieChange, UdiskieStatus},
};

use super::{
    InlineMessage, IntegrationRow, MessageKind, PORTAL_PACKAGE_NOTE, PortalCheckResult, PortalPair,
    TestBackend, UDISKIE_PACKAGE_NOTE, view::indicator_description,
};
use crate::{
    host::offscreen::Offscreen,
    settings_dialog::tests::{click, has_state, type_text},
    test_support::{PATIENCE, hosted, view},
};

const MODULE: &str = "settings_dialog::desktop_integration::tests";

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn portal_status(configured: bool, has_installation: bool) -> PortalStatus {
    PortalStatus {
        configured,
        has_installation,
    }
}

fn file_manager_status(
    default: bool,
    has_service: bool,
    has_installation: bool,
    shortcuts: Option<bool>,
) -> FileManagerStatus {
    FileManagerStatus {
        default,
        has_service,
        has_installation,
        shortcuts,
    }
}

fn unconfigured_portal() -> PortalCheckResult {
    Ok((
        portal_status(false, false),
        file_manager_status(false, false, false, None),
    ))
}

fn udiskie_status(available: bool, configured: bool, has_installation: bool) -> UdiskieStatus {
    UdiskieStatus {
        available,
        configured,
        has_installation,
    }
}

fn unavailable_udiskie() -> Result<UdiskieStatus, String> {
    Ok(udiskie_status(false, false, false))
}

struct MockControl {
    portal_status: Arc<Mutex<PortalCheckResult>>,
    portal_apply: Arc<Mutex<Result<bool, String>>>,
    portal_calls: Arc<Mutex<Vec<bool>>>,
    udiskie_status: Arc<Mutex<Result<UdiskieStatus, String>>>,
    udiskie_calls: Arc<Mutex<Vec<bool>>>,
    udiskie_checks: Arc<AtomicUsize>,
}

fn install_mock_backend(host: &mut Offscreen, udiskie_restart_needed: bool) -> MockControl {
    let control = MockControl {
        portal_status: Arc::new(Mutex::new(unconfigured_portal())),
        portal_apply: Arc::new(Mutex::new(Ok(false))),
        portal_calls: Arc::new(Mutex::new(Vec::new())),
        udiskie_status: Arc::new(Mutex::new(unavailable_udiskie())),
        udiskie_calls: Arc::new(Mutex::new(Vec::new())),
        udiskie_checks: Arc::new(AtomicUsize::new(0)),
    };
    let ps = Arc::clone(&control.portal_status);
    let pa = Arc::clone(&control.portal_apply);
    let pc = Arc::clone(&control.portal_calls);
    let us = Arc::clone(&control.udiskie_status);
    let uc = Arc::clone(&control.udiskie_calls);
    let uch = Arc::clone(&control.udiskie_checks);
    host.app_mut().settings_dialog.desktop_integration.backend = Some(TestBackend {
        portal_status: Arc::new(move || ps.lock().expect("portal status").clone()),
        portal_apply: Arc::new(move |enable| {
            pc.lock().expect("portal calls").push(enable);
            pa.lock().expect("portal apply").clone()
        }),
        udiskie_status: Arc::new(move || {
            uch.fetch_add(1, Ordering::AcqRel);
            us.lock().expect("udiskie status").clone()
        }),
        udiskie_apply: Arc::new(move |enable| {
            uc.lock().expect("udiskie calls").push(enable);
            Ok(UdiskieChange::for_test(udiskie_restart_needed))
        }),
    });
    control
}

fn open_settings_ready(host: &mut Offscreen) {
    click(host, "header-settings");
    assert!(host.run_until(PATIENCE, |h| {
        let d = &h.app().settings_dialog.desktop_integration;
        d.portal.known && d.udiskie.known
    }));
}

fn assert_indicator(tree: &Value, key: &str, name: &str, configured: bool) {
    assert_eq!(
        view::text(find_by_key(tree, key).expect(key), "name"),
        indicator_description(name, configured)
    );
}

fn wait_until(timeout: Duration, predicate: impl Fn() -> bool) -> bool {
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
fn system_file_manager_indicators_and_actions_follow_status() {
    hosted(
        MODULE,
        "system_file_manager_indicators_and_actions_follow_status",
        |mut host| {
            let mock = install_mock_backend(&mut host, false);
            open_settings_ready(&mut host);

            let tree = host.tree();
            assert_indicator(
                &tree,
                "settings-desktop-indicator-dialogs",
                "Open and Save dialogs",
                false,
            );
            assert_indicator(
                &tree,
                "settings-desktop-indicator-folders",
                "Opening folders",
                false,
            );
            assert_indicator(
                &tree,
                "settings-desktop-indicator-reveal",
                "Reveal in File Manager",
                false,
            );
            assert!(find_by_key(&tree, "settings-desktop-indicator-shortcuts").is_none());
            let complete = find_by_key(&tree, "settings-desktop-complete").expect("complete");
            assert_eq!(view::text(complete, "name"), tr("Complete setup"));
            assert!(!has_state(complete, "disabled"));
            assert!(find_by_key(&tree, "settings-desktop-restore").is_none());

            *mock.portal_status.lock().expect("status") = Ok((
                portal_status(true, true),
                file_manager_status(true, true, true, Some(false)),
            ));
            click(&mut host, "settings-desktop-complete");
            assert!(host.run_until(PATIENCE, |h| {
                let p = &h.app().settings_dialog.desktop_integration.portal;
                !p.busy() && p.status.is_some_and(|(_, fm)| fm.shortcuts == Some(false))
            }));
            assert_eq!(*mock.portal_calls.lock().expect("calls"), vec![true]);
            let tree = host.tree();
            assert_indicator(
                &tree,
                "settings-desktop-indicator-shortcuts",
                "Keyboard shortcuts",
                false,
            );
            assert!(find_by_key(&tree, "settings-desktop-complete").is_some());
            assert!(find_by_key(&tree, "settings-desktop-restore").is_some());

            *mock.portal_status.lock().expect("status") = Ok((
                portal_status(true, true),
                file_manager_status(true, true, true, Some(true)),
            ));
            click(&mut host, "settings-desktop-complete");
            assert!(host.run_until(PATIENCE, |h| {
                let p = &h.app().settings_dialog.desktop_integration.portal;
                !p.busy() && p.status.is_some_and(|(_, fm)| fm.shortcuts == Some(true))
            }));
            let tree = host.tree();
            assert!(find_by_key(&tree, "settings-desktop-complete").is_none());
            assert!(find_by_key(&tree, "settings-desktop-restore").is_some());
        },
    );
}

#[test]
fn transient_status_error_clears_on_recovery_while_apply_error_persists() {
    hosted(
        MODULE,
        "transient_status_error_clears_on_recovery_while_apply_error_persists",
        |mut host| {
            let mock = install_mock_backend(&mut host, false);
            *mock.portal_status.lock().expect("status") = Ok((
                portal_status(true, true),
                file_manager_status(true, true, true, Some(true)),
            ));
            open_settings_ready(&mut host);

            // Apply error persists across subsequent Ok status polls.
            *mock.portal_apply.lock().expect("apply") = Err("permission denied".to_owned());
            click(&mut host, "settings-desktop-restore");
            assert!(host.run_until(PATIENCE, |h| {
                let p = &h.app().settings_dialog.desktop_integration.portal;
                !p.busy()
                    && p.message.as_ref().is_some_and(|m| {
                        m.kind == MessageKind::ApplyError && m.text == "permission denied"
                    })
            }));
            host.runtime().frame(2.1);
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.portal.busy()
            }));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-desktop-message").expect("apply error"),
                    "name"
                ),
                "permission denied"
            );

            // Transient status error hides indicators and disables button, then clears on recovery.
            *mock.portal_status.lock().expect("status") = Err("xdg missing".to_owned());
            host.runtime().frame(2.1);
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.portal.known
            }));
            let tree = host.tree();
            assert!(find_by_key(&tree, "settings-desktop-indicator-dialogs").is_none());
            assert!(has_state(
                find_by_key(&tree, "settings-desktop-complete").expect("disabled btn"),
                "disabled"
            ));
            assert!(
                view::text(
                    find_by_key(&tree, "settings-desktop-message").expect("unavailable msg"),
                    "name"
                )
                .contains("xdg missing")
            );

            *mock.portal_status.lock().expect("status") = unconfigured_portal();
            host.runtime().frame(2.1);
            assert!(host.run_until(PATIENCE, |h| {
                let p = &h.app().settings_dialog.desktop_integration.portal;
                p.known && p.message.is_none()
            }));
            assert!(find_by_key(&host.tree(), "settings-desktop-message").is_none());
        },
    );
}

#[test]
fn udiskie_availability_restart_notice_and_search_exclusion() {
    hosted(
        MODULE,
        "udiskie_availability_restart_notice_and_search_exclusion",
        |mut host| {
            let mock = install_mock_backend(&mut host, true);
            open_settings_ready(&mut host);

            // Unavailable: hidden, excluded from search, and "udiskie" does not match "desktop".
            assert!(find_by_key(&host.tree(), "settings-udiskie-use").is_none());
            assert!(
                !host
                    .app()
                    .settings_dialog
                    .index
                    .rows
                    .iter()
                    .any(|row| row.key == "udiskie-unlock")
            );
            for query in ["udiskie", "encrypted"] {
                click(&mut host, "settings-search-field");
                type_text(&mut host, query);
                host.runtime().frame(0.25);
                let tree = host.tree();
                assert!(
                    find_by_key(&tree, "settings-nav-general").is_none(),
                    "{query}"
                );
                assert!(
                    find_by_key(&tree, "settings-desktop-complete").is_none(),
                    "{query}"
                );
                click(&mut host, "settings-search-clear");
                host.runtime().frame(0.25);
            }
            click(&mut host, "settings-nav-general");

            // Become available on poll, apply, and verify restart notice persists.
            *mock.udiskie_status.lock().expect("udiskie") = Ok(udiskie_status(true, false, false));
            host.runtime().frame(2.1);
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .settings_dialog
                    .desktop_integration
                    .udiskie_available()
            }));
            host.runtime().frame(0.05);
            assert!(find_by_key(&host.tree(), "settings-udiskie-use").is_some());

            *mock.udiskie_status.lock().expect("udiskie") = Ok(udiskie_status(true, true, true));
            click(&mut host, "settings-udiskie-use");
            assert!(host.run_until(PATIENCE, |h| {
                let u = &h.app().settings_dialog.desktop_integration.udiskie;
                !u.busy() && u.status.is_some_and(|s| s.configured)
            }));
            assert_eq!(*mock.udiskie_calls.lock().expect("calls"), vec![true]);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-udiskie-message").expect("restart notice"),
                    "name"
                ),
                tr(
                    "Saved the udiskie configuration. Restart udiskie or log out for it to take effect."
                )
            );
        },
    );
}

#[test]
fn shared_setup_lock_disables_controls_and_survives_window_drop() {
    hosted(
        MODULE,
        "shared_setup_lock_disables_controls_and_survives_window_drop",
        |mut host| {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let release_rx = Arc::new(Mutex::new(release_rx));
            host.app_mut().settings_dialog.desktop_integration.backend = Some(TestBackend {
                portal_status: Arc::new(unconfigured_portal),
                portal_apply: Arc::new(move |_| {
                    let _ = entered_tx.send(());
                    let _ = release_rx.lock().expect("rx").recv();
                    Ok(false)
                }),
                udiskie_status: Arc::new(|| {
                    Ok(UdiskieStatus {
                        available: true,
                        configured: false,
                        has_installation: false,
                    })
                }),
                udiskie_apply: Arc::new(|_| Ok(UdiskieChange::for_test(false))),
            });
            open_settings_ready(&mut host);

            {
                let _lock = super::try_acquire_setup_lock().expect("hold lock");
                host.runtime().frame(0.05);
                assert!(has_state(
                    find_by_key(&host.tree(), "settings-desktop-complete").expect("complete"),
                    "disabled"
                ));
                assert!(has_state(
                    find_by_key(&host.tree(), "settings-udiskie-use").expect("use"),
                    "disabled"
                ));
                super::apply_portal(host.app_mut(), true);
                assert_eq!(
                    host.app()
                        .settings_dialog
                        .desktop_integration
                        .portal
                        .message
                        .as_ref()
                        .map(|m| m.text.as_str()),
                    Some(
                        tr("Another integration change is running. Try again when it finishes.")
                            .as_str()
                    )
                );
            }

            host.runtime().frame(0.05);
            click(&mut host, "settings-desktop-complete");
            assert!(
                host.run_until(PATIENCE, |_| entered_rx.try_recv().is_ok()),
                "portal apply entered worker"
            );
            assert!(super::setup_running());

            drop(host);
            assert!(super::setup_running());
            assert!(super::try_acquire_setup_lock().is_none());

            let _ = release_tx.send(());
            assert!(wait_until(PATIENCE, || !super::setup_running()));
            assert!(super::try_acquire_setup_lock().is_some());
        },
    );
}

#[test]
fn udiskie_periodic_poll_only_runs_on_general_page() {
    hosted(
        MODULE,
        "udiskie_periodic_poll_only_runs_on_general_page",
        |mut host| {
            let mock = install_mock_backend(&mut host, false);
            open_settings_ready(&mut host);
            let after_open = mock.udiskie_checks.load(Ordering::Acquire);
            assert!(after_open >= 1);

            // Switching away from General stops periodic udiskie polling and clears its timer.
            click(&mut host, "settings-nav-theme");
            host.runtime().frame(2.5);
            host.runtime().frame(2.5);
            assert_eq!(mock.udiskie_checks.load(Ordering::Acquire), after_open);
            assert!(
                host.app()
                    .settings_dialog
                    .desktop_integration
                    .next_poll_at
                    .is_none()
            );

            // Returning to General resumes polling.
            click(&mut host, "settings-nav-general");
            assert!(host.run_until(PATIENCE, |_| {
                mock.udiskie_checks.load(Ordering::Acquire) > after_open
            }));
        },
    );
}

#[test]
fn package_builds_show_package_notes_and_keep_both_rows_searchable() {
    hosted(
        MODULE,
        "package_builds_show_package_notes_and_keep_both_rows_searchable",
        |mut host| {
            host.app_mut()
                .settings_dialog
                .desktop_integration
                .runtime_override = Some(false);
            click(&mut host, "header-settings");
            host.runtime().frame(0.05);

            let tree = host.tree();
            assert!(find_by_key(&tree, "settings-desktop-complete").is_none());
            assert!(find_by_key(&tree, "settings-udiskie-use").is_none());
            assert!(find_by_key(&tree, "settings-desktop-indicator-dialogs").is_none());
            assert!(find_by_key(&tree, "settings-udiskie-indicator").is_none());

            let portal_note = tr(PORTAL_PACKAGE_NOTE);
            let udiskie_note = tr(UDISKIE_PACKAGE_NOTE);
            assert!(
                !view::all(&tree, &|node| view::text(node, "name") == portal_note).is_empty(),
                "System file manager package note shown"
            );
            assert!(
                !view::all(&tree, &|node| view::text(node, "name") == udiskie_note).is_empty(),
                "Unlock encrypted volumes package note shown"
            );

            click(&mut host, "settings-search-field");
            type_text(&mut host, "udiskie");
            assert!(
                !view::all(&host.tree(), &|node| {
                    view::text(node, "name") == udiskie_note
                })
                .is_empty(),
                "search matches Unlock encrypted volumes in package builds"
            );
        },
    );
}

#[test]
fn opening_settings_in_isolated_xdg_dir_reads_status_without_writing_config() {
    hosted(
        MODULE,
        "opening_settings_in_isolated_xdg_dir_reads_status_without_writing_config",
        |mut host| {
            let config_home = std::path::PathBuf::from(
                std::env::var_os("XDG_CONFIG_HOME").expect("isolated XDG_CONFIG_HOME"),
            );
            let data_home = std::path::PathBuf::from(
                std::env::var_os("XDG_DATA_HOME").expect("isolated XDG_DATA_HOME"),
            );

            click(&mut host, "header-settings");
            assert!(host.run_until(PATIENCE, |h| {
                let d = &h.app().settings_dialog.desktop_integration;
                !d.portal.checking && !d.udiskie.checking
            }));

            assert!(!config_home.join("xdg-desktop-portal/portals.conf").exists());
            assert!(!config_home.join("udiskie/config.yml").exists());
            assert!(!data_home.join("strata/portal-install/state.toml").exists());
            assert!(!data_home.join("strata/udiskie-install/state.toml").exists());
        },
    );
}

#[test]
fn portal_apply_notice_maps_reload_warning_clean_apply_and_error() {
    assert_eq!(
        PortalPair::apply_notice(Ok(true)),
        Some(InlineMessage::new(
            tr(PORTAL_RESTART_WARNING),
            MessageKind::RestartNotice,
        ))
    );
    assert_eq!(PortalPair::apply_notice(Ok(false)), None);
    assert_eq!(
        PortalPair::apply_notice(Err("permission denied".to_owned())),
        Some(InlineMessage::new(
            "permission denied".to_owned(),
            MessageKind::ApplyError,
        ))
    );
}

impl MockControl {
    fn queue_portal(&self, status: PortalCheckResult, restart_needed: bool) {
        *self.portal_apply.lock().expect("apply") = Ok(restart_needed);
        *self.portal_status.lock().expect("status") = status;
    }
}

fn click_and_wait_portal(host: &mut Offscreen, button: &str, configured: bool) {
    click(host, button);
    assert!(host.run_until(PATIENCE, |h| {
        let p = &h.app().settings_dialog.desktop_integration.portal;
        !p.busy()
            && p.status
                .is_some_and(|(chooser, _)| chooser.configured == configured)
    }));
}

#[test]
fn portal_restart_notice_shown_on_reload_warning_and_cleared_on_clean_apply() {
    hosted(
        MODULE,
        "portal_restart_notice_shown_on_reload_warning_and_cleared_on_clean_apply",
        |mut host| {
            let mock = install_mock_backend(&mut host, false);
            open_settings_ready(&mut host);
            let configured = Ok((
                portal_status(true, true),
                file_manager_status(true, true, true, Some(true)),
            ));
            let expected_warning = tr(PORTAL_RESTART_WARNING);

            // Complete setup with a portal reload warning surfaces RestartNotice and persists across polls.
            mock.queue_portal(configured.clone(), true);
            click_and_wait_portal(&mut host, "settings-desktop-complete", true);
            let portal = &host.app().settings_dialog.desktop_integration.portal;
            assert_eq!(
                portal.message,
                Some(InlineMessage::new(
                    expected_warning.clone(),
                    MessageKind::RestartNotice,
                ))
            );
            assert!(!portal.has_error());
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-desktop-message").expect("restart notice"),
                    "name"
                ),
                expected_warning
            );

            host.runtime().frame(2.1);
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.portal.busy()
            }));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-desktop-message")
                        .expect("persisted restart notice"),
                    "name"
                ),
                expected_warning
            );

            // Clean restore clears the notice; clean Complete setup leaves no message.
            mock.queue_portal(unconfigured_portal(), false);
            click_and_wait_portal(&mut host, "settings-desktop-restore", false);
            assert!(
                host.app()
                    .settings_dialog
                    .desktop_integration
                    .portal
                    .message
                    .is_none()
            );
            assert!(find_by_key(&host.tree(), "settings-desktop-message").is_none());

            mock.queue_portal(configured, false);
            click_and_wait_portal(&mut host, "settings-desktop-complete", true);
            assert!(find_by_key(&host.tree(), "settings-desktop-message").is_none());

            // Restore with a portal reload warning also surfaces RestartNotice.
            mock.queue_portal(unconfigured_portal(), true);
            click_and_wait_portal(&mut host, "settings-desktop-restore", false);
            assert_eq!(
                host.app()
                    .settings_dialog
                    .desktop_integration
                    .portal
                    .message,
                Some(InlineMessage::new(
                    expected_warning.clone(),
                    MessageKind::RestartNotice,
                ))
            );
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-desktop-message")
                        .expect("restore restart notice"),
                    "name"
                ),
                expected_warning
            );
        },
    );
}
