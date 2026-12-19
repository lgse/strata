// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use gio::prelude::{FileExt, ObjectExt};
use rune::{Cursor, Key, Mods, PointerButton, TitlebarAction, Tx};
use strata_core::model::Location;
use strata_fs::services::LocationValidationError;

use crate::{
    App,
    chooser::source::ChooserFileSource,
    commands::{self, On, Outcome},
    error_dialog,
    host::offscreen::Offscreen,
    open_failed,
    portal::{ChooserKind, ChooserRequest},
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, folder_of, hosted, hosted_with_source, in_own_process,
        remote::{RemoteFileSource, next_reply, remote_file_entry},
        view::{self, idle, press},
    },
};

const MODULE: &str = "location::tests";

fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|a, tx| out = Some(f(a, tx)));
    idle(host);
    out.unwrap()
}
fn focused(host: &mut Offscreen) -> Option<String> {
    act(host, |_, tx| tx.focused().map(str::to_owned))
}
fn tap(host: &mut Offscreen, key: Key) {
    press(host, key, Mods::default());
}
fn edit(host: &mut Offscreen) {
    assert_eq!(
        act(host, |a, tx| commands::run(a, "location", On::Focus, tx)),
        Outcome::Ran
    );
    assert!(host.app().location.state.entry_focused());
}
fn submit(host: &mut Offscreen, text: &str) {
    edit(host);
    let text = text.to_owned();
    act(host, move |a, _| {
        let mut t = rune::TextEdit::new(&text);
        t.focused = true;
        a.location.state.edit = t;
    });
    tap(host, Key::Enter);
}
fn reopened(host: &mut Offscreen) -> String {
    edit(host);
    let text = host.app().location.state.edit.text.clone();
    tap(host, Key::Escape);
    text
}
fn dialog_name(host: &Offscreen) -> Option<String> {
    view::all(&host.tree(), &|n| n["role"] == "dialog")
        .first()
        .map(|d| view::text(d, "name"))
}
fn dismiss(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| dialog_name(h).is_some()));
    tap(host, Key::Escape);
    assert!(host.run_until(PATIENCE, |h| dialog_name(h).is_none()));
}
fn hover(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key}"))
        .visible;
    let pt = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(pt.0, pt.1);
    idle(host);
    pt
}
fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = hover(host, key);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

/// Lets Rune's double-click interval pass, so the next press on a drag region starts a new
/// gesture instead of pairing with the last one as a titlebar double-click.
fn outlast_double_click(host: &mut Offscreen) {
    let interval = host.runtime_ref().double_click_interval;
    let _ = host.step_virtual(interval + 0.05);
    idle(host);
}

fn crumb_space_drags_the_window_and_the_current_name_edits(host: &mut Offscreen) {
    let (x, y) = hover(host, "location-crumbs-space");
    assert_eq!(host.runtime().cursor(), Cursor::Default);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
    assert!(host.app().location.state.entry_focused());
    tap(host, Key::Escape);
    assert!(!host.app().location.state.editing());

    outlast_double_click(host);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_move(x + 12.0, y);
    assert_eq!(
        host.runtime().take_titlebar_action(),
        Some(TitlebarAction::Drag)
    );
    host.runtime().pointer_up(x + 12.0, y);
    idle(host);
    assert!(!host.app().location.state.editing());

    outlast_double_click(host);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_move(x + 4.0, y + 2.0);
    host.runtime().pointer_up(x + 4.0, y + 2.0);
    idle(host);
    assert!(host.app().location.state.entry_focused());
    tap(host, Key::Escape);
    assert!(!host.app().location.state.editing());

    hover(host, "location-current");
    assert_eq!(host.runtime().cursor(), Cursor::Pointer);
    click(host, "location-current");
    assert!(host.app().location.state.entry_focused());
}

#[test]
fn strip_focus_hierarchy_menu_middle_click_and_local_submit_flows() {
    for (input, exp) in [
        (
            " 'smb://alice:secret@host/share' ",
            "smb://alice@host/share",
        ),
        (r#" "file:///tmp/my%20docs" "#, "file:///tmp/my%20docs"),
        (r"/tmp/my\ docs", r"/tmp/my\ docs"),
    ] {
        assert_eq!(super::intents::typed(input), Ok(exp.to_owned()));
    }

    hosted(
        MODULE,
        "strip_focus_hierarchy_menu_middle_click_and_local_submit_flows",
        |mut host| {
            let folder = folder_of(&["one.txt"]);
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| h.app().location.shown.is_some()));
            idle(&mut host);

            let (docs, report) = (
                folder.path().join("my docs"),
                folder.path().join("report.md"),
            );
            std::fs::create_dir(&docs).unwrap();
            std::fs::write(&report, "notes\n").unwrap();
            let path = |p: &std::path::Path| p.display().to_string();
            let folder_path = path(folder.path());

            // Blur vs Escape focus return, click-to-edit vs copy button, and hierarchy menu.
            edit(&mut host);
            act(&mut host, |_, tx| tx.focus("header-search", true));
            assert!(
                !host.app().location.state.editing()
                    && focused(&mut host).as_deref() == Some("header-search")
            );
            edit(&mut host);
            tap(&mut host, Key::Escape);
            assert_eq!(
                focused(&mut host),
                shell::view_focus(host.app()).map(str::to_owned)
            );

            crumb_space_drags_the_window_and_the_current_name_edits(&mut host);
            tap(&mut host, Key::Escape);
            click(&mut host, "location-copy");
            assert!(!host.app().location.state.entry_focused());

            let (x, y) = hover(&mut host, "location-crumbs");
            host.runtime().secondary_down(x, y);
            host.turn();
            host.runtime().secondary_up(x, y);
            idle(&mut host);
            let holds: Vec<_> = shell::parts(host.app())
                .active()
                .filter_map(|p| (p.keyboard)(host.app()))
                .collect();
            assert!(host.app().location.state.menu().is_some() && holds == [commands::Holds::Menu]);
            tap(&mut host, Key::Escape);

            // Relative/missing paths error without losing view focus; local file reveals; escaped & file:// open; non-local file:// rejected.
            for bad in ["not/absolute", &path(&folder.path().join("missing"))] {
                submit(&mut host, bad);
                assert!(host.run_until(PATIENCE, |h| dialog_name(h).as_deref()
                    == Some("Unable to open location")));
                dismiss(&mut host);
                assert_eq!(
                    focused(&mut host),
                    shell::view_focus(host.app()).map(str::to_owned)
                );
                assert_eq!(reopened(&mut host), folder_path);
            }

            submit(&mut host, &path(&report));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .selected_entries()
                    .iter()
                    .any(|e| e.location == Location::local(&report))
            }));
            idle(&mut host);
            assert_eq!(reopened(&mut host), folder_path);

            let docs_loc = Location::local(&docs);
            for pasted in [
                format!("{}/my\\ docs", folder.path().display()),
                gio::File::for_path(&docs).uri().to_string(),
            ] {
                host.app().open(Location::local(folder.path()));
                assert!(host.run_until(PATIENCE, |h| h.app().location.shown
                    == Some(Location::local(folder.path()))));
                idle(&mut host);
                submit(&mut host, &pasted);
                assert!(host.run_until(PATIENCE, |h| h.app().location.shown.as_ref()
                    == Some(&docs_loc)));
                idle(&mut host);
            }
            submit(&mut host, "file://other-host/tmp");
            dismiss(&mut host);
            assert_eq!(host.app().location.shown.as_ref(), Some(&docs_loc));

            // Middle-clicking an ancestor crumb opens a new tab at that ancestor.
            let crumb_key = format!("location-crumb-{}", host.app().location.crumbs.len() - 2);
            let (x, y) = hover(&mut host, &crumb_key);
            host.runtime().button_down(x, y, PointerButton::Middle);
            host.turn();
            host.runtime().button_up(x, y, PointerButton::Middle);
            let ancestor = Location::local(folder.path());
            assert!(host.run_until(PATIENCE, |h| {
                shell::tabs::tabs(h.app()).len() == 2
                    && h.app().browser().active_location().as_ref() == Some(&ancestor)
            }));
            idle(&mut host);
            assert_eq!(
                (
                    shell::tabs::tabs(host.app()).len(),
                    host.app().browser().active_location()
                ),
                (2, Some(ancestor))
            );
        },
    );
}

fn mount_runner(started: Rc<Cell<usize>>) -> open_failed::MountRunner {
    Rc::new(move |loc, _, op| {
        started.set(started.get() + 1);
        let uri = loc.uri_value().unwrap_or_default().to_owned();
        Box::pin(async move {
            if uri.contains("slow") {
                std::future::pending::<()>().await;
                unreachable!()
            }
            if uri.contains("prompt-cancel") {
                let reply = next_reply(&op);
                let flags = gio::AskPasswordFlags::NEED_PASSWORD;
                op.emit_by_name::<()>("ask-password", &[&"Password", &"", &"", &flags]);
                assert_eq!(reply.await, gio::MountOperationResult::Aborted);
                return Err(glib::Error::new(gio::IOErrorEnum::Cancelled, "Cancelled"));
            }
            Err(glib::Error::new(
                gio::IOErrorEnum::HostNotFound,
                "Not found",
            ))
        })
    })
}

#[test]
fn remote_reveal_errors_credentials_and_mount_lifecycle() {
    let share_uri = "smb://alice@nas.example/share";
    let ghost = "smb://alice@nas.example/share/ghost.txt";
    let source = RemoteFileSource::new();
    source.mark_mounted(share_uri);
    source.set_listing(
        share_uri,
        vec![remote_file_entry(
            Location::uri(format!("{share_uri}/notes.txt")),
            "notes.txt",
        )],
    );
    source.set_validation_error(&Location::uri(ghost), LocationValidationError::NotDirectory);

    hosted_with_source(
        MODULE,
        "remote_reveal_errors_credentials_and_mount_lifecycle",
        move || Rc::new(source),
        move |mut host| {
            let folder = folder_of(&["alpha.txt", "beta.txt"]);
            let (local_loc, folder_path) = (
                Location::local(folder.path()),
                folder.path().display().to_string(),
            );
            host.app().open(local_loc.clone());
            assert!(host.run_until(PATIENCE, |h| h.app().location.shown.as_ref()
                == Some(&local_loc)));
            idle(&mut host);
            let view_key = shell::view_focus(host.app()).map(str::to_owned);

            // Missing remote file scrubs password, clears credentials, reports error, keeps parent open.
            submit(&mut host, "smb://alice:secret@nas.example/share/ghost.txt");
            assert!(host.run_until(PATIENCE, |h| dialog_name(h).as_deref()
                == Some("Unable to select file")));
            let (_, _, title, _, msg) = error_dialog::shown_details(host.app()).unwrap();
            assert_eq!(
                (title, msg),
                (
                    "Unable to select file",
                    format!("{ghost} is not available in the loaded folder.").as_str()
                )
            );
            assert!(
                host.app().location.typed.is_none()
                    && !open_failed::has_pending_credentials(host.app())
            );
            dismiss(&mut host);
            assert_eq!(
                (focused(&mut host), reopened(&mut host)),
                (view_key, share_uri.into())
            );
            submit(&mut host, "smb://alice:secret@nas.example/share");
            assert!(
                !open_failed::has_pending_credentials(host.app())
                    && !reopened(&mut host).contains("secret")
            );

            // In-flight mount, replacement, cancel, transport failure, and password prompt Escape cancel.
            host.app().open(local_loc.clone());
            assert!(host.run_until(PATIENCE, |h| h.app().location.shown.as_ref()
                == Some(&local_loc)));
            idle(&mut host);
            let started = Rc::new(Cell::new(0usize));
            let runner = mount_runner(Rc::clone(&started));
            act(&mut host, move |a, _| {
                open_failed::set_mount_runner(a, Some(runner))
            });

            submit(&mut host, "smb://alice:secret@slow-one.example/share");
            assert!(host.run_until(PATIENCE, |_| started.get() == 1));
            act(&mut host, |a, _| a.browser.select(0, 1));
            assert_eq!(reopened(&mut host), "smb://alice@slow-one.example/share");
            assert_eq!(reopened(&mut host), folder_path);

            submit(&mut host, "smb://bob:pw@slow-two.example/share");
            assert!(host.run_until(PATIENCE, |_| started.get() == 2));
            idle(&mut host);
            assert_eq!(
                host.app().location.typed.as_deref(),
                Some("smb://bob@slow-two.example/share")
            );
            act(&mut host, |a, _| open_failed::cancel_active_mount(a));
            assert_eq!(reopened(&mut host), folder_path);

            submit(&mut host, "sftp://missing.invalid/home");
            assert!(host.run_until(PATIENCE, |h| dialog_name(h).as_deref()
                == Some("Unable to connect")));
            dismiss(&mut host);

            submit(&mut host, "smb://alice@prompt-cancel.example/share");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.password_form().is_some()
            }));
            tap(&mut host, Key::Escape);
            assert!(host.run_until(PATIENCE, |h| !h.app().mount_prompts.prompt.is_open()));
            assert!(dialog_name(&host).is_none() && reopened(&mut host) == folder_path);
        },
    );
}

#[test]
fn chooser_ancestor_crumb_omits_middle_handler() {
    in_own_process(
        &format!("{MODULE}::chooser_ancestor_crumb_omits_middle_handler"),
        &[],
        || {
            let root = tempfile::tempdir().unwrap();
            let deep = root.path().join("segment_one_long_name/segment_two_long_name/segment_three_long_name/segment_four_long_name/leaf_directory_name");
            std::fs::create_dir_all(&deep).unwrap();
            let ui = UiThread::claim().unwrap();
            let req = ChooserRequest {
                token: "t".into(),
                title: "Open".into(),
                accept_label: "Open".into(),
                modal: true,
                parent: None,
                parent_size_hint: None,
                initial_directory: deep.clone(),
                kind: ChooserKind::Open {
                    multiple: false,
                    directory: false,
                },
                filters: vec![],
                current_filter: None,
                choices: vec![],
            };
            let app = App::new_chooser(
                &ui,
                startup::load_settings(),
                (req, ChooserFileSource::new(None), None, Box::new(|_| {})),
            );
            let mut chooser = Offscreen::from_app(ui, app, (640.0, 480.0));
            chooser.app().open(Location::local(&deep));
            assert!(
                chooser.run_until(PATIENCE, |h| h.app().location.shown.as_ref()
                    == Some(&Location::local(&deep)))
            );
            idle(&mut chooser);

            let crumb = chooser
                .runtime()
                .elements()
                .into_iter()
                .rev()
                .find(|e| {
                    !e.exiting
                        && e.key
                            .as_deref()
                            .is_some_and(|k| k.starts_with("location-crumb-"))
                        && e.visible[2] > 4.0
                })
                .and_then(|e| e.key)
                .unwrap();
            let (x, y) = hover(&mut chooser, &crumb);
            assert_eq!(chooser.runtime().cursor(), Cursor::Pointer);
            chooser.runtime().button_down(x, y, PointerButton::Middle);
            chooser.turn();
            assert!(matches!(chooser.runtime().cursor(), Cursor::Image(_)));
            chooser.runtime().button_up(x, y, PointerButton::Middle);
            idle(&mut chooser);
            assert_eq!(shell::tabs::tabs(chooser.app()).len(), 1);
        },
    );
}
