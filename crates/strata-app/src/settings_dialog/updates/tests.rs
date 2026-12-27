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
    CurrentNotesState, UpdatePhase, coordinator, install,
    messages::{
        effective_update_channel, installed_version_status, offer_still_eligible,
        show_release_channel, split_anchor,
    },
    on_action_press,
    view::{
        ACTION_BUTTON_KEY, AVAILABLE_NOTES_GITHUB_KEY, CURRENT_NOTES_BODY_KEY,
        CURRENT_NOTES_GITHUB_KEY, CURRENT_NOTES_TOGGLE_KEY, MANAGED_BANNER_KEY, NOTES_CARD_KEY,
        STATUS_LINK_KEY, STATUS_TEXT_KEY,
    },
};
use crate::{
    host::offscreen::Offscreen,
    settings_dialog::tests::{assert_keyboard_stepped_aside, click, has_state, press},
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
const OMARCHY_TOML: &str = "manager = \"Omarchy\"\npackage = \"strata\"\nchannel = \"stable\"\n";
const NIX_TOML: &str = "provider = \"nix\"\nmanager = \"Nix\"\npackage = \"strata\"\n";

type CheckCalls = Rc<RefCell<Vec<(Channel, UpdateMethod, bool, mpsc::Sender<UpdateCheck>)>>>;
type InstallSessions = Rc<RefCell<Vec<(InstallCancel, mpsc::Sender<UpdateInstall>)>>>;
type NotesCalls = Rc<RefCell<Vec<(&'static str, mpsc::Sender<ReleaseNotes>)>>>;
type MethodCbs = Rc<RefCell<Vec<Box<dyn FnOnce(UpdateMethod)>>>>;
type ManagedLaunches = Rc<RefCell<Vec<(UpdateMethod, Box<dyn FnOnce(Result<String, String>)>)>>>;

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}
fn ups(h: &Offscreen) -> &super::UpdatesState {
    &h.app().settings_dialog.updates
}
fn ups_mut(h: &mut Offscreen) -> &mut super::UpdatesState {
    &mut h.app_mut().settings_dialog.updates
}
fn esc(h: &mut Offscreen) {
    press(h, Key::Escape, Mods::default());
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
fn omarchy_managed() -> ManagedInstall {
    toml::from_str(OMARCHY_TOML).unwrap()
}
fn nix_managed() -> ManagedInstall {
    toml::from_str(NIX_TOML).unwrap()
}
fn release(ver: &str, kind: BuildKind, notes: &str) -> (ReleaseMetadata, InstallRequest) {
    let tag = format!("v{ver}");
    (
        ReleaseMetadata {
            version: ver.into(),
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
            asset_name: format!("strata-{ver}-x86_64.tar.gz"),
            advertised_url: format!("https://example.test/{ver}.tar.gz"),
        },
    )
}
fn hook_checks(h: &mut Offscreen) -> CheckCalls {
    let calls: CheckCalls = Rc::default();
    let cap = Rc::clone(&calls);
    ups_mut(h).check_hook = Some(Rc::new(move |ch, _, m, force| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((ch, m, force, tx));
        rx
    }));
    calls
}
fn write_logger(dir: &Path, name: &str, log: &Path) {
    let p = dir.join(name);
    fs::write(
        &p,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 0\n",
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
}
fn logged(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .map(|c| c.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}
fn send_avail(tx: &mpsc::Sender<UpdateCheck>, ver: &str, kind: BuildKind, notes: &str) -> String {
    let (release, install) = release(ver, kind, notes);
    let url = release.url.clone();
    let _ = tx.send(UpdateCheck::Available { release, install });
    url
}
fn offer(h: &mut Offscreen, calls: &CheckCalls, ver: &str, kind: BuildKind, notes: &str) -> String {
    click(h, ACTION_BUTTON_KEY);
    let url = send_avail(&calls.borrow().last().unwrap().3, ver, kind, notes);
    wait(h, is_available);
    url
}
fn is_available(h: &Offscreen) -> bool {
    matches!(ups(h).phase, UpdatePhase::Available { .. })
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
    let managed = omarchy_managed();
    assert!(
        !show_release_channel(None, None)
            && show_release_channel(None, Some(&managed))
            && show_release_channel(Some(UpdateMethod::InPlace), None)
    );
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
fn a_nix_install_stays_on_stable_and_hides_the_channel() {
    let (v, nix) = (Version::parse("2.0.0").unwrap(), nix_managed());
    assert_eq!(
        effective_update_channel(Channel::Nightly, UpdateMethod::Notify),
        Channel::Stable
    );
    assert!(
        installed_version_status(&v, BuildKind::Stable, UpdateMethod::Notify, Some(&nix))
            .contains("Managed by Nix")
    );
    assert!(!show_release_channel(None, Some(&nix)));
    assert!(!show_release_channel(
        Some(UpdateMethod::Notify),
        Some(&nix)
    ));
}

#[test]
fn check_transitions_release_notes_and_in_place_install_lifecycle() {
    hosted(
        MODULE,
        "check_transitions_release_notes_and_in_place_install_lifecycle",
        run_checks_notes_and_install,
    );
}
fn run_checks_notes_and_install(mut host: Offscreen) {
    let checks = hook_checks(&mut host);
    let (installs, uris, fetches): (InstallSessions, Rc<RefCell<Vec<String>>>, NotesCalls) =
        Default::default();
    let (ic, uc, fc) = (Rc::clone(&installs), Rc::clone(&uris), Rc::clone(&fetches));
    let restarts = Arc::new(AtomicUsize::new(0));
    let rh = Arc::clone(&restarts);
    let u = ups_mut(&mut host);
    u.method = Some(UpdateMethod::InPlace);
    u.managed_override = Some(None);
    u.install_hook = Some(Rc::new(move |_, cancel| {
        let (tx, rx) = mpsc::channel();
        ic.borrow_mut().push((cancel, tx));
        rx
    }));
    u.open_uri_hook = Some(Rc::new(move |s| uc.borrow_mut().push(s.to_owned())));
    u.release_notes_hook = Some(Rc::new(move |tag| {
        let (tx, rx) = mpsc::channel();
        fc.borrow_mut().push((tag, tx));
        rx
    }));
    u.restart_hook = Some(Rc::new(move || _ = rh.fetch_add(1, Ordering::SeqCst)));
    click(&mut host, "header-settings");
    click(&mut host, "settings-nav-updates");

    click(&mut host, ACTION_BUTTON_KEY);
    checks.borrow()[0]
        .3
        .send(UpdateCheck::Failed("offline".into()))
        .unwrap();
    wait(&mut host, |h| {
        matches!(ups(h).phase, UpdatePhase::CheckFailed { .. })
    });
    click(&mut host, STATUS_LINK_KEY);
    assert_eq!(
        uris.borrow().last().map(String::as_str),
        Some("https://github.com/lgse/strata/releases/latest")
    );

    click(&mut host, ACTION_BUTTON_KEY);
    assert_keyboard_stepped_aside(&host);
    let stale = checks.borrow().len() - 1;
    click(&mut host, CHANNEL_KEY);
    click(&mut host, "settings-choice-release-channel-opt-1");
    assert_eq!(
        (
            checks.borrow().last().unwrap().0,
            checks.borrow().last().unwrap().2
        ),
        (Channel::Preview, false)
    );
    send_avail(&checks.borrow()[stale].3, "8.0.0", BuildKind::Stable, "");
    host.runtime().frame(0.1);
    assert!(matches!(ups(&host).phase, UpdatePhase::Checking { .. }));

    let url = send_avail(
        &checks.borrow().last().unwrap().3,
        "9.9.9",
        BuildKind::Stable,
        "<!-- auto -->\n",
    );
    wait(&mut host, is_available);
    let badge = host
        .runtime()
        .elements()
        .iter()
        .any(|e| e.key.as_deref() == Some("settings-nav-updates-badge"));
    assert!(has(&host, NOTES_CARD_KEY) && badge);
    assert!(
        all_text(find(&host.tree(), NOTES_CARD_KEY).unwrap())
            .contains(&tr("No release notes were provided for this release."))
    );
    click(&mut host, AVAILABLE_NOTES_GITHUB_KEY);
    assert_eq!(uris.borrow().last().map(String::as_str), Some(url.as_str()));

    assert!(
        fetches.borrow().is_empty()
            && !has(&host, CURRENT_NOTES_BODY_KEY)
            && !has(&host, CURRENT_NOTES_GITHUB_KEY)
    );
    click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
    assert_eq!(
        (fetches.borrow().len(), fetches.borrow()[0].0),
        (1, RELEASE_TAG)
    );
    esc(&mut host);
    let _ = fetches.borrow()[0].1.send(ReleaseNotes::Found(
        release("0.0.1", BuildKind::Stable, "- Stale").0,
    ));
    click(&mut host, "header-settings");
    assert!(matches!(ups(&host).current_notes, CurrentNotesState::Idle));

    click(&mut host, CURRENT_NOTES_TOGGLE_KEY);
    let found = release(
        "2.5.0",
        BuildKind::Stable,
        "## New\n\n- [log](https://ex.test/log)",
    )
    .0;
    fetches.borrow()[1]
        .1
        .send(ReleaseNotes::Found(found))
        .unwrap();
    wait(&mut host, |h| {
        matches!(ups(h).current_notes, CurrentNotesState::Loaded(_))
    });
    let lk = {
        let tree = host.tree();
        let body = find(&tree, CURRENT_NOTES_BODY_KEY).unwrap();
        view::text(
            view::all(body, &|n| {
                n["role"] == "link" && view::text(n, "name") == "log"
            })[0],
            "key",
        )
        .to_owned()
    };
    click(&mut host, &lk);
    assert_eq!(
        uris.borrow().last().map(String::as_str),
        Some("https://ex.test/log")
    );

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
        matches!(ups(h).phase, UpdatePhase::InstallCancelled)
    });

    offer(&mut host, &checks, "9.1.0", BuildKind::Stable, "");
    click(&mut host, ACTION_BUTTON_KEY);
    installs.borrow()[1]
        .1
        .send(UpdateInstall::Failed("disk full".into()))
        .unwrap();
    wait(&mut host, |h| {
        matches!(ups(h).phase, UpdatePhase::InstallFailed { .. })
    });
    assert!(
        label(&host, STATUS_TEXT_KEY).contains("disk full")
            && label(&host, ACTION_BUTTON_KEY) == tr("Check now")
    );

    let set_ch = |h: &mut Offscreen, ch| {
        h.runtime()
            .update(move |a, _| shell::saved(a).change(|s| _ = s.set_release_channel(ch)))
    };
    set_ch(&mut host, Channel::Preview);
    offer(&mut host, &checks, "9.3.0-rc.1", BuildKind::Rc, "");
    set_ch(&mut host, Channel::Stable);
    let (ib, cb) = (installs.borrow().len(), checks.borrow().len());
    click(&mut host, ACTION_BUTTON_KEY);
    assert_eq!(
        (installs.borrow().len(), checks.borrow().len()),
        (ib, cb + 1)
    );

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
    esc(&mut host);
    assert!(!host.app().settings_dialog.is_open());
    tx.send(UpdateInstall::Installed).unwrap();
    wait(&mut host, |_| restarts.load(Ordering::SeqCst) == 1);
    assert!(shell::close_requested(host.app()));
}

#[test]
fn release_channel_gating_deferred_detection_and_managed_launch() {
    hosted(
        MODULE,
        "release_channel_gating_deferred_detection_and_managed_launch",
        run_channel_and_managed,
    );
}
fn run_channel_and_managed(mut host: Offscreen) {
    let (cbs, launches): (MethodCbs, ManagedLaunches) = Default::default();
    let (cap, lcap) = (Rc::clone(&cbs), Rc::clone(&launches));
    coordinator::set_test_method_resolve_hook(Some(Rc::new(move |cb| cap.borrow_mut().push(cb))));
    let checks = hook_checks(&mut host);
    ups_mut(&mut host).managed_launch_async_hook =
        Some(Rc::new(move |m, done| lcap.borrow_mut().push((m, done))));
    ups_mut(&mut host).managed_override = Some(None);
    host.runtime().update(|a, _| {
        shell::saved(a).change(|s| {
            s.check_for_updates = false;
            let _ = s.set_release_channel(Channel::Nightly);
        })
    });

    click(&mut host, "header-settings");
    click(&mut host, "settings-nav-updates");
    assert!(!has(&host, CHANNEL_KEY) && cbs.borrow().len() == 1);
    click(&mut host, ACTION_BUTTON_KEY);
    host.runtime().update(on_action_press);
    assert!(checks.borrow().is_empty() && disabled(&host, ACTION_BUTTON_KEY));
    cbs.borrow_mut().pop().unwrap()(UpdateMethod::Omarchy);
    wait(&mut host, |_| checks.borrow().len() == 1);
    let tx0 = {
        let c = checks.borrow();
        assert_eq!(
            (c[0].0, c[0].1, c[0].2),
            (Channel::Stable, UpdateMethod::Omarchy, true)
        );
        c[0].3.clone()
    };
    send_avail(&tx0, "9.6.0", BuildKind::Stable, "");
    wait(&mut host, |h| {
        matches!(
            ups(h).phase,
            UpdatePhase::Available {
                method: UpdateMethod::Omarchy,
                ..
            }
        )
    });
    assert_eq!(label(&host, ACTION_BUTTON_KEY), tr("Open Omarchy Update"));

    host.runtime()
        .update(|a, _| shell::saved(a).change(|s| s.check_for_updates = true));
    ups_mut(&mut host).set_test_install(UpdateMethod::InPlace, None);
    idle(&mut host);
    click(&mut host, CHANNEL_KEY);
    assert_eq!(
        host.app().settings_dialog.open_choice,
        Some("release-channel")
    );
    ups_mut(&mut host).set_test_install(UpdateMethod::Pacman, None);
    idle(&mut host);
    assert!(host.app().settings_dialog.open_choice.is_none() && !has(&host, CHANNEL_KEY));

    run_notify_only(&mut host, &checks, &launches);

    ups_mut(&mut host).set_test_install(UpdateMethod::Omarchy, Some(omarchy_managed()));
    idle(&mut host);
    assert!(disabled(&host, CHANNEL_KEY) && has(&host, MANAGED_BANNER_KEY));

    ups_mut(&mut host).phase = UpdatePhase::Idle;
    idle(&mut host);
    offer(&mut host, &checks, "9.2.0", BuildKind::Stable, "");
    click(&mut host, ACTION_BUTTON_KEY);
    click(&mut host, ACTION_BUTTON_KEY);
    host.runtime().update(on_action_press);
    assert!(launches.borrow().len() == 1 && disabled(&host, ACTION_BUTTON_KEY));
    for (res, want) in [
        (Err("spawn failed".into()), "spawn failed"),
        (Ok("opened".into()), "opened"),
    ] {
        if launches.borrow().is_empty() {
            click(&mut host, ACTION_BUTTON_KEY);
        }
        launches.borrow_mut().pop().unwrap().1(res);
        wait(
            &mut host,
            |h| matches!(&ups(h).phase, UpdatePhase::Available { managed_launching: false, managed_status: Some(s), .. } if s == want),
        );
    }
}

fn run_notify_only(host: &mut Offscreen, checks: &CheckCalls, launches: &ManagedLaunches) {
    host.runtime().update(|a, _| {
        let updates = &mut a.settings_dialog.updates;
        updates.set_test_install(UpdateMethod::Notify, Some(nix_managed()));
        updates.phase = UpdatePhase::Idle;
    });
    idle(host);
    assert!(
        !has(host, CHANNEL_KEY)
            && all_text(find(&host.tree(), MANAGED_BANNER_KEY).unwrap())
                .contains(&tr("Update the Strata flake input and rebuild."))
    );
    offer(host, checks, "9.3.0", BuildKind::Stable, "");
    assert_eq!(label(host, ACTION_BUTTON_KEY), tr("Check again"));
    let asked = checks.borrow().len();
    click(host, ACTION_BUTTON_KEY);
    {
        let c = checks.borrow();
        let again = c.last().unwrap();
        assert_eq!(
            (c.len(), again.0, again.1, again.2),
            (asked + 1, Channel::Stable, UpdateMethod::Notify, true)
        );
        again.3.send(UpdateCheck::UpToDate).unwrap();
    }
    wait(host, |h| matches!(ups(h).phase, UpdatePhase::UpToDate));
    assert!(launches.borrow().is_empty());
}

#[test]
fn omarchy_update_launcher_prefers_floating_falls_back_and_integrates_with_ui() {
    for (floating, has_term, want_f, want_t) in [
        (true, true, vec!["omarchy-update"], vec![]),
        (false, true, vec![], vec!["-- omarchy update"]),
        (false, false, vec![], vec![]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (flog, tlog) = (dir.path().join("f.log"), dir.path().join("t.log"));
        if floating {
            write_logger(dir.path(), OMARCHY_PRESENTATION_LAUNCHER, &flog);
        }
        if has_term {
            write_logger(dir.path(), "xdg-terminal-exec", &tlog);
        }
        let res = install::spawn_omarchy_update_process(
            Some(dir.path().as_os_str()),
            Some(OsStr::new("")),
            None,
        );
        if has_term {
            assert!(
                res.unwrap().wait().unwrap().success()
                    && logged(&flog) == want_f
                    && logged(&tlog) == want_t
            );
        } else {
            assert!(res.unwrap_err().contains("No terminal emulator"));
        }
    }

    let dir = tempfile::tempdir().unwrap();
    write_logger(
        dir.path(),
        OMARCHY_PRESENTATION_LAUNCHER,
        &dir.path().join("f.log"),
    );
    write_logger(dir.path(), "xdg-terminal-exec", &dir.path().join("t.log"));
    let path = format!(
        "{MODULE}::omarchy_update_launcher_prefers_floating_falls_back_and_integrates_with_ui"
    );
    let env = [
        ("PATH", dir.path().as_os_str()),
        ("TERMINAL", OsStr::new("")),
    ];
    in_own_process(&path, &env, || {
        let p = PathBuf::from(std::env::var_os("PATH").unwrap());
        let (flog, tlog) = (p.join("f.log"), p.join("t.log"));
        let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
        let u = ups_mut(&mut host);
        u.set_test_install(UpdateMethod::Omarchy, Some(omarchy_managed()));
        u.check_hook = Some(Rc::new(|_, _, _, _| {
            let (tx, rx) = mpsc::channel();
            send_avail(&tx, "9.2.0", BuildKind::Stable, "");
            rx
        }));
        click(&mut host, "header-settings");
        click(&mut host, "settings-nav-updates");
        click(&mut host, ACTION_BUTTON_KEY);
        wait(&mut host, is_available);
        click(&mut host, ACTION_BUTTON_KEY);
        wait(&mut host, |_| logged(&flog) == ["omarchy-update"]);
        assert!(logged(&tlog).is_empty());
    });
}
