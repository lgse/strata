// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::portal_setup::{
    FileManagerStatus, PortalStatus,
    udiskie::{UdiskieChange, UdiskieStatus},
};

use super::{PORTAL_PACKAGE_NOTE, TestBackend, UDISKIE_PACKAGE_NOTE, view::indicator_description};
use crate::{
    portal_offer,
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

#[test]
fn system_file_manager_indicators_actions_and_errors_follow_status() {
    hosted(
        MODULE,
        "system_file_manager_indicators_actions_and_errors_follow_status",
        |mut host| {
            let current = Rc::new(RefCell::new(Ok((
                portal_status(false, false),
                file_manager_status(false, false, false, None),
            ))));
            let apply_calls = Rc::new(RefCell::new(Vec::<bool>::new()));
            let apply_result = Rc::new(RefCell::new(Ok(())));
            {
                let current = Rc::clone(&current);
                let apply_calls = Rc::clone(&apply_calls);
                let apply_result = Rc::clone(&apply_result);
                host.app_mut().settings_dialog.desktop_integration.backend = Some(TestBackend {
                    portal_status: Rc::new(move || current.borrow().clone()),
                    portal_apply: Rc::new(move |enable| {
                        apply_calls.borrow_mut().push(enable);
                        apply_result.borrow().clone()
                    }),
                    udiskie_status: Rc::new(|| {
                        Ok(UdiskieStatus {
                            available: false,
                            configured: false,
                            has_installation: false,
                        })
                    }),
                    udiskie_apply: Rc::new(|_| Ok(UdiskieChange::for_test(false))),
                });
            }

            click(&mut host, "header-settings");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().settings_dialog.desktop_integration.portal.known
            }));

            // Unconfigured non-Omarchy: 3 indicators, Complete setup shown, Restore hidden.
            let tree = host.tree();
            assert_eq!(
                view::text(
                    find_by_key(&tree, "settings-desktop-indicator-dialogs").expect("dialogs"),
                    "name"
                ),
                indicator_description("Open and Save dialogs", false)
            );
            assert_eq!(
                view::text(
                    find_by_key(&tree, "settings-desktop-indicator-folders").expect("folders"),
                    "name"
                ),
                indicator_description("Opening folders", false)
            );
            assert_eq!(
                view::text(
                    find_by_key(&tree, "settings-desktop-indicator-reveal").expect("reveal"),
                    "name"
                ),
                indicator_description("Reveal in File Manager", false)
            );
            assert!(find_by_key(&tree, "settings-desktop-indicator-shortcuts").is_none());
            let complete = find_by_key(&tree, "settings-desktop-complete").expect("complete");
            assert_eq!(view::text(complete, "name"), tr("Complete setup"));
            assert!(!has_state(complete, "disabled"));
            assert!(find_by_key(&tree, "settings-desktop-restore").is_none());

            // Clicking Complete setup runs install, reloads status, and reflects Omarchy drift.
            *current.borrow_mut() = Ok((
                portal_status(true, true),
                file_manager_status(true, true, true, Some(false)),
            ));
            click(&mut host, "settings-desktop-complete");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.portal.busy()
                    && h.app()
                        .settings_dialog
                        .desktop_integration
                        .portal
                        .status
                        .is_some_and(|(_, fm)| fm.shortcuts == Some(false))
            }));
            assert_eq!(*apply_calls.borrow(), vec![true]);

            let tree = host.tree();
            assert_eq!(
                view::text(
                    find_by_key(&tree, "settings-desktop-indicator-shortcuts").expect("shortcuts"),
                    "name"
                ),
                indicator_description("Keyboard shortcuts", false)
            );
            assert!(find_by_key(&tree, "settings-desktop-complete").is_some());
            assert!(find_by_key(&tree, "settings-desktop-restore").is_some());

            // Fully configured: hides Complete setup, keeps Restore default.
            *current.borrow_mut() = Ok((
                portal_status(true, true),
                file_manager_status(true, true, true, Some(true)),
            ));
            click(&mut host, "settings-desktop-complete");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.portal.busy()
                    && h.app()
                        .settings_dialog
                        .desktop_integration
                        .portal
                        .status
                        .is_some_and(|(_, fm)| fm.shortcuts == Some(true))
            }));
            let tree = host.tree();
            assert!(find_by_key(&tree, "settings-desktop-complete").is_none());
            assert!(find_by_key(&tree, "settings-desktop-restore").is_some());

            // Apply failure surfaces the error message after post-apply reload.
            *apply_result.borrow_mut() = Err("permission denied".to_owned());
            click(&mut host, "settings-desktop-restore");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.portal.busy()
                    && h.app()
                        .settings_dialog
                        .desktop_integration
                        .portal
                        .message
                        .as_ref()
                        .is_some_and(|m| m.is_error && m.text == "permission denied")
            }));
            assert_eq!(*apply_calls.borrow(), vec![true, true, false]);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-desktop-message").expect("error message"),
                    "name"
                ),
                "permission denied"
            );

            // Status error hides indicators, disables button, and shows status-unavailable error.
            *current.borrow_mut() = Err("xdg missing".to_owned());
            host.runtime().frame(2.1);
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.portal.known
            }));
            let tree = host.tree();
            assert!(find_by_key(&tree, "settings-desktop-indicator-dialogs").is_none());
            let complete = find_by_key(&tree, "settings-desktop-complete").expect("disabled btn");
            assert!(has_state(complete, "disabled"));
            assert!(
                view::text(
                    find_by_key(&tree, "settings-desktop-message").expect("unavailable msg"),
                    "name"
                )
                .contains("xdg missing")
            );
        },
    );
}

#[test]
fn udiskie_availability_search_restart_notice_and_shared_lock() {
    hosted(
        MODULE,
        "udiskie_availability_search_restart_notice_and_shared_lock",
        |mut host| {
            let udiskie = Rc::new(RefCell::new(Ok(UdiskieStatus {
                available: false,
                configured: false,
                has_installation: false,
            })));
            let udiskie_calls = Rc::new(RefCell::new(Vec::<bool>::new()));
            let portal_calls = Rc::new(RefCell::new(Vec::<bool>::new()));
            {
                let udiskie = Rc::clone(&udiskie);
                let udiskie_calls = Rc::clone(&udiskie_calls);
                let portal_calls = Rc::clone(&portal_calls);
                host.app_mut().settings_dialog.desktop_integration.backend = Some(TestBackend {
                    portal_status: Rc::new(|| {
                        Ok((
                            portal_status(false, false),
                            file_manager_status(false, false, false, None),
                        ))
                    }),
                    portal_apply: Rc::new(move |enable| {
                        portal_calls.borrow_mut().push(enable);
                        Ok(())
                    }),
                    udiskie_status: Rc::new(move || udiskie.borrow().clone()),
                    udiskie_apply: Rc::new(move |enable| {
                        udiskie_calls.borrow_mut().push(enable);
                        Ok(UdiskieChange::for_test(true))
                    }),
                });
            }

            click(&mut host, "header-settings");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().settings_dialog.desktop_integration.udiskie.known
                    && h.app().settings_dialog.desktop_integration.portal.known
            }));

            // Unavailable: row hidden and excluded from Settings search.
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

            // Becomes available on poll: row appears and Settings search indexes it.
            *udiskie.borrow_mut() = Ok(UdiskieStatus {
                available: true,
                configured: false,
                has_installation: false,
            });
            host.runtime().frame(2.1);
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .settings_dialog
                    .desktop_integration
                    .udiskie_available()
            }));
            host.runtime().frame(0.05);
            assert!(
                host.app()
                    .settings_dialog
                    .index
                    .rows
                    .iter()
                    .any(|row| row.key == "udiskie-unlock")
            );
            let tree = host.tree();
            let use_btn = find_by_key(&tree, "settings-udiskie-use").expect("Use Strata");
            assert_eq!(view::text(use_btn, "name"), tr("Use Strata"));
            assert!(find_by_key(&tree, "settings-udiskie-restore").is_none());

            // Shared setup lock refuses both portal and udiskie actions without invoking apply.
            {
                let _lock = portal_offer::try_acquire_setup_lock().expect("hold lock");
                host.runtime().frame(0.05);
                assert!(has_state(
                    find_by_key(&host.tree(), "settings-udiskie-use").expect("use btn"),
                    "disabled"
                ));
                assert!(has_state(
                    find_by_key(&host.tree(), "settings-desktop-complete").expect("complete btn"),
                    "disabled"
                ));
                super::apply_portal(host.app_mut(), true);
                super::apply_udiskie(host.app_mut(), true);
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
                assert_eq!(
                    host.app()
                        .settings_dialog
                        .desktop_integration
                        .udiskie
                        .message
                        .as_ref()
                        .map(|m| m.text.as_str()),
                    Some(
                        tr("Another integration change is running. Try again when it finishes.")
                            .as_str()
                    )
                );
            }
            assert!(portal_calls.borrow().is_empty());
            assert!(udiskie_calls.borrow().is_empty());

            // Releasing the lock allows Use Strata, and restart warning survives post-apply reload.
            *udiskie.borrow_mut() = Ok(UdiskieStatus {
                available: true,
                configured: true,
                has_installation: true,
            });
            host.runtime().frame(0.05);
            click(&mut host, "settings-udiskie-use");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app().settings_dialog.desktop_integration.udiskie.busy()
                    && h.app()
                        .settings_dialog
                        .desktop_integration
                        .udiskie
                        .status
                        .is_some_and(|s| s.configured)
            }));
            assert_eq!(*udiskie_calls.borrow(), vec![true]);
            let tree = host.tree();
            assert!(find_by_key(&tree, "settings-udiskie-use").is_none());
            assert!(find_by_key(&tree, "settings-udiskie-restore").is_some());
            assert_eq!(
                view::text(
                    find_by_key(&tree, "settings-udiskie-message").expect("restart notice"),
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

            // Search finds the udiskie row even without runtime integration polling.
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

            assert!(
                !config_home.join("xdg-desktop-portal/portals.conf").exists(),
                "status check must not write portals.conf"
            );
            assert!(
                !config_home.join("udiskie/config.yml").exists(),
                "status check must not write udiskie config.yml"
            );
            assert!(
                !data_home.join("strata/portal-install/state.toml").exists(),
                "status check must not write portal state"
            );
            assert!(
                !data_home.join("strata/udiskie-install/state.toml").exists(),
                "status check must not write udiskie state"
            );
        },
    );
}
