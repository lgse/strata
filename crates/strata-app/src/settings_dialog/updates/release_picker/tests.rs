// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc, sync::mpsc};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::installed_version,
    keys::{
        Binding, Key as DesktopKey, Map,
        bindings::{DOWN, ESCAPE},
    },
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
        tests::{click, has_state, press, type_text},
        updates::{
            dialog::{CANCEL_KEY, DETAILS_KEY, PRIMARY_KEY, STATUS_KEY as DIALOG_STATUS_KEY},
            release_notes::release_date,
        },
    },
    shell,
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::updates::release_picker::tests";

type ListReqs = Rc<RefCell<Vec<(Channel, mpsc::Sender<Result<Vec<ReleaseChoice>, String>>)>>>;
type CommitReqs = Rc<RefCell<Vec<(ReleaseMetadata, mpsc::Sender<ReleaseMetadata>)>>>;
type InstallReqs = Rc<RefCell<Vec<(InstallRequest, mpsc::Sender<UpdateInstall>)>>>;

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

fn focused(h: &mut Offscreen) -> Option<String> {
    let mut f = None;
    h.runtime()
        .update(|_, tx| f = tx.focused().map(str::to_owned));
    f
}

fn choice(version: &str) -> ReleaseChoice {
    ReleaseChoice {
        release: ReleaseMetadata {
            version: version.into(),
            url: format!("https://github.com/lgse/strata/releases/tag/v{version}"),
            notes: String::new(),
            note_blocks: Vec::new(),
            kind: BuildKind::Stable,
            tag: format!("v{version}"),
            published_at: Some("2026-09-20T12:00:00Z".into()),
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

fn hook_lists(h: &mut Offscreen) -> ListReqs {
    let reqs: ListReqs = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&reqs);
    h.app_mut().settings_dialog.updates.release_picker.list_hook = Some(Rc::new(move |ch| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((ch, tx));
        rx
    }));
    reqs
}

fn hook_commits(h: &mut Offscreen) -> CommitReqs {
    let reqs: CommitReqs = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&reqs);
    h.app_mut()
        .settings_dialog
        .updates
        .release_picker
        .commit_hook = Some(Rc::new(move |rel| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((rel, tx));
        rx
    }));
    reqs
}

fn hook_installs(h: &mut Offscreen) -> InstallReqs {
    let reqs: InstallReqs = Rc::new(RefCell::new(Vec::new()));
    let cap = Rc::clone(&reqs);
    h.app_mut().settings_dialog.updates.install_hook = Some(Rc::new(move |req, _| {
        let (tx, rx) = mpsc::channel();
        cap.borrow_mut().push((req, tx));
        rx
    }));
    reqs
}

fn open_in_place(h: &mut Offscreen) {
    h.app_mut()
        .settings_dialog
        .updates
        .set_test_install(UpdateMethod::InPlace, None);
    click(h, "header-settings");
    click(h, "settings-nav-updates");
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

#[test]
fn lazy_fetch_error_recovery_cache_channel_switching_and_keyboard_navigation() {
    run(
        "lazy_fetch_error_recovery_cache_channel_switching_and_keyboard_navigation",
        |mut host| {
            let lists = hook_lists(&mut host);
            open_in_place(&mut host);

            let installed = installed_version().to_string();
            assert!(lists.borrow().is_empty());
            assert_eq!(
                view::text(find(&host.tree(), TOGGLE_KEY).unwrap(), "description"),
                format!("v{installed}")
            );

            // Ctrl+Down ignored; plain Down opens lazily on Stable.
            host.runtime().update(|_, tx| tx.focus(TOGGLE_KEY, true));
            idle(&mut host);
            press(
                &mut host,
                Key::Down,
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            );
            assert!(!host.app().settings_dialog.updates.release_picker.open);
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(
                (lists.borrow().len(), lists.borrow()[0].0),
                (1, Channel::Stable)
            );

            // Error -> Retry -> Disconnect -> Escape -> reopen retries and loads options.
            lists.borrow()[0].1.send(Err("rate limit".into())).unwrap();
            wait(&mut host, |h| label(h, STATUS_KEY).contains("rate limit"));
            click(&mut host, RETRY_KEY);
            assert_eq!(lists.borrow().len(), 2);
            lists.borrow_mut().pop();
            wait(&mut host, |h| {
                label(h, STATUS_KEY) == tr("Couldn't load releases")
            });
            press(&mut host, Key::Escape, Mods::default());
            assert!(!has(&host, POPOVER_KEY) && host.app().settings_dialog.is_open());

            click(&mut host, TOGGLE_KEY);
            lists.borrow()[1]
                .1
                .send(Ok(vec![
                    choice(&installed),
                    choice("0.4.0"),
                    choice("0.3.0"),
                ]))
                .unwrap();
            wait(&mut host, |h| has(h, &option_key(2)));

            let tree = host.tree();
            assert!(has_state(find(&tree, &option_key(0)).unwrap(), "checked"));
            let older = find(&tree, &option_key(1)).unwrap();
            assert!(!has_state(older, "checked"));
            assert_eq!(
                view::text(older, "description"),
                format!(
                    "{} · {}",
                    BuildKind::Stable.localized_label(),
                    release_date("2026-09-20T12:00:00Z")
                )
            );

            for (k, idx) in [(Key::Down, 1), (Key::End, 2), (Key::Home, 0)] {
                press(&mut host, k, Mods::default());
                assert_eq!(
                    focused(&mut host).as_deref(),
                    Some(option_key(idx).as_str())
                );
            }
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(focused(&mut host).as_deref(), Some(TOGGLE_KEY));

            // Reopen reuses cache; live channel change reloads & shows empty; closed switch invalidates lazily.
            click(&mut host, TOGGLE_KEY);
            assert_eq!(lists.borrow().len(), 2);
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Nightly))
            });
            wait(&mut host, |_| lists.borrow().len() == 3);
            lists.borrow()[2].1.send(Ok(Vec::new())).unwrap();
            wait(&mut host, |h| {
                label(h, STATUS_KEY) == tr("No releases are available on this channel.")
            });

            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "settings-choice-release-channel-toggle");
            click(&mut host, "settings-choice-release-channel-opt-0");
            assert_eq!(lists.borrow().len(), 3);
            click(&mut host, TOGGLE_KEY);
            assert_eq!(
                (lists.borrow().len(), lists.borrow()[3].0),
                (4, Channel::Stable)
            );
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| _ = s.set_release_channel(Channel::Preview))
            });
            wait(&mut host, |_| lists.borrow().len() == 5);
            assert!(lists.borrow()[3].1.send(Ok(vec![choice("0.1.0")])).is_err());
        },
    );
}

#[test]
fn picking_release_resolves_commit_installs_handles_cancel_and_close_settings() {
    run(
        "picking_release_resolves_commit_installs_handles_cancel_and_close_settings",
        |mut host| {
            let (lists, commits, installs) = (
                hook_lists(&mut host),
                hook_commits(&mut host),
                hook_installs(&mut host),
            );
            open_in_place(&mut host);

            let installed = installed_version().to_string();
            let older = choice("0.4.0");
            click(&mut host, TOGGLE_KEY);
            lists.borrow()[0]
                .1
                .send(Ok(vec![choice(&installed), older.clone()]))
                .unwrap();
            wait(&mut host, |h| has(h, &option_key(1)));

            // Already-installed version closes menu without dialog.
            click(&mut host, &option_key(0));
            assert!(!has(&host, POPOVER_KEY) && commits.borrow().is_empty());
            assert_eq!(focused(&mut host).as_deref(), Some(TOGGLE_KEY));

            // Other release resolves commit, stacks Chosen dialog, and installs.
            click(&mut host, TOGGLE_KEY);
            click(&mut host, &option_key(1));
            assert!(has_state(
                find(&host.tree(), TOGGLE_KEY).unwrap(),
                "disabled"
            ));
            let mut res = commits.borrow()[0].0.clone();
            res.commit = Some("0123abcd".into());
            commits.borrow()[0].1.send(res).unwrap();
            wait(&mut host, |h| h.app().settings_dialog.updates.dialog_open());
            assert!(
                host.app().settings_dialog.is_open()
                    && label(&host, PRIMARY_KEY) == tr("Install release")
            );
            let tree = host.tree();
            assert!(
                view::all(find(&tree, DETAILS_KEY).unwrap(), &|n| view::text(
                    n, "name"
                )
                .contains("0123abcd"))
                .len()
                    == 1
            );

            click(&mut host, PRIMARY_KEY);
            assert_eq!(installs.borrow()[0].0, older.install);
            installs.borrow()[0]
                .1
                .send(UpdateInstall::Installed)
                .unwrap();
            wait(&mut host, |h| {
                label(h, DIALOG_STATUS_KEY) == tr("Release installed — restart to apply")
            });
            click(&mut host, CANCEL_KEY);
            assert!(
                !host.app().settings_dialog.updates.dialog_open()
                    && focused(&mut host).as_deref() == Some(TOGGLE_KEY)
            );

            // Disconnected commit resolver falls back & opens dialog; closing Settings cancels in-flight resolve.
            click(&mut host, TOGGLE_KEY);
            click(&mut host, &option_key(1));
            commits.borrow_mut().pop();
            wait(&mut host, |h| h.app().settings_dialog.updates.dialog_open());
            click(&mut host, CANCEL_KEY);

            click(&mut host, TOGGLE_KEY);
            click(&mut host, &option_key(1));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            let last = commits.borrow().last().unwrap().0.clone();
            assert!(commits.borrow().last().unwrap().1.send(last).is_err());
            host.runtime().frame(0.1);
            assert!(!host.app().settings_dialog.updates.dialog_open());
        },
    );
}

#[test]
fn visibility_search_and_structural_aliases_require_in_place_method() {
    run(
        "visibility_search_and_structural_aliases_require_in_place_method",
        |mut host| {
            let lists = hook_lists(&mut host);
            host.app_mut()
                .settings_dialog
                .updates
                .set_test_install(UpdateMethod::InPlace, None);
            click(&mut host, "header-settings");

            set_search(&mut host, "Install a specific release");
            assert_eq!(host.app().settings_dialog.page, PageId::Updates);
            assert!(has(&host, TOGGLE_KEY) && !has(&host, "settings-switch-auto-updates"));

            // Structural aliases Ctrl+J / Ctrl+[ navigate and dismiss popover.
            set_search(&mut host, "");
            host.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                    s.keymap.set_bindings(
                        Map::Default,
                        DOWN,
                        vec![
                            Binding::plain(DesktopKey::Down),
                            Binding::ctrl(DesktopKey::j),
                        ],
                    );
                });
            });
            idle(&mut host);
            click(&mut host, TOGGLE_KEY);
            lists.borrow()[0]
                .1
                .send(Ok(vec![choice("1.2.2"), choice("1.2.1")]))
                .unwrap();
            wait(&mut host, |h| has(h, &option_key(1)));
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('j'), ctrl);
            let first = focused(&mut host);
            press(&mut host, Key::Command('j'), ctrl);
            assert_ne!(focused(&mut host), first);
            press(&mut host, Key::Command('['), ctrl);
            assert!(!has(&host, POPOVER_KEY) && host.app().settings_dialog.is_open());

            let managed: ManagedInstall = toml::from_str(
                "manager = \"pacman\"\npackage = \"strata-bin\"\naur_helpers = [\"yay\"]\n",
            )
            .unwrap();
            for (method, m) in [
                (UpdateMethod::Pacman, None),
                (UpdateMethod::Omarchy, None),
                (UpdateMethod::Aur, Some(managed)),
            ] {
                host.app_mut()
                    .settings_dialog
                    .updates
                    .set_test_install(method, m);
                set_search(&mut host, "rollback");
                assert!(host.app().settings_dialog.search.no_results(), "{method:?}");
                set_search(&mut host, "");
                click(&mut host, "settings-nav-updates");
                assert!(!has(&host, TOGGLE_KEY), "{method:?}");
            }
        },
    );
}
