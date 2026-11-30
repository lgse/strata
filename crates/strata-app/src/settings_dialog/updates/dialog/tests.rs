// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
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
    build_info::installed_version,
    services::{
        BuildKind, Channel, InstallCancel, InstallRequest, ManagedInstall, ReleaseMetadata,
        UpdateCheck, UpdateInstall, UpdateMethod,
    },
};

use super::{
    CANCEL_KEY, CLOSE_KEY, DETAILS_KEY, DIALOG_KEY, GITHUB_LINK_KEY, NOTES_SCROLL_KEY, PRIMARY_KEY,
    PROGRESS_KEY, ReleaseOfferSpec, STATUS_KEY, SUBTITLE_KEY, UpdateOffer, WITHDRAWN_NOTICE,
    open_release_tx,
};
use crate::{
    host::offscreen::Offscreen,
    launch::Initial,
    settings_dialog::{
        tests::{click, has_state, press},
        updates::{
            coordinator::{set_test_check_hook, set_test_method_override},
            install::{FINALIZING_STATUS, InstallLock},
            release_notes::release_date,
        },
    },
    shell,
    sidebar::update_notice,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, hosted, in_own_process, send_key,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::updates::dialog::tests";

type InstallSessions =
    Rc<RefCell<Vec<(InstallRequest, InstallCancel, mpsc::Sender<UpdateInstall>)>>>;

#[derive(Clone, Copy, Debug)]
enum Dismisser {
    Cancel,
    Close,
    Escape,
    Backdrop,
}

const DISMISSERS: [Dismisser; 4] = [
    Dismisser::Cancel,
    Dismisser::Close,
    Dismisser::Escape,
    Dismisser::Backdrop,
];

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn find_link_named<'a>(tree: &'a Value, name: &str) -> Option<&'a Value> {
    view::all(tree, &|node| {
        node["role"] == "link" && view::text(node, "name") == name
    })
    .into_iter()
    .next()
}

fn all_text_names(tree: &Value) -> Vec<String> {
    view::all(tree, &|node| !view::text(node, "name").is_empty())
        .into_iter()
        .map(|node| view::text(node, "name").to_owned())
        .collect()
}

fn click_at(host: &mut Offscreen, x: f32, y: f32) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut focused = None;
    host.runtime().update(|_, tx| {
        focused = tx.focused().map(str::to_owned);
    });
    focused
}

fn focus_and_press(host: &mut Offscreen, key: &str, key_sym: Key) {
    let owned = key.to_owned();
    host.runtime()
        .update(move |_: &mut crate::App, tx| tx.focus(owned.clone(), true));
    idle(host);
    send_key(
        host,
        KeyEvent {
            key: key_sym,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
    idle(host);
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

fn attach_install_hook(host: &mut Offscreen) -> InstallSessions {
    let sessions: InstallSessions = Rc::new(RefCell::new(Vec::new()));
    let hook_sessions = Rc::clone(&sessions);
    host.app_mut().settings_dialog.updates.install_hook = Some(Rc::new(move |request, cancel| {
        let (tx, rx) = mpsc::channel();
        hook_sessions.borrow_mut().push((request, cancel, tx));
        rx
    }));
    sessions
}

fn open_dialog_directly(
    host: &mut Offscreen,
    release: ReleaseMetadata,
    install: InstallRequest,
    method: UpdateMethod,
    offer: UpdateOffer,
    opener: Option<String>,
) {
    host.runtime().update(move |app, tx| {
        open_release_tx(
            app,
            ReleaseOfferSpec {
                release,
                install,
                method,
                offer,
                opener,
            },
            tx,
        );
    });
    idle(host);
}

fn trigger_dismisser(host: &mut Offscreen, dismisser: Dismisser) {
    match dismisser {
        Dismisser::Cancel => click(host, CANCEL_KEY),
        Dismisser::Close => click(host, CLOSE_KEY),
        Dismisser::Escape => press(host, Key::Escape, Mods::default()),
        Dismisser::Backdrop => click_at(host, 5.0, 5.0),
    }
}

fn dialog_status(host: &Offscreen) -> String {
    let tree = host.tree();
    view::text(find_by_key(&tree, STATUS_KEY).expect("status"), "name").to_owned()
}

#[test]
fn sidebar_notice_opens_standalone_dialog_with_notes_links_and_restores_focus() {
    in_own_process(
        &format!(
            "{MODULE}::sidebar_notice_opens_standalone_dialog_with_notes_links_and_restores_focus"
        ),
        &[],
        || {
            let markdown = "<!-- auto generated -->\n\n## Highlights\n\n- Added [fast search](https://example.test/search) support";
            let (release, install) = sample_release("9.9.0", BuildKind::Stable, markdown);
            let expected_github_url = release.url.clone();

            set_test_method_override(Some(UpdateMethod::InPlace));
            set_test_check_hook(Some(Rc::new(move |_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                tx.send(UpdateCheck::Available {
                    release: release.clone(),
                    install: install.clone(),
                })
                .unwrap();
                rx
            })));

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("UI thread");
            let mut host = Offscreen::new(ui, settings);
            let opened_uris: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let uris_hook = Rc::clone(&opened_uris);
            host.app_mut().settings_dialog.updates.open_uri_hook = Some(Rc::new(move |uri| {
                uris_hook.borrow_mut().push(uri.to_owned());
            }));
            host.start(Initial::Plain(None));

            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), update_notice::KEY).is_some()
            }));

            // Click opens standalone dialog WITHOUT opening Settings.
            click(&mut host, update_notice::KEY);
            assert!(host.app().settings_dialog.updates.dialog_open());
            assert!(!host.app().settings_dialog.is_open());

            let tree = host.tree();
            let dialog = find_by_key(&tree, &format!("{DIALOG_KEY}-dialog")).expect("dialog");
            assert_eq!(
                view::text(dialog, "name"),
                rust_i18n::t!("Strata v%{value1} is available", value1 = "9.9.0")
            );
            let expected_sub = rust_i18n::t!(
                "Installed v%{value1}  →  Available v%{value2}",
                value1 = installed_version(),
                value2 = "9.9.0"
            );
            assert_eq!(
                view::text(find_by_key(&tree, SUBTITLE_KEY).expect("subtitle"), "name"),
                expected_sub
            );
            // Stable available offers omit the prerelease/chosen metadata card.
            assert!(find_by_key(&tree, DETAILS_KEY).is_none());

            let notes = find_by_key(&tree, NOTES_SCROLL_KEY).expect("notes scroll");
            let notes_text = all_text_names(notes).join("\n");
            assert!(notes_text.contains("Highlights"));
            assert!(!notes_text.contains("<!--"));

            // Inline Markdown link and GitHub link both activate through open_uri.
            let inline_link = find_link_named(notes, "fast search").expect("inline link");
            let inline_key = view::text(inline_link, "key").to_owned();
            click(&mut host, &inline_key);
            click(&mut host, GITHUB_LINK_KEY);
            assert_eq!(
                opened_uris.borrow().as_slice(),
                ["https://example.test/search", expected_github_url.as_str()]
            );

            // Escape closes the dialog and restores focus to sidebar-update-notice.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert_eq!(focused_key(&mut host).as_deref(), Some(update_notice::KEY));

            // Return and Space on sidebar-update-notice also open the standalone dialog.
            for key_sym in [Key::Enter, Key::Text(" ".into())] {
                focus_and_press(&mut host, update_notice::KEY, key_sym);
                assert!(host.app().settings_dialog.updates.dialog_open());
                assert!(!host.app().settings_dialog.is_open());
                press(&mut host, Key::Escape, Mods::default());
                assert!(!host.app().settings_dialog.updates.dialog_open());
                assert_eq!(focused_key(&mut host).as_deref(), Some(update_notice::KEY));
            }
        },
    );
}

#[test]
fn prerelease_and_chosen_offers_render_metadata_rows_and_empty_notes_placeholder() {
    hosted(
        MODULE,
        "prerelease_and_chosen_offers_render_metadata_rows_and_empty_notes_placeholder",
        |mut host| {
            // 1. Prerelease offer shows badge, all 4 metadata rows, and comment-only placeholder.
            let (mut rc, rc_install) = sample_release(
                "9.4.0-rc.2",
                BuildKind::Rc,
                "<!-- Release notes generated automatically -->\n",
            );
            rc.commit = Some("abc1234".to_owned());
            rc.published_at = Some("2026-09-07T12:00:00Z".to_owned());
            open_dialog_directly(
                &mut host,
                rc,
                rc_install,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );

            let tree = host.tree();
            let details = find_by_key(&tree, DETAILS_KEY).expect("prerelease details");
            let details_text = all_text_names(details).join("\n");
            assert!(details_text.contains(&tr("Channel")));
            assert!(details_text.contains(&BuildKind::Rc.localized_label()));
            assert!(details_text.contains(&tr("Tag")));
            assert!(details_text.contains("v9.4.0-rc.2"));
            assert!(details_text.contains(&tr("Commit")));
            assert!(details_text.contains("abc1234"));
            assert!(details_text.contains(&tr("Published")));
            assert!(details_text.contains(&release_date("2026-09-07T12:00:00Z")));

            let notes_text =
                all_text_names(find_by_key(&tree, NOTES_SCROLL_KEY).expect("notes")).join("\n");
            assert!(notes_text.contains(&tr("No release notes were provided for this release.")));
            assert!(!notes_text.contains("<!--"));
            press(&mut host, Key::Escape, Mods::default());

            // 2. Chosen stable release uses "Install Strata vX", "Selected vX", "Install release",
            //    shows metadata rows with "Unknown" fallbacks, and stacks cleanly over Settings.
            click(&mut host, "header-settings");
            assert!(host.app().settings_dialog.is_open());
            let (chosen, chosen_install) = sample_release("1.0.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                chosen,
                chosen_install,
                UpdateMethod::InPlace,
                UpdateOffer::Chosen,
                Some("settings-nav-updates".to_owned()),
            );

            let tree = host.tree();
            let dialog = find_by_key(&tree, &format!("{DIALOG_KEY}-dialog")).expect("dialog");
            assert_eq!(
                view::text(dialog, "name"),
                rust_i18n::t!("Install Strata v%{value1}", value1 = "1.0.0")
            );
            assert_eq!(
                view::text(find_by_key(&tree, SUBTITLE_KEY).expect("subtitle"), "name"),
                rust_i18n::t!(
                    "Installed v%{value1}  →  Selected v%{value2}",
                    value1 = installed_version(),
                    value2 = "1.0.0"
                )
            );
            assert_eq!(
                view::text(find_by_key(&tree, PRIMARY_KEY).expect("primary"), "name"),
                tr("Install release")
            );
            let details_text =
                all_text_names(find_by_key(&tree, DETAILS_KEY).expect("chosen details")).join("\n");
            assert!(details_text.contains(&tr("Unknown")));
            assert_eq!(
                view::text(find_by_key(&tree, STATUS_KEY).expect("status"), "name"),
                tr("Review the release notes before installing this release.")
            );

            // Escape closes ONLY the stacked update dialog, keeping Settings open and restoring focus.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("settings-nav-updates")
            );
        },
    );
}

#[test]
fn dismissing_during_download_cancels_and_holds_lock_until_installer_stops() {
    hosted(
        MODULE,
        "dismissing_during_download_cancels_and_holds_lock_until_installer_stops",
        |mut host| {
            let sessions = attach_install_hook(&mut host);

            for (idx, dismisser) in DISMISSERS.into_iter().enumerate() {
                assert!(!InstallLock::is_locked(), "{dismisser:?}: lock starts free");
                let (release, install) = sample_release("9.1.0", BuildKind::Stable, "");
                open_dialog_directly(
                    &mut host,
                    release,
                    install.clone(),
                    UpdateMethod::InPlace,
                    UpdateOffer::Available,
                    None,
                );

                click(&mut host, PRIMARY_KEY);
                assert_eq!(sessions.borrow().len(), idx + 1, "{dismisser:?}");
                assert_eq!(sessions.borrow()[idx].0, install, "{dismisser:?}");
                assert!(
                    InstallLock::is_locked(),
                    "{dismisser:?}: download holds lock"
                );
                let tree = host.tree();
                assert!(has_state(
                    find_by_key(&tree, PRIMARY_KEY).expect("primary"),
                    "disabled"
                ));
                assert!(find_by_key(&tree, PROGRESS_KEY).is_some());

                // Verify live downloading percentage + MB and Verifying updates before dismissing.
                if idx == 0 {
                    sessions.borrow()[idx]
                        .2
                        .send(UpdateInstall::Downloading {
                            downloaded: 524_288,
                            total: Some(1_048_576),
                        })
                        .unwrap();
                    assert!(host.run_until(PATIENCE, |h| dialog_status(h).contains("50%")));
                    sessions.borrow()[idx]
                        .2
                        .send(UpdateInstall::Verifying)
                        .unwrap();
                    assert!(host.run_until(PATIENCE, |h| {
                        dialog_status(h) == tr("Verifying update…")
                    }));
                }

                trigger_dismisser(&mut host, dismisser);
                assert!(
                    !host.app().settings_dialog.updates.dialog_open(),
                    "{dismisser:?}: dialog closes immediately"
                );
                assert!(
                    sessions.borrow()[idx].1.is_cancelled(),
                    "{dismisser:?}: cancel requested"
                );
                assert!(
                    InstallLock::is_locked(),
                    "{dismisser:?}: lock held until installer reports Cancelled"
                );

                sessions.borrow()[idx]
                    .2
                    .send(UpdateInstall::Cancelled)
                    .unwrap();
                assert!(
                    host.run_until(PATIENCE, |_| !InstallLock::is_locked()),
                    "{dismisser:?}: Cancelled releases lock"
                );
            }
        },
    );
}

#[test]
fn guard_rejection_and_install_failures_keep_dismissers_working() {
    hosted(
        MODULE,
        "guard_rejection_and_install_failures_keep_dismissers_working",
        |mut host| {
            let sessions = attach_install_hook(&mut host);

            // 1. Guard rejection when another install already holds InstallLock.
            let external_lock = InstallLock::try_acquire().expect("acquire external lock");
            let (release, install) = sample_release("9.2.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );
            click(&mut host, PRIMARY_KEY);
            assert!(sessions.borrow().is_empty());
            assert_eq!(
                dialog_status(&host),
                tr("Another install is already running — try again shortly.")
            );
            assert!(!has_state(
                find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                "disabled"
            ));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert!(InstallLock::is_locked(), "external lock stays held");
            drop(external_lock);

            // 2. Failed download releases lock, shows detail, and Close primary dismisses without retry.
            let (release, install) = sample_release("9.2.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );
            click(&mut host, PRIMARY_KEY);
            sessions.borrow()[0]
                .2
                .send(UpdateInstall::Failed("checksum".to_owned()))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| dialog_status(h).contains("checksum")));
            assert!(!InstallLock::is_locked());
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                    "name"
                ),
                tr("Close")
            );
            click(&mut host, PRIMARY_KEY);
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert_eq!(sessions.borrow().len(), 1, "Close does not retry install");

            // 3. Disconnected installer counts as a failure and releases the lock.
            let (release, install) = sample_release("9.2.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );
            click(&mut host, PRIMARY_KEY);
            sessions.borrow_mut().pop();
            assert!(host.run_until(PATIENCE, |h| {
                dialog_status(h) == tr("Couldn't install update")
            }));
            assert!(!InstallLock::is_locked());
            click(&mut host, CLOSE_KEY);
            assert!(!host.app().settings_dialog.updates.dialog_open());
        },
    );
}

#[test]
fn finalizing_and_committed_cancel_block_every_dismisser_until_completion() {
    hosted(
        MODULE,
        "finalizing_and_committed_cancel_block_every_dismisser_until_completion",
        |mut host| {
            let sessions = attach_install_hook(&mut host);
            let restarted = Arc::new(AtomicBool::new(false));
            let restarted_hook = Arc::clone(&restarted);
            host.app_mut().settings_dialog.updates.restart_hook = Some(Rc::new(move || {
                restarted_hook.store(true, Ordering::SeqCst);
            }));

            // 1. Explicit Finalizing event blocks Escape, Backdrop, and disables Cancel / hides X.
            let (release, install) = sample_release("9.3.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );
            click(&mut host, PRIMARY_KEY);
            assert!(sessions.borrow()[0].1.try_commit());
            sessions.borrow()[0]
                .2
                .send(UpdateInstall::Finalizing)
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| { dialog_status(h) == tr(FINALIZING_STATUS) }));

            let tree = host.tree();
            assert!(has_state(
                find_by_key(&tree, CANCEL_KEY).expect("cancel"),
                "disabled"
            ));
            assert!(
                find_by_key(&tree, CLOSE_KEY).is_none(),
                "close X hidden while finalizing"
            );
            press(&mut host, Key::Escape, Mods::default());
            click_at(&mut host, 5.0, 5.0);
            assert!(
                host.app().settings_dialog.updates.dialog_open(),
                "Escape and backdrop must be ignored while finalizing"
            );
            assert!(InstallLock::is_locked());

            // Installed unlocks every dismisser, releases lock, enables Restart now, and auto-restarts.
            sessions.borrow()[0]
                .2
                .send(UpdateInstall::Installed)
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), PRIMARY_KEY)
                    .is_some_and(|n| view::text(n, "name") == tr("Restart now"))
            }));
            assert!(!InstallLock::is_locked());
            assert!(find_by_key(&host.tree(), CLOSE_KEY).is_some());
            assert!(
                restarted.load(Ordering::SeqCst),
                "standalone update dialog auto-restarts on Installed"
            );
            assert!(shell::close_requested(host.app()));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.updates.dialog_open());

            // 2. Dismissing after commit() but before Finalizing arrives switches to Finalizing.
            let (release, install) = sample_release("9.3.1", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );
            click(&mut host, PRIMARY_KEY);
            assert!(sessions.borrow()[1].1.try_commit());
            press(&mut host, Key::Escape, Mods::default());

            assert!(
                host.app().settings_dialog.updates.dialog_open(),
                "committed install refuses cancel and stays open"
            );
            assert_eq!(dialog_status(&host), tr(FINALIZING_STATUS));
            assert!(!sessions.borrow()[1].1.is_cancelled());
            assert!(has_state(
                find_by_key(&host.tree(), CANCEL_KEY).expect("cancel"),
                "disabled"
            ));
            assert!(find_by_key(&host.tree(), CLOSE_KEY).is_none());

            sessions.borrow()[1]
                .2
                .send(UpdateInstall::Failed("disk full".to_owned()))
                .unwrap();
            assert!(host.run_until(PATIENCE, |_| !InstallLock::is_locked()));
            click(&mut host, CANCEL_KEY);
            assert!(!host.app().settings_dialog.updates.dialog_open());
        },
    );
}

#[test]
fn package_managed_methods_show_instructions_handle_retry_and_dismiss_on_success() {
    hosted(
        MODULE,
        "package_managed_methods_show_instructions_handle_retry_and_dismiss_on_success",
        |mut host| {
            // 1. Pacman shows system-update instructions and Close button dismisses.
            let (release, install) = sample_release("9.5.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::Pacman,
                UpdateOffer::Available,
                None,
            );
            assert_eq!(
                dialog_status(&host),
                tr(
                    "This installation is managed by pacman. Install it through a full system update."
                )
            );
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                    "name"
                ),
                tr("Close")
            );
            click(&mut host, PRIMARY_KEY);
            assert!(!host.app().settings_dialog.updates.dialog_open());

            // 2. Omarchy launch failure reports error, stays open, and lets primary retry to succeed.
            let attempts = Arc::new(AtomicUsize::new(0));
            let attempts_hook = Arc::clone(&attempts);
            host.app_mut().settings_dialog.updates.managed_launch_hook =
                Some(Rc::new(move |method| {
                    assert_eq!(method, UpdateMethod::Omarchy);
                    let n = attempts_hook.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        Err("Couldn't open Omarchy Update: No terminal emulator found".to_owned())
                    } else {
                        Ok(tr("Omarchy Update opened in your terminal."))
                    }
                }));

            let (release, install) = sample_release("9.5.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::Omarchy,
                UpdateOffer::Available,
                None,
            );
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                    "name"
                ),
                tr("Open Omarchy Update")
            );
            click(&mut host, PRIMARY_KEY);
            assert!(host.app().settings_dialog.updates.dialog_open());
            assert!(dialog_status(&host).contains("No terminal emulator"));
            assert!(!has_state(
                find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                "disabled"
            ));

            // Retry succeeds -> dialog dismisses.
            click(&mut host, PRIMARY_KEY);
            assert_eq!(attempts.load(Ordering::SeqCst), 2);
            assert!(!host.app().settings_dialog.updates.dialog_open());

            // 3. AUR with managed metadata shows ownership + instruction and View on AUR action.
            let managed: ManagedInstall = toml::from_str(
                "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"yay\"]\n",
            )
            .expect("managed install");
            host.app_mut().settings_dialog.updates.managed_override = Some(Some(managed));
            host.app_mut().settings_dialog.updates.managed_launch_hook = None;
            let opened_uris: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let uris_hook = Rc::clone(&opened_uris);
            host.app_mut().settings_dialog.updates.open_uri_hook = Some(Rc::new(move |uri| {
                uris_hook.borrow_mut().push(uri.to_owned());
            }));
            let (release, install) = sample_release("9.5.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut host,
                release,
                install,
                UpdateMethod::Aur,
                UpdateOffer::Available,
                None,
            );
            assert!(dialog_status(&host).contains("strata-bin"));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                    "name"
                ),
                tr("View on AUR")
            );
            click(&mut host, PRIMARY_KEY);
            assert_eq!(
                opened_uris.borrow().as_slice(),
                ["https://aur.archlinux.org/packages/strata-bin"]
            );
            assert!(!host.app().settings_dialog.updates.dialog_open());
        },
    );
}

#[test]
fn channel_change_withdraws_ineligible_offer_live_and_turns_primary_into_close() {
    hosted(
        MODULE,
        "channel_change_withdraws_ineligible_offer_live_and_turns_primary_into_close",
        |mut host| {
            let sessions = attach_install_hook(&mut host);
            let managed_launches = Arc::new(AtomicUsize::new(0));
            let managed_launches_hook = Arc::clone(&managed_launches);
            host.app_mut().settings_dialog.updates.managed_launch_hook = Some(Rc::new(move |_| {
                managed_launches_hook.fetch_add(1, Ordering::SeqCst);
                Ok(String::new())
            }));
            let managed: ManagedInstall = toml::from_str(
                "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"yay\"]\n",
            )
            .expect("managed install");
            host.app_mut().settings_dialog.updates.managed_override = Some(Some(managed));

            for (method, expected_ready_label) in [
                (UpdateMethod::InPlace, "Download update"),
                (UpdateMethod::Aur, "View on AUR"),
                (UpdateMethod::Omarchy, "Open Omarchy Update"),
            ] {
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|s| {
                        let _ = s.set_release_channel(Channel::Preview);
                    });
                });
                idle(&mut host);

                let (rc, rc_install) =
                    sample_release("9.6.0-rc.1", BuildKind::Rc, "- Preview feature");
                open_dialog_directly(
                    &mut host,
                    rc,
                    rc_install,
                    method,
                    UpdateOffer::Available,
                    None,
                );
                assert_eq!(
                    view::text(
                        find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                        "name"
                    ),
                    tr(expected_ready_label),
                    "{method:?}: ready label"
                );

                // Switching channel back to Stable while open withdraws the prerelease offer live.
                host.runtime().update(|app, _| {
                    shell::saved(app).change(|s| {
                        let _ = s.set_release_channel(Channel::Stable);
                    });
                });
                assert!(
                    host.run_until(PATIENCE, |h| dialog_status(h) == tr(WITHDRAWN_NOTICE)),
                    "{method:?}: withdrawal notice"
                );
                assert_eq!(
                    view::text(
                        find_by_key(&host.tree(), PRIMARY_KEY).expect("primary"),
                        "name"
                    ),
                    tr("Close"),
                    "{method:?}: primary flips to Close"
                );

                // Clicking the withdrawn Close button dismisses without installing or launching.
                click(&mut host, PRIMARY_KEY);
                assert!(
                    !host.app().settings_dialog.updates.dialog_open(),
                    "{method:?}: Close dismisses dialog"
                );
                assert!(
                    sessions.borrow().is_empty(),
                    "{method:?}: must not start in-place install"
                );
                assert_eq!(
                    managed_launches.load(Ordering::SeqCst),
                    0,
                    "{method:?}: must not launch package manager"
                );
            }
        },
    );
}

#[test]
fn dialog_auto_restart_respects_close_guards_and_keeps_restart_button_ready() {
    use strata_core::model::Location;

    use crate::{
        error_dialog,
        test_support::{fixture, held},
    };

    in_own_process(
        &format!(
            "{MODULE}::dialog_auto_restart_respects_close_guards_and_keeps_restart_button_ready"
        ),
        &[],
        || {
            let folder = fixture();
            let ui = UiThread::claim().expect("the UI thread");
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

            let sessions = attach_install_hook(&mut first);
            let restarts = Arc::new(AtomicUsize::new(0));
            let restarts_hook = Arc::clone(&restarts);
            first.app_mut().settings_dialog.updates.restart_hook = Some(Rc::new(move || {
                restarts_hook.fetch_add(1, Ordering::SeqCst);
            }));

            let (release, install) = sample_release("9.7.0", BuildKind::Stable, "");
            open_dialog_directly(
                &mut first,
                release,
                install,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );
            click(&mut first, PRIMARY_KEY);

            // Busy sibling blocks auto-restart when Installed arrives.
            second.runtime().update(|app, _| {
                held::busy(&app.browser, "todo.txt");
            });
            sessions.borrow()[0]
                .2
                .send(UpdateInstall::Installed)
                .unwrap();
            assert!(first.run_until(PATIENCE, |h| {
                matches!(
                    h.app()
                        .settings_dialog
                        .updates
                        .dialog
                        .active
                        .as_ref()
                        .map(|active| &active.phase),
                    Some(super::DialogPhase::Installed)
                )
            }));
            assert!(!InstallLock::is_locked());
            assert_eq!(restarts.load(Ordering::SeqCst), 0);
            assert!(!shell::close_requested(first.app()));
            assert!(!shell::close_requested(second.app()));
            assert!(error_dialog::shown_details(first.app()).is_some());

            // Dismiss refusal, clear busy sibling, and verify Restart now + Close X are ready.
            press(&mut first, Key::Escape, Mods::default());
            assert!(error_dialog::shown_details(first.app()).is_none());
            drop(second);
            assert_eq!(
                view::text(
                    find_by_key(&first.tree(), PRIMARY_KEY).expect("primary"),
                    "name"
                ),
                tr("Restart now")
            );
            assert!(find_by_key(&first.tree(), CLOSE_KEY).is_some());
            click(&mut first, PRIMARY_KEY);
            assert_eq!(restarts.load(Ordering::SeqCst), 1);
            assert!(shell::close_requested(first.app()));
        },
    );
}
