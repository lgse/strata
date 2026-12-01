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
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::RELEASE_TAG,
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
        CURRENT_NOTES_GITHUB_KEY, CURRENT_NOTES_TOGGLE_KEY, MANAGED_BANNER_KEY, NOTES_CARD_KEY,
        STATUS_LINK_KEY, STATUS_TEXT_KEY,
    },
};
use crate::{
    host::offscreen::Offscreen,
    settings_dialog::{
        PageId,
        tests::{click, has_state, press, type_text},
    },
    shell,
    startup::{self, UiThread},
    terminal::OMARCHY_PRESENTATION_LAUNCHER,
    test_support::{
        PATIENCE, hosted, in_own_process,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::updates::tests";
const CHANNEL_KEY: &str = "settings-choice-release-channel-toggle";

type CheckCalls = Rc<RefCell<Vec<(Channel, UpdateMethod, bool, mpsc::Sender<UpdateCheck>)>>>;
type InstallSessions = Rc<RefCell<Vec<(InstallCancel, mpsc::Sender<UpdateInstall>)>>>;
type NotesCalls = Rc<RefCell<Vec<(&'static str, mpsc::Sender<ReleaseNotes>)>>>;
type MethodCbs = Rc<RefCell<Vec<Box<dyn FnOnce(UpdateMethod)>>>>;
type ManagedLaunches = Rc<RefCell<Vec<(UpdateMethod, Box<dyn FnOnce(Result<String, String>)>)>>>;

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

fn disabled(h: &Offscreen, key: &str) -> bool {
    has_state(find(&h.tree(), key).unwrap(), "disabled")
}

fn label(h: &Offscreen, key: &str) -> String {
    view::text(find(&h.tree(), key).unwrap(), "name").to_owned()
}

fn all_text(node: &Value) -> String {
    view::all(node, &|n| !view::text(n, "name").is_empty())
        .into_iter()
        .map(|n| view::text(n, "name"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn open_updates(h: &mut Offscreen) {
    h.app_mut().settings_dialog.updates.method = Some(UpdateMethod::InPlace);
    click(h, "header-settings");
    click(h, "settings-nav-updates");
}

fn release(version: &str, kind: BuildKind, notes: &str) -> (ReleaseMetadata, InstallRequest) {
    let tag = format!("v{version}");
    (
        ReleaseMetadata {
            version: version.into(),
            url: format!("https://github.com/lgse/strata/releases/tag/{tag}"),
            notes: notes.into(),
            note_blocks: Vec::new(),
            kind,
            tag: tag.clone(),
            published_at: None,
            commit: None,
        },
        InstallRequest {
            tag,
            asset_name: format!("strata-{version}-x86_64.tar.gz"),
            advertised_url: format!("https://example.test/{version}.tar.gz"),
        },
    )
}

fn hook_checks(h: &mut Offscreen) -> CheckCalls {
    let calls: CheckCalls = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&calls);
    h.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(move |ch, _, m, force| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((ch, m, force, tx));
        rx
    }));
    calls
}

fn hook_installs(h: &mut Offscreen) -> InstallSessions {
    let sessions: InstallSessions = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&sessions);
    h.app_mut().settings_dialog.updates.install_hook = Some(Rc::new(move |_, cancel| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((cancel, tx));
        rx
    }));
    sessions
}

fn hook_uris(h: &mut Offscreen) -> Rc<RefCell<Vec<String>>> {
    let uris = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&uris);
    h.app_mut().settings_dialog.updates.open_uri_hook =
        Some(Rc::new(move |u| cap.borrow_mut().push(u.to_owned())));
    uris
}

fn set_search(h: &mut Offscreen, q: &str) {
    click(h, "settings-search-field");
    press(
        h,
        Key::Command('a'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    press(h, Key::Backspace, Mods::default());
    if !q.is_empty() {
        type_text(h, q);
    }
    h.runtime().frame(0.05);
    idle(h);
}

fn write_stub(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, body).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn write_logger(dir: &Path, name: &str, log: &Path) -> PathBuf {
    write_stub(
        dir,
        name,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 0\n",
            log.display()
        ),
    )
}

fn logged(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .map(|c| c.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

fn send_avail(tx: &mpsc::Sender<UpdateCheck>, ver: &str, kind: BuildKind, notes: &str) -> String {
    let (rel, inst) = release(ver, kind, notes);
    let url = rel.url.clone();
    let _ = tx.send(UpdateCheck::Available {
        release: rel,
        install: inst,
    });
    url
}

fn is_available(h: &Offscreen) -> bool {
    matches!(
        h.app().settings_dialog.updates.phase,
        UpdatePhase::Available { .. }
    )
}

#[test]
fn channel_and_status_helpers_match_expected_rules() {
    for (ch, m, want) in [
        (Channel::Nightly, UpdateMethod::InPlace, Channel::Nightly),
        (Channel::Preview, UpdateMethod::Aur, Channel::Preview),
        (Channel::Nightly, UpdateMethod::Omarchy, Channel::Stable),
        (Channel::Preview, UpdateMethod::Pacman, Channel::Stable),
    ] {
        assert_eq!(effective_update_channel(ch, m), want);
    }
    for (ch, kind, ok) in [
        (Channel::Stable, BuildKind::Stable, true),
        (Channel::Stable, BuildKind::Rc, false),
        (Channel::Preview, BuildKind::Rc, true),
        (Channel::Preview, BuildKind::Nightly, false),
        (Channel::Nightly, BuildKind::Nightly, true),
    ] {
        assert_eq!(offer_still_eligible(ch, kind), ok);
    }
    let v = Version::parse("2.0.0").unwrap();
    assert_eq!(
        installed_version_status(&v, BuildKind::Stable, UpdateMethod::InPlace, None),
        "Version 2.0.0"
    );
    assert!(
        installed_version_status(&v, BuildKind::Rc, UpdateMethod::Pacman, None)
            .contains("Managed by pacman")
    );
    assert_eq!(
        split_anchor(
            "Update: <a href=\"https://ex.com\">v2.1</a> · tail",
            "https://ex.com"
        ),
        Some(("Update: ", "v2.1", " · tail"))
    );
    let managed: ManagedInstall =
        toml::from_str("manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n")
            .unwrap();
    assert!(!show_release_channel(None, None) && show_release_channel(None, Some(&managed)));
    assert!(show_release_channel(Some(UpdateMethod::InPlace), None));
    for m in [
        UpdateMethod::Omarchy,
        UpdateMethod::Pacman,
        UpdateMethod::Aur,
    ] {
        assert!(
            !show_release_channel(Some(m), None) && show_release_channel(Some(m), Some(&managed))
        );
    }
}

#[test]
fn check_transitions_superseded_cancellation_and_compact_nav_badge() {
    run(
        "check_transitions_superseded_cancellation_and_compact_nav_badge",
        |mut host| {
            open_updates(&mut host);
            host.app_mut().settings_dialog.updates.managed_override = Some(None);
            let calls = hook_checks(&mut host);
            let uris = hook_uris(&mut host);

            // Checking -> UpToDate persists across reopen; Failed opens GitHub link.
            click(&mut host, ACTION_BUTTON_KEY);
            assert!(disabled(&host, ACTION_BUTTON_KEY));
            calls
                .borrow()
                .last()
                .unwrap()
                .3
                .send(UpdateCheck::UpToDate)
                .unwrap();
            wait(&mut host, |h| {
                matches!(h.app().settings_dialog.updates.phase, UpdatePhase::UpToDate)
            });
            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "header-settings");
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::UpToDate
            ));

            click(&mut host, ACTION_BUTTON_KEY);
            calls
                .borrow()
                .last()
                .unwrap()
                .3
                .send(UpdateCheck::Failed("offline".into()))
                .unwrap();
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::CheckFailed { .. }
                )
            });
            click(&mut host, STATUS_LINK_KEY);
            assert_eq!(
                uris.borrow().last().map(String::as_str),
                Some("https://github.com/lgse/strata/releases/latest")
            );

            // Superseded check discarded on channel switch; Available shows notes & compact rail badge.
            click(&mut host, ACTION_BUTTON_KEY);
            let stale = calls.borrow().len() - 1;
            click(&mut host, CHANNEL_KEY);
            click(&mut host, "settings-choice-release-channel-opt-1");
            assert_eq!(
                (
                    calls.borrow().last().unwrap().0,
                    calls.borrow().last().unwrap().2
                ),
                (Channel::Preview, false)
            );
            send_avail(&calls.borrow()[stale].3, "8.0.0", BuildKind::Stable, "");
            host.runtime().frame(0.1);
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Checking { .. }
            ));

            let url = send_avail(
                &calls.borrow().last().unwrap().3,
                "9.9.9",
                BuildKind::Stable,
                "- Fast",
            );
            wait(&mut host, is_available);
            assert!(has(&host, NOTES_CARD_KEY));
            click(&mut host, STATUS_LINK_KEY);
            assert_eq!(uris.borrow().last().map(String::as_str), Some(url.as_str()));

            let has_badge = |h: &mut Offscreen| {
                h.runtime()
                    .elements()
                    .into_iter()
                    .any(|e| e.key.as_deref() == Some("settings-nav-updates-badge"))
            };
            assert!(has_badge(&mut host));
            host.runtime().set_viewport((600.0, 640.0), 1.0);
            host.runtime().frame(0.016);
            host.runtime().frame(0.016);
            while host.turn() {}
            assert!(has_badge(&mut host));

            // Auto-updates toggle & Escape reset Checking to Idle.
            host.runtime().set_viewport((1280.0, 800.0), 1.0);
            idle(&mut host);
            click(&mut host, "settings-switch-auto-updates");
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Idle
            ));
            click(&mut host, "settings-switch-auto-updates");
            assert!(!calls.borrow().last().unwrap().2);
            press(&mut host, Key::Escape, Mods::default());
            assert!(matches!(
                host.app().settings_dialog.updates.phase,
                UpdatePhase::Idle
            ));
        },
    );
}

#[test]
fn in_place_install_cancel_ineligible_offer_and_background_restart() {
    run(
        "in_place_install_cancel_ineligible_offer_and_background_restart",
        |mut host| {
            open_updates(&mut host);
            let checks = hook_checks(&mut host);
            let installs = hook_installs(&mut host);
            let restarts = Arc::new(AtomicUsize::new(0));
            let rh = Arc::clone(&restarts);
            host.app_mut().settings_dialog.updates.restart_hook =
                Some(Rc::new(move || _ = rh.fetch_add(1, Ordering::SeqCst)));

            let offer = |h: &mut Offscreen, ver: &str, kind: BuildKind| {
                click(h, ACTION_BUTTON_KEY);
                send_avail(&checks.borrow().last().unwrap().3, ver, kind, "");
                wait(h, is_available);
            };

            // 1. Download -> Cancel -> Cancelled; Failure resets CTA.
            offer(&mut host, "9.1.0", BuildKind::Stable);
            click(&mut host, ACTION_BUTTON_KEY);
            installs.borrow()[0]
                .1
                .send(UpdateInstall::Downloading {
                    downloaded: 50,
                    total: Some(100),
                })
                .unwrap();
            wait(&mut host, |h| label(h, STATUS_TEXT_KEY).contains("50%"));
            click(&mut host, ACTION_BUTTON_KEY);
            assert!(installs.borrow()[0].0.is_cancelled());
            installs.borrow()[0]
                .1
                .send(UpdateInstall::Cancelled)
                .unwrap();
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::InstallCancelled
                )
            });

            offer(&mut host, "9.1.0", BuildKind::Stable);
            click(&mut host, ACTION_BUTTON_KEY);
            installs.borrow()[1]
                .1
                .send(UpdateInstall::Failed("disk full".into()))
                .unwrap();
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::InstallFailed { .. }
                )
            });
            assert!(
                label(&host, STATUS_TEXT_KEY).contains("disk full")
                    && label(&host, ACTION_BUTTON_KEY) == tr("Check now")
            );

            // 2. Cached RC offer becomes ineligible after channel reverts to Stable: clicking Install re-checks.
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Preview))
            });
            offer(&mut host, "9.3.0-rc.1", BuildKind::Rc);
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Stable))
            });
            let (ib, cb) = (installs.borrow().len(), checks.borrow().len());
            click(&mut host, ACTION_BUTTON_KEY);
            assert_eq!(
                (installs.borrow().len(), checks.borrow().len()),
                (ib, cb + 1)
            );

            // 3. Finalizing disables CTA; closing Settings mid-download still auto-restarts on Installed.
            send_avail(
                &checks.borrow().last().unwrap().3,
                "9.2.0",
                BuildKind::Stable,
                "",
            );
            wait(&mut host, is_available);
            click(&mut host, ACTION_BUTTON_KEY);
            let tx = &installs.borrow()[2].1;
            tx.send(UpdateInstall::Finalizing).unwrap();
            wait(&mut host, |h| disabled(h, ACTION_BUTTON_KEY));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            tx.send(UpdateInstall::Installed).unwrap();
            wait(&mut host, |_| restarts.load(Ordering::SeqCst) == 1);
            assert!(shell::close_requested(host.app()));
        },
    );
}

#[test]
fn release_notes_markdown_links_placeholder_and_installed_expander_lifecycle() {
    run(
        "release_notes_markdown_links_placeholder_and_installed_expander_lifecycle",
        |mut host| {
            let uris = hook_uris(&mut host);
            let fetches: NotesCalls = Rc::new(RefCell::new(Vec::new()));
            let fch = Rc::clone(&fetches);
            host.app_mut().settings_dialog.updates.release_notes_hook = Some(Rc::new(move |tag| {
                let (tx, rx) = mpsc::channel();
                fch.borrow_mut().push((tag, tx));
                rx
            }));
            let checks = hook_checks(&mut host);
            open_updates(&mut host);

            // 1. Structured Markdown notes: comment stripped, no truncation, roles & link activation.
            let tail = "z".repeat(750);
            let md = format!(
                "<!-- gen -->\n\n## [Overview](https://ex.test/o)\n\nRead [guide](https://ex.test/g) and `strata`.\n\n\
             - Added search\n- {tail}\n\n```\ncargo test\n```\n\n---"
            );
            let (mut rel, inst) = release("9.8.0-rc.1", BuildKind::Rc, &md);
            rel.published_at = Some("2026-09-07T12:00:00Z".into());
            let gh = rel.url.clone();
            click(&mut host, ACTION_BUTTON_KEY);
            checks.borrow()[0]
                .3
                .send(UpdateCheck::Available {
                    release: rel,
                    install: inst,
                })
                .unwrap();
            wait(&mut host, is_available);

            let tree = host.tree();
            let card = find(&tree, NOTES_CARD_KEY).unwrap();
            let joined = all_text(card);
            assert!(
                !joined.contains("<!--")
                    && joined.contains(&BuildKind::Rc.localized_label())
                    && joined.contains(&tail)
            );
            assert!(joined.contains(&format!(
                "2 changes · published {}",
                release_date("2026-09-07T12:00:00Z")
            )));
            for role in ["heading", "list-item", "code"] {
                assert!(
                    !view::all(card, &|n| n["role"] == role).is_empty(),
                    "{role}"
                );
            }
            let k1 = view::text(
                view::all(card, &|n| {
                    n["role"] == "link" && view::text(n, "name") == "Overview"
                })[0],
                "key",
            )
            .to_owned();
            click(&mut host, &k1);
            click(&mut host, AVAILABLE_NOTES_GITHUB_KEY);
            assert_eq!(uris.borrow().as_slice(), ["https://ex.test/o", gh.as_str()]);

            // 2. Comment-only available notes render placeholder card.
            host.app_mut().settings_dialog.updates.phase = UpdatePhase::Idle;
            idle(&mut host);
            click(&mut host, ACTION_BUTTON_KEY);
            send_avail(
                &checks.borrow().last().unwrap().3,
                "9.9.0",
                BuildKind::Stable,
                "<!-- auto -->\n",
            );
            wait(&mut host, is_available);
            let joined = all_text(find(&host.tree(), NOTES_CARD_KEY).unwrap());
            assert!(
                joined.contains(&tr("No release notes were provided for this release."))
                    && !joined.contains("<!--")
            );

            // 3. Installed notes expander: lazy, close cancels, Failed retries, Unavailable caches until reopen, Found renders.
            assert!(fetches.borrow().is_empty() && !has(&host, CURRENT_NOTES_BODY_KEY));
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            assert_eq!(
                (fetches.borrow().len(), fetches.borrow()[0].0),
                (1, RELEASE_TAG)
            );
            press(&mut host, Key::Escape, Mods::default());
            let _ = fetches.borrow()[0].1.send(ReleaseNotes::Found(
                release("0.0.1", BuildKind::Stable, "- Stale").0,
            ));
            click(&mut host, "header-settings");
            assert!(matches!(
                host.app().settings_dialog.updates.current_notes,
                CurrentNotesState::Idle
            ));

            let tag_url = format!("https://github.com/lgse/strata/releases/tag/{RELEASE_TAG}");
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            fetches.borrow()[1]
                .1
                .send(ReleaseNotes::Failed {
                    message: "offline".into(),
                    url: tag_url.clone(),
                })
                .unwrap();
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.current_notes,
                    CurrentNotesState::Failed { .. }
                )
            });
            click(&mut host, CURRENT_NOTES_GITHUB_KEY);
            assert_eq!(
                uris.borrow().last().map(String::as_str),
                Some(tag_url.as_str())
            );

            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            fetches.borrow()[2]
                .1
                .send(ReleaseNotes::Unavailable { url: tag_url })
                .unwrap();
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.current_notes,
                    CurrentNotesState::Unavailable { .. }
                )
            });
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            assert_eq!(fetches.borrow().len(), 3);

            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "header-settings");
            click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
            let found = release(
                "2.5.0",
                BuildKind::Stable,
                "<!-- a -->\n## New\n\n- [log](https://ex.test/log)",
            )
            .0;
            fetches.borrow()[3]
                .1
                .send(ReleaseNotes::Found(found))
                .unwrap();
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.current_notes,
                    CurrentNotesState::Loaded(_)
                )
            });
            let tree = host.tree();
            let body = find(&tree, CURRENT_NOTES_BODY_KEY).unwrap();
            let lk = view::text(
                view::all(body, &|n| {
                    n["role"] == "link" && view::text(n, "name") == "log"
                })[0],
                "key",
            )
            .to_owned();
            click(&mut host, &lk);
            assert_eq!(
                uris.borrow().last().map(String::as_str),
                Some("https://ex.test/log")
            );
        },
    );
}

#[test]
fn release_channel_gating_and_deferred_method_detection() {
    run(
        "release_channel_gating_and_deferred_method_detection",
        |mut host| {
            let cbs: MethodCbs = Rc::new(RefCell::new(Vec::new()));
            let cap = Rc::clone(&cbs);
            coordinator::set_test_method_resolve_hook(Some(Rc::new(move |cb| {
                cap.borrow_mut().push(cb)
            })));
            let checks = hook_checks(&mut host);
            host.app_mut().settings_dialog.updates.managed_override = Some(None);
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.check_for_updates = false;
                    let _ = s.set_release_channel(Channel::Nightly);
                });
            });

            // 1. Pending method hides channel & defers auto-update check; Escape cancels cleanly.
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            assert!(!has(&host, CHANNEL_KEY) && cbs.borrow().len() == 1);
            click(&mut host, "settings-switch-auto-updates");
            assert!(checks.borrow().is_empty() && coordinator::is_check_in_flight());
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                matches!(host.app().settings_dialog.updates.phase, UpdatePhase::Idle)
                    && !coordinator::is_check_in_flight()
            );

            // 2. Check now before detection dedupes and dispatches resolved Omarchy on Stable.
            click(&mut host, "header-settings");
            click(&mut host, ACTION_BUTTON_KEY);
            host.runtime().update(on_action_press);
            assert!(checks.borrow().is_empty() && disabled(&host, ACTION_BUTTON_KEY));
            cbs.borrow_mut().pop().unwrap()(UpdateMethod::Omarchy);
            wait(&mut host, |_| checks.borrow().len() == 1);
            assert_eq!(
                (
                    checks.borrow()[0].0,
                    checks.borrow()[0].1,
                    checks.borrow()[0].2
                ),
                (Channel::Stable, UpdateMethod::Omarchy, true)
            );
            send_avail(&checks.borrow()[0].3, "9.6.0", BuildKind::Stable, "");
            wait(&mut host, |h| {
                matches!(
                    h.app().settings_dialog.updates.phase,
                    UpdatePhase::Available {
                        method: UpdateMethod::Omarchy,
                        ..
                    }
                )
            });
            assert_eq!(label(&host, ACTION_BUTTON_KEY), tr("Open Omarchy Update"));

            // 3. Channel row gates on markerless vs marker installs; switching to markerless closes open choice.
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::InPlace, None);
            idle(&mut host);
            click(&mut host, CHANNEL_KEY);
            assert_eq!(
                host.app().settings_dialog.open_choice,
                Some("release-channel")
            );
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::Pacman, None);
            idle(&mut host);
            assert!(host.app().settings_dialog.open_choice.is_none() && !has(&host, CHANNEL_KEY));

            let managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .unwrap();
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::Omarchy, Some(managed));
            set_search(&mut host, "Release channel");
            assert_eq!(host.app().settings_dialog.page, PageId::Updates);
            assert!(disabled(&host, CHANNEL_KEY));
        },
    );
}

#[test]
fn managed_install_banner_launch_and_duplicate_click_suppression() {
    run(
        "managed_install_banner_launch_and_duplicate_click_suppression",
        |mut host| {
            let launches: ManagedLaunches = Rc::new(RefCell::new(Vec::new()));
            let cap = Rc::clone(&launches);
            host.app_mut()
                .settings_dialog
                .updates
                .managed_launch_async_hook =
                Some(Rc::new(move |m, done| cap.borrow_mut().push((m, done))));
            host.app_mut().settings_dialog.updates.check_hook = Some(Rc::new(|_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                send_avail(&tx, "9.2.0", BuildKind::Stable, "");
                rx
            }));

            let omarchy: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .unwrap();
            let aur = std::thread::spawn(|| {
                let m: ManagedInstall = toml::from_str(
                    "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"sh\"]\n",
                )
                .unwrap();
                m.find_installed_aur_helper();
                m
            })
            .join()
            .unwrap();

            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::Omarchy, Some(omarchy.clone()));
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            assert!(has(&host, MANAGED_BANNER_KEY) && disabled(&host, CHANNEL_KEY));

            for (method, btn_label, managed) in [
                (UpdateMethod::Omarchy, "Open Omarchy Update", omarchy),
                (UpdateMethod::Aur, "Open AUR Update", aur),
            ] {
                let u = &mut host.app_mut().settings_dialog.updates;
                u.set_test_install(method, Some(managed));
                u.phase = UpdatePhase::Idle;
                idle(&mut host);
                click(&mut host, ACTION_BUTTON_KEY);
                wait(
                    &mut host,
                    |h| matches!(h.app().settings_dialog.updates.phase, UpdatePhase::Available { method: m, .. } if m == method),
                );
                assert_eq!(label(&host, ACTION_BUTTON_KEY), tr(btn_label));

                let n = launches.borrow().len();
                click(&mut host, ACTION_BUTTON_KEY);
                click(&mut host, ACTION_BUTTON_KEY);
                host.runtime().update(on_action_press);
                assert!(launches.borrow().len() == n + 1 && disabled(&host, ACTION_BUTTON_KEY));

                launches.borrow_mut().pop().unwrap().1(Err("spawn failed".into()));
                wait(
                    &mut host,
                    |h| matches!(&h.app().settings_dialog.updates.phase, UpdatePhase::Available { managed_launching: false, managed_status: Some(s), .. } if s == "spawn failed"),
                );
                click(&mut host, ACTION_BUTTON_KEY);
                launches.borrow_mut().pop().unwrap().1(Ok("opened".into()));
                wait(
                    &mut host,
                    |h| matches!(&h.app().settings_dialog.updates.phase, UpdatePhase::Available { managed_launching: false, managed_status: Some(s), .. } if s == "opened"),
                );
            }
        },
    );
}

#[test]
fn omarchy_update_launcher_prefers_floating_falls_back_and_integrates_with_ui() {
    for (floating, has_term, want_f, want_t) in [
        (Some("log"), true, vec!["omarchy-update"], vec![]),
        (None, true, vec![], vec!["-- omarchy update"]),
        (Some("broken"), true, vec![], vec!["-- omarchy update"]),
        (None, false, vec![], vec![]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (flog, tlog) = (dir.path().join("f.log"), dir.path().join("t.log"));
        match floating {
            Some("log") => _ = write_logger(dir.path(), OMARCHY_PRESENTATION_LAUNCHER, &flog),
            Some("broken") => {
                _ = write_stub(
                    dir.path(),
                    OMARCHY_PRESENTATION_LAUNCHER,
                    "#!/nonexistent/missing\n",
                )
            }
            _ => {}
        }
        if has_term {
            write_logger(dir.path(), "xdg-terminal-exec", &tlog);
        }
        let res = install::spawn_omarchy_update_process(
            Some(dir.path().as_os_str()),
            Some(OsStr::new("")),
        );
        if has_term {
            assert!(res.unwrap().wait().unwrap().success());
            assert_eq!(logged(&flog), want_f);
            assert_eq!(logged(&tlog), want_t);
        } else {
            assert!(res.unwrap_err().contains("No terminal emulator"));
        }
    }

    let dir = tempfile::tempdir().unwrap();
    write_logger(
        dir.path(),
        OMARCHY_PRESENTATION_LAUNCHER,
        &dir.path().join("floating.log"),
    );
    write_logger(
        dir.path(),
        "xdg-terminal-exec",
        &dir.path().join("fallback.log"),
    );
    let path = format!(
        "{MODULE}::omarchy_update_launcher_prefers_floating_falls_back_and_integrates_with_ui"
    );
    in_own_process(
        &path,
        &[
            ("PATH", dir.path().as_os_str()),
            ("TERMINAL", OsStr::new("")),
        ],
        || {
            let p = PathBuf::from(std::env::var_os("PATH").unwrap());
            let (flog, tlog) = (p.join("floating.log"), p.join("fallback.log"));
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            let managed: ManagedInstall = toml::from_str(
                "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n",
            )
            .unwrap();
            {
                let u = &mut host.app_mut().settings_dialog.updates;
                u.set_test_install(UpdateMethod::Omarchy, Some(managed));
                u.check_hook = Some(Rc::new(|_, _, _, _| {
                    let (tx, rx) = mpsc::channel();
                    send_avail(&tx, "9.2.0", BuildKind::Stable, "");
                    rx
                }));
            }
            click(&mut host, "header-settings");
            click(&mut host, "settings-nav-updates");
            click(&mut host, ACTION_BUTTON_KEY);
            wait(&mut host, is_available);
            click(&mut host, ACTION_BUTTON_KEY);
            wait(&mut host, |_| logged(&flog).len() == 1);

            let (rel, inst) = release("9.2.0", BuildKind::Stable, "");
            host.runtime().update(move |a, tx| {
                dialog::open_release_tx(
                    a,
                    dialog::ReleaseOfferSpec {
                        release: rel,
                        install: inst,
                        method: UpdateMethod::Omarchy,
                        offer: dialog::UpdateOffer::Available,
                        opener: None,
                    },
                    tx,
                );
            });
            idle(&mut host);
            click(&mut host, dialog::PRIMARY_KEY);
            wait(&mut host, |h| {
                !h.app().settings_dialog.updates.dialog_open()
            });
            wait(&mut host, |_| logged(&flog).len() == 2);
            assert_eq!(logged(&flog), ["omarchy-update", "omarchy-update"]);
            assert!(logged(&tlog).is_empty());
        },
    );
}
