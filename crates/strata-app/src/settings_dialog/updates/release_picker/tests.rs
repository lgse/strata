// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc, sync::mpsc};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::installed_version,
    services::{
        BuildKind, Channel, InstallRequest, ManagedInstall, ReleaseChoice, ReleaseMetadata,
        UpdateInstall, UpdateMethod,
    },
};

use super::{POPOVER_KEY, RETRY_KEY, STATUS_KEY, TOGGLE_KEY, option_key};
use crate::{
    host::offscreen::Offscreen,
    settings_dialog::{
        PageId,
        tests::{click, has_state, press},
        updates::{
            dialog::{
                CANCEL_KEY, DETAILS_KEY, DIALOG_KEY, PRIMARY_KEY, STATUS_KEY as DIALOG_STATUS_KEY,
                SUBTITLE_KEY,
            },
            release_notes::release_date,
        },
    },
    shell,
    test_support::{
        PATIENCE, hosted, send_key,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::updates::release_picker::tests";

type ListRequests = Rc<RefCell<Vec<(Channel, mpsc::Sender<Result<Vec<ReleaseChoice>, String>>)>>>;
type CommitRequests = Rc<RefCell<Vec<(ReleaseMetadata, mpsc::Sender<ReleaseMetadata>)>>>;
type InstallRequests = Rc<RefCell<Vec<(InstallRequest, mpsc::Sender<UpdateInstall>)>>>;

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn all_text_names(tree: &Value) -> Vec<String> {
    view::all(tree, &|node| !view::text(node, "name").is_empty())
        .into_iter()
        .map(|node| view::text(node, "name").to_owned())
        .collect()
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut focused = None;
    host.runtime().update(|_, tx| {
        focused = tx.focused().map(str::to_owned);
    });
    focused
}

fn sample_choice(version: &str, kind: BuildKind) -> ReleaseChoice {
    ReleaseChoice {
        release: ReleaseMetadata {
            version: version.to_owned(),
            url: format!("https://github.com/lgse/strata/releases/tag/v{version}"),
            notes: String::new(),
            note_blocks: Vec::new(),
            kind,
            tag: format!("v{version}"),
            published_at: Some("2026-09-20T12:00:00Z".to_owned()),
            commit: None,
        },
        install: InstallRequest {
            tag: format!("v{version}"),
            asset_name: format!(
                "strata-{version}-{}-unknown-linux-gnu.tar.gz",
                std::env::consts::ARCH
            ),
            advertised_url: format!("http://127.0.0.1:9/{version}.tar.gz"),
        },
    }
}

fn attach_list_hook(host: &mut Offscreen) -> ListRequests {
    let requests: ListRequests = Rc::new(RefCell::new(Vec::new()));
    let hook = Rc::clone(&requests);
    host.app_mut()
        .settings_dialog
        .updates
        .release_picker
        .list_hook = Some(Rc::new(move |channel| {
        let (tx, rx) = mpsc::channel();
        hook.borrow_mut().push((channel, tx));
        rx
    }));
    requests
}

fn attach_commit_hook(host: &mut Offscreen) -> CommitRequests {
    let requests: CommitRequests = Rc::new(RefCell::new(Vec::new()));
    let hook = Rc::clone(&requests);
    host.app_mut()
        .settings_dialog
        .updates
        .release_picker
        .commit_hook = Some(Rc::new(move |release| {
        let (tx, rx) = mpsc::channel();
        hook.borrow_mut().push((release, tx));
        rx
    }));
    requests
}

fn attach_install_hook(host: &mut Offscreen) -> InstallRequests {
    let requests: InstallRequests = Rc::new(RefCell::new(Vec::new()));
    let hook = Rc::clone(&requests);
    host.app_mut().settings_dialog.updates.install_hook = Some(Rc::new(move |request, _| {
        let (tx, rx) = mpsc::channel();
        hook.borrow_mut().push((request, tx));
        rx
    }));
    requests
}

fn open_updates_in_place(host: &mut Offscreen) {
    host.app_mut().settings_dialog.updates.method = Some(UpdateMethod::InPlace);
    host.app_mut().settings_dialog.updates.managed_override = Some(None);
    click(host, "header-settings");
    click(host, "settings-nav-updates");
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
fn lazy_fetch_error_recovery_radio_state_and_channel_switching() {
    hosted(
        MODULE,
        "lazy_fetch_error_recovery_radio_state_and_channel_switching",
        |mut host| {
            let lists = attach_list_hook(&mut host);
            open_updates_in_place(&mut host);

            // Settings must not fetch releases before the picker menu opens.
            let installed = installed_version().to_string();
            let tree = host.tree();
            let toggle = find_by_key(&tree, TOGGLE_KEY).expect("picker toggle");
            assert_eq!(view::text(toggle, "name"), tr("Install a specific release"));
            assert_eq!(view::text(toggle, "description"), format!("v{installed}"));
            assert!(lists.borrow().is_empty());

            // 1. First open loads lazily and handles error + Retry button + disconnect + reopen retry.
            click(&mut host, TOGGLE_KEY);
            assert_eq!(lists.borrow().len(), 1);
            assert_eq!(lists.borrow()[0].0, Channel::Stable);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), STATUS_KEY).expect("loading status"),
                    "name"
                ),
                tr("Loading releases…")
            );

            lists.borrow()[0]
                .1
                .send(Err("GitHub API rate limit reached".to_owned()))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), STATUS_KEY).is_some_and(|n| {
                    view::text(n, "name").contains("GitHub API rate limit reached")
                })
            }));
            assert!(find_by_key(&host.tree(), RETRY_KEY).is_some());

            // Retry button starts a fresh fetch on the active channel.
            click(&mut host, RETRY_KEY);
            assert_eq!(lists.borrow().len(), 2);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), STATUS_KEY).expect("retrying status"),
                    "name"
                ),
                tr("Loading releases…")
            );

            // Disconnected worker reports generic failure; closing & reopening retries again.
            lists.borrow_mut().pop();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), STATUS_KEY)
                    .is_some_and(|n| view::text(n, "name") == tr("Couldn't load releases"))
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert!(find_by_key(&host.tree(), POPOVER_KEY).is_none());
            assert!(host.app().settings_dialog.is_open());

            click(&mut host, TOGGLE_KEY);
            assert_eq!(lists.borrow().len(), 2);

            // 2. Loaded options render version, kind + date, and radio checked state on installed version.
            lists.borrow()[1]
                .1
                .send(Ok(vec![
                    sample_choice(&installed, BuildKind::Stable),
                    sample_choice("0.4.0", BuildKind::Stable),
                ]))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), &option_key(1)).is_some()
            }));

            let tree = host.tree();
            let opt_installed = find_by_key(&tree, &option_key(0)).expect("installed option");
            let opt_older = find_by_key(&tree, &option_key(1)).expect("older option");
            assert_eq!(view::text(opt_installed, "name"), format!("v{installed}"));
            assert!(has_state(opt_installed, "checked"));
            assert_eq!(view::text(opt_older, "name"), "v0.4.0");
            assert!(!has_state(opt_older, "checked"));
            let expected_detail = format!(
                "{} · {}",
                BuildKind::Stable.localized_label(),
                release_date("2026-09-20T12:00:00Z")
            );
            assert_eq!(view::text(opt_older, "description"), expected_detail);

            // Reopening on the same channel reuses the cached list.
            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, TOGGLE_KEY);
            assert_eq!(lists.borrow().len(), 2, "cached channel list is reused");

            // 3. External channel switch while popover is open reloads immediately and shows empty state.
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    let _ = s.set_release_channel(Channel::Nightly);
                });
            });
            assert!(host.run_until(PATIENCE, |_| lists.borrow().len() == 3));
            assert_eq!(lists.borrow()[2].0, Channel::Nightly);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), STATUS_KEY).expect("reloading status"),
                    "name"
                ),
                tr("Loading releases…")
            );

            lists.borrow()[2].1.send(Ok(Vec::new())).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), STATUS_KEY).is_some_and(|n| {
                    view::text(n, "name") == tr("No releases are available on this channel.")
                })
            }));

            // 4. Switching channel while closed invalidates cache without eagerly fetching.
            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "settings-choice-release-channel-toggle");
            click(&mut host, "settings-choice-release-channel-opt-0");
            assert_eq!(
                lists.borrow().len(),
                3,
                "switching channel while picker is closed must not fetch eagerly"
            );

            // Opening fetches Stable, and a superseded request is discarded on channel switch.
            click(&mut host, TOGGLE_KEY);
            assert_eq!(lists.borrow().len(), 4);
            assert_eq!(lists.borrow()[3].0, Channel::Stable);
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    let _ = s.set_release_channel(Channel::Preview);
                });
            });
            assert!(host.run_until(PATIENCE, |_| lists.borrow().len() == 5));
            assert_eq!(lists.borrow()[4].0, Channel::Preview);
            // Send a stale result to the superseded Stable request (receiver already dropped).
            assert!(
                lists.borrow()[3]
                    .1
                    .send(Ok(vec![sample_choice("0.1.0", BuildKind::Stable)]))
                    .is_err()
            );
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), STATUS_KEY).expect("still loading preview"),
                    "name"
                ),
                tr("Loading releases…")
            );
        },
    );
}

#[test]
fn picking_release_resolves_commit_opens_chosen_dialog_stacked_over_settings_and_installs() {
    hosted(
        MODULE,
        "picking_release_resolves_commit_opens_chosen_dialog_stacked_over_settings_and_installs",
        |mut host| {
            let lists = attach_list_hook(&mut host);
            let commits = attach_commit_hook(&mut host);
            let installs = attach_install_hook(&mut host);
            open_updates_in_place(&mut host);

            let installed = installed_version().to_string();
            let older = sample_choice("0.4.0", BuildKind::Stable);

            click(&mut host, TOGGLE_KEY);
            lists.borrow()[0]
                .1
                .send(Ok(vec![
                    sample_choice(&installed, BuildKind::Stable),
                    older.clone(),
                ]))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), &option_key(1)).is_some()
            }));

            // Picking the already-installed version closes the menu without opening the dialog.
            click(&mut host, &option_key(0));
            assert!(find_by_key(&host.tree(), POPOVER_KEY).is_none());
            assert!(commits.borrow().is_empty());
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert_eq!(focused_key(&mut host).as_deref(), Some(TOGGLE_KEY));

            // Picking another release disables the picker until commit resolution completes.
            click(&mut host, TOGGLE_KEY);
            click(&mut host, &option_key(1));
            assert_eq!(commits.borrow().len(), 1);
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert!(has_state(
                find_by_key(&host.tree(), TOGGLE_KEY).expect("disabled picker"),
                "disabled"
            ));

            let mut resolved = commits.borrow()[0].0.clone();
            resolved.commit = Some("0123abcd".to_owned());
            commits.borrow()[0].1.send(resolved).unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                h.app().settings_dialog.updates.dialog_open()
            }));

            // Dialog stacks over Settings with Chosen copy, resolved commit, and Install release CTA.
            assert!(host.app().settings_dialog.is_open());
            assert!(
                !host
                    .app()
                    .settings_dialog
                    .updates
                    .release_picker
                    .is_resolving()
            );
            let tree = host.tree();
            let dialog = find_by_key(&tree, &format!("{DIALOG_KEY}-dialog")).expect("dialog");
            assert_eq!(
                view::text(dialog, "name"),
                rust_i18n::t!("Install Strata v%{value1}", value1 = "0.4.0")
            );
            assert_eq!(
                view::text(find_by_key(&tree, SUBTITLE_KEY).expect("subtitle"), "name"),
                rust_i18n::t!(
                    "Installed v%{value1}  →  Selected v%{value2}",
                    value1 = installed,
                    value2 = "0.4.0"
                )
            );
            let details_text =
                all_text_names(find_by_key(&tree, DETAILS_KEY).expect("details")).join("\n");
            assert!(details_text.contains("0123abcd"));
            assert_eq!(
                view::text(
                    find_by_key(&tree, DIALOG_STATUS_KEY).expect("dialog status"),
                    "name"
                ),
                tr("Review the release notes before installing this release.")
            );
            assert_eq!(
                view::text(find_by_key(&tree, PRIMARY_KEY).expect("primary"), "name"),
                tr("Install release")
            );
            assert!(installs.borrow().is_empty());

            // Confirming installs the exact chosen release and reports chosen-release installed text.
            click(&mut host, PRIMARY_KEY);
            assert_eq!(installs.borrow().len(), 1);
            assert_eq!(installs.borrow()[0].0, older.install);

            installs.borrow()[0]
                .1
                .send(UpdateInstall::Installed)
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), DIALOG_STATUS_KEY).is_some_and(|n| {
                    view::text(n, "name") == tr("Release installed — restart to apply")
                })
            }));
        },
    );
}

#[test]
fn cancelling_dialog_restores_picker_focus_and_closing_settings_cancels_pending_resolve() {
    hosted(
        MODULE,
        "cancelling_dialog_restores_picker_focus_and_closing_settings_cancels_pending_resolve",
        |mut host| {
            let lists = attach_list_hook(&mut host);
            let commits = attach_commit_hook(&mut host);
            open_updates_in_place(&mut host);

            click(&mut host, TOGGLE_KEY);
            lists.borrow()[0]
                .1
                .send(Ok(vec![sample_choice("0.4.0", BuildKind::Stable)]))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), &option_key(0)).is_some()
            }));

            // Disconnected commit resolver falls back to original release metadata and still opens dialog.
            click(&mut host, &option_key(0));
            assert_eq!(commits.borrow().len(), 1);
            commits.borrow_mut().pop();
            assert!(host.run_until(PATIENCE, |h| {
                h.app().settings_dialog.updates.dialog_open()
            }));

            // Clicking Cancel closes only the update dialog and returns focus to the picker button.
            click(&mut host, CANCEL_KEY);
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(focused_key(&mut host).as_deref(), Some(TOGGLE_KEY));

            // Closing Settings while commit resolution is in flight cancels it cleanly.
            click(&mut host, TOGGLE_KEY);
            click(&mut host, &option_key(0));
            assert_eq!(commits.borrow().len(), 1);
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert!(
                commits.borrow()[0]
                    .1
                    .send(commits.borrow()[0].0.clone())
                    .is_err(),
                "closing Settings must drop pending commit receiver"
            );
            host.runtime().frame(0.1);
            assert!(
                !host.app().settings_dialog.updates.dialog_open(),
                "stray update dialog must not open after Settings closed"
            );
        },
    );
}

#[test]
fn keyboard_navigation_moves_between_release_options_and_escape_returns_focus() {
    hosted(
        MODULE,
        "keyboard_navigation_moves_between_release_options_and_escape_returns_focus",
        |mut host| {
            let lists = attach_list_hook(&mut host);
            open_updates_in_place(&mut host);

            click(&mut host, TOGGLE_KEY);
            lists.borrow()[0]
                .1
                .send(Ok(vec![
                    sample_choice("0.5.0", BuildKind::Stable),
                    sample_choice("0.4.0", BuildKind::Stable),
                    sample_choice("0.3.0", BuildKind::Stable),
                ]))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), &option_key(2)).is_some()
            }));
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(option_key(0).as_str())
            );

            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(option_key(1).as_str())
            );

            press(&mut host, Key::End, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(option_key(2).as_str())
            );

            press(&mut host, Key::Home, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(option_key(0).as_str())
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(find_by_key(&host.tree(), POPOVER_KEY).is_none());
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(focused_key(&mut host).as_deref(), Some(TOGGLE_KEY));
        },
    );
}

#[test]
fn release_picker_visibility_and_search_navigation_require_in_place_method() {
    hosted(
        MODULE,
        "release_picker_visibility_and_search_navigation_require_in_place_method",
        |mut host| {
            // 1. In-place install: searching from General navigates to Updates and isolates the picker row.
            host.app_mut().settings_dialog.updates.method = Some(UpdateMethod::InPlace);
            host.app_mut().settings_dialog.updates.managed_override = Some(None);
            click(&mut host, "header-settings");
            assert_eq!(host.app().settings_dialog.page, PageId::General);

            set_settings_search(&mut host, "Install a specific release");
            assert_eq!(host.app().settings_dialog.page, PageId::Updates);
            let tree = host.tree();
            assert!(find_by_key(&tree, TOGGLE_KEY).is_some());
            assert!(find_by_key(&tree, "settings-switch-auto-updates").is_none());
            assert!(find_by_key(&tree, "settings-choice-release-channel-toggle").is_none());

            // 2. Package-managed methods hide the picker row and exclude it from Settings search.
            let managed: ManagedInstall = toml::from_str(
                "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"yay\"]\n",
            )
            .expect("managed install");
            for (method, managed_val) in [
                (UpdateMethod::Pacman, None),
                (UpdateMethod::Omarchy, None),
                (UpdateMethod::Aur, Some(managed)),
            ] {
                {
                    let updates = &mut host.app_mut().settings_dialog.updates;
                    updates.method = Some(method);
                    updates.managed_override = Some(managed_val);
                }
                set_settings_search(&mut host, "rollback");
                assert!(
                    host.app().settings_dialog.search.no_results(),
                    "{method:?}: rollback must not match outside InPlace"
                );
                set_settings_search(&mut host, "");
                click(&mut host, "settings-nav-updates");
                assert!(
                    find_by_key(&host.tree(), TOGGLE_KEY).is_none(),
                    "{method:?}: release picker row must be hidden"
                );
            }
        },
    );
}

#[test]
fn structural_aliases_navigate_and_dismiss_release_picker_popover() {
    hosted(
        MODULE,
        "structural_aliases_navigate_and_dismiss_release_picker_popover",
        |mut host| {
            use strata_desktop::keys::{
                Binding, Key as DesktopKey, Map,
                bindings::{DOWN, ESCAPE},
            };

            let lists = attach_list_hook(&mut host);
            open_updates_in_place(&mut host);

            host.runtime().update(|app, _| {
                shell::saved(app).change(|settings| {
                    settings.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        DOWN,
                        vec![
                            Binding::plain(DesktopKey::Down),
                            Binding::plain(DesktopKey::j),
                            Binding::ctrl(DesktopKey::j),
                        ],
                    );
                });
            });
            idle(&mut host);

            click(&mut host, TOGGLE_KEY);
            lists.borrow()[0]
                .1
                .send(Ok(vec![
                    sample_choice("1.2.2", BuildKind::Stable),
                    sample_choice("1.2.1", BuildKind::Stable),
                ]))
                .unwrap();
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), &option_key(1)).is_some()
            }));

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('j'), ctrl);
            let first = focused_key(&mut host);
            press(&mut host, Key::Command('j'), ctrl);
            let second = focused_key(&mut host);
            assert_ne!(
                second, first,
                "Ctrl+J (down alias) navigates options inside the release picker modal"
            );

            press(&mut host, Key::Command('['), ctrl);
            assert!(
                find_by_key(&host.tree(), POPOVER_KEY).is_none(),
                "Ctrl+[ (escape alias) dismisses the release picker popover"
            );
            assert!(
                host.app().settings_dialog.is_open(),
                "dismissing release picker popover keeps Settings open"
            );
        },
    );
}

#[test]
fn down_on_focused_release_picker_trigger_opens_popover() {
    hosted(
        MODULE,
        "down_on_focused_release_picker_trigger_opens_popover",
        |mut host| {
            let _lists = attach_list_hook(&mut host);
            open_updates_in_place(&mut host);

            host.runtime().update(|_, tx| tx.focus(TOGGLE_KEY, true));
            idle(&mut host);

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            press(&mut host, Key::Down, ctrl);
            assert!(
                !host.app().settings_dialog.updates.release_picker.open,
                "Ctrl+Down must not open release picker popover"
            );

            press(&mut host, Key::Down, Mods::default());
            assert!(
                host.app().settings_dialog.updates.release_picker.open,
                "unmodified Down on focused release picker trigger opens popover"
            );
            assert!(find_by_key(&host.tree(), POPOVER_KEY).is_some());
        },
    );
}
