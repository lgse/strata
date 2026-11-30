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
use strata_test_support::PrivateContext;

use super::{FloatingRequest, existing_folder, send_to_with_resolver, take, transferable};
use crate::{
    App,
    chooser::source::OUTSIDE_ROOT,
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    portal::{ChooserKind, PortalError, SelectedResult, local_uri},
    shell,
    test_support::{PATIENCE, hosted, send_key, view::idle},
};

const MODULE: &str = "chooser::floating::tests";

fn run_async<T>(future: impl Future<Output = T>) -> T {
    let context = PrivateContext::new();
    context
        .with_thread_default(|| context.block_on(future))
        .expect("test main context")
}

/// Opens `root` and waits for it to list `name`.
fn open_listing(host: &mut Offscreen, root: &Path, name: &str) {
    host.app().open(Location::local(root));
    let wanted = Location::local(root.join(name));
    let listed = |host: &Offscreen| {
        let browser = host.app().browser();
        let count = browser
            .column_entry_counts(0)
            .map_or(0, |counts| counts.total);
        browser.active_location().as_ref() == Some(&Location::local(root))
            && browser
                .with_entries(0, 0..count, |entries| {
                    entries.iter().any(|entry| entry.location == wanted)
                })
                .unwrap_or(false)
    };
    assert!(host.run_until(PATIENCE, listed), "the folder lists {name}");
    while host.turn() {}
}

/// Runs the row `command` on `path` and takes the chooser it asked for.
fn ask(host: &mut Offscreen, command: &'static str, path: &Path) -> Option<FloatingRequest> {
    ask_at(host, (command, 0), path)
}

/// [`ask`], on a row of the column at `depth`.
fn ask_at(
    host: &mut Offscreen,
    (command, depth): (&'static str, usize),
    path: &Path,
) -> Option<FloatingRequest> {
    let id = shell::id_of(host.app(), &Location::local(path));
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        assert_eq!(
            commands::run(app, command, On::Row((depth, id)), tx),
            Outcome::Ran
        );
    });
    idle(host);
    take(host.app_mut())
}

fn copy_through_chooser(host: &mut Offscreen, (depth, source): (usize, &Path), folder: &Path) {
    let request = ask_at(host, ("copy-to", depth), source).expect("a chooser");
    answer(host, request, Some(folder));
    let copied = folder.join(source.file_name().expect("a name"));
    assert!(
        host.run_until(PATIENCE, |_| copied.exists()),
        "the copy lands"
    );
    idle(host);
}

fn answer(host: &mut Offscreen, request: FloatingRequest, folder: Option<&Path>) {
    let result = match folder {
        Some(folder) => Ok(SelectedResult {
            uris: vec![local_uri(folder).expect("a local URI")],
            ..SelectedResult::default()
        }),
        None => Err(PortalError::Cancelled("dismissed".into())),
    };
    (request.completion)(result);
    idle(host);
}

fn assert_folder_chooser(
    host: &Offscreen,
    request: &FloatingRequest,
    (title, accept): (&str, &str),
    base: &Path,
) {
    let asked = &request.request;
    let browser = host.app().window_size();
    assert!(browser.is_some(), "the browser window has been laid out");
    assert_eq!(
        asked.parent_size_hint, browser,
        "{title}: sized against the browser"
    );
    assert_eq!(
        (asked.title.as_str(), asked.accept_label.as_str()),
        (title, accept)
    );
    assert_eq!(
        (&asked.kind, asked.initial_directory.as_path()),
        (
            &ChooserKind::Open {
                directory: true,
                multiple: false
            },
            base
        )
    );
}

#[test]
fn the_destination_rows_ask_for_a_folder_chooser_and_act_on_its_answer() {
    hosted(
        MODULE,
        "the_destination_rows_ask_for_a_folder_chooser_and_act_on_its_answer",
        |mut host| {
            let temp = tempfile::tempdir().expect("a folder");
            let dest = temp.path().join("dest");
            std::fs::create_dir(&dest).expect("dest");
            for name in ["copied.txt", "moved.txt", "bundle.zip"] {
                std::fs::write(temp.path().join(name), "x\n").expect("a file");
            }
            for (command, name, title, accept) in [
                ("copy-to", "copied.txt", "Copy to", "Copy here"),
                ("move-to", "moved.txt", "Move to", "Move here"),
                ("extract-to", "bundle.zip", "Extract to", "Extract here"),
            ] {
                open_listing(&mut host, temp.path(), name);
                let source = temp.path().join(name);
                let request = ask(&mut host, command, &source).expect(command);
                assert_folder_chooser(&host, &request, (title, accept), temp.path());
                assert!(
                    ask(&mut host, command, &source).is_none(),
                    "{command}: one chooser at a time"
                );
                assert!(
                    super::take_raise(host.app_mut()),
                    "{command}: asked again, the open one is brought forward"
                );
                let chosen = (command != "extract-to").then_some(dest.as_path());
                answer(&mut host, request, chosen);
                if chosen.is_none() {
                    continue;
                }
                // The transfer ends by showing its destination: the next row is asked from
                // the source folder only once that has happened.
                let (landed, shown) = (dest.join(name), Some(Location::local(&dest)));
                let settled = |host: &Offscreen| {
                    landed.exists() && host.app().browser().active_location() == shown
                };
                assert!(
                    host.run_until(PATIENCE, settled),
                    "{command}: lands in the folder chosen and shows it"
                );
            }
            let landed =
                |_: &Offscreen| dest.join("moved.txt").exists() && dest.join("copied.txt").exists();
            assert!(
                host.run_until(PATIENCE, landed),
                "both transfers land in the folder chosen"
            );
            assert!(
                temp.path().join("copied.txt").exists(),
                "a copy leaves its source"
            );
            assert!(
                !temp.path().join("moved.txt").exists(),
                "a move takes its source"
            );
            open_listing(&mut host, temp.path(), "bundle.zip");
            let again = ask(&mut host, "extract-to", &temp.path().join("bundle.zip"));
            assert!(
                again.is_some(),
                "a cancelled chooser lets the next one open"
            );
        },
    );
}

#[test]
fn a_chosen_copy_leaves_the_browser_on_its_destination() {
    hosted(
        MODULE,
        "a_chosen_copy_leaves_the_browser_on_its_destination",
        |mut host| {
            let temp = tempfile::tempdir().expect("a folder");
            let (dest, sub) = (temp.path().join("dest"), temp.path().join("sub"));
            for folder in [&dest, &sub] {
                std::fs::create_dir(folder).expect("a folder");
            }
            std::fs::write(temp.path().join("top.txt"), "x\n").expect("a file");
            std::fs::write(sub.join("inner.txt"), "x\n").expect("a file");
            open_listing(&mut host, temp.path(), "top.txt");
            copy_through_chooser(&mut host, (0, &temp.path().join("top.txt")), &dest);
            host.run_until(PATIENCE, |host| {
                host.app().browser().active_location() == Some(Location::local(&dest))
            });
            assert_eq!(
                host.app().browser().active_location(),
                Some(Location::local(&dest)),
                "a folder the shown one holds"
            );
            open_listing(&mut host, temp.path(), "sub");
            host.app().browser().descend(0, Location::local(&sub));
            let opened = |host: &Offscreen| {
                host.app().browser().active_location() == Some(Location::local(&sub))
            };
            assert!(
                host.run_until(PATIENCE, opened),
                "the subfolder's column opens"
            );
            idle(&mut host);
            copy_through_chooser(&mut host, (1, &sub.join("inner.txt")), temp.path());
            host.run_until(PATIENCE, |host| {
                host.app().browser().active_location() == Some(Location::local(temp.path()))
            });
            assert_eq!(
                host.app().browser().active_location(),
                Some(Location::local(temp.path())),
                "the open ancestor column"
            );
        },
    );
}

#[test]
fn only_existing_folders_are_destinations() {
    let temp = tempfile::tempdir().expect("a folder");
    let file = temp.path().join("file.txt");
    std::fs::write(&file, "x\n").expect("a file");
    let refused = Err("Choose an existing folder.".to_owned());
    for (path, expected) in [
        (temp.path().to_path_buf(), Ok(temp.path().to_path_buf())),
        (temp.path().join("missing"), refused.clone()),
        (file, refused),
    ] {
        assert_eq!(run_async(existing_folder(&path)), expected, "{path:?}");
    }
}

#[test]
fn a_move_leaves_out_what_cannot_be_removed_from_where_it_is() {
    let local = Location::local("/tmp/a");
    let inside_trashed = Location::uri("trash:///folder/inner");
    for (sources, move_sources, allowed) in [
        (vec![], false, false),
        (vec![local.clone()], false, true),
        (vec![local.clone()], true, true),
        (vec![local.clone(), inside_trashed.clone()], false, true),
        (vec![local, inside_trashed], true, false),
    ] {
        assert_eq!(
            transferable(&sources, move_sources),
            allowed,
            "{sources:?} move={move_sources}"
        );
    }
}

#[test]
fn send_to_opens_confined_chooser_refuses_outside_symlinks_and_copies_without_navigating() {
    hosted(
        MODULE,
        "send_to_opens_confined_chooser_refuses_outside_symlinks_and_copies_without_navigating",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let source_dir = temp.path().join("source");
            let drive = temp.path().join("drive");
            let photos = drive.join("Photos");
            let outside = temp.path().join("outside");
            for dir in [&source_dir, &drive, &photos, &outside] {
                std::fs::create_dir_all(dir).expect("create dir");
            }
            let escape_link = drive.join("escape");
            symlink(&outside, &escape_link).expect("create escape symlink");
            let note = source_dir.join("note.txt");
            std::fs::write(&note, "hello usb").expect("write source");

            open_listing(&mut host, &source_dir, "note.txt");

            let device_id = "volume:confined-usb";
            let current_root: Rc<RefCell<Option<PathBuf>>> =
                Rc::new(RefCell::new(Some(drive.clone())));
            let resolver = {
                let current_root = Rc::clone(&current_root);
                Rc::new(move |id: &str| {
                    (id == device_id)
                        .then(|| current_root.borrow().clone())
                        .flatten()
                })
            };

            let sources = vec![Location::local(&note)];
            let resolver_for_open = Rc::clone(&resolver);
            host.runtime().update(move |app: &mut App, _| {
                send_to_with_resolver(app, device_id.to_owned(), sources, resolver_for_open);
            });
            assert!(
                host.run_until(PATIENCE, |h| h.app().chooser.floating.pending.is_some()),
                "confined send-to chooser request becomes pending"
            );
            let request = take(host.app_mut()).expect("send-to chooser request");
            let canonical_drive = std::fs::canonicalize(&drive).expect("canonical drive");
            let canonical_photos = std::fs::canonicalize(&photos).expect("canonical photos");
            assert_folder_chooser(
                &host,
                &request,
                ("Send to folder", "Copy here"),
                &canonical_drive,
            );
            assert_eq!(
                request.source.root_limit.as_deref(),
                Some(canonical_drive.as_path()),
                "source is confined to the device root"
            );
            assert!(request.destination.confined, "destination host is confined");
            assert!(
                !request.destination.allow_create,
                "Send to folder disables New Folder creation"
            );

            // Validator refuses off-device paths and off-device symlinks with OUTSIDE_ROOT.
            let outside_err = run_async((request.destination.validate)(&outside));
            assert_eq!(outside_err, Err(OUTSIDE_ROOT.to_owned()));
            let symlink_err = run_async((request.destination.validate)(&escape_link));
            assert_eq!(symlink_err, Err(OUTSIDE_ROOT.to_owned()));

            // When the device disappears, validator refuses with unavailable message.
            current_root.replace(None);
            let unmounted_err = run_async((request.destination.validate)(&canonical_photos));
            assert_eq!(
                unmounted_err,
                Err("The removable device is no longer available.".to_owned())
            );
            current_root.replace(Some(drive.clone()));

            // Valid subfolder inside the device passes validation and records validated_root.
            let validated = run_async((request.destination.validate)(&canonical_photos))
                .expect("in-device folder validates");
            assert_eq!(validated, canonical_photos);

            answer(&mut host, request, Some(&validated));
            let copied = photos.join("note.txt");
            assert!(
                host.run_until(PATIENCE, |_| copied.exists()),
                "file copies to chosen in-device subfolder"
            );
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location(),
                Some(Location::local(&source_dir)),
                "Send to never navigates away from the source folder"
            );
            assert_eq!(
                shell::preferences(host.app()).send_to_recent_destinations(device_id),
                [PathBuf::from("Photos")],
                "chosen subfolder is remembered for the device"
            );

            // Choosing the drive root copies without recording an empty recent path.
            let sources = vec![Location::local(&note)];
            let resolver_for_root = Rc::clone(&resolver);
            host.runtime().update(move |app: &mut App, _| {
                send_to_with_resolver(app, device_id.to_owned(), sources, resolver_for_root);
            });
            assert!(host.run_until(PATIENCE, |h| h.app().chooser.floating.pending.is_some()));
            let root_request = take(host.app_mut()).expect("root request");
            let validated_root = run_async((root_request.destination.validate)(&canonical_drive))
                .expect("drive root validates");
            answer(&mut host, root_request, Some(&validated_root));
            assert!(
                host.run_until(PATIENCE, |_| drive.join("note.txt").exists()),
                "file copies to drive root"
            );
            assert_eq!(
                shell::preferences(host.app()).send_to_recent_destinations(device_id),
                [PathBuf::from("Photos")],
                "drive root is not added to recent destinations"
            );

            // Opening Send to folder when the device is gone shows Destination unavailable dialog.
            current_root.replace(None);
            let sources = vec![Location::local(&note)];
            host.runtime().update(move |app: &mut App, _| {
                send_to_with_resolver(app, device_id.to_owned(), sources, resolver);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    crate::error_dialog::shown_details(h.app())
                        .is_some_and(|(_, _, title, _, _)| title == "Destination unavailable")
                }),
                "unavailable device shows Destination unavailable error dialog"
            );
            assert!(take(host.app_mut()).is_none(), "no chooser opens");
        },
    );
}

#[test]
fn send_to_confined_chooser_hides_sidebar_blocks_global_search_and_disables_new_folder() {
    hosted(
        MODULE,
        "send_to_confined_chooser_hides_sidebar_blocks_global_search_and_disables_new_folder",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let drive = temp.path().join("usb");
            std::fs::create_dir_all(drive.join("Sub")).expect("usb/Sub");
            let src = temp.path().join("doc.txt");
            std::fs::write(&src, "abc").expect("src");
            open_listing(&mut host, temp.path(), "doc.txt");

            let drive_clone = drive.clone();
            host.runtime().update(move |app: &mut App, _| {
                send_to_with_resolver(
                    app,
                    "volume:usb".to_owned(),
                    vec![Location::local(src)],
                    Rc::new(move |_| Some(drive_clone.clone())),
                );
            });
            assert!(host.run_until(PATIENCE, |h| h.app().chooser.floating.pending.is_some()));
            let FloatingRequest {
                request,
                source,
                destination,
                completion,
            } = take(host.app_mut()).expect("floating request");

            // Mount the chooser request into a real chooser App state on the same UI thread.
            let initial = Location::local(request.initial_directory.clone());
            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let chooser_app = App::new_chooser(
                &ui,
                crate::startup::load_settings(),
                (request, source, Some(destination), completion),
            );
            chooser_app.open(initial.clone());
            let mut chooser = Offscreen::from_app(ui, chooser_app, (800.0, 560.0));
            assert!(chooser.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&initial)
            }));
            idle(&mut chooser);

            assert!(chooser.app().chooser.is_confined(), "chooser is confined");
            assert!(
                !chooser.app().chooser.allows_create(),
                "chooser forbids creating folders"
            );
            assert!(
                !chooser
                    .runtime()
                    .elements()
                    .iter()
                    .any(|el| el.key.as_deref().is_some_and(|k| k.starts_with("sidebar-"))),
                "sidebar is hidden in confined Send to chooser"
            );

            // Ctrl+K must not open global search palette while confined.
            send_key(
                &mut chooser,
                KeyEvent {
                    key: Key::Text("k".to_owned()),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            idle(&mut chooser);
            assert!(
                !chooser.app().palette.state().is_open(),
                "Ctrl+K is blocked in confined Send to chooser"
            );

            // Background context menu shows New Folder disabled.
            chooser.runtime().update(|app: &mut App, tx: &mut Tx| {
                crate::menus::open(
                    app,
                    crate::menus::Request {
                        depth: 0,
                        entry: None,
                        anchor: Rect::new(20.0, 20.0, 0.0, 0.0),
                    },
                    tx,
                );
            });
            idle(&mut chooser);
            let new_folder = chooser
                .app()
                .menu
                .state
                .model()
                .and_then(|model| {
                    model
                        .sections
                        .iter()
                        .flat_map(|s| &s.items)
                        .find(|i| &*i.action == "new-folder")
                })
                .expect("New Folder row");
            assert!(
                !new_folder.enabled,
                "New Folder is disabled in confined Send to chooser"
            );
        },
    );
}
