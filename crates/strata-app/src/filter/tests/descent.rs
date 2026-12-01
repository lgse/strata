// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::filter_bar::filter::Shows;
use strata_core::model::{FileEntry, Location};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError, RequestId,
};

use super::super::{DEBOUNCE, Where, bar, descent, has_pending_search, is_open};
use crate::{
    App,
    host::offscreen::Offscreen,
    listing::Load,
    startup::{UiThread, load_settings},
    tenxer::{PromptKind, finish_filter_descent, has_pending_filter_descent},
    test_support::{
        PATIENCE, fixture, in_own_process,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        view::{field, idle, press},
    },
};

const MODULE: &str = "filter::tests::descent";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Default::default()
    }
}
fn rfile(u: &str, name: &str) -> FileEntry {
    remote_file_entry(Location::uri(u), name)
}

type PendingLoad = (RequestId, Rc<dyn Fn(DirectoryEvent)>);

#[derive(Clone, Default)]
struct DeferredRemoteSource {
    inner: RemoteFileSource,
    deferred: Rc<RefCell<HashMap<String, Option<PendingLoad>>>>,
}

impl DeferredRemoteSource {
    fn norm(u: &str) -> String {
        u.trim_end_matches('/').to_owned()
    }
    fn hold(&self, u: &str) {
        self.deferred.borrow_mut().insert(Self::norm(u), None);
    }
    fn batch(&self, u: &str, entries: Vec<FileEntry>) {
        let (id, emit) = self
            .deferred
            .borrow()
            .get(&Self::norm(u))
            .and_then(Clone::clone)
            .unwrap();
        emit(DirectoryEvent::Batch {
            request_id: id,
            entries,
        });
    }
    fn take(&self, u: &str) -> PendingLoad {
        self.deferred
            .borrow_mut()
            .remove(&Self::norm(u))
            .flatten()
            .unwrap()
    }
    fn finish(&self, u: &str) {
        let (request_id, emit) = self.take(u);
        emit(DirectoryEvent::Finished {
            request_id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
    }
    fn fail(&self, u: &str, msg: &str) {
        let (request_id, emit) = self.take(u);
        emit(DirectoryEvent::Failed {
            request_id,
            message: msg.into(),
            refused: false,
            denied: false,
        });
    }
}

impl FileSource for DeferredRemoteSource {
    fn validate_location(&self, loc: &Location) -> Result<(), LocationValidationError> {
        self.inner.validate_location(loc)
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if let Some(u) = req.location.uri_value()
            && let Some(s) = self.deferred.borrow_mut().get_mut(&Self::norm(u))
        {
            *s = Some((req.id, emit));
            return LoadHandle::new(|| {});
        }
        self.inner.enumerate(req, emit)
    }
}

fn type_text(h: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        press(h, Key::Text(ch.to_string()), Mods::default());
    }
}
fn type_fast(h: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        h.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    h.runtime().frame(0.0);
}
fn open_dir(h: &mut Offscreen, place: Where, loc: Location) {
    h.app().open(loc);
    assert!(h.run_until(PATIENCE, |h| place.listed(h.app(), 0)));
    idle(h);
    h.runtime()
        .update(|_: &mut App, tx: &mut Tx| tx.focus(place.view_key(), true));
    idle(h);
}
fn new_host(ui: UiThread, mode: &str, tenxer: bool, src: Rc<dyn FileSource>) -> Offscreen {
    let cfg = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(
        &cfg,
        format!("browser_mode = \"{mode}\"\ntenxer_mode = {tenxer}\n"),
    )
    .unwrap();
    Offscreen::with_source(src, ui, load_settings())
}
fn open_prompt(h: &mut Offscreen, tenxer: bool) {
    press(
        h,
        Key::Text("f".into()),
        if tenxer { Mods::default() } else { ctrl() },
    );
}
fn prompt_state(app: &App, tenxer: bool) -> (&str, (usize, usize)) {
    if tenxer {
        (app.tenxer.prompt.text(), app.tenxer.prompt.edit.range())
    } else {
        (app.filter.state.text(), app.filter.state.edit.range())
    }
}
fn pending(app: &App, tenxer: bool) -> bool {
    if tenxer {
        has_pending_filter_descent(app)
    } else {
        app.filter.descent.is_some()
    }
}

fn remote_source() -> RemoteFileSource {
    let s = RemoteFileSource::new();
    for u in [
        "sftp://server/share",
        "sftp://server/share/docs-alpha",
        "sftp://server/share/docs-beta",
        "trash:///",
        "trash:///opaque-dir",
    ] {
        s.mark_mounted(u);
    }
    s.set_listing(
        "sftp://server/share",
        vec![
            remote_directory_entry("sftp://server/share/docs-alpha", "docs-alpha"),
            remote_directory_entry("sftp://server/share/docs-beta", "docs-beta"),
            rfile("sftp://server/share/readme.md", "readme.md"),
        ],
    );
    s.set_listing(
        "sftp://server/share/docs-alpha",
        vec![rfile("sftp://server/share/docs-alpha/plan.txt", "plan.txt")],
    );
    s.set_listing(
        "sftp://server/share/docs-beta",
        vec![rfile(
            "sftp://server/share/docs-beta/notes.txt",
            "notes.txt",
        )],
    );
    s.set_listing(
        "trash:///",
        vec![
            remote_directory_entry("trash:///opaque-dir", "Old Project"),
            rfile("trash:///opaque-file", "notes.txt"),
        ],
    );
    s.set_listing(
        "trash:///opaque-dir",
        vec![rfile("trash:///opaque-dir/inside.txt", "inside.txt")],
    );
    s
}

#[test]
fn slash_swallow_caret_restore_non_local_descent_and_blur_cancel() {
    in_own_process(
        &format!("{MODULE}::slash_swallow_caret_restore_non_local_descent_and_blur_cancel"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let root = Location::local(folder.path());

            // 1. Empty/whitespace `/` swallow, mid-query caret restore, paste, and blur-refocus cancel.
            for tenxer in [false, true] {
                let (mode, place) = if tenxer {
                    ("columns", Where::Columns)
                } else {
                    ("list", Where::List)
                };
                let mut h = new_host(ui, mode, tenxer, Rc::new(RemoteFileSource::new()));
                open_dir(&mut h, place, root.clone());
                open_prompt(&mut h, tenxer);
                assert!(if tenxer {
                    h.app().tenxer.prompt.kind() == Some(PromptKind::Filter)
                } else {
                    is_open(h.app())
                });

                type_text(&mut h, "/");
                assert_eq!(prompt_state(h.app(), tenxer), ("", (0, 0)));
                assert!(!pending(h.app(), tenxer));
                type_text(&mut h, "   /");
                assert_eq!(prompt_state(h.app(), tenxer), ("   ", (3, 3)));

                press(&mut h, Key::Command('a'), ctrl());
                type_text(&mut h, "readme");
                assert!(h.run_until(PATIENCE, |h| !h.app().filter.found.is_empty()));
                for _ in 0..4 {
                    press(&mut h, Key::Left, Mods::default());
                }
                type_text(&mut h, "/");
                assert_eq!(prompt_state(h.app(), tenxer), ("readme", (2, 2)));

                if !tenxer {
                    h.runtime().update(|a, tx| {
                        a.filter.state.edit.replace_text("foo/bar");
                        let p = a.filter.state.text_edited(Default::default());
                        bar(a).route(a, p, tx);
                    });
                    idle(&mut h);
                    assert_eq!(h.app().filter.state.text(), "foo/bar");
                }

                press(&mut h, Key::Escape, Mods::default());
                open_dir(&mut h, place, root.clone());
                open_prompt(&mut h, tenxer);
                type_fast(&mut h, "pictures/");
                assert!(pending(h.app(), tenxer));
                if tenxer {
                    h.runtime().update(|a, _| a.shortcuts.reference.open());
                    h.runtime().frame(0.0);
                    h.runtime().frame(0.0);
                    assert!(!pending(h.app(), true));
                    h.runtime().update(|a, tx| {
                        a.shortcuts.reference.toggle();
                        a.tenxer.prompt.edit.focused = true;
                        tx.focus("prompt-field", false);
                    });
                } else {
                    let fk = bar(h.app()).field_key();
                    h.runtime()
                        .update(|_, tx| tx.focus("sidebar-place-home", true));
                    h.runtime().frame(0.0);
                    h.runtime().frame(0.0);
                    assert!(!pending(h.app(), false));
                    h.runtime().update(move |a, tx| {
                        a.filter.state.focus_field();
                        tx.focus(fk, false);
                    });
                }
                h.runtime().frame(0.0);
                assert!(h.run_until(PATIENCE, |h| !h.app().filter.found.is_empty()));
                idle(&mut h);
                assert_eq!(h.app().browser().active_location(), Some(root.clone()));
            }

            // 2. Non-local SFTP & Trash descent in Ctrl+F (Columns) and 10xer `f` (List, incl. Down pick).
            {
                let mut h = new_host(ui, "columns", false, Rc::new(remote_source()));
                open_dir(&mut h, Where::Columns, Location::uri("sftp://server/share"));
                open_prompt(&mut h, false);
                type_text(&mut h, "docs/");
                let alpha = Location::uri("sftp://server/share/docs-alpha");
                assert!(h.run_until(PATIENCE, |h| h.app().browser().location_at(0)
                    == Some(alpha.clone())
                    && Where::Columns.listed(h.app(), 0)
                    && field(h) == Some((String::new(), true))));
                assert_eq!(h.app().filter.state.shows(), Shows::InPlace);

                open_dir(&mut h, Where::Columns, Location::uri("trash:///"));
                open_prompt(&mut h, false);
                type_text(&mut h, "project/");
                let tr = Location::uri("trash:///opaque-dir");
                assert!(h.run_until(PATIENCE, |h| h.app().browser().location_at(0)
                    == Some(tr.clone())
                    && field(h) == Some((String::new(), true))));
            }
            {
                let mut h = new_host(ui, "list", true, Rc::new(remote_source()));
                open_dir(&mut h, Where::List, Location::uri("sftp://server/share"));
                open_prompt(&mut h, true);
                type_text(&mut h, "docs");
                press(&mut h, Key::Down, Mods::default());
                type_text(&mut h, "/");
                let beta = Location::uri("sftp://server/share/docs-beta");
                assert!(
                    h.run_until(PATIENCE, |h| h.app().browser().active_location()
                        == Some(beta.clone())
                        && h.app().tenxer.prompt.text().is_empty())
                );

                press(&mut h, Key::Escape, Mods::default());
                open_dir(&mut h, Where::List, Location::uri("trash:///"));
                open_prompt(&mut h, true);
                type_text(&mut h, "project/");
                let tr = Location::uri("trash:///opaque-dir");
                assert!(
                    h.run_until(PATIENCE, |h| h.app().browser().active_location()
                        == Some(tr.clone())
                        && h.app().tenxer.prompt.text().is_empty())
                );
            }
        },
    );
}

#[test]
fn slash_descent_waits_for_deferred_loading_and_queued_debounce_search() {
    in_own_process(
        &format!("{MODULE}::slash_descent_waits_for_deferred_loading_and_queued_debounce_search"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");

            // 1. Deferred remote loading: waits during Load::Loading, descends on Finish, clears on empty/fail.
            let open_loading = |h: &mut Offscreen, place: Where, uri: &str| {
                let loc = Location::uri(uri);
                h.app().open(loc.clone());
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(0) == Some(loc.clone())
                        && place
                            .listing(h.app(), 0)
                            .is_some_and(|c| *c.load() == Load::Loading)
                }));
                idle(h);
                h.runtime().update(|_, tx| tx.focus(place.view_key(), true));
                idle(h);
                loc
            };
            for (tenxer, mode, place) in [
                (false, "columns", Where::Columns),
                (true, "list", Where::List),
            ] {
                let src = DeferredRemoteSource::default();
                for u in [
                    "sftp://server/slow",
                    "sftp://server/slow/docs",
                    "sftp://server/empty",
                    "sftp://server/failing",
                ] {
                    src.inner.mark_mounted(u);
                }
                src.inner.set_listing(
                    "sftp://server/slow/docs",
                    vec![rfile("sftp://server/slow/docs/plan.txt", "plan.txt")],
                );
                for u in [
                    "sftp://server/slow",
                    "sftp://server/empty",
                    "sftp://server/failing",
                ] {
                    src.hold(u);
                }
                let mut h = new_host(ui, mode, tenxer, Rc::new(src.clone()));
                let slow = open_loading(&mut h, place, "sftp://server/slow");
                src.batch(
                    "sftp://server/slow",
                    vec![rfile("sftp://server/slow/docs.txt", "docs.txt")],
                );
                idle(&mut h);
                open_prompt(&mut h, tenxer);
                type_text(&mut h, "docs/");
                assert!(pending(h.app(), tenxer) && h.app().browser().location_at(0) == Some(slow));
                src.batch(
                    "sftp://server/slow",
                    vec![remote_directory_entry("sftp://server/slow/docs", "docs")],
                );
                src.finish("sftp://server/slow");
                let docs = Location::uri("sftp://server/slow/docs");
                assert!(h.run_until(PATIENCE, |h| h.app().browser().location_at(0)
                    == Some(docs.clone())
                    && place.listed(h.app(), 0)));

                for (uri, fail) in [
                    ("sftp://server/empty", false),
                    ("sftp://server/failing", true),
                ] {
                    press(&mut h, Key::Escape, Mods::default());
                    let loc = open_loading(&mut h, place, uri);
                    open_prompt(&mut h, tenxer);
                    type_text(&mut h, "docs/");
                    if fail {
                        src.fail(uri, "connection lost");
                        assert!(h.run_until(PATIENCE, |h| {
                            place
                                .listing(h.app(), 0)
                                .is_some_and(|c| matches!(c.load(), Load::Failed(_)))
                                && !pending(h.app(), tenxer)
                        }));
                    } else {
                        src.finish(uri);
                        assert!(h.run_until(PATIENCE, |h| place.listed(h.app(), 0)
                            && !pending(h.app(), tenxer)));
                    }
                    assert_eq!(h.app().browser().location_at(0), Some(loc));
                }
            }

            // 2. Queued debounce search race descends into `beta`, never stale `alpha`.
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir(dir.path().join("alpha")).unwrap();
            std::fs::create_dir(dir.path().join("beta")).unwrap();
            let (root, beta) = (
                Location::local(dir.path()),
                Location::local(dir.path().join("beta")),
            );
            for tenxer in [false, true] {
                let mut h = new_host(ui, "columns", tenxer, Rc::new(RemoteFileSource::new()));
                open_dir(&mut h, Where::Columns, root.clone());
                open_prompt(&mut h, tenxer);
                type_text(&mut h, "alpha");
                assert!(h.run_until(PATIENCE, |h| h.app().filter.found.len() == 1));
                press(&mut h, Key::Command('a'), ctrl());
                type_fast(&mut h, "beta/");
                std::thread::sleep(DEBOUNCE * 3);
                while glib::MainContext::default().iteration(false) {}
                h.runtime().update(move |a, tx| {
                    assert!(a.filter.debounce.borrow().is_none() && has_pending_search(a));
                    if tenxer {
                        finish_filter_descent(a, tx);
                    } else {
                        descent::finish(a, tx);
                    }
                });
                assert!(pending(h.app(), tenxer));
                assert!(
                    h.run_until(PATIENCE, |h| h.app().browser().active_location()
                        == Some(beta.clone())
                        && Where::Columns.listed(h.app(), 0))
                );
            }
        },
    );
}
