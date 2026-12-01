// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::{RELEASE_TAG, build_kind, installed_version},
    services::{
        BuildKind, Channel, InstallCancel, InstallRequest, ManagedInstall, ReleaseMetadata,
        ReleaseNotes, UpdateCheck, UpdateInstall, UpdateMethod, Version,
    },
};

use super::{
    CurrentNotesState, UpdatePhase, coordinator, dialog, install,
    messages::{
        effective_update_channel, installed_version_status, offer_still_eligible,
        show_release_channel, split_anchor,
    },
    on_action_press,
    release_notes::release_date,
    view::{
        ACTION_BUTTON_KEY, AVAILABLE_NOTES_GITHUB_KEY, CURRENT_NOTES_BODY_KEY,
        CURRENT_NOTES_EXPANDER_KEY, CURRENT_NOTES_GITHUB_KEY, CURRENT_NOTES_TOGGLE_KEY,
        MANAGED_BANNER_KEY, NOTES_CARD_KEY, PROGRESS_BAR_KEY, STATUS_LINK_KEY, STATUS_TEXT_KEY,
        STATUS_TITLE_KEY,
    },
};
use crate::{
    host::offscreen::Offscreen,
    settings_dialog::{
        PageId,
        tests::{click, has_state, press},
    },
    shell,
    terminal::OMARCHY_PRESENTATION_LAUNCHER,
    test_support::{
        PATIENCE, hosted, send_key,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::updates::tests";
type CheckCalls = Rc<RefCell<Vec<(Channel, bool, mpsc::Sender<UpdateCheck>)>>>;
type InstallSessions = Rc<RefCell<Vec<(InstallCancel, mpsc::Sender<UpdateInstall>)>>>;
type ReleaseNotesCalls = Rc<RefCell<Vec<(&'static str, mpsc::Sender<ReleaseNotes>)>>>;

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn open_updates(host: &mut Offscreen) {
    host.app_mut().settings_dialog.updates.method = Some(UpdateMethod::InPlace);
    click(host, "header-settings");
    click(host, "settings-nav-updates");
}

fn sample_release(
    version: &str,
    kind: BuildKind,
    notes: &str,
) -> (ReleaseMetadata, InstallRequest) {
    let tag = format!("v{version}");
    let release = ReleaseMetadata {
        version: version.to_owned(),
        url: format!("https://github.com/lgse/strata/releases/tag/{tag}"),
        notes: notes.to_owned(),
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

#[test]
fn channel_and_status_helpers_match_expected_rules() {
    assert_eq!(
        effective_update_channel(Channel::Nightly, UpdateMethod::InPlace),
        Channel::Nightly
    );
    assert_eq!(
        effective_update_channel(Channel::Preview, UpdateMethod::Aur),
        Channel::Preview
    );
    assert_eq!(
        effective_update_channel(Channel::Nightly, UpdateMethod::Omarchy),
        Channel::Stable
    );
    assert_eq!(
        effective_update_channel(Channel::Preview, UpdateMethod::Pacman),
        Channel::Stable
    );

    assert!(offer_still_eligible(Channel::Stable, BuildKind::Stable));
    assert!(!offer_still_eligible(Channel::Stable, BuildKind::Rc));
    assert!(!offer_still_eligible(Channel::Stable, BuildKind::Nightly));
    assert!(offer_still_eligible(Channel::Preview, BuildKind::Rc));
    assert!(!offer_still_eligible(Channel::Preview, BuildKind::Nightly));
    assert!(offer_still_eligible(Channel::Nightly, BuildKind::Nightly));

    let v = Version::parse("2.0.0").expect("version");
    assert_eq!(
        installed_version_status(&v, BuildKind::Stable, UpdateMethod::InPlace, None),
        "Version 2.0.0"
    );
    assert!(
        installed_version_status(&v, BuildKind::Rc, UpdateMethod::Pacman, None)
            .contains("Managed by pacman")
    );

    let split = split_anchor(
        "Update available: <a href=\"https://example.com\">v2.1.0</a> · tail",
        "https://example.com",
    );
    assert_eq!(split, Some(("Update available: ", "v2.1.0", " · tail")));

    let managed: ManagedInstall =
        toml::from_str("manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n")
            .expect("managed install");
    assert!(!show_release_channel(None, None));
    assert!(show_release_channel(None, Some(&managed)));
    assert!(show_release_channel(Some(UpdateMethod::InPlace), None));
    assert!(show_release_channel(
        Some(UpdateMethod::InPlace),
        Some(&managed)
    ));
    for method in [
        UpdateMethod::Omarchy,
        UpdateMethod::Pacman,
        UpdateMethod::Aur,
    ] {
        assert!(!show_release_channel(Some(method), None), "{method:?}");
        assert!(
            show_release_channel(Some(method), Some(&managed)),
            "{method:?}"
        );
    }
}

#[test]
fn check_now_transitions_through_checking_to_up_to_date_available_and_failed() {
    hosted(
        MODULE,
        "check_now_transitions_through_checking_to_up_to_date_available_and_failed",
        |mut host| {
            open_updates(&mut host);

            let tree = host.tree();
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_TITLE_KEY).expect("title"), "name"),
                tr("Check for updates")
            );
            assert_eq!(
                view::text(find_by_key(&tree, ACTION_BUTTON_KEY).expect("btn"), "name"),
                tr("Check now")
            );

            // Queue senders per check call so we control exact timing.
            let senders: Rc<RefCell<Vec<mpsc::Sender<UpdateCheck>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let senders_hook = Rc::clone(&senders);
            let opened_uris: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let uris_hook = Rc::clone(&opened_uris);
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(move |_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                senders_hook.borrow_mut().push(tx);
                rx
            }));
            host.app_mut().settings_dialog.updates.open_uri_hook = Some(Rc::new(move |uri| {
                uris_hook.borrow_mut().push(uri.to_owned());
            }));

            // 1. Checking -> UpToDate
            click(&mut host, ACTION_BUTTON_KEY);
            let tree = host.tree();
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_TITLE_KEY).expect("title"), "name"),
                tr("Checking for updates…")
            );
            assert!(has_state(
                find_by_key(&tree, ACTION_BUTTON_KEY).expect("btn"),
                "disabled"
            ));

            senders
                .borrow()
                .last()
                .expect("sender")
                .send(UpdateCheck::UpToDate)
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(h.app().settings_dialog.updates.phase, UpdatePhase::UpToDate)
            }));
            let tree = host.tree();
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_TITLE_KEY).expect("title"), "name"),
                tr("Strata is up to date")
            );
            assert!(!has_state(
                find_by_key(&tree, ACTION_BUTTON_KEY).expect("btn"),
                "disabled"
            ));

            // Closing and reopening preserves finished check result.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            click(&mut host, "header-settings");
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::UpToDate
            ));

            // 2. Checking -> Failed with clickable GitHub link
            click(&mut host, ACTION_BUTTON_KEY);
            senders
                .borrow()
                .last()
                .expect("sender")
                .send(UpdateCheck::Failed("offline".to_owned()))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::CheckFailed { .. }
                )
            }));
            let tree = host.tree();
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_TITLE_KEY).expect("title"), "name"),
                tr("Couldn't check for updates")
            );
            click(&mut host, STATUS_LINK_KEY);
            assert_eq!(
                opened_uris.borrow().last().map(String::as_str),
                Some("https://github.com/lgse/strata/releases/latest")
            );

            // 3. Checking -> Available with release notes preview and clickable release link
            click(&mut host, ACTION_BUTTON_KEY);
            let (release, install) =
                sample_release("9.9.9", BuildKind::Stable, "- Faster indexing\n- Bug fixes");
            let expected_url = release.url.clone();
            senders
                .borrow()
                .last()
                .expect("sender")
                .send(UpdateCheck::Available { release, install })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available { .. }
                )
            }));
            let tree = host.tree();
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_TITLE_KEY).expect("title"), "name"),
                tr("An update is available")
            );
            assert_eq!(
                view::text(find_by_key(&tree, ACTION_BUTTON_KEY).expect("btn"), "name"),
                tr("Install update")
            );
            assert!(find_by_key(&tree, NOTES_CARD_KEY).is_some());
            click(&mut host, STATUS_LINK_KEY);
            assert_eq!(
                opened_uris.borrow().last().map(String::as_str),
                Some(expected_url.as_str())
            );
        },
    );
}

#[test]
fn superseded_check_is_discarded_on_channel_switch_and_auto_toggle_controls_checks() {
    hosted(
        MODULE,
        "superseded_check_is_discarded_on_channel_switch_and_auto_toggle_controls_checks",
        |mut host| {
            open_updates(&mut host);

            let calls: CheckCalls = Rc::new(RefCell::new(Vec::new()));
            let calls_hook = Rc::clone(&calls);
            host.app_mut().settings_dialog.updates.check_hook =
                Some(Rc::new(move |channel, _, _, force| {
                    let (tx, rx) = mpsc::channel();
                    calls_hook.borrow_mut().push((channel, force, tx));
                    rx
                }));

            // Start check #1 on Stable (force = true).
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(calls.borrow().len(), 1);
            assert_eq!(calls.borrow()[0].0, Channel::Stable);
            assert!(calls.borrow()[0].1);

            // While check #1 is still in flight, switch release channel to Preview -> check #2 (force = false).
            click(&mut host, "settings-choice-release-channel-toggle");
            click(&mut host, "settings-choice-release-channel-opt-1");
            assert_eq!(calls.borrow().len(), 2);
            assert_eq!(calls.borrow()[1].0, Channel::Preview);
            assert!(!calls.borrow()[1].1);

            // Stale check #1 resolves with Available; it must be discarded.
            let (stale_release, stale_install) = sample_release("8.0.0", BuildKind::Stable, "");
            let _ = calls.borrow()[0].2.send(UpdateCheck::Available {
                release: stale_release,
                install: stale_install,
            });
            host.runtime().frame(0.1);
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Checking { .. }
            ));

            // Current check #2 resolves with UpToDate.
            calls.borrow()[1].2.send(UpdateCheck::UpToDate).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(h.app().settings_dialog.updates.phase, UpdatePhase::UpToDate)
            }));

            // Toggling auto-updates OFF clears result to Idle; toggling ON runs a fresh non-forced check.
            click(&mut host, "settings-switch-auto-updates");
            assert!(!shell::preferences(host.app()).check_for_updates);
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Idle
            ));

            click(&mut host, "settings-switch-auto-updates");
            assert!(shell::preferences(host.app()).check_for_updates);
            assert_eq!(calls.borrow().len(), 3);
            assert!(!calls.borrow()[2].1);

            // Closing Settings while Checking stops polling and resets to Idle.
            press(&mut host, Key::Escape, Mods::default());
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Idle
            ));
        },
    );
}

#[test]
fn in_place_install_progress_cancel_failure_and_restart_work_end_to_end() {
    hosted(
        MODULE,
        "in_place_install_progress_cancel_failure_and_restart_work_end_to_end",
        |mut host| {
            open_updates(&mut host);

            let check_senders: Rc<RefCell<Vec<mpsc::Sender<UpdateCheck>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let check_hook_senders = Rc::clone(&check_senders);
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(move |_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                check_hook_senders.borrow_mut().push(tx);
                rx
            }));

            let install_sessions: InstallSessions = Rc::new(RefCell::new(Vec::new()));
            let install_hook_sessions = Rc::clone(&install_sessions);
            host.app_mut().settings_dialog.updates.install_hook =
                Some(Rc::new(move |_, cancel| {
                    let (tx, rx) = mpsc::channel();
                    install_hook_sessions.borrow_mut().push((cancel, tx));
                    rx
                }));

            let restarted = Arc::new(AtomicBool::new(false));
            let restarted_hook = Arc::clone(&restarted);
            host.app_mut().settings_dialog.updates.restart_hook = Some(Rc::new(move || {
                restarted_hook.store(true, Ordering::SeqCst);
            }));

            let offer = |host: &mut Offscreen| {
                click(host, ACTION_BUTTON_KEY);
                let (release, install) = sample_release("9.1.0", BuildKind::Stable, "");
                check_senders
                    .borrow()
                    .last()
                    .unwrap()
                    .send(UpdateCheck::Available { release, install })
                    .unwrap();
                assert!(host.run_until(PATIENCE, |h| {
                    matches!(
                        h.app().settings_dialog.updates.phase,
                        UpdatePhase::Available { .. }
                    )
                }));
            };

            // 1. Progress -> Cancel -> Cancelled
            offer(&mut host);
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(install_sessions.borrow().len(), 1);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("cancel btn"),
                    "name"
                ),
                tr("Cancel")
            );
            assert!(find_by_key(&host.tree(), PROGRESS_BAR_KEY).is_some());

            install_sessions.borrow()[0]
                .1
                .send(UpdateInstall::Downloading {
                    downloaded: 50,
                    total: Some(100),
                })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), STATUS_TEXT_KEY)
                    .is_some_and(|n| view::text(n, "name").contains("50%"))
            }));

            click(&mut host, ACTION_BUTTON_KEY);
            assert!(install_sessions.borrow()[0].0.is_cancelled());
            install_sessions.borrow()[0]
                .1
                .send(UpdateInstall::Cancelled)
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::InstallCancelled
                )
            }));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), STATUS_TEXT_KEY).expect("status"),
                    "name"
                ),
                tr("Update cancelled")
            );

            // 2. Install failure surfaces error and resets action to Check now.
            offer(&mut host);
            click(&mut host, ACTION_BUTTON_KEY);
            install_sessions.borrow()[1]
                .1
                .send(UpdateInstall::Failed("disk full".to_owned()))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::InstallFailed { .. }
                )
            }));
            assert!(
                view::text(
                    find_by_key(&host.tree(), STATUS_TEXT_KEY).expect("status"),
                    "name"
                )
                .contains("disk full")
            );
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("btn"),
                    "name"
                ),
                tr("Check now")
            );

            // Cached prerelease offer becomes ineligible when channel reverts to Stable externally:
            // clicking Install drops the offer and re-checks instead of installing.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    let _ = s.set_release_channel(Channel::Preview);
                });
            });
            click(&mut host, ACTION_BUTTON_KEY);
            let (rc_release, rc_install) = sample_release("9.3.0-rc.1", BuildKind::Rc, "");
            check_senders
                .borrow()
                .last()
                .unwrap()
                .send(UpdateCheck::Available {
                    release: rc_release,
                    install: rc_install,
                })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available { .. }
                )
            }));
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    let _ = s.set_release_channel(Channel::Stable);
                });
            });
            let installs_before = install_sessions.borrow().len();
            let checks_before = check_senders.borrow().len();
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(
                install_sessions.borrow().len(),
                installs_before,
                "ineligible prerelease offer must not start an install"
            );
            assert_eq!(
                check_senders.borrow().len(),
                checks_before + 1,
                "ineligible prerelease offer triggers a fresh check"
            );

            // 3. Full install -> Verifying -> Installing -> Finalizing -> Installed -> Restart
            offer(&mut host);
            click(&mut host, ACTION_BUTTON_KEY);
            let tx = &install_sessions.borrow()[2].1;
            tx.send(UpdateInstall::Verifying).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), STATUS_TEXT_KEY)
                    .is_some_and(|n| view::text(n, "name") == tr("Verifying update…"))
            }));
            tx.send(UpdateInstall::Finalizing).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), ACTION_BUTTON_KEY).is_some_and(|n| has_state(n, "disabled"))
            }));
            tx.send(UpdateInstall::Installed).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Installed { .. }
                )
            }));
            assert!(
                restarted.load(Ordering::SeqCst),
                "completing an install automatically initiates restart"
            );
            assert!(shell::close_requested(host.app()));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("restart btn"),
                    "name"
                ),
                tr("Restart now")
            );
        },
    );
}

#[test]
fn managed_install_shows_banner_disables_channel_and_launches_managed_updater() {
    hosted(
        MODULE,
        "managed_install_shows_banner_disables_channel_and_launches_managed_updater",
        |mut host| {
            let managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .expect("managed install");
            {
                let updates = &mut host.app_mut().settings_dialog.updates;
                updates.method = Some(UpdateMethod::Omarchy);
                updates.managed_override = Some(Some(managed));
            }
            let launched = Arc::new(AtomicUsize::new(0));
            let launched_hook = Arc::clone(&launched);
            host.app_mut().settings_dialog.updates.managed_launch_hook =
                Some(Rc::new(move |method| {
                    assert_eq!(method, UpdateMethod::Omarchy);
                    launched_hook.fetch_add(1, Ordering::SeqCst);
                    Ok(tr("Omarchy Update opened in your terminal."))
                }));
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(|_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                let (release, install) = sample_release("9.2.0", BuildKind::Stable, "");
                tx.send(UpdateCheck::Available { release, install })
                    .unwrap();
                rx
            }));

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");

            let tree = host.tree();
            assert!(find_by_key(&tree, MANAGED_BANNER_KEY).is_some());
            let channel_choice = find_by_key(&tree, "settings-choice-release-channel-toggle")
                .expect("channel choice");
            assert!(has_state(channel_choice, "disabled"));

            click(&mut host, ACTION_BUTTON_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available { .. }
                )
            }));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("btn"),
                    "name"
                ),
                tr("Open Omarchy Update")
            );
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(launched.load(Ordering::SeqCst), 1);
            assert!(matches!(
                &host.app().settings_dialog.updates.phase,
                UpdatePhase::Available {
                    managed_status: Some(status),
                    ..
                } if status == &tr("Omarchy Update opened in your terminal.")
            ));
        },
    );
}

#[test]
fn updates_nav_badge_renders_in_compact_sidebar_mode() {
    hosted(
        MODULE,
        "updates_nav_badge_renders_in_compact_sidebar_mode",
        |mut host| {
            host.app_mut().settings_dialog.updates.method = Some(UpdateMethod::InPlace);
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(|_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                let (release, install) = sample_release("9.3.0", BuildKind::Stable, "");
                tx.send(UpdateCheck::Available { release, install })
                    .unwrap();
                rx
            }));
            open_updates(&mut host);
            click(&mut host, ACTION_BUTTON_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available { .. }
                )
            }));

            let has_badge = |host: &mut Offscreen| {
                host.runtime()
                    .elements()
                    .into_iter()
                    .any(|el| el.key.as_deref() == Some("settings-nav-updates-badge"))
            };
            assert!(
                has_badge(&mut host),
                "badge dot renders in wide sidebar mode"
            );

            host.runtime().set_viewport((600.0, 640.0), 1.0);
            host.runtime().frame(0.016);
            host.runtime().frame(0.016);
            while host.turn() {}
            assert!(
                has_badge(&mut host),
                "badge dot also renders in compact sidebar mode"
            );
        },
    );
}

fn set_settings_search(host: &mut Offscreen, query: &str) {
    click(host, "settings-search-field");
    press(
        host,
        Key::Command('a'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    press(host, Key::Backspace, Mods::default());
    for ch in query.chars() {
        send_key(
            host,
            KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            },
        );
    }
    host.runtime().frame(0.05);
    idle(host);
}

#[test]
fn settings_search_gates_release_notes_and_rollback_on_availability() {
    hosted(
        MODULE,
        "settings_search_gates_release_notes_and_rollback_on_availability",
        |mut host| {
            host.app_mut().settings_dialog.updates.method = Some(UpdateMethod::InPlace);
            host.app_mut().settings_dialog.updates.managed_override = Some(None);

            open_updates(&mut host);

            // On in-place installs, both rollback and release notes are searchable.
            set_settings_search(&mut host, "rollback");
            assert_eq!(host.app().settings_dialog.page, PageId::Updates);
            let tree = host.tree();
            assert!(find_by_key(&tree, super::release_picker::TOGGLE_KEY).is_some());
            assert!(find_by_key(&tree, CURRENT_NOTES_EXPANDER_KEY).is_none());

            set_settings_search(&mut host, "release notes");
            assert_eq!(host.app().settings_dialog.page, PageId::Updates);
            let tree = host.tree();
            assert!(find_by_key(&tree, CURRENT_NOTES_EXPANDER_KEY).is_some());
            assert!(find_by_key(&tree, CURRENT_NOTES_TOGGLE_KEY).is_some());
            assert!(find_by_key(&tree, super::release_picker::TOGGLE_KEY).is_none());
            assert!(find_by_key(&tree, ACTION_BUTTON_KEY).is_none());
            assert!(find_by_key(&tree, "settings-switch-auto-updates").is_none());
            assert!(find_by_key(&tree, "settings-choice-release-channel-toggle").is_none());

            // On package-managed installs, rollback is excluded while release notes remains searchable.
            host.app_mut().settings_dialog.updates.method = Some(UpdateMethod::Pacman);
            set_settings_search(&mut host, "rollback");
            assert!(host.app().settings_dialog.search.no_results());
        },
    );
}

fn all_text_names(tree: &Value) -> Vec<String> {
    view::all(tree, &|node| !view::text(node, "name").is_empty())
        .into_iter()
        .map(|node| view::text(node, "name").to_owned())
        .collect()
}

fn find_link_named<'a>(tree: &'a Value, name: &str) -> Option<&'a Value> {
    view::all(tree, &|node| {
        node["role"] == "link" && view::text(node, "name") == name
    })
    .into_iter()
    .next()
}

fn focus_and_press(host: &mut Offscreen, key: &str, key_sym: Key) {
    let owned = key.to_owned();
    host.runtime()
        .update(move |_: &mut crate::App, tx| tx.focus(owned.clone(), true));
    idle(host);
    press(host, key_sym, Mods::default());
}

#[test]
fn available_release_notes_renders_structured_markdown_and_activates_named_links() {
    hosted(
        MODULE,
        "available_release_notes_renders_structured_markdown_and_activates_named_links",
        |mut host| {
            open_updates(&mut host);

            let long_tail = "z".repeat(750);
            let markdown = format!(
                "<!-- Release notes generated using configuration in .github/release.yml -->\n\n\
                 ## [Release overview](https://example.test/overview)\n\n\
                 Read the [migration guide](https://example.test/guide) and run `strata --check`.\n\n\
                 - Added [smart search](https://example.test/search) support\n\
                 - Long note body: {long_tail}\n\n\
                 ```\ncargo test\n```\n\n\
                 ---"
            );
            let (mut release, install) = sample_release("9.8.0-rc.1", BuildKind::Rc, &markdown);
            release.published_at = Some("2026-09-07T12:00:00Z".to_owned());
            let expected_github_url = release.url.clone();

            let opened_uris: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let uris_hook = Rc::clone(&opened_uris);
            host.app_mut().settings_dialog.updates.open_uri_hook = Some(Rc::new(move |uri| {
                uris_hook.borrow_mut().push(uri.to_owned());
            }));
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(move |_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                tx.send(UpdateCheck::Available {
                    release: release.clone(),
                    install: install.clone(),
                })
                .unwrap();
                rx
            }));

            click(&mut host, ACTION_BUTTON_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available { .. }
                )
            }));

            let tree = host.tree();
            let card = find_by_key(&tree, NOTES_CARD_KEY).expect("notes card");
            let card_names = all_text_names(card);
            let joined = card_names.join("\n");

            // HTML comment stripped, prerelease badge + summary shown, no 600-char truncation.
            assert!(
                !joined.contains("<!--"),
                "raw HTML comment leaked: {joined}"
            );
            assert!(
                joined.contains(&BuildKind::Rc.localized_label()),
                "prerelease badge missing: {joined}"
            );
            let expected_date = release_date("2026-09-07T12:00:00Z");
            assert!(
                joined.contains(&format!("2 changes · published {expected_date}")),
                "summary missing change count + date: {joined}"
            );
            assert!(
                joined.contains(&long_tail),
                "long release notes were truncated instead of rendering in full"
            );
            assert!(
                !view::all(card, &|n| n["role"] == "heading").is_empty(),
                "heading role missing"
            );
            assert!(
                !view::all(card, &|n| n["role"] == "list-item").is_empty(),
                "list-item role missing"
            );
            assert!(
                !view::all(card, &|n| n["role"] == "code").is_empty(),
                "code block role missing"
            );
            assert!(
                host.runtime()
                    .elements()
                    .iter()
                    .any(|el| el.role == "separator"),
                "horizontal rule separator missing"
            );

            // Links in heading, paragraph, and list are role("link") named after their link text.
            let heading_link = find_link_named(card, "Release overview").expect("heading link");
            let para_link = find_link_named(card, "migration guide").expect("paragraph link");
            let list_link = find_link_named(card, "smart search").expect("list link");
            let heading_key = view::text(heading_link, "key").to_owned();
            let para_key = view::text(para_link, "key").to_owned();
            let list_key = view::text(list_link, "key").to_owned();

            // Activate via click (heading), Return (paragraph), and Space (list).
            click(&mut host, &heading_key);
            focus_and_press(&mut host, &para_key, Key::Enter);
            focus_and_press(&mut host, &list_key, Key::Text(" ".into()));

            // Also verify "View on GitHub" button via Return.
            focus_and_press(&mut host, AVAILABLE_NOTES_GITHUB_KEY, Key::Enter);

            assert_eq!(
                opened_uris.borrow().as_slice(),
                [
                    "https://example.test/overview",
                    "https://example.test/guide",
                    "https://example.test/search",
                    expected_github_url.as_str(),
                ]
            );
        },
    );
}

#[test]
fn empty_and_comment_only_available_notes_render_placeholder_card() {
    hosted(
        MODULE,
        "empty_and_comment_only_available_notes_render_placeholder_card",
        |mut host| {
            open_updates(&mut host);

            let bodies = Rc::new(RefCell::new(vec![
                "<!-- Release notes generated automatically -->\n".to_owned(),
                "".to_owned(),
            ]));
            let bodies_hook = Rc::clone(&bodies);
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(move |_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                let body = bodies_hook.borrow_mut().pop().unwrap_or_default();
                let (release, install) = sample_release("9.9.0", BuildKind::Stable, &body);
                tx.send(UpdateCheck::Available { release, install })
                    .unwrap();
                rx
            }));

            for label in ["empty", "comment-only"] {
                click(&mut host, ACTION_BUTTON_KEY);
                assert!(
                    host.run_until(PATIENCE, |h| {
                        matches!(
                            h.app().settings_dialog.updates.phase,
                            UpdatePhase::Available { .. }
                        )
                    }),
                    "{label} check finished"
                );
                let tree = host.tree();
                let card = find_by_key(&tree, NOTES_CARD_KEY)
                    .unwrap_or_else(|| panic!("notes card must not be omitted for {label} body"));
                let joined = all_text_names(card).join("\n");
                assert!(
                    joined.contains(&tr("No release notes were provided for this release.")),
                    "{label}: expected empty placeholder in {joined}"
                );
                assert!(
                    !joined.contains("<!--"),
                    "{label}: leaked raw HTML comment in {joined}"
                );

                // Reset to idle before next iteration by toggling auto-updates off and back on.
                host.app_mut().settings_dialog.updates.phase = UpdatePhase::Idle;
                host.runtime().frame(0.05);
                idle(&mut host);
            }
        },
    );
}

#[test]
fn installed_release_notes_expander_lazily_fetches_renders_and_handles_fallbacks() {
    hosted(
        MODULE,
        "installed_release_notes_expander_lazily_fetches_renders_and_handles_fallbacks",
        |mut host| {
            let fetch_calls: ReleaseNotesCalls = Rc::new(RefCell::new(Vec::new()));
            let calls_hook = Rc::clone(&fetch_calls);
            host.app_mut().settings_dialog.updates.release_notes_hook = Some(Rc::new(move |tag| {
                let (tx, rx) = mpsc::channel();
                calls_hook.borrow_mut().push((tag, tx));
                rx
            }));

            let opened_uris: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let uris_hook = Rc::clone(&opened_uris);
            host.app_mut().settings_dialog.updates.open_uri_hook = Some(Rc::new(move |uri| {
                uris_hook.borrow_mut().push(uri.to_owned());
            }));

            open_updates(&mut host);

            // Collapsed by default; must not fetch until expanded.
            let tree = host.tree();
            let toggle = find_by_key(&tree, CURRENT_NOTES_TOGGLE_KEY).expect("expander toggle");
            assert!(!has_state(toggle, "expanded"));
            assert!(find_by_key(&tree, CURRENT_NOTES_BODY_KEY).is_none());
            assert!(fetch_calls.borrow().is_empty());

            // 1. Expand -> starts fetch, shows Loading; closing Settings cancels in-flight fetch.
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            assert_eq!(fetch_calls.borrow().len(), 1);
            assert_eq!(fetch_calls.borrow()[0].0, RELEASE_TAG);
            let tree = host.tree();
            assert!(has_state(
                find_by_key(&tree, CURRENT_NOTES_TOGGLE_KEY).expect("toggle"),
                "expanded"
            ));
            let body = find_by_key(&tree, CURRENT_NOTES_BODY_KEY).expect("body");
            assert!(
                all_text_names(body)
                    .join("\n")
                    .contains(&tr("Loading release notes…"))
            );

            // Close Settings before fetch #1 completes; sending a stale response must be ignored.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            let (stale_release, _) = sample_release("0.0.1", BuildKind::Stable, "- Stale");
            let _ = fetch_calls.borrow()[0]
                .1
                .send(ReleaseNotes::Found(stale_release));
            click(&mut host, "header-settings");
            assert!(matches!(
                host.app().settings_dialog.updates.current_notes,
                CurrentNotesState::Idle
            ));
            assert!(!host.app().settings_dialog.updates.current_notes_expanded);

            // 2. Expand via Return -> Failed shows error + GitHub link; collapse & re-expand retries.
            focus_and_press(&mut host, CURRENT_NOTES_TOGGLE_KEY, Key::Enter);
            assert_eq!(fetch_calls.borrow().len(), 2);
            let fail_url = format!("https://github.com/lgse/strata/releases/tag/{RELEASE_TAG}");
            fetch_calls.borrow()[1]
                .1
                .send(ReleaseNotes::Failed {
                    message: "offline".to_owned(),
                    url: fail_url.clone(),
                })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.current_notes,
                    CurrentNotesState::Failed { .. }
                )
            }));
            let tree = host.tree();
            let body = find_by_key(&tree, CURRENT_NOTES_BODY_KEY).expect("failed body");
            assert!(all_text_names(body).join("\n").contains("offline"));
            click(&mut host, CURRENT_NOTES_GITHUB_KEY);
            assert_eq!(
                opened_uris.borrow().last().map(String::as_str),
                Some(fail_url.as_str())
            );

            // Collapse and re-expand -> retries (fetch #3) -> Unavailable shows missing-tag fallback.
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            assert_eq!(fetch_calls.borrow().len(), 3);
            let missing_url = format!("https://github.com/lgse/strata/releases/tag/{RELEASE_TAG}");
            fetch_calls.borrow()[2]
                .1
                .send(ReleaseNotes::Unavailable {
                    url: missing_url.clone(),
                })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.current_notes,
                    CurrentNotesState::Unavailable { .. }
                )
            }));
            let tree = host.tree();
            let body = find_by_key(&tree, CURRENT_NOTES_BODY_KEY).expect("unavailable body");
            assert!(all_text_names(body).join("\n").contains(&tr(
                "Release notes are unavailable because this version's tag was not found."
            )));
            click(&mut host, CURRENT_NOTES_GITHUB_KEY);
            assert_eq!(
                opened_uris.borrow().last().map(String::as_str),
                Some(missing_url.as_str())
            );

            // Collapsing and re-expanding within one session keeps the Unavailable result cached.
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            assert_eq!(fetch_calls.borrow().len(), 3);

            // 3. Closing and reopening Settings resets Unavailable to Idle + collapsed so
            // expanding re-fetches (allowing release-notes.toml's 6h TTL to be re-checked).
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert!(matches!(
                host.app().settings_dialog.updates.current_notes,
                CurrentNotesState::Idle
            ));
            assert!(!host.app().settings_dialog.updates.current_notes_expanded);
            click(&mut host, "header-settings");

            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            assert_eq!(fetch_calls.borrow().len(), 4);
            let (mut found, _) = sample_release(
                "2.5.0",
                BuildKind::Stable,
                "<!-- auto -->\n## Highlights\n\n- Added [changelog](https://example.test/log)",
            );
            found.published_at = Some("2026-10-01T12:00:00Z".to_owned());
            let found_url = found.url.clone();
            fetch_calls.borrow()[3]
                .1
                .send(ReleaseNotes::Found(found))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.current_notes,
                    CurrentNotesState::Loaded(_)
                )
            }));
            let tree = host.tree();
            let body = find_by_key(&tree, CURRENT_NOTES_BODY_KEY).expect("loaded body");
            let joined = all_text_names(body).join("\n");
            assert!(!joined.contains("<!--"));
            assert!(joined.contains("Highlights"));
            let link = find_link_named(body, "changelog").expect("changelog link");
            let link_key = view::text(link, "key").to_owned();
            click(&mut host, &link_key);
            click(&mut host, CURRENT_NOTES_GITHUB_KEY);
            assert_eq!(
                opened_uris
                    .borrow()
                    .iter()
                    .rev()
                    .take(2)
                    .collect::<Vec<_>>(),
                vec![&found_url, &"https://example.test/log".to_owned()]
            );
        },
    );
}

#[test]
fn auto_restart_on_install_respects_close_guards_and_runs_when_settings_is_closed() {
    use strata_core::model::Location;

    use crate::{
        error_dialog,
        startup::{self, UiThread},
        test_support::{fixture, held, in_own_process},
    };

    in_own_process(
        &format!(
            "{MODULE}::auto_restart_on_install_respects_close_guards_and_runs_when_settings_is_closed"
        ),
        &[],
        || {
            let folder = fixture();
            let ui = UiThread::claim().expect("the UI thread");

            // 1. Active close guard in a sibling window blocks auto-restart, leaves Restart now
            //    ready, and once the guard clears clicking Restart now proceeds.
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for host in [&mut first, &mut second] {
                host.app().open(Location::local(folder.path()));
                assert!(host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .with_column_entries(0, |entries| {
                            entries.iter().any(|entry| entry.display_name == "todo.txt")
                        })
                        .unwrap_or(false)
                }));
            }

            let install_sessions: InstallSessions = Rc::new(RefCell::new(Vec::new()));
            let install_hook_sessions = Rc::clone(&install_sessions);
            let restarts = Arc::new(AtomicUsize::new(0));
            let restarts_hook = Arc::clone(&restarts);
            let check_txs: Rc<RefCell<Vec<mpsc::Sender<UpdateCheck>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let check_hook_txs = Rc::clone(&check_txs);
            {
                let updates = &mut first.app_mut().settings_dialog.updates;
                updates.method = Some(UpdateMethod::InPlace);
                updates.managed_override = Some(None);
                updates.check_hook = Some(Rc::new(move |_, _, _, _| {
                    let (tx, rx) = mpsc::channel();
                    check_hook_txs.borrow_mut().push(tx);
                    rx
                }));
                updates.install_hook = Some(Rc::new(move |_, cancel| {
                    let (tx, rx) = mpsc::channel();
                    install_hook_sessions.borrow_mut().push((cancel, tx));
                    rx
                }));
                updates.restart_hook = Some(Rc::new(move || {
                    restarts_hook.fetch_add(1, Ordering::SeqCst);
                }));
            }

            open_updates(&mut first);
            click(&mut first, ACTION_BUTTON_KEY);
            let (release, install) = sample_release("9.4.0", BuildKind::Stable, "");
            check_txs
                .borrow()
                .last()
                .unwrap()
                .send(UpdateCheck::Available { release, install })
                .unwrap();
            assert!(first.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available { .. }
                )
            }));
            click(&mut first, ACTION_BUTTON_KEY);
            assert_eq!(install_sessions.borrow().len(), 1);

            second.runtime().update(|app, _| {
                held::busy(&app.browser, "todo.txt");
            });
            install_sessions.borrow()[0]
                .1
                .send(UpdateInstall::Installed)
                .unwrap();
            assert!(first.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Installed { .. }
                )
            }));
            assert_eq!(
                restarts.load(Ordering::SeqCst),
                0,
                "active close guard blocks automatic restart"
            );
            assert!(!shell::close_requested(first.app()));
            assert!(!shell::close_requested(second.app()));
            assert!(
                error_dialog::shown_details(first.app()).is_some(),
                "close-guard refusal notice shown"
            );

            // Dismiss refusal, clear busy sibling, and click the still-ready Restart now button.
            press(&mut first, Key::Escape, Mods::default());
            assert!(error_dialog::shown_details(first.app()).is_none());
            drop(second);
            assert_eq!(
                view::text(
                    find_by_key(&first.tree(), ACTION_BUTTON_KEY).expect("restart button"),
                    "name"
                ),
                tr("Restart now")
            );
            click(&mut first, ACTION_BUTTON_KEY);
            assert_eq!(restarts.load(Ordering::SeqCst), 1);
            assert!(shell::close_requested(first.app()));
            drop(first);

            // 2. Closing Settings during download still auto-restarts once Installed arrives.
            let mut host = Offscreen::new(ui, startup::load_settings());
            while host.turn() {}
            let bg_sessions: InstallSessions = Rc::new(RefCell::new(Vec::new()));
            let bg_hook_sessions = Rc::clone(&bg_sessions);
            let bg_restarts = Arc::new(AtomicUsize::new(0));
            let bg_restarts_hook = Arc::clone(&bg_restarts);
            {
                let updates = &mut host.app_mut().settings_dialog.updates;
                updates.method = Some(UpdateMethod::InPlace);
                updates.managed_override = Some(None);
                updates.install_hook = Some(Rc::new(move |_, cancel| {
                    let (tx, rx) = mpsc::channel();
                    bg_hook_sessions.borrow_mut().push((cancel, tx));
                    rx
                }));
                updates.restart_hook = Some(Rc::new(move || {
                    bg_restarts_hook.fetch_add(1, Ordering::SeqCst);
                }));
            }
            open_updates(&mut host);
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Available { .. }
            ));
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(bg_sessions.borrow().len(), 1);
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());

            bg_sessions.borrow()[0]
                .1
                .send(UpdateInstall::Installed)
                .unwrap();
            assert!(
                host.run_until(PATIENCE, |_| bg_restarts.load(Ordering::SeqCst) == 1),
                "background install auto-restarts even after Settings closed"
            );
            assert!(shell::close_requested(host.app()));
        },
    );
}

const RELEASE_CHANNEL_TOGGLE_KEY: &str = "settings-choice-release-channel-toggle";

fn assert_release_channel_hidden(host: &mut Offscreen, label: &str) {
    set_settings_search(host, "");
    click(host, "settings-nav-updates");
    let tree = host.tree();
    assert!(
        find_by_key(&tree, RELEASE_CHANNEL_TOGGLE_KEY).is_none(),
        "{label}: release channel toggle must be hidden"
    );
    assert!(
        !all_text_names(&tree)
            .iter()
            .any(|name| name == &tr("Release channel")),
        "{label}: Release channel row must not render"
    );
    assert!(
        host.app()
            .settings_dialog
            .index
            .rows
            .iter()
            .all(|row| row.key != "channel"),
        "{label}: channel target must be omitted from Settings search index"
    );
    click(host, "settings-nav-general");
    for q in ["Release channel", "stable", "nightly"] {
        set_settings_search(host, q);
        assert_ne!(
            host.app().settings_dialog.search.highlighted(),
            Some("channel"),
            "{label}: search {q:?} must not highlight hidden channel target"
        );
        assert!(
            find_by_key(&host.tree(), RELEASE_CHANNEL_TOGGLE_KEY).is_none(),
            "{label}: search {q:?} must not render hidden release channel row"
        );
    }
}

fn assert_release_channel_shown(host: &mut Offscreen, expected_disabled: bool, label: &str) {
    set_settings_search(host, "");
    click(host, "settings-nav-general");
    assert!(
        host.app()
            .settings_dialog
            .index
            .rows
            .iter()
            .any(|row| row.key == "channel"),
        "{label}: channel target must be present in Settings search index"
    );
    set_settings_search(host, "Release channel");
    assert_eq!(
        host.app().settings_dialog.page,
        PageId::Updates,
        "{label}: Release channel search must navigate to Updates"
    );
    assert!(
        crate::settings_dialog::controls::search_handle().shows_row(host.app(), "channel"),
        "{label}: search must include visible channel target"
    );
    let tree = host.tree();
    let toggle = find_by_key(&tree, RELEASE_CHANNEL_TOGGLE_KEY)
        .unwrap_or_else(|| panic!("{label}: release channel toggle must be shown"));
    assert_eq!(
        has_state(toggle, "disabled"),
        expected_disabled,
        "{label}: release channel disabled state"
    );
}

#[test]
fn release_channel_row_and_search_gate_on_markerless_package_managed_installs() {
    hosted(
        MODULE,
        "release_channel_row_and_search_gate_on_markerless_package_managed_installs",
        |mut host| {
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::InPlace, None);
            click(&mut host, "header-settings");
            assert!(shell::preferences(host.app()).check_for_updates);

            // In-place install: shown (enabled) and searchable.
            assert_release_channel_shown(&mut host, false, "InPlace");

            // Open the dropdown on InPlace, then switch to markerless Pacman: closes choice and hides row.
            set_settings_search(&mut host, "");
            click(&mut host, RELEASE_CHANNEL_TOGGLE_KEY);
            assert_eq!(
                host.app().settings_dialog.open_choice,
                Some("release-channel")
            );
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::Pacman, None);
            idle(&mut host);
            assert_eq!(host.app().settings_dialog.open_choice, None);

            // Markerless package-managed installs and pending detection hide the row and exclude search.
            for (method, label) in [
                (Some(UpdateMethod::Omarchy), "markerless Omarchy"),
                (Some(UpdateMethod::Pacman), "markerless Pacman"),
                (Some(UpdateMethod::Aur), "markerless Aur"),
                (None, "pending method detection"),
            ] {
                let updates = &mut host.app_mut().settings_dialog.updates;
                updates.method = method;
                updates.detecting_method = method.is_none();
                updates.managed_override = Some(None);
                assert_release_channel_hidden(&mut host, label);
            }

            // Package-managed installs with a marker still show the disabled row and keep it searchable.
            let managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .expect("managed install");
            for (method, label) in [
                (UpdateMethod::Omarchy, "managed Omarchy"),
                (UpdateMethod::Pacman, "managed Pacman"),
                (UpdateMethod::Aur, "managed Aur"),
            ] {
                host.app_mut()
                    .settings_dialog
                    .updates
                    .set_test_install(method, Some(managed.clone()));
                assert_release_channel_shown(&mut host, true, label);
            }
        },
    );
}

type MethodCallbacks = Rc<RefCell<Vec<Box<dyn FnOnce(UpdateMethod)>>>>;
type DetailedCheckCalls =
    Rc<RefCell<Vec<(Channel, UpdateMethod, bool, mpsc::Sender<UpdateCheck>)>>>;

fn install_deferred_method_hooks(host: &mut Offscreen) -> (MethodCallbacks, DetailedCheckCalls) {
    let method_callbacks: MethodCallbacks = Rc::new(RefCell::new(Vec::new()));
    let captured_callbacks = Rc::clone(&method_callbacks);
    coordinator::set_test_method_resolve_hook(Some(Rc::new(move |callback| {
        captured_callbacks.borrow_mut().push(callback);
    })));

    let check_calls: DetailedCheckCalls = Rc::new(RefCell::new(Vec::new()));
    let captured_checks = Rc::clone(&check_calls);
    host.app_mut().settings_dialog.updates.check_hook =
        Some(Rc::new(move |channel, _, method, force| {
            let (tx, rx) = mpsc::channel();
            captured_checks
                .borrow_mut()
                .push((channel, method, force, tx));
            rx
        }));
    (method_callbacks, check_calls)
}

#[test]
fn check_now_before_method_detection_defers_until_resolved_method() {
    hosted(
        MODULE,
        "check_now_before_method_detection_defers_until_resolved_method",
        |mut host| {
            let (method_callbacks, check_calls) = install_deferred_method_hooks(&mut host);
            host.app_mut().settings_dialog.updates.managed_override = Some(None);
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    let _ = s.set_release_channel(Channel::Nightly);
                });
            });

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            assert!(host.app().settings_dialog.updates.method.is_none());
            assert!(host.app().settings_dialog.updates.detecting_method);
            assert_eq!(method_callbacks.borrow().len(), 1);
            assert!(check_calls.borrow().is_empty());

            // Clicking Check now while detection is still pending must not dispatch an InPlace check.
            click(&mut host, ACTION_BUTTON_KEY);
            assert!(
                check_calls.borrow().is_empty(),
                "Check now must wait for UpdateMethod detection instead of guessing InPlace"
            );
            assert_eq!(
                method_callbacks.borrow().len(),
                1,
                "Check now must reuse the in-flight method detection"
            );
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::ResolvingMethod { force: true, .. }
            ));
            let tree = host.tree();
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_TITLE_KEY).expect("title"), "name"),
                tr("Checking for updates…")
            );
            assert!(has_state(
                find_by_key(&tree, ACTION_BUTTON_KEY).expect("btn"),
                "disabled"
            ));

            // Duplicate action presses while waiting must not spawn duplicate detections or checks.
            host.runtime().update(|app, tx| {
                on_action_press(app, tx);
            });
            assert!(check_calls.borrow().is_empty());
            assert_eq!(method_callbacks.borrow().len(), 1);

            // Once detection resolves to Omarchy, the queued check runs with Omarchy on Stable.
            let resolve = method_callbacks
                .borrow_mut()
                .pop()
                .expect("pending callback");
            resolve(UpdateMethod::Omarchy);
            assert!(host.run_until(PATIENCE, |_| check_calls.borrow().len() == 1));
            assert_eq!(check_calls.borrow()[0].0, Channel::Stable);
            assert_eq!(check_calls.borrow()[0].1, UpdateMethod::Omarchy);
            assert!(check_calls.borrow()[0].2);
            assert_eq!(
                host.app().settings_dialog.updates.method,
                Some(UpdateMethod::Omarchy)
            );

            let (release, install) = sample_release("9.6.0", BuildKind::Stable, "");
            check_calls.borrow()[0]
                .3
                .send(UpdateCheck::Available { release, install })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available {
                        method: UpdateMethod::Omarchy,
                        ..
                    }
                )
            }));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("btn"),
                    "name"
                ),
                tr("Open Omarchy Update")
            );

            // Once resolved, subsequent Check now clicks dispatch immediately with the resolved method.
            host.app_mut().settings_dialog.updates.phase = UpdatePhase::UpToDate;
            host.runtime().frame(0.05);
            idle(&mut host);
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(check_calls.borrow().len(), 2);
            assert_eq!(check_calls.borrow()[1].1, UpdateMethod::Omarchy);
            assert!(method_callbacks.borrow().is_empty());

            // InPlace installs with resolved method also dispatch immediately.
            host.app_mut().settings_dialog.updates.method = Some(UpdateMethod::InPlace);
            host.app_mut().settings_dialog.updates.phase = UpdatePhase::Idle;
            host.runtime().frame(0.05);
            idle(&mut host);
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(check_calls.borrow().len(), 3);
            assert_eq!(check_calls.borrow()[2].0, Channel::Nightly);
            assert_eq!(check_calls.borrow()[2].1, UpdateMethod::InPlace);
        },
    );
}

#[test]
fn deferred_check_cancels_on_close_and_defers_auto_update_toggle_for_pacman() {
    hosted(
        MODULE,
        "deferred_check_cancels_on_close_and_defers_auto_update_toggle_for_pacman",
        |mut host| {
            let (method_callbacks, check_calls) = install_deferred_method_hooks(&mut host);
            host.app_mut().settings_dialog.updates.managed_override = Some(None);
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.check_for_updates = false);
            });

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            assert!(host.app().settings_dialog.updates.method.is_none());
            assert_eq!(method_callbacks.borrow().len(), 1);

            // Toggling automatic updates ON while method is None must defer instead of running InPlace.
            click(&mut host, "settings-switch-auto-updates");
            assert!(shell::preferences(host.app()).check_for_updates);
            assert!(check_calls.borrow().is_empty());
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::ResolvingMethod { force: false, .. }
            ));
            assert!(coordinator::is_check_in_flight());

            // Closing Settings before detection finishes cancels the queued check and clears coordinator state.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Idle
            ));
            assert!(!coordinator::is_check_in_flight());

            // Detection finishing with Pacman updates state.method without spawning the cancelled check.
            let resolve = method_callbacks
                .borrow_mut()
                .pop()
                .expect("pending callback");
            resolve(UpdateMethod::Pacman);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().settings_dialog.updates.method == Some(UpdateMethod::Pacman)
            }));
            assert!(check_calls.borrow().is_empty());

            // Reopening Settings and clicking Check now runs immediately with Pacman and never offers InPlace install.
            click(&mut host, "header-settings");
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(check_calls.borrow().len(), 1);
            assert_eq!(check_calls.borrow()[0].1, UpdateMethod::Pacman);
            assert!(check_calls.borrow()[0].2);

            let (release, install) = sample_release("9.7.0", BuildKind::Stable, "");
            check_calls.borrow()[0]
                .3
                .send(UpdateCheck::Available { release, install })
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available {
                        method: UpdateMethod::Pacman,
                        ..
                    }
                )
            }));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("btn"),
                    "name"
                ),
                tr("Check again")
            );
        },
    );
}

fn write_executable_stub(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).expect("write stub");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod stub");
    path
}

fn write_arg_logging_stub(dir: &Path, name: &str, log: &Path) -> PathBuf {
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 0\n",
        log.display()
    );
    write_executable_stub(dir, name, &script)
}

fn read_logged_lines(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .map(|content| content.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

#[test]
fn omarchy_update_prefers_floating_presentation_launcher_and_falls_back_on_missing_or_failed_spawn()
{
    // 1. Floating presentation launcher on PATH is preferred over the terminal emulator.
    let preferred_dir = tempfile::tempdir().expect("preferred PATH");
    let floating_log = preferred_dir.path().join("floating.log");
    let fallback_log = preferred_dir.path().join("fallback.log");
    write_arg_logging_stub(
        preferred_dir.path(),
        OMARCHY_PRESENTATION_LAUNCHER,
        &floating_log,
    );
    write_arg_logging_stub(preferred_dir.path(), "xdg-terminal-exec", &fallback_log);

    let mut child = install::spawn_omarchy_update_process(
        Some(preferred_dir.path().as_os_str()),
        Some(OsStr::new("")),
    )
    .expect("floating launcher spawns");
    assert!(child.wait().expect("reap floating").success());
    assert_eq!(read_logged_lines(&floating_log), ["omarchy-update"]);
    assert!(read_logged_lines(&fallback_log).is_empty());

    // 2. Absent floating launcher falls back to the resolved terminal emulator with `omarchy update`.
    let absent_dir = tempfile::tempdir().expect("absent PATH");
    let absent_fallback_log = absent_dir.path().join("fallback.log");
    write_arg_logging_stub(absent_dir.path(), "xdg-terminal-exec", &absent_fallback_log);

    let mut child = install::spawn_omarchy_update_process(
        Some(absent_dir.path().as_os_str()),
        Some(OsStr::new("")),
    )
    .expect("fallback terminal spawns when floating launcher is absent");
    assert!(child.wait().expect("reap fallback").success());
    assert_eq!(
        read_logged_lines(&absent_fallback_log),
        ["-- omarchy update"]
    );

    // 3. Broken floating launcher (spawn fails) falls back to the terminal emulator.
    let broken_dir = tempfile::tempdir().expect("broken PATH");
    let broken_fallback_log = broken_dir.path().join("fallback.log");
    write_executable_stub(
        broken_dir.path(),
        OMARCHY_PRESENTATION_LAUNCHER,
        "#!/nonexistent/strata-missing-interpreter\n",
    );
    write_arg_logging_stub(broken_dir.path(), "xdg-terminal-exec", &broken_fallback_log);

    let mut child = install::spawn_omarchy_update_process(
        Some(broken_dir.path().as_os_str()),
        Some(OsStr::new("")),
    )
    .expect("fallback terminal spawns when floating launcher fails to start");
    assert!(child.wait().expect("reap broken fallback").success());
    assert_eq!(
        read_logged_lines(&broken_fallback_log),
        ["-- omarchy update"]
    );

    // 4. Neither launcher nor terminal present returns a descriptive error.
    let empty_dir = tempfile::tempdir().expect("empty PATH");
    let error = install::spawn_omarchy_update_process(
        Some(empty_dir.path().as_os_str()),
        Some(OsStr::new("")),
    )
    .expect_err("missing terminal error");
    assert!(error.contains("No terminal emulator"), "{error}");
}

#[test]
fn omarchy_update_ui_in_settings_and_dialog_invokes_floating_presentation_launcher() {
    use crate::{
        startup::{self, UiThread},
        test_support::in_own_process,
    };

    let dir = tempfile::tempdir().expect("launcher dir");
    let floating_log = dir.path().join("floating.log");
    let fallback_log = dir.path().join("fallback.log");
    write_arg_logging_stub(dir.path(), OMARCHY_PRESENTATION_LAUNCHER, &floating_log);
    write_arg_logging_stub(dir.path(), "xdg-terminal-exec", &fallback_log);

    in_own_process(
        &format!(
            "{MODULE}::omarchy_update_ui_in_settings_and_dialog_invokes_floating_presentation_launcher"
        ),
        &[
            ("PATH", dir.path().as_os_str()),
            ("TERMINAL", OsStr::new("")),
        ],
        || {
            let path_dir = PathBuf::from(std::env::var_os("PATH").expect("PATH"));
            let floating_log = path_dir.join("floating.log");
            let fallback_log = path_dir.join("fallback.log");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .expect("managed install");
            {
                let updates = &mut host.app_mut().settings_dialog.updates;
                updates.set_test_install(UpdateMethod::Omarchy, Some(managed));
                updates.check_hook = Some(Rc::new(|_, _, _, _| {
                    let (tx, rx) = mpsc::channel();
                    let (release, install) = sample_release("9.2.0", BuildKind::Stable, "");
                    tx.send(UpdateCheck::Available { release, install })
                        .unwrap();
                    rx
                }));
            }

            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            click(&mut host, ACTION_BUTTON_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available { .. }
                )
            }));

            // Settings -> Updates invokes the floating presentation launcher.
            click(&mut host, ACTION_BUTTON_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    &h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available {
                        managed_status: Some(status),
                        managed_launching: false,
                        ..
                    } if status == &tr("Omarchy Update opened in your terminal.")
                )
            }));
            assert!(host.run_until(PATIENCE, |_| read_logged_lines(&floating_log).len() == 1));
            assert_eq!(read_logged_lines(&floating_log), ["omarchy-update"]);
            assert!(read_logged_lines(&fallback_log).is_empty());

            // Standalone Update Dialog uses the same floating presentation launcher.
            let (release, install_req) = sample_release("9.2.0", BuildKind::Stable, "");
            host.runtime().update(move |app, tx| {
                dialog::open_release_tx(
                    app,
                    dialog::ReleaseOfferSpec {
                        release,
                        install: install_req,
                        method: UpdateMethod::Omarchy,
                        offer: dialog::UpdateOffer::Available,
                        opener: None,
                    },
                    tx,
                );
            });
            idle(&mut host);
            click(&mut host, dialog::PRIMARY_KEY);
            assert!(host.run_until(PATIENCE, |h| !h.app().settings_dialog.updates.dialog_open()));
            assert!(host.run_until(PATIENCE, |_| read_logged_lines(&floating_log).len() == 2));
            assert_eq!(
                read_logged_lines(&floating_log),
                ["omarchy-update", "omarchy-update"]
            );
            assert!(read_logged_lines(&fallback_log).is_empty());
        },
    );
}

type DeferredManagedLaunches =
    Rc<RefCell<Vec<(UpdateMethod, Box<dyn FnOnce(Result<String, String>)>)>>>;

fn attach_deferred_managed_launch_hook(host: &mut Offscreen) -> DeferredManagedLaunches {
    let calls: DeferredManagedLaunches = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&calls);
    host.app_mut()
        .settings_dialog
        .updates
        .managed_launch_async_hook = Some(Rc::new(move |method, complete| {
        captured.borrow_mut().push((method, complete));
    }));
    calls
}

fn managed_aur_with_installed_helper() -> ManagedInstall {
    std::thread::spawn(|| {
        let managed: ManagedInstall = toml::from_str(
            "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"sh\"]\n",
        )
        .expect("managed aur install");
        managed.find_installed_aur_helper();
        managed
    })
    .join()
    .expect("probe helper off UI thread")
}

fn assert_settings_managed_duplicate_clicks_suppressed(
    host: &mut Offscreen,
    calls: &DeferredManagedLaunches,
    method: UpdateMethod,
    expected_label: &str,
    managed: ManagedInstall,
) {
    {
        let updates = &mut host.app_mut().settings_dialog.updates;
        updates.set_test_install(method, Some(managed));
        updates.phase = UpdatePhase::Idle;
    }
    idle(host);
    click(host, ACTION_BUTTON_KEY);
    assert!(host.run_until(PATIENCE, |h| {
        matches!(
            h.app().settings_dialog.updates.phase,
            UpdatePhase::Available {
                method: actual,
                managed_launching: false,
                ..
            } if actual == method
        )
    }));
    assert_eq!(
        view::text(
            find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("btn"),
            "name"
        ),
        tr(expected_label)
    );

    // First click starts one launch and disables the button while in flight.
    let before = calls.borrow().len();
    click(host, ACTION_BUTTON_KEY);
    assert_eq!(calls.borrow().len(), before + 1);
    assert_eq!(calls.borrow().last().expect("call").0, method);
    assert!(has_state(
        find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("disabled btn"),
        "disabled"
    ));

    // Rapid duplicate click and direct action press while in flight must both be ignored.
    click(host, ACTION_BUTTON_KEY);
    host.runtime().update(on_action_press);
    idle(host);
    assert_eq!(
        calls.borrow().len(),
        before + 1,
        "{method:?}: duplicate activations must not spawn another launcher"
    );

    // Completion updates status and re-enables the button.
    let (_, complete) = calls.borrow_mut().pop().expect("in-flight launch");
    complete(Err("spawn failed".to_owned()));
    assert!(host.run_until(PATIENCE, |h| {
        matches!(
            &h.app().settings_dialog.updates.phase,
            UpdatePhase::Available {
                managed_launching: false,
                managed_status: Some(status),
                ..
            } if status == "spawn failed"
        )
    }));
    assert!(!has_state(
        find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("re-enabled btn"),
        "disabled"
    ));

    // Retrying after completion works and clears stale status while re-launching.
    click(host, ACTION_BUTTON_KEY);
    assert_eq!(calls.borrow().len(), before + 1);
    assert!(has_state(
        find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("disabled on retry"),
        "disabled"
    ));
    let (_, complete) = calls.borrow_mut().pop().expect("retry launch");
    complete(Ok("opened".to_owned()));
    assert!(host.run_until(PATIENCE, |h| {
        matches!(
            &h.app().settings_dialog.updates.phase,
            UpdatePhase::Available {
                managed_launching: false,
                managed_status: Some(status),
                ..
            } if status == "opened"
        )
    }));
    assert!(!has_state(
        find_by_key(&host.tree(), ACTION_BUTTON_KEY).expect("re-enabled after ok"),
        "disabled"
    ));
}

#[test]
fn managed_update_buttons_disable_and_suppress_duplicate_clicks_while_in_flight() {
    hosted(
        MODULE,
        "managed_update_buttons_disable_and_suppress_duplicate_clicks_while_in_flight",
        |mut host| {
            let calls = attach_deferred_managed_launch_hook(&mut host);
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(|_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                let (release, install) = sample_release("9.2.0", BuildKind::Stable, "");
                tx.send(UpdateCheck::Available { release, install })
                    .unwrap();
                rx
            }));
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");

            let omarchy_managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .expect("omarchy managed");
            assert_settings_managed_duplicate_clicks_suppressed(
                &mut host,
                &calls,
                UpdateMethod::Omarchy,
                "Open Omarchy Update",
                omarchy_managed,
            );

            let aur_managed = managed_aur_with_installed_helper();
            assert_settings_managed_duplicate_clicks_suppressed(
                &mut host,
                &calls,
                UpdateMethod::Aur,
                "Open AUR Update",
                aur_managed.clone(),
            );

            // Standalone Update Dialog also disables and suppresses duplicate clicks while in flight.
            for (method, expected_label) in [
                (UpdateMethod::Omarchy, "Open Omarchy Update"),
                (UpdateMethod::Aur, "Open AUR Update"),
            ] {
                host.app_mut()
                    .settings_dialog
                    .updates
                    .set_test_install(method, Some(aur_managed.clone()));
                let (release, install_req) = sample_release("9.2.0", BuildKind::Stable, "");
                host.runtime().update(move |app, tx| {
                    dialog::open_release_tx(
                        app,
                        dialog::ReleaseOfferSpec {
                            release,
                            install: install_req,
                            method,
                            offer: dialog::UpdateOffer::Available,
                            opener: None,
                        },
                        tx,
                    );
                });
                idle(&mut host);
                assert_eq!(
                    view::text(
                        find_by_key(&host.tree(), dialog::PRIMARY_KEY).expect("primary"),
                        "name"
                    ),
                    tr(expected_label)
                );

                let before = calls.borrow().len();
                click(&mut host, dialog::PRIMARY_KEY);
                assert_eq!(calls.borrow().len(), before + 1);
                assert!(has_state(
                    find_by_key(&host.tree(), dialog::PRIMARY_KEY).expect("disabled primary"),
                    "disabled"
                ));

                click(&mut host, dialog::PRIMARY_KEY);
                host.runtime().update(dialog::on_primary_press);
                idle(&mut host);
                assert_eq!(calls.borrow().len(), before + 1);

                let (_, complete) = calls.borrow_mut().pop().expect("dialog launch");
                complete(Ok("opened".to_owned()));
                assert!(
                    host.run_until(PATIENCE, |h| !h.app().settings_dialog.updates.dialog_open())
                );
            }
        },
    );
}

fn status_title_and_detail(host: &mut Offscreen) -> (String, String) {
    let tree = host.tree();
    let title = view::text(
        find_by_key(&tree, STATUS_TITLE_KEY).expect("status title"),
        "name",
    );
    let detail_node = find_by_key(&tree, STATUS_TEXT_KEY).expect("status detail");
    let own = view::text(detail_node, "name");
    let detail = if !own.is_empty() {
        own
    } else {
        all_text_names(detail_node).concat()
    };
    (title, detail)
}

fn all_update_phase_samples(
    check_rx: mpsc::Receiver<UpdateCheck>,
    install_rx: mpsc::Receiver<UpdateInstall>,
) -> Vec<(&'static str, UpdatePhase)> {
    let (release, install_req) = sample_release("9.9.9", BuildKind::Stable, "- Fixes");
    let generation = coordinator::begin_row_check(Channel::Stable);
    vec![
        ("Idle", UpdatePhase::Idle),
        (
            "ResolvingMethod",
            UpdatePhase::ResolvingMethod {
                generation,
                force: true,
            },
        ),
        (
            "Checking",
            UpdatePhase::Checking {
                receiver: check_rx,
                channel: Channel::Stable,
                method: UpdateMethod::InPlace,
                generation,
            },
        ),
        ("UpToDate", UpdatePhase::UpToDate),
        (
            "Available",
            UpdatePhase::Available {
                release: Box::new(release),
                install: install_req,
                method: UpdateMethod::InPlace,
                returns_to_stable: false,
                managed_status: None,
                managed_launching: false,
                install_busy: false,
            },
        ),
        (
            "Installing",
            UpdatePhase::Installing {
                receiver: install_rx,
                cancel: InstallCancel::new(),
                returns_to_stable: false,
                progress: install::InstallProgressState::starting(false),
                cancelling: false,
                finalizing: false,
                _lock: install::InstallLock::try_acquire().expect("install lock"),
            },
        ),
        (
            "Installed",
            UpdatePhase::Installed {
                returns_to_stable: false,
            },
        ),
        ("InstallCancelled", UpdatePhase::InstallCancelled),
        (
            "InstallFailed",
            UpdatePhase::InstallFailed { message: None },
        ),
        (
            "CheckFailed",
            UpdatePhase::CheckFailed {
                message: "offline".to_owned(),
            },
        ),
    ]
}

#[test]
fn status_title_and_subtitle_stay_distinct_across_update_phases() {
    hosted(
        MODULE,
        "status_title_and_subtitle_stay_distinct_across_update_phases",
        |mut host| {
            open_updates(&mut host);
            host.app_mut().settings_dialog.updates.managed_override = Some(None);
            let expected_version = installed_version_status(
                &installed_version(),
                build_kind(),
                UpdateMethod::InPlace,
                None,
            );

            // Live Check now click enters UpdatePhase::Checking with distinct heading and version subtitle.
            let pending_senders: Rc<RefCell<Vec<mpsc::Sender<UpdateCheck>>>> =
                Rc::new(RefCell::new(Vec::new()));
            let senders_hook = Rc::clone(&pending_senders);
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(move |_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                senders_hook.borrow_mut().push(tx);
                rx
            }));
            click(&mut host, ACTION_BUTTON_KEY);
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Checking { .. }
            ));
            let (title, detail) = status_title_and_detail(&mut host);
            assert_eq!(title, tr("Checking for updates…"));
            assert_eq!(detail, expected_version);
            assert_ne!(title, detail);

            // Every UpdatePhase variant must render non-empty, distinct title and subtitle copy.
            let (_check_tx, check_rx) = mpsc::channel();
            let (_install_tx, install_rx) = mpsc::channel();
            for (name, phase) in all_update_phase_samples(check_rx, install_rx) {
                let expect_installed = matches!(
                    phase,
                    UpdatePhase::Idle
                        | UpdatePhase::ResolvingMethod { .. }
                        | UpdatePhase::Checking { .. }
                );
                host.app_mut().settings_dialog.updates.phase = phase;
                host.runtime().frame(0.05);
                let (title, detail) = status_title_and_detail(&mut host);
                assert!(!title.is_empty(), "{name}: empty status title");
                assert!(!detail.is_empty(), "{name}: empty status detail");
                assert_ne!(
                    title, detail,
                    "{name}: status title and subtitle must not duplicate each other"
                );
                if expect_installed {
                    assert_eq!(
                        detail, expected_version,
                        "{name}: expected installed version"
                    );
                }
            }
            host.app_mut().settings_dialog.updates.phase = UpdatePhase::Idle;
        },
    );
}
