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
use strata_core::{i18n::tr, model::Location};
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
    error_dialog,
    host::offscreen::Offscreen,
    launch::Initial,
    settings_dialog::{
        tests::{click, click_at, has_state, press},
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
        PATIENCE, fixture, held, hosted, in_own_process, send_key,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::updates::dialog::tests";

type Sessions = Rc<RefCell<Vec<(InstallRequest, InstallCancel, mpsc::Sender<UpdateInstall>)>>>;

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

fn in_proc(name: &str, f: impl FnOnce()) {
    in_own_process(&format!("{MODULE}::{name}"), &[], f);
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

fn all_text(node: &Value) -> String {
    view::all(node, &|n| !view::text(n, "name").is_empty())
        .into_iter()
        .map(|n| view::text(n, "name"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn focused(h: &mut Offscreen) -> Option<String> {
    let mut f = None;
    h.runtime()
        .update(|_, tx| f = tx.focused().map(str::to_owned));
    f
}

fn sample(version: &str, kind: BuildKind, notes: &str) -> (ReleaseMetadata, InstallRequest) {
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

fn hook_installs(h: &mut Offscreen) -> Sessions {
    let sessions: Sessions = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&sessions);
    h.app_mut().settings_dialog.updates.install_hook = Some(Rc::new(move |req, cancel| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((req, cancel, tx));
        rx
    }));
    sessions
}

fn open(
    h: &mut Offscreen,
    release: ReleaseMetadata,
    install: InstallRequest,
    method: UpdateMethod,
    offer: UpdateOffer,
    opener: Option<&str>,
) {
    let opener = opener.map(str::to_owned);
    h.runtime().update(move |a, tx| {
        open_release_tx(
            a,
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
    idle(h);
}

fn open_simple(h: &mut Offscreen, ver: &str, method: UpdateMethod) {
    let (r, i) = sample(ver, BuildKind::Stable, "");
    open(h, r, i, method, UpdateOffer::Available, None);
}

#[test]
fn sidebar_notice_and_offers_render_notes_metadata_links_and_restore_focus() {
    in_proc(
        "sidebar_notice_and_offers_render_notes_metadata_links_and_restore_focus",
        || {
            let (rel, inst) = sample(
                "9.9.0",
                BuildKind::Stable,
                "<!-- auto -->\n\n## Highlights\n\n- Added [fast search](https://example.test/search)",
            );
            let gh = rel.url.clone();
            set_test_method_override(Some(UpdateMethod::InPlace));
            set_test_check_hook(Some(Rc::new(move |_, _, _, _| {
                let (tx, rx) = mpsc::channel();
                tx.send(UpdateCheck::Available {
                    release: rel.clone(),
                    install: inst.clone(),
                })
                .unwrap();
                rx
            })));

            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            let uris: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let uh = Rc::clone(&uris);
            host.app_mut().settings_dialog.updates.open_uri_hook =
                Some(Rc::new(move |u| uh.borrow_mut().push(u.to_owned())));
            host.start(Initial::Plain(None));
            wait(&mut host, |h| has(h, update_notice::KEY));

            click(&mut host, update_notice::KEY);
            assert!(
                host.app().settings_dialog.updates.dialog_open()
                    && !host.app().settings_dialog.is_open()
            );
            let tree = host.tree();
            assert_eq!(
                view::text(
                    find(&tree, &format!("{DIALOG_KEY}-dialog")).unwrap(),
                    "name"
                ),
                rust_i18n::t!("Strata v%{value1} is available", value1 = "9.9.0")
            );
            assert_eq!(
                view::text(find(&tree, SUBTITLE_KEY).unwrap(), "name"),
                rust_i18n::t!(
                    "Installed v%{value1}  →  Available v%{value2}",
                    value1 = installed_version(),
                    value2 = "9.9.0"
                )
            );
            assert!(find(&tree, DETAILS_KEY).is_none());
            let notes = find(&tree, NOTES_SCROLL_KEY).unwrap();
            let text = all_text(notes);
            assert!(text.contains("Highlights") && !text.contains("<!--"));
            let lk = view::text(
                view::all(notes, &|n| {
                    n["role"] == "link" && view::text(n, "name") == "fast search"
                })[0],
                "key",
            )
            .to_owned();
            click(&mut host, &lk);
            click(&mut host, GITHUB_LINK_KEY);
            assert_eq!(
                uris.borrow().as_slice(),
                ["https://example.test/search", gh.as_str()]
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.updates.dialog_open());
            assert_eq!(focused(&mut host).as_deref(), Some(update_notice::KEY));

            for sym in [Key::Enter, Key::Text(" ".into())] {
                host.runtime()
                    .update(|_, tx| tx.focus(update_notice::KEY, true));
                idle(&mut host);
                send_key(
                    &mut host,
                    KeyEvent {
                        key: sym,
                        mods: Mods::default(),
                    },
                );
                while host.turn() {}
                idle(&mut host);
                assert!(
                    host.app().settings_dialog.updates.dialog_open()
                        && !host.app().settings_dialog.is_open()
                );
                press(&mut host, Key::Escape, Mods::default());
                assert_eq!(focused(&mut host).as_deref(), Some(update_notice::KEY));
            }

            // Prerelease shows metadata & empty-notes placeholder; Chosen stacks over Settings & restores focus.
            let (mut rc, rc_i) = sample("9.4.0-rc.2", BuildKind::Rc, "<!-- gen -->\n");
            rc.commit = Some("abc1234".into());
            rc.published_at = Some("2026-09-07T12:00:00Z".into());
            open(
                &mut host,
                rc,
                rc_i,
                UpdateMethod::InPlace,
                UpdateOffer::Available,
                None,
            );
            let tree = host.tree();
            let det = all_text(find(&tree, DETAILS_KEY).unwrap());
            for s in [
                BuildKind::Rc.localized_label(),
                "v9.4.0-rc.2".into(),
                "abc1234".into(),
                release_date("2026-09-07T12:00:00Z"),
            ] {
                assert!(det.contains(&s));
            }
            assert!(
                all_text(find(&tree, NOTES_SCROLL_KEY).unwrap())
                    .contains(&tr("No release notes were provided for this release."))
            );
            press(&mut host, Key::Escape, Mods::default());

            click(&mut host, "header-settings");
            let (ch, ch_i) = sample("1.0.0", BuildKind::Stable, "");
            open(
                &mut host,
                ch,
                ch_i,
                UpdateMethod::InPlace,
                UpdateOffer::Chosen,
                Some("settings-nav-updates"),
            );
            assert_eq!(label(&host, PRIMARY_KEY), tr("Install release"));
            assert!(all_text(find(&host.tree(), DETAILS_KEY).unwrap()).contains(&tr("Unknown")));
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !host.app().settings_dialog.updates.dialog_open()
                    && host.app().settings_dialog.is_open()
            );
            assert_eq!(focused(&mut host).as_deref(), Some("settings-nav-updates"));
        },
    );
}

#[test]
fn download_dismissers_guard_rejection_failures_and_finalizing_lock_lifecycle() {
    run(
        "download_dismissers_guard_rejection_failures_and_finalizing_lock_lifecycle",
        |mut host| {
            let sessions = hook_installs(&mut host);
            let restarted = Arc::new(AtomicBool::new(false));
            let rh = Arc::clone(&restarted);
            host.app_mut().settings_dialog.updates.restart_hook =
                Some(Rc::new(move || rh.store(true, Ordering::SeqCst)));

            let dismissers: [fn(&mut Offscreen); 4] = [
                |h| click(h, CANCEL_KEY),
                |h| click(h, CLOSE_KEY),
                |h| press(h, Key::Escape, Mods::default()),
                |h| click_at(h, 5.0, 5.0),
            ];
            for (i, dismiss) in dismissers.into_iter().enumerate() {
                assert!(!InstallLock::is_locked());
                open_simple(&mut host, "9.1.0", UpdateMethod::InPlace);
                click(&mut host, PRIMARY_KEY);
                assert!(
                    InstallLock::is_locked()
                        && disabled(&host, PRIMARY_KEY)
                        && has(&host, PROGRESS_KEY)
                );
                if i == 0 {
                    sessions.borrow()[0]
                        .2
                        .send(UpdateInstall::Downloading {
                            downloaded: 524_288,
                            total: Some(1_048_576),
                        })
                        .unwrap();
                    wait(&mut host, |h| label(h, STATUS_KEY).contains("50%"));
                    sessions.borrow()[0]
                        .2
                        .send(UpdateInstall::Verifying)
                        .unwrap();
                    wait(&mut host, |h| {
                        label(h, STATUS_KEY) == tr("Verifying update…")
                    });
                }
                dismiss(&mut host);
                assert!(
                    !host.app().settings_dialog.updates.dialog_open()
                        && sessions.borrow()[i].1.is_cancelled()
                        && InstallLock::is_locked()
                );
                sessions.borrow()[i]
                    .2
                    .send(UpdateInstall::Cancelled)
                    .unwrap();
                wait(&mut host, |_| !InstallLock::is_locked());
            }

            // External lock rejection, Failed, and Disconnected installer all keep dismissers working.
            let ext = InstallLock::try_acquire().unwrap();
            open_simple(&mut host, "9.2.0", UpdateMethod::InPlace);
            click(&mut host, PRIMARY_KEY);
            assert_eq!(
                label(&host, STATUS_KEY),
                tr("Another install is already running — try again shortly.")
            );
            press(&mut host, Key::Escape, Mods::default());
            drop(ext);

            open_simple(&mut host, "9.2.0", UpdateMethod::InPlace);
            click(&mut host, PRIMARY_KEY);
            sessions
                .borrow()
                .last()
                .unwrap()
                .2
                .send(UpdateInstall::Failed("checksum".into()))
                .unwrap();
            wait(&mut host, |h| label(h, STATUS_KEY).contains("checksum"));
            assert!(!InstallLock::is_locked() && label(&host, PRIMARY_KEY) == tr("Close"));
            let n = sessions.borrow().len();
            click(&mut host, PRIMARY_KEY);
            assert!(
                !host.app().settings_dialog.updates.dialog_open() && sessions.borrow().len() == n
            );

            open_simple(&mut host, "9.2.0", UpdateMethod::InPlace);
            click(&mut host, PRIMARY_KEY);
            sessions.borrow_mut().pop();
            wait(&mut host, |h| {
                label(h, STATUS_KEY) == tr("Couldn't install update")
            });
            assert!(!InstallLock::is_locked());
            click(&mut host, CLOSE_KEY);

            // Finalizing & committed cancel block every dismisser; Installed unlocks & auto-restarts.
            open_simple(&mut host, "9.3.0", UpdateMethod::InPlace);
            click(&mut host, PRIMARY_KEY);
            assert!(sessions.borrow().last().unwrap().1.try_commit());
            sessions
                .borrow()
                .last()
                .unwrap()
                .2
                .send(UpdateInstall::Finalizing)
                .unwrap();
            wait(&mut host, |h| label(h, STATUS_KEY) == tr(FINALIZING_STATUS));
            assert!(disabled(&host, CANCEL_KEY) && !has(&host, CLOSE_KEY));
            press(&mut host, Key::Escape, Mods::default());
            click_at(&mut host, 5.0, 5.0);
            assert!(host.app().settings_dialog.updates.dialog_open() && InstallLock::is_locked());

            sessions
                .borrow()
                .last()
                .unwrap()
                .2
                .send(UpdateInstall::Installed)
                .unwrap();
            wait(&mut host, |h| label(h, PRIMARY_KEY) == tr("Restart now"));
            assert!(
                !InstallLock::is_locked()
                    && restarted.load(Ordering::SeqCst)
                    && shell::close_requested(host.app())
            );
            press(&mut host, Key::Escape, Mods::default());

            open_simple(&mut host, "9.3.1", UpdateMethod::InPlace);
            click(&mut host, PRIMARY_KEY);
            assert!(sessions.borrow().last().unwrap().1.try_commit());
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.app().settings_dialog.updates.dialog_open()
                    && label(&host, STATUS_KEY) == tr(FINALIZING_STATUS)
            );
            assert!(!sessions.borrow().last().unwrap().1.is_cancelled() && !has(&host, CLOSE_KEY));
            sessions
                .borrow()
                .last()
                .unwrap()
                .2
                .send(UpdateInstall::Failed("disk full".into()))
                .unwrap();
            wait(&mut host, |_| !InstallLock::is_locked());
            click(&mut host, CANCEL_KEY);
        },
    );
}

fn closes_without_installing(host: &mut Offscreen, method: UpdateMethod, status: &str) {
    open_simple(host, "9.5.0", method);
    assert_eq!(label(host, PRIMARY_KEY), tr("Close"));
    assert!(label(host, STATUS_KEY).contains(status));
    click(host, PRIMARY_KEY);
    assert!(!host.app().settings_dialog.updates.dialog_open());
}

#[test]
fn package_managed_methods_and_channel_withdrawal_update_actions_live() {
    run(
        "package_managed_methods_and_channel_withdrawal_update_actions_live",
        |mut host| {
            closes_without_installing(&mut host, UpdateMethod::Pacman, "pacman");
            closes_without_installing(&mut host, UpdateMethod::Notify, "package manager");

            let attempts = Arc::new(AtomicUsize::new(0));
            let ah = Arc::clone(&attempts);
            host.app_mut().settings_dialog.updates.managed_launch_hook = Some(Rc::new(move |m| {
                assert_eq!(m, UpdateMethod::Omarchy);
                if ah.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err("No terminal".into())
                } else {
                    Ok("ok".into())
                }
            }));
            open_simple(&mut host, "9.5.0", UpdateMethod::Omarchy);
            click(&mut host, PRIMARY_KEY);
            assert!(
                host.app().settings_dialog.updates.dialog_open()
                    && label(&host, STATUS_KEY).contains("No terminal")
            );
            click(&mut host, PRIMARY_KEY);
            assert_eq!(attempts.load(Ordering::SeqCst), 2);
            assert!(!host.app().settings_dialog.updates.dialog_open());

            let managed: ManagedInstall = toml::from_str(
                "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"yay\"]\n",
            )
            .unwrap();
            host.app_mut().settings_dialog.updates.managed_override = Some(Some(managed));
            host.app_mut().settings_dialog.updates.managed_launch_hook = None;
            let uris: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let uh = Rc::clone(&uris);
            host.app_mut().settings_dialog.updates.open_uri_hook =
                Some(Rc::new(move |u| uh.borrow_mut().push(u.to_owned())));
            open_simple(&mut host, "9.5.0", UpdateMethod::Aur);
            assert!(
                label(&host, STATUS_KEY).contains("strata-bin")
                    && label(&host, PRIMARY_KEY) == tr("View on AUR")
            );
            click(&mut host, PRIMARY_KEY);
            assert_eq!(
                uris.borrow().as_slice(),
                ["https://aur.archlinux.org/packages/strata-bin"]
            );

            // Switching channel from Preview to Stable withdraws RC offer live across all methods.
            let sessions = hook_installs(&mut host);
            let launches = Arc::new(AtomicUsize::new(0));
            let lh = Arc::clone(&launches);
            host.app_mut().settings_dialog.updates.managed_launch_hook = Some(Rc::new(move |_| {
                lh.fetch_add(1, Ordering::SeqCst);
                Ok(String::new())
            }));
            for (method, ready) in [
                (UpdateMethod::InPlace, "Download update"),
                (UpdateMethod::Aur, "View on AUR"),
                (UpdateMethod::Omarchy, "Open Omarchy Update"),
            ] {
                host.runtime().update(|a, _| {
                    shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Preview))
                });
                idle(&mut host);
                let (rc, rc_i) = sample("9.6.0-rc.1", BuildKind::Rc, "- Preview");
                open(&mut host, rc, rc_i, method, UpdateOffer::Available, None);
                assert_eq!(label(&host, PRIMARY_KEY), tr(ready), "{method:?}");

                host.runtime().update(|a, _| {
                    shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Stable))
                });
                wait(&mut host, |h| label(h, STATUS_KEY) == tr(WITHDRAWN_NOTICE));
                assert_eq!(label(&host, PRIMARY_KEY), tr("Close"));
                click(&mut host, PRIMARY_KEY);
                assert!(!host.app().settings_dialog.updates.dialog_open());
                assert!(sessions.borrow().is_empty() && launches.load(Ordering::SeqCst) == 0);
            }
        },
    );
}

#[test]
fn dialog_auto_restart_respects_close_guards_and_keeps_restart_button_ready() {
    in_proc(
        "dialog_auto_restart_respects_close_guards_and_keeps_restart_button_ready",
        || {
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for h in [&mut first, &mut second] {
                h.app().open(Location::local(folder.path()));
                wait(h, |h| {
                    h.app()
                        .browser()
                        .with_column_entries(0, |es| {
                            es.iter().any(|e| e.display_name == "todo.txt")
                        })
                        .unwrap_or(false)
                });
            }

            let sessions = hook_installs(&mut first);
            let restarts = Arc::new(AtomicUsize::new(0));
            let rh = Arc::clone(&restarts);
            first.app_mut().settings_dialog.updates.restart_hook =
                Some(Rc::new(move || _ = rh.fetch_add(1, Ordering::SeqCst)));

            open_simple(&mut first, "9.7.0", UpdateMethod::InPlace);
            click(&mut first, PRIMARY_KEY);
            second
                .runtime()
                .update(|a, _| held::busy(&a.browser, "todo.txt"));
            sessions.borrow()[0]
                .2
                .send(UpdateInstall::Installed)
                .unwrap();
            wait(&mut first, |h| {
                matches!(
                    h.app()
                        .settings_dialog
                        .updates
                        .dialog
                        .active
                        .as_ref()
                        .map(|a| &a.phase),
                    Some(super::DialogPhase::Installed)
                )
            });
            assert!(
                !InstallLock::is_locked()
                    && restarts.load(Ordering::SeqCst) == 0
                    && !shell::close_requested(first.app())
            );
            assert!(error_dialog::shown_details(first.app()).is_some());

            press(&mut first, Key::Escape, Mods::default());
            drop(second);
            assert_eq!(label(&first, PRIMARY_KEY), tr("Restart now"));
            assert!(has(&first, CLOSE_KEY));
            click(&mut first, PRIMARY_KEY);
            assert_eq!(restarts.load(Ordering::SeqCst), 1);
            assert!(shell::close_requested(first.app()));
        },
    );
}
