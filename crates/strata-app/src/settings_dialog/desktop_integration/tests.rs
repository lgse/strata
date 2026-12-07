// SPDX-License-Identifier: MIT

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use rune::{Key, Mods};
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
    settings_dialog::tests::{click, has_state, press, type_text},
    test_support::{PATIENCE, hosted, view},
};

const MODULE: &str = "settings_dialog::desktop_integration::tests";

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn find<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

fn has(h: &Offscreen, key: &str) -> bool {
    find(&h.tree(), key).is_some()
}

fn label(h: &Offscreen, key: &str) -> String {
    view::text(find(&h.tree(), key).unwrap(), "name").to_owned()
}

fn disabled(h: &Offscreen, key: &str) -> bool {
    has_state(find(&h.tree(), key).unwrap(), "disabled")
}

fn portal_pair(configured: bool, shortcuts: Option<bool>) -> PortalCheckResult {
    Ok((
        PortalStatus {
            configured,
            has_installation: configured,
        },
        FileManagerStatus {
            default: configured,
            has_service: configured,
            has_installation: configured,
            shortcuts,
        },
    ))
}

fn udiskie_st(available: bool, configured: bool) -> Result<UdiskieStatus, String> {
    Ok(UdiskieStatus {
        available,
        configured,
        has_installation: configured,
    })
}

struct Mock {
    portal_status: Arc<Mutex<PortalCheckResult>>,
    portal_next: Arc<Mutex<Option<PortalCheckResult>>>,
    portal_apply: Arc<Mutex<Result<bool, String>>>,
    portal_calls: Arc<Mutex<Vec<bool>>>,
    udiskie_status: Arc<Mutex<Result<UdiskieStatus, String>>>,
    udiskie_calls: Arc<Mutex<Vec<bool>>>,
    udiskie_checks: Arc<AtomicUsize>,
}

impl Mock {
    fn queue_portal(&self, status: PortalCheckResult, restart: bool) {
        *self.portal_apply.lock().unwrap() = Ok(restart);
        *self.portal_next.lock().unwrap() = Some(status);
    }
}

fn install_mock(h: &mut Offscreen, udiskie_restart: bool) -> Mock {
    let m = Mock {
        portal_status: Arc::new(Mutex::new(portal_pair(false, None))),
        portal_next: Arc::new(Mutex::new(None)),
        portal_apply: Arc::new(Mutex::new(Ok(false))),
        portal_calls: Arc::new(Mutex::new(Vec::new())),
        udiskie_status: Arc::new(Mutex::new(udiskie_st(false, false))),
        udiskie_calls: Arc::new(Mutex::new(Vec::new())),
        udiskie_checks: Arc::new(AtomicUsize::new(0)),
    };
    let (ps, ps_apply, p_next, pa, pc, us, us_apply, uc, uch) = (
        Arc::clone(&m.portal_status),
        Arc::clone(&m.portal_status),
        Arc::clone(&m.portal_next),
        Arc::clone(&m.portal_apply),
        Arc::clone(&m.portal_calls),
        Arc::clone(&m.udiskie_status),
        Arc::clone(&m.udiskie_status),
        Arc::clone(&m.udiskie_calls),
        Arc::clone(&m.udiskie_checks),
    );
    h.app_mut().settings_dialog.desktop_integration.backend = Some(TestBackend {
        portal_status: Arc::new(move || ps.lock().unwrap().clone()),
        portal_apply: Arc::new(move |enable| {
            pc.lock().unwrap().push(enable);
            let res = pa.lock().unwrap().clone();
            if res.is_ok()
                && let Some(next) = p_next.lock().unwrap().take()
            {
                *ps_apply.lock().unwrap() = next;
            }
            res
        }),
        udiskie_status: Arc::new(move || {
            uch.fetch_add(1, Ordering::AcqRel);
            us.lock().unwrap().clone()
        }),
        udiskie_apply: Arc::new(move |enable| {
            uc.lock().unwrap().push(enable);
            if let Ok(status) = us_apply.lock().unwrap().as_mut() {
                status.configured = enable;
                status.has_installation = enable;
            }
            Ok(UdiskieChange::for_test(udiskie_restart))
        }),
    });
    m
}

fn open_ready(h: &mut Offscreen) {
    click(h, "header-settings");
    pause_polling(h);
    wait(h, |h| {
        let d = &h.app().settings_dialog.desktop_integration;
        d.portal.known && d.udiskie.known
    });
}

fn pause_polling(h: &mut Offscreen) {
    let paused_until = h.runtime().clock + 3600.0;
    h.app_mut().settings_dialog.desktop_integration.next_poll_at = Some(paused_until);
}

fn poll_once(h: &mut Offscreen) {
    h.app_mut().settings_dialog.desktop_integration.next_poll_at = Some(0.0);
    h.runtime().frame(2.1);
    pause_polling(h);
}

fn apply_portal_btn(h: &mut Offscreen, btn: &str, configured: bool) {
    click(h, btn);
    wait(h, |h| {
        let p = &h.app().settings_dialog.desktop_integration.portal;
        !p.busy() && p.status.is_some_and(|(ch, _)| ch.configured == configured)
    });
}

#[test]
fn portal_indicators_actions_errors_and_restart_notices() {
    assert_eq!(
        PortalPair::apply_notice(Ok(true)),
        Some(InlineMessage::new(
            tr(PORTAL_RESTART_WARNING),
            MessageKind::RestartNotice
        ))
    );
    assert_eq!(PortalPair::apply_notice(Ok(false)), None);
    assert_eq!(
        PortalPair::apply_notice(Err("denied".into())),
        Some(InlineMessage::new("denied".into(), MessageKind::ApplyError))
    );

    run(
        "portal_indicators_actions_errors_and_restart_notices",
        |mut host| {
            let mock = install_mock(&mut host, false);
            open_ready(&mut host);
            pause_polling(&mut host);

            for (key, name) in [
                (
                    "settings-desktop-indicator-dialogs",
                    "Open and Save dialogs",
                ),
                ("settings-desktop-indicator-folders", "Opening folders"),
                (
                    "settings-desktop-indicator-reveal",
                    "Reveal in File Manager",
                ),
            ] {
                assert_eq!(label(&host, key), indicator_description(name, false));
            }
            assert!(
                !has(&host, "settings-desktop-indicator-shortcuts")
                    && !has(&host, "settings-desktop-restore")
            );

            // Partial setup shows both Complete and Restore; full setup with reload warning shows RestartNotice.
            mock.queue_portal(portal_pair(true, Some(false)), false);
            apply_portal_btn(&mut host, "settings-desktop-complete", true);
            assert_eq!(*mock.portal_calls.lock().unwrap(), vec![true]);
            assert_eq!(
                label(&host, "settings-desktop-indicator-shortcuts"),
                indicator_description("Keyboard shortcuts", false)
            );
            assert!(
                has(&host, "settings-desktop-complete") && has(&host, "settings-desktop-restore")
            );

            mock.queue_portal(portal_pair(true, Some(true)), true);
            apply_portal_btn(&mut host, "settings-desktop-complete", true);
            let warning = tr(PORTAL_RESTART_WARNING);
            assert!(!has(&host, "settings-desktop-complete"));
            let p = &host.app().settings_dialog.desktop_integration.portal;
            assert_eq!(
                p.message,
                Some(InlineMessage::new(
                    warning.clone(),
                    MessageKind::RestartNotice
                ))
            );
            assert!(!p.has_error());

            // RestartNotice persists across status polls; clean restore clears it.
            poll_once(&mut host);
            wait(&mut host, |h| {
                !h.app().settings_dialog.desktop_integration.portal.busy()
            });
            assert_eq!(label(&host, "settings-desktop-message"), warning);
            mock.queue_portal(portal_pair(false, None), false);
            apply_portal_btn(&mut host, "settings-desktop-restore", false);
            assert!(!has(&host, "settings-desktop-message"));

            // Apply error persists across polls; transient status error disables button and recovers.
            mock.queue_portal(portal_pair(true, Some(true)), false);
            apply_portal_btn(&mut host, "settings-desktop-complete", true);
            *mock.portal_apply.lock().unwrap() = Err("permission denied".into());
            click(&mut host, "settings-desktop-restore");
            wait(&mut host, |h| {
                let p = &h.app().settings_dialog.desktop_integration.portal;
                !p.busy()
                    && p.message.as_ref().is_some_and(|m| {
                        m.kind == MessageKind::ApplyError && m.text == "permission denied"
                    })
            });
            poll_once(&mut host);
            wait(&mut host, |h| {
                !h.app().settings_dialog.desktop_integration.portal.busy()
            });
            assert_eq!(
                label(&host, "settings-desktop-message"),
                "permission denied"
            );

            *mock.portal_status.lock().unwrap() = Err("xdg missing".into());
            poll_once(&mut host);
            wait(&mut host, |h| {
                !h.app().settings_dialog.desktop_integration.portal.known
            });
            assert!(
                !has(&host, "settings-desktop-indicator-dialogs")
                    && disabled(&host, "settings-desktop-complete")
            );

            *mock.portal_status.lock().unwrap() = portal_pair(false, None);
            poll_once(&mut host);
            wait(&mut host, |h| {
                h.app().settings_dialog.desktop_integration.portal.known
            });
            assert!(
                has(&host, "settings-desktop-indicator-dialogs")
                    && !has(&host, "settings-desktop-message")
            );
        },
    );
}

#[test]
fn udiskie_row_visibility_actions_polling_and_restart_notice() {
    run(
        "udiskie_row_visibility_actions_polling_and_restart_notice",
        |mut host| {
            let mock = install_mock(&mut host, true);
            open_ready(&mut host);
            assert!(!has(&host, "settings-udiskie-use"));

            *mock.udiskie_status.lock().unwrap() = udiskie_st(true, false);
            poll_once(&mut host);
            wait(&mut host, |h| has(h, "settings-udiskie-use"));
            assert_eq!(
                label(&host, "settings-udiskie-indicator"),
                indicator_description("Unlock encrypted volumes", false)
            );

            click(&mut host, "settings-udiskie-use");
            wait(&mut host, |h| {
                has(h, "settings-udiskie-restore")
                    && !h.app().settings_dialog.desktop_integration.udiskie.busy()
            });
            assert_eq!(*mock.udiskie_calls.lock().unwrap(), vec![true]);
            assert!(label(&host, "settings-udiskie-message").contains("Restart udiskie"));

            click(&mut host, "settings-udiskie-restore");
            wait(&mut host, |h| {
                has(h, "settings-udiskie-use")
                    && !h.app().settings_dialog.desktop_integration.udiskie.busy()
            });
            assert_eq!(*mock.udiskie_calls.lock().unwrap(), vec![true, false]);

            let checks = mock.udiskie_checks.load(Ordering::Acquire);
            poll_once(&mut host);
            wait(&mut host, |_| {
                mock.udiskie_checks.load(Ordering::Acquire) > checks
            });
        },
    );
}

#[test]
fn shared_setup_lock_disables_controls_and_survives_window_drop() {
    run(
        "shared_setup_lock_disables_controls_and_survives_window_drop",
        |mut host| {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let entered = Arc::new(Mutex::new(Some(entered_tx)));
            let release = Arc::new(Mutex::new(Some(release_rx)));
            host.app_mut().settings_dialog.desktop_integration.backend = Some(TestBackend {
                portal_status: Arc::new(|| portal_pair(false, None)),
                portal_apply: Arc::new(move |_| {
                    if let Some(tx) = entered.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    if let Some(rx) = release.lock().unwrap().take() {
                        let _ = rx.recv();
                    }
                    Ok(false)
                }),
                udiskie_status: Arc::new(|| udiskie_st(true, false)),
                udiskie_apply: Arc::new(|_| Ok(UdiskieChange::for_test(false))),
            });
            open_ready(&mut host);

            {
                let _lock = super::try_acquire_setup_lock().unwrap();
                host.runtime().frame(0.05);
                assert!(
                    disabled(&host, "settings-desktop-complete")
                        && disabled(&host, "settings-udiskie-use")
                );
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
            wait(&mut host, |_| entered_rx.try_recv().is_ok());
            assert!(super::setup_running());

            drop(host);
            assert!(super::setup_running() && super::try_acquire_setup_lock().is_none());
            let _ = release_tx.send(());
            let deadline = Instant::now() + PATIENCE;
            while Instant::now() < deadline && super::setup_running() {
                while glib::MainContext::default().iteration(false) {}
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!super::setup_running() && super::try_acquire_setup_lock().is_some());
        },
    );
}

#[test]
fn package_builds_show_package_notes_and_isolated_xdg_reads_without_writing() {
    run(
        "package_builds_show_package_notes_and_isolated_xdg_reads_without_writing",
        |mut host| {
            let cfg = std::path::PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap());
            let data = std::path::PathBuf::from(std::env::var_os("XDG_DATA_HOME").unwrap());

            click(&mut host, "header-settings");
            wait(&mut host, |h| {
                let d = &h.app().settings_dialog.desktop_integration;
                !d.portal.checking && !d.udiskie.checking
            });
            for p in [
                cfg.join("xdg-desktop-portal/portals.conf"),
                cfg.join("udiskie/config.yml"),
                data.join("strata/portal-install/state.toml"),
                data.join("strata/udiskie-install/state.toml"),
            ] {
                assert!(!p.exists(), "must not create {}", p.display());
            }

            press(&mut host, Key::Escape, Mods::default());
            host.app_mut()
                .settings_dialog
                .desktop_integration
                .runtime_override = Some(false);
            click(&mut host, "header-settings");
            host.runtime().frame(0.05);
            assert!(
                !has(&host, "settings-desktop-complete") && !has(&host, "settings-udiskie-use")
            );
            let tree = host.tree();
            for note in [tr(PORTAL_PACKAGE_NOTE), tr(UDISKIE_PACKAGE_NOTE)] {
                assert!(!view::all(&tree, &|n| view::text(n, "name") == note).is_empty());
            }

            click(&mut host, "settings-search-field");
            type_text(&mut host, "udiskie");
            let udiskie_note = tr(UDISKIE_PACKAGE_NOTE);
            assert!(
                !view::all(&host.tree(), &|n| view::text(n, "name") == udiskie_note).is_empty()
            );
        },
    );
}
