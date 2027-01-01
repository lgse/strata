// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    future::Future,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    rc::Rc,
};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::contract::Rect;
use strata_core::model::Location;
use strata_fs::services::FileSource;
use strata_test_support::PrivateContext;

use super::{
    FloatingRequest, choose_transfer, existing_file, existing_folder, pick_file,
    send_to_with_resolver, take, transferable,
};
use crate::{
    App,
    chooser::source::{ChooserFileSource, OUTSIDE_ROOT},
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    portal::{ChooserKind, PortalError, SelectedResult, local_uri},
    shell,
    test_support::{
        PATIENCE, hosted, hosted_with_source,
        remote::{RemoteFileSource, remote_directory_entry, remote_file_entry},
        send_key,
        view::idle,
    },
};

const MODULE: &str = "chooser::floating::tests";

fn run_async<T>(future: impl Future<Output = T>) -> T {
    let ctx = PrivateContext::new();
    ctx.with_thread_default(|| ctx.block_on(future)).unwrap()
}

fn open_listing(h: &mut Offscreen, root: &Path, name: &str) {
    let (loc, want) = (Location::local(root), Location::local(root.join(name)));
    h.app().open(loc.clone());
    assert!(h.run_until(PATIENCE, |h| {
        let b = h.app().browser();
        let n = b.column_entry_counts(0).map_or(0, |c| c.total);
        b.active_location().as_ref() == Some(&loc)
            && b.with_entries(0, 0..n, |es| es.iter().any(|e| e.location == want))
                .unwrap_or(false)
    }));
    while h.turn() {}
}

fn ask(h: &mut Offscreen, cmd: &'static str, depth: usize, p: &Path) -> Option<FloatingRequest> {
    let id = shell::id_of(h.app(), &Location::local(p));
    h.runtime().update(move |a: &mut App, tx: &mut Tx| {
        assert_eq!(
            commands::run(a, cmd, On::Row((depth, id)), tx),
            Outcome::Ran
        );
    });
    idle(h);
    take(h.app_mut())
}

fn answer(h: &mut Offscreen, req: FloatingRequest, folder: Option<&Path>) {
    let res = match folder {
        Some(f) => Ok(SelectedResult {
            uris: vec![local_uri(f).unwrap()],
            ..Default::default()
        }),
        None => Err(PortalError::Cancelled("dismissed".into())),
    };
    (req.completion)(res);
    idle(h);
}

fn check_req(h: &Offscreen, req: &FloatingRequest, title: &str, accept: &str, base: &Path) {
    let a = &req.request;
    assert_eq!(a.parent_size_hint, h.app().window_size());
    assert_eq!((a.title.as_str(), a.accept_label.as_str()), (title, accept));
    assert_eq!(a.initial_directory.as_path(), base);
    assert!(matches!(
        a.kind,
        ChooserKind::Open {
            directory: true,
            multiple: false
        }
    ));
}

#[test]
fn existing_folder_and_transferable_validate_destinations_and_sources() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("file.txt");
    std::fs::write(&file, "x\n").unwrap();
    let err = Err("Choose an existing folder.".to_owned());
    for (p, want) in [
        (temp.path().to_path_buf(), Ok(temp.path().to_path_buf())),
        (temp.path().join("missing"), err.clone()),
        (file.clone(), err),
    ] {
        let want = want.map(Location::local);
        assert_eq!(run_async(existing_folder(&Location::local(p))), want);
    }
    let not_file = Err("This path is not a file.".to_owned());
    for (p, want) in [
        (file.clone(), Ok(file.clone())),
        (temp.path().to_path_buf(), not_file.clone()),
        (temp.path().join("missing"), not_file),
    ] {
        let want = want.map(Location::local);
        assert_eq!(run_async(existing_file(&Location::local(p))), want);
    }
    let (loc, trash) = (
        Location::local("/tmp/a"),
        Location::uri("trash:///folder/inner"),
    );
    for (srcs, mv, ok) in [
        (vec![], false, false),
        (vec![loc.clone()], false, true),
        (vec![loc.clone()], true, true),
        (vec![loc.clone(), trash.clone()], false, true),
        (vec![loc, trash], true, false),
    ] {
        assert_eq!(transferable(&srcs, mv), ok);
    }
}

#[test]
fn floating_destination_and_confined_send_to_choosers_lifecycle() {
    hosted(
        MODULE,
        "floating_destination_and_confined_send_to_choosers_lifecycle",
        |mut h| {
            let temp = tempfile::tempdir().unwrap();
            let (dest, sub, drive, outside) = (
                temp.path().join("dest"),
                temp.path().join("sub"),
                temp.path().join("drive"),
                temp.path().join("outside"),
            );
            let photos = drive.join("Photos");
            for d in [&dest, &sub, &photos, &outside] {
                std::fs::create_dir_all(d).unwrap();
            }
            let escape_link = drive.join("escape");
            symlink(&outside, &escape_link).unwrap();
            for name in ["copied.txt", "moved.txt", "bundle.zip"] {
                std::fs::write(temp.path().join(name), "x\n").unwrap();
            }
            std::fs::write(sub.join("inner.txt"), "x\n").unwrap();

            // 1. Copy/Move/Extract-to open single folder chooser, raise duplicate, and navigate on copy/move.
            for (cmd, name, title, accept) in [
                ("copy-to", "copied.txt", "Copy to", "Copy here"),
                ("move-to", "moved.txt", "Move to", "Move here"),
                ("extract-to", "bundle.zip", "Extract to", "Extract here"),
                (
                    "extract-to-delete",
                    "bundle.zip",
                    "Extract to",
                    "Extract here and delete",
                ),
            ] {
                open_listing(&mut h, temp.path(), name);
                let src = temp.path().join(name);
                let req = ask(&mut h, cmd, 0, &src).expect(cmd);
                check_req(&h, &req, title, accept, temp.path());
                assert!(ask(&mut h, cmd, 0, &src).is_none());
                assert!(super::take_raise(h.app_mut()));
                let chosen = (!cmd.starts_with("extract-to")).then_some(dest.as_path());
                answer(&mut h, req, chosen);
                if chosen.is_some() {
                    assert!(h.run_until(PATIENCE, |h| dest.join(name).exists()
                        && h.app().browser().active_location() == Some(Location::local(&dest))));
                }
            }
            assert!(temp.path().join("copied.txt").exists());
            assert!(!temp.path().join("moved.txt").exists());

            open_listing(&mut h, temp.path(), "copied.txt");
            h.app().browser().descend(0, Location::local(&sub));
            assert!(
                h.run_until(PATIENCE, |h| h.app().browser().active_location()
                    == Some(Location::local(&sub)))
            );
            idle(&mut h);
            let req = ask(&mut h, "copy-to", 1, &sub.join("inner.txt")).unwrap();
            answer(&mut h, req, Some(temp.path()));
            assert!(
                h.run_until(PATIENCE, |h| temp.path().join("inner.txt").exists()
                    && h.app().browser().active_location()
                        == Some(Location::local(temp.path())))
            );

            // 2. Confined Send-to: validation, UI confinement, copy without navigating, recent tracking, unavailable error.
            let note = temp.path().join("copied.txt");
            let dev_id = "volume:confined-usb";
            let cur_root: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(Some(drive.clone())));
            let resolver = {
                let r = Rc::clone(&cur_root);
                Rc::new(move |id: &str| (id == dev_id).then(|| r.borrow().clone()).flatten())
            };
            let ask_send = |h: &mut Offscreen| {
                let (srcs, r) = (vec![Location::local(&note)], Rc::clone(&resolver));
                h.runtime()
                    .update(move |a, _| send_to_with_resolver(a, dev_id.into(), srcs, r));
                assert!(h.run_until(PATIENCE, |h| h.app().chooser.floating.pending.is_some()));
                take(h.app_mut()).unwrap()
            };

            let req = ask_send(&mut h);
            let (cdrive, cphotos) = (
                std::fs::canonicalize(&drive).unwrap(),
                std::fs::canonicalize(&photos).unwrap(),
            );
            check_req(&h, &req, "Send to folder", "Copy here", &cdrive);
            assert_eq!(req.source.root_limit.as_deref(), Some(cdrive.as_path()));
            assert!(req.destination.confined && !req.destination.allow_create);
            for bad in [&outside, &escape_link] {
                assert_eq!(
                    run_async((req.destination.validate)(&Location::local(bad))),
                    Err(OUTSIDE_ROOT.into())
                );
            }
            cur_root.replace(None);
            assert_eq!(
                run_async((req.destination.validate)(&Location::local(&cphotos))),
                Err("The removable device is no longer available.".into())
            );
            cur_root.replace(Some(drive.clone()));
            assert_eq!(
                run_async((req.destination.validate)(&Location::local(&cphotos))),
                Ok(Location::local(&cphotos))
            );

            let ui = crate::startup::UiThread::claim().unwrap();
            let FloatingRequest {
                request,
                initial,
                source,
                destination,
                completion,
            } = req;
            let app = App::new_chooser(
                &ui,
                crate::startup::load_settings(),
                (request, source, Some(destination), completion),
            );
            app.open(initial.clone());
            let mut ch = Offscreen::from_app(ui, app, (800.0, 560.0));
            assert!(
                ch.run_until(PATIENCE, |h| h.app().browser().active_location()
                    == Some(initial.clone()))
            );
            idle(&mut ch);
            assert!(ch.app().chooser.is_confined() && !ch.app().chooser.allows_create());
            assert!(
                !ch.runtime()
                    .elements()
                    .iter()
                    .any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("sidebar-")))
            );
            let ctrl = Mods {
                ctrl: true,
                ..Default::default()
            };
            send_key(
                &mut ch,
                KeyEvent {
                    key: Key::Text("k".into()),
                    mods: ctrl,
                },
            );
            idle(&mut ch);
            assert!(!ch.app().palette.state().is_open());
            ch.runtime().update(|a, tx| {
                crate::menus::open(
                    a,
                    crate::menus::Request {
                        depth: 0,
                        entry: None,
                        anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
                    },
                    tx,
                )
            });
            idle(&mut ch);
            let items = ch
                .app()
                .menu
                .state
                .model()
                .unwrap()
                .sections
                .iter()
                .flat_map(|s| &s.items);
            assert!(
                !items
                    .into_iter()
                    .find(|i| &*i.action == "new-folder")
                    .unwrap()
                    .enabled
            );
            for _ in 0..2 {
                send_key(
                    &mut ch,
                    KeyEvent {
                        key: Key::Escape,
                        mods: Mods::default(),
                    },
                );
            }
            idle(&mut ch);
            drop(ch);
            idle(&mut h);

            for (target, expected_file) in [
                (&cphotos, photos.join("copied.txt")),
                (&cdrive, drive.join("copied.txt")),
            ] {
                let r = ask_send(&mut h);
                assert_eq!(
                    run_async((r.destination.validate)(&Location::local(target))),
                    Ok(Location::local(target))
                );
                answer(&mut h, r, Some(target));
                assert!(h.run_until(PATIENCE, |_| expected_file.exists()));
                idle(&mut h);
                assert_eq!(
                    h.app().browser().active_location(),
                    Some(Location::local(temp.path()))
                );
                assert_eq!(
                    shell::preferences(h.app()).send_to_recent_destinations(dev_id),
                    [PathBuf::from("Photos")]
                );
            }

            cur_root.replace(None);
            let srcs = vec![Location::local(&note)];
            h.runtime()
                .update(move |a, _| send_to_with_resolver(a, dev_id.into(), srcs, resolver));
            assert!(h.run_until(PATIENCE, |h| {
                crate::error_dialog::shown_details(h.app())
                    .is_some_and(|(_, _, t, _, _)| t == "Destination unavailable")
            }));
            assert!(take(h.app_mut()).is_none());
        },
    );
}

#[test]
fn concurrent_windows_generate_distinct_tokens_and_dropped_completion_resets_open() {
    crate::test_support::in_own_process(
        &format!(
            "{MODULE}::concurrent_windows_generate_distinct_tokens_and_dropped_completion_resets_open"
        ),
        &[],
        || {
            let ui = crate::startup::UiThread::claim().unwrap();
            let temp = tempfile::tempdir().unwrap();
            let file = temp.path().join("note.txt");
            std::fs::write(&file, "x\n").unwrap();

            let mut w1 = Offscreen::new(ui, crate::startup::load_settings());
            let mut w2 = Offscreen::new(ui, crate::startup::load_settings());
            open_listing(&mut w1, temp.path(), "note.txt");
            open_listing(&mut w2, temp.path(), "note.txt");

            let req1 = ask(&mut w1, "copy-to", 0, &file).expect("first window chooser");
            let req2 = ask(&mut w2, "copy-to", 0, &file).expect("second window chooser");
            assert_ne!(
                req1.request.token, req2.request.token,
                "simultaneous floating choosers across windows must not collide on window key"
            );

            // Dropping a floating request without invoking its completion still clears `open`.
            drop(req1);
            idle(&mut w1);
            let retry = ask(&mut w1, "copy-to", 0, &file).expect("reopened after dropped request");
            assert_ne!(retry.request.token, req2.request.token);

            answer(&mut w1, retry, None);
            answer(&mut w2, req2, None);
        },
    );
}

#[test]
fn file_picker_asks_for_one_file_and_delivers_it() {
    hosted(
        MODULE,
        "file_picker_asks_for_one_file_and_delivers_it",
        |mut h| {
            let temp = tempfile::tempdir().unwrap();
            let file = temp.path().join("Report.docx");
            std::fs::write(&file, b"x").unwrap();
            open_listing(&mut h, temp.path(), "Report.docx");
            let picked = Rc::new(RefCell::new(None));
            for answered in [None, Some(file.as_path())] {
                let seen = Rc::clone(&picked);
                h.runtime().update(move |a: &mut App, _: &mut Tx| {
                    pick_file(a, "Choose".into(), "Open".into(), move |_, _, path| {
                        *seen.borrow_mut() = Some(path);
                    });
                });
                idle(&mut h);
                let req = take(h.app_mut()).expect("a file chooser request");
                assert!(matches!(
                    req.request.kind,
                    ChooserKind::Open {
                        directory: false,
                        multiple: false
                    }
                ));
                assert_eq!(req.request.initial_directory.as_path(), temp.path());
                assert!(!req.destination.allow_create);
                answer(&mut h, req, answered);
                assert_eq!(
                    picked.borrow_mut().take(),
                    Some(answered.map(Path::to_path_buf))
                );
            }
        },
    );
}

#[test]
fn a_transfer_opens_on_the_remote_folder_and_chooses_one_there() {
    let source = RemoteFileSource::new();
    let (docs, sub) = ("sftp://pick.test/docs", "sftp://pick.test/docs/sub");
    source.mark_mounted(docs);
    source.mark_mounted(sub);
    source.set_listing(
        docs,
        vec![
            remote_directory_entry(sub, "sub"),
            remote_file_entry(Location::uri(format!("{docs}/a.txt")), "a.txt"),
        ],
    );
    let browsed = source.clone();
    hosted_with_source(
        MODULE,
        "a_transfer_opens_on_the_remote_folder_and_chooses_one_there",
        move || Rc::new(browsed),
        move |mut h| {
            let docs = Location::uri(docs);
            h.app().open(docs.clone());
            assert!(h.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 2)
            }));
            let sources = vec![Location::local("/tmp/a.txt")];
            h.runtime()
                .update(move |a, _| choose_transfer(a, sources, false));
            idle(&mut h);
            let mut asked = None;
            h.runtime().update(|a, _| asked = take(a));
            let mut asked = asked.expect("a chooser");
            assert_eq!(asked.initial, docs);
            asked.source =
                ChooserFileSource::over(Rc::new(source), None, asked.source.takes_remote);
            asked.destination.validate = Rc::new(|folder| {
                let folder = folder.clone();
                Box::pin(async move { Ok(folder) })
            });
            let chosen = Rc::new(RefCell::new(None));
            let answer = chosen.clone();
            let ui = crate::startup::UiThread::claim().unwrap();
            let app = App::new_chooser(
                &ui,
                crate::startup::load_settings(),
                (
                    asked.request,
                    asked.source,
                    Some(asked.destination),
                    Box::new(move |result| *answer.borrow_mut() = Some(result)),
                ),
            );
            app.open(asked.initial);
            let mut chooser = Offscreen::from_app(ui, app, (800.0, 560.0));
            assert!(chooser.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 2)
            }));
            chooser.runtime().update(|a, _| {
                a.browser.commit_selection();
                a.browser.set_selection(0, &[0], Some(0));
            });
            idle(&mut chooser);
            chooser.runtime().update(crate::chooser::accept::accept);
            assert!(chooser.run_until(PATIENCE, |_| chosen.borrow().is_some()));
            let answered = chosen.borrow_mut().take().unwrap().expect("a folder");
            assert_eq!(answered.uris, [sub]);
        },
    );
}

#[test]
fn only_a_transfer_chooser_reaches_remote_folders() {
    for (uri, reached) in [
        ("sftp://pick.test/docs", true),
        ("trash:///", false),
        ("network:///", false),
        ("admin:///etc", false),
    ] {
        let folder = Location::uri(uri);
        for (takes_remote, allowed) in [(true, reached), (false, false)] {
            let remote = RemoteFileSource::new();
            remote.mark_mounted(uri);
            let source = ChooserFileSource::over(Rc::new(remote), None, takes_remote);
            assert_eq!(source.validate_location(&folder).is_ok(), allowed, "{uri}");
        }
    }
}
