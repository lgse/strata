// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use rune::Tx;
use strata_core::{model::Location, storage::writer};
use strata_desktop::tabs_session::{self, RestoredSession};
use strata_fs::{
    adapters::LocalFileSource,
    services::{DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError},
};

use crate::{
    App,
    host::offscreen::Offscreen,
    launch::{self, Initial},
    open_failed,
    shell::{
        self,
        tabs::{awaited, close, located, move_to, show, shown_tab, tab_browser, tabs},
    },
    startup::{self, UiThread},
    tab_strip,
    test_support::{PATIENCE, in_own_process, view::idle},
};

const MODULE: &str = "shell::tabs::session::tests";

fn session_file() -> PathBuf {
    strata_core::storage::config_directory().join("tabs.toml")
}
fn write_settings(extra: &str) {
    let dir = strata_core::storage::config_directory();
    std::fs::create_dir_all(&dir).expect("config dir");
    std::fs::write(
        dir.join("settings.toml"),
        format!("mode = \"theme\"\ntheme = \"tokyo-night\"\n{extra}"),
    )
    .expect("settings");
}
fn seed(locations: &[Location], active: usize) {
    tabs_session::save(locations, active);
    writer::flush_at_exit();
}
fn saved() -> Option<(Vec<Location>, usize)> {
    writer::flush_at_exit();
    tabs_session::load_restorable().map(|RestoredSession { tabs, active }| (tabs, active))
}
fn mk_dirs(root: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|n| {
            let f = root.join(n);
            std::fs::create_dir_all(f.join("sub")).expect("sub");
            std::fs::write(f.join("file.txt"), "file").expect("file");
            f
        })
        .collect()
}
fn start_plain(ui: UiThread) -> Offscreen {
    let s = startup::load_settings();
    let init = launch::initial(None, &s).expect("plain");
    let mut host = Offscreen::new(ui, s);
    host.start(init);
    host
}
fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(host);
    out.expect("update")
}
fn wait_locs(host: &mut Offscreen, want: &[&Location]) {
    let exp: Vec<_> = want.iter().map(|l| Some((*l).clone())).collect();
    assert!(host.run_until(PATIENCE, |h| {
        tabs(h.app())
            .iter()
            .map(|&k| tab_browser(h.app(), k).and_then(|b| b.active_location()))
            .collect::<Vec<_>>()
            == exp
    }));
    idle(host);
}
fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut f = None;
    host.runtime()
        .update(|_, tx| f = tx.focused().map(str::to_owned));
    f
}
fn esc_modal(host: &mut Offscreen) {
    crate::test_support::view::press(host, rune::Key::Escape, rune::Mods::default());
    assert!(host.run_until(PATIENCE, |h| !shell::modal_open(h.app())));
    idle(host);
}

#[test]
fn local_session_persistence_restore_version_explicit_missing_and_modal() {
    in_own_process(
        &format!("{MODULE}::local_session_persistence_restore_version_explicit_missing_and_modal"),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let root = strata_core::storage::config_directory().join("session-root");
            let f = mk_dirs(&root, &["alpha", "beta", "gamma", "extra", "sentinel"]);
            let (a, b, g, extra, sent) = (
                Location::local(&f[0]),
                Location::local(&f[1]),
                Location::local(&f[2]),
                Location::local(&f[3]),
                Location::local(&f[4]),
            );
            let file = root.join("not-a-folder");
            std::fs::write(&file, "x").expect("file");
            let home = Location::local(launch::home_directory());

            // 1) Plain launch opens default_directory, focuses listing, persists strip mutations.
            write_settings(&format!(
                "default_directory = {:?}\n",
                f[0].to_string_lossy()
            ));
            let mut host = start_plain(ui);
            wait_locs(&mut host, &[&a]);
            assert!(
                focused_key(&mut host).as_deref() == shell::view_focus(host.app())
                    && saved() == Some((vec![a.clone()], 0))
            );

            act(&mut host, |app, tx| {
                tab_strip::open_in_new_tab(app, b.clone(), tx);
                tab_strip::open_in_new_tab(app, g.clone(), tx);
            });
            wait_locs(&mut host, &[&a, &b, &g]);
            let keys = tabs(host.app()).to_vec();
            act(&mut host, |app, tx| {
                show(app, keys[1], tx);
                move_to(app, keys[0], 3);
            });
            assert_eq!(saved(), Some((vec![b.clone(), g.clone(), a.clone()], 0)));
            act(&mut host, |app, tx| close(app, keys[1], tx));
            assert_eq!(saved(), Some((vec![g.clone(), a.clone()], 0)));
            drop(host);

            // 2) Saved session restores in order, selects active, focuses revealed tabs.
            seed(&[a.clone(), b.clone(), g.clone()], 2);
            let mut host = start_plain(ui);
            wait_locs(&mut host, &[&a, &b, &g]);
            let order = tabs(host.app()).to_vec();
            assert!(shown_tab(host.app()) == order[2] && host.app().title() == "gamma — Strata");
            assert!(act(&mut host, |app, tx| tab_strip::select(
                app, order[0], tx
            )));
            assert_eq!(
                focused_key(&mut host).as_deref(),
                shell::view_focus(host.app())
            );
            drop(host);

            // 3) restore_tabs = false ignores/deletes tabs.toml; live toggle writes/removes; v2 overwritten; explicit target preserves.
            write_settings("restore_tabs = false\n");
            seed(&[a.clone(), b.clone()], 1);
            let mut host = start_plain(ui);
            wait_locs(&mut host, &[&home]);
            assert!(saved().is_none() && !session_file().exists());
            act(&mut host, |app, tx| {
                shell::saved(app).change(|p| p.restore_tabs = true);
                tab_strip::open_in_new_tab(app, a.clone(), tx);
            });
            wait_locs(&mut host, &[&home, &a]);
            assert!(session_file().exists());
            act(&mut host, |app, _| {
                shell::saved(app).change(|p| p.restore_tabs = false)
            });
            assert!(saved().is_none() && !session_file().exists());
            drop(host);

            write_settings(&format!(
                "restore_tabs = true\ndefault_directory = {:?}\n",
                f[2].to_string_lossy()
            ));
            std::fs::write(
                session_file(),
                "version = 2\nactive = 0\n[[tabs]]\nkind = \"path\"\nvalue = \"/tmp/future\"\n",
            )
            .expect("v2");
            let mut host = start_plain(ui);
            wait_locs(&mut host, &[&g]);
            let raw: toml::Value =
                toml::from_str(&std::fs::read_to_string(session_file()).expect("toml")).expect("p");
            assert_eq!(
                raw.get("version").and_then(toml::Value::as_integer),
                Some(1)
            );
            drop(host);

            seed(&[a.clone(), b.clone()], 1);
            let s = startup::load_settings();
            let init = launch::initial(Some(f[3].as_os_str()), &s).expect("target");
            let mut host = Offscreen::new(ui, s);
            host.start(init);
            wait_locs(&mut host, &[&extra]);
            act(&mut host, |app, tx| {
                tab_strip::open_in_new_tab(app, sent.clone(), tx)
            });
            wait_locs(&mut host, &[&extra, &sent]);
            assert_eq!(saved(), Some((vec![a.clone(), b.clone()], 1)));
            drop(host);

            // 4) Partial/all missing folders drop cleanly; open modal falls back without stealing focus or clobbering.
            seed(
                &[
                    Location::local(root.join("gone")),
                    a.clone(),
                    Location::local(&file),
                    b.clone(),
                ],
                3,
            );
            let mut host = start_plain(ui);
            wait_locs(&mut host, &[&a, &b]);
            assert!(
                shown_tab(host.app()) == tabs(host.app())[1]
                    && saved() == Some((vec![a.clone(), b.clone()], 1))
            );
            act(&mut host, tab_strip::reopen);
            assert_eq!(tabs(host.app()).len(), 2);
            drop(host);

            seed(&[Location::local(root.join("g1"))], 0);
            let mut host = start_plain(ui);
            wait_locs(&mut host, &[&g]);
            drop(host);

            let kept = vec![a, b];
            seed(&kept, 1);
            let s = startup::load_settings();
            let Initial::Plain(Some(restored)) = launch::initial(None, &s).expect("plain") else {
                panic!("restored")
            };
            let mut host = Offscreen::new(ui, s);
            host.runtime().update(|app, _| {
                crate::error_dialog::show(app, crate::error_dialog::Error::new("Notice", "Open"))
            });
            idle(&mut host);
            act(&mut host, |app, tx| {
                super::start_plain(app, Some(restored), tx)
            });
            wait_locs(&mut host, &[&g]);
            assert!(
                host.app().sidebar.is_started()
                    && shell::modal_open(host.app())
                    && focused_key(&mut host).as_deref() != shell::view_focus(host.app())
            );
            esc_modal(&mut host);
            act(&mut host, |app, tx| {
                tab_strip::open_in_new_tab(app, sent.clone(), tx)
            });
            wait_locs(&mut host, &[&g, &sent]);
            assert_eq!(saved(), Some((kept, 1)));
        },
    );
}

type ValidationEmit = Rc<dyn Fn(Result<(), LocationValidationError>)>;
type MountOutcome = Result<Option<Location>, glib::Error>;
type PendingValidations = Vec<(String, Rc<Cell<bool>>, ValidationEmit)>;
type MountState = (bool, Option<MountOutcome>, Option<Waker>);

#[derive(Clone, Default)]
struct DeferredRemoteSource(Rc<RefCell<PendingValidations>>);

impl DeferredRemoteSource {
    fn has(&self, uri: &str) -> bool {
        self.0.borrow().iter().any(|(u, c, _)| !c.get() && u == uri)
    }
    fn finish(&self, uri: &str, res: Result<(), LocationValidationError>) -> bool {
        let mut p = self.0.borrow_mut();
        let Some(i) = p.iter().position(|(u, c, _)| !c.get() && u == uri) else {
            return false;
        };
        let (_, c, emit) = p.remove(i);
        drop(p);
        if c.get() {
            return false;
        }
        emit(res);
        true
    }
}

impl FileSource for DeferredRemoteSource {
    fn validate_location(&self, loc: &Location) -> Result<(), LocationValidationError> {
        if loc.native_path().is_some() {
            LocalFileSource.validate_location(loc)
        } else {
            Ok(())
        }
    }
    fn validate_location_async(&self, loc: Location, emit: ValidationEmit) -> LoadHandle {
        if loc.native_path().is_some() {
            return LocalFileSource.validate_location_async(loc, emit);
        }
        let c = Rc::new(Cell::new(false));
        let flag = Rc::clone(&c);
        self.0
            .borrow_mut()
            .push((loc.uri_value().unwrap_or_default().to_owned(), c, emit));
        LoadHandle::new(move || flag.set(true))
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if req.location.native_path().is_some() {
            return LocalFileSource.enumerate(req, emit);
        }
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
        LoadHandle::new(|| {})
    }
}

#[derive(Clone, Default)]
struct MountGate(Rc<RefCell<MountState>>);

impl MountGate {
    fn started(&self) -> bool {
        self.0.borrow().0
    }
    fn finish(&self, res: MountOutcome) {
        let mut s = self.0.borrow_mut();
        s.1 = Some(res);
        if let Some(w) = s.2.take() {
            w.wake();
        }
    }
    fn runner(&self) -> open_failed::MountRunner {
        let g = self.clone();
        Rc::new(move |_, _, _| {
            g.0.borrow_mut().0 = true;
            Box::pin(MountGateFuture(g.clone()))
        })
    }
}
struct MountGateFuture(MountGate);
impl Future for MountGateFuture {
    type Output = MountOutcome;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut s = self.0.0.borrow_mut();
        if let Some(r) = s.1.take() {
            Poll::Ready(r)
        } else {
            s.2 = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

fn start_remote(ui: UiThread, src: &DeferredRemoteSource) -> Offscreen {
    let s = startup::load_settings();
    let init = launch::initial(None, &s).expect("plain");
    let mut host = Offscreen::with_source(Rc::new(src.clone()), ui, s);
    host.start(init);
    host
}

fn begin_mount(
    host: &mut Offscreen,
    src: &DeferredRemoteSource,
    uri: &str,
    loc: &Location,
) -> MountGate {
    let gate = MountGate::default();
    act(host, |app, _| {
        open_failed::set_mount_runner(app, Some(gate.runner()))
    });
    assert!(src.finish(uri, Err(LocationValidationError::NotMounted(loc.clone()))));
    assert!(host.run_until(PATIENCE, |_| gate.started()));
    idle(host);
    gate
}

#[test]
fn restored_remote_tabs_awaited_arrival_failures_mounts_and_navigation_away() {
    in_own_process(
        &format!(
            "{MODULE}::restored_remote_tabs_awaited_arrival_failures_mounts_and_navigation_away"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let root = strata_core::storage::config_directory().join("remote-root");
            let alpha = Location::local(&mk_dirs(&root, &["alpha"])[0]);
            let (share_u, docs_u) = ("sftp://host/share", "sftp://host/docs");
            let (share, docs) = (Location::uri(share_u), Location::uri(docs_u));

            // 1) Pending remote tabs show names, preserve session, clear awaited on arrival.
            seed(&[alpha.clone(), share.clone(), docs.clone()], 1);
            let src = DeferredRemoteSource::default();
            let mut host = start_remote(ui, &src);
            assert!(host.run_until(PATIENCE, |h| tabs(h.app()).len() == 3
                && src.has(share_u)
                && src.has(docs_u)));
            idle(&mut host);
            let keys = tabs(host.app()).to_vec();
            assert!(
                tab_strip::tab_labels(host.app()) == vec!["alpha", "share", "docs"]
                    && host.app().title() == "share — Strata"
            );
            assert!(
                awaited(host.app(), keys[1]) == Some(share.clone())
                    && saved() == Some((vec![alpha.clone(), share.clone(), docs.clone()], 1))
            );
            assert!(src.finish(share_u, Ok(())) && src.finish(docs_u, Ok(())));
            wait_locs(&mut host, &[&alpha, &share, &docs]);
            assert!(
                awaited(host.app(), keys[1]).is_none() && awaited(host.app(), keys[2]).is_none()
            );
            drop(host);

            // 2) Missing validation, mount fail, auth cancel, single-tab cancel fallback, and mount success arrival.
            let home = Location::local(launch::home_directory());
            let (act_m, unm_f, unm_cancel, unm_ok) = (
                "sftp://host/active-missing",
                "sftp://host/unmounted-fail",
                "sftp://host/unmounted-cancel",
                "sftp://host/unmounted-ok",
            );
            let (uf_loc, uc_loc, uok_loc) = (
                Location::uri(unm_f),
                Location::uri(unm_cancel),
                Location::uri(unm_ok),
            );
            seed(
                &[
                    alpha,
                    Location::uri(act_m),
                    uf_loc.clone(),
                    uc_loc.clone(),
                    uok_loc.clone(),
                ],
                1,
            );
            let src = DeferredRemoteSource::default();
            let mut host = start_remote(ui, &src);
            assert!(host.run_until(PATIENCE, |h| {
                tabs(h.app()).len() == 5
                    && [act_m, unm_f, unm_cancel, unm_ok]
                        .iter()
                        .all(|u| src.has(u))
            }));
            idle(&mut host);
            let keys = tabs(host.app()).to_vec();

            // Missing validation shows an error modal -> falls back to default folder instead of empty tab.
            assert!(src.finish(act_m, Err(LocationValidationError::Missing)));
            assert!(
                host.run_until(PATIENCE, |h| awaited(h.app(), keys[1]).is_none()
                    && tab_browser(h.app(), keys[1]).and_then(|b| b.active_location())
                        == Some(home.clone()))
            );
            esc_modal(&mut host);

            // Transport mount failure shows an error modal -> falls back to default folder.
            assert!(act(&mut host, |app, tx| show(app, keys[2], tx)));
            let fg = begin_mount(&mut host, &src, unm_f, &uf_loc);
            assert_eq!(awaited(host.app(), keys[2]), Some(uf_loc));
            fg.finish(Err(glib::Error::new(
                gio::IOErrorEnum::HostUnreachable,
                "down",
            )));
            assert!(
                host.run_until(PATIENCE, |h| awaited(h.app(), keys[2]).is_none()
                    && tab_browser(h.app(), keys[2]).and_then(|b| b.active_location())
                        == Some(home.clone()))
            );
            esc_modal(&mut host);

            // Auth retry cancel with other tabs open and no modal closes the empty restored tab.
            assert!(act(&mut host, |app, tx| show(app, keys[3], tx)));
            let ag = begin_mount(&mut host, &src, unm_cancel, &uc_loc);
            ag.finish(Err(glib::Error::new(
                gio::IOErrorEnum::PermissionDenied,
                "denied",
            )));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.password_form().is_some()
            }));
            assert_eq!(awaited(host.app(), keys[3]), Some(uc_loc));
            crate::test_support::view::press(&mut host, rune::Key::Escape, rune::Mods::default());
            assert!(host.run_until(PATIENCE, |h| !tabs(h.app()).contains(&keys[3])));

            // Closing `keys[3]` automatically advances to its right neighbor `keys[4]`.
            assert_eq!(shown_tab(host.app()), keys[4]);
            let og = begin_mount(&mut host, &src, unm_ok, &uok_loc);
            og.finish(Ok(None));
            assert!(
                host.run_until(PATIENCE, |_| src.has(unm_ok))
                    && awaited(host.app(), keys[4]) == Some(uok_loc.clone())
            );
            assert!(src.finish(unm_ok, Ok(())));
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                    == Some(&uok_loc))
            );
            idle(&mut host);
            assert_eq!(awaited(host.app(), keys[4]), None);
            drop(host);

            // Single restored remote tab falls back to default folder when mount is cancelled.
            seed(std::slice::from_ref(&uok_loc), 0);
            let src = DeferredRemoteSource::default();
            let mut host = start_remote(ui, &src);
            assert!(host.run_until(PATIENCE, |h| tabs(h.app()).len() == 1 && src.has(unm_ok)));
            idle(&mut host);
            let cg = begin_mount(&mut host, &src, unm_ok, &uok_loc);
            cg.finish(Err(glib::Error::new(
                gio::IOErrorEnum::Cancelled,
                "cancelled",
            )));
            wait_locs(&mut host, &[&home]);
            drop(host);

            // Parked restored remote tab rejecting silently (`NotAuthorized`) closes re-entrantly
            // during `show`/`catch_up` without running remaining held updates against its neighbor.
            let beta = Location::local(&mk_dirs(&root, &["beta"])[0]);
            let denied_u = "sftp://host/parked-denied";
            seed(&[beta.clone(), Location::uri(denied_u)], 0);
            let src = DeferredRemoteSource::default();
            let mut host = start_remote(ui, &src);
            assert!(host.run_until(PATIENCE, |h| tabs(h.app()).len() == 2
                && tab_browser(h.app(), tabs(h.app())[0]).and_then(|b| b.active_location())
                    == Some(beta.clone())
                && src.has(denied_u)));
            idle(&mut host);
            let keys = tabs(host.app()).to_vec();
            let parked_key = keys[1];
            let trailing_ran = Rc::new(Cell::new(false));
            let ran = Rc::clone(&trailing_ran);
            assert!(src.finish(denied_u, Err(LocationValidationError::NotAuthorized)));
            // Queue a follow-up update for the parked tab behind the rejection; it must NOT run on `keys[0]`.
            act(&mut host, move |app, _| {
                crate::shell::tabs::later_for(app, parked_key).then(move |_, _| {
                    ran.set(true);
                    true
                });
            });
            assert!(act(&mut host, |app, tx| show(app, parked_key, tx)));
            assert!(
                tabs(host.app()) == [keys[0]]
                    && shown_tab(host.app()) == keys[0]
                    && host.app().browser().active_location() == Some(beta)
                    && !trailing_ran.get()
            );
            drop(host);

            // 3) Navigating away clears stale awaited immediately.
            let repl_u = "sftp://other/replacement";
            seed(&[share], 0);
            let src = DeferredRemoteSource::default();
            let mut host = start_remote(ui, &src);
            assert!(host.run_until(PATIENCE, |h| tabs(h.app()).len() == 1 && src.has(share_u)));
            idle(&mut host);
            let k0 = tabs(host.app())[0];
            act(&mut host, |app, _| {
                app.browser.navigate_location(Location::uri(repl_u), true)
            });
            assert!(
                src.has(repl_u)
                    && awaited(host.app(), k0).is_none()
                    && located(host.app(), k0).is_none()
                    && host.app().title() == "Strata"
            );
        },
    );
}
