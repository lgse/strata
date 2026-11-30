// SPDX-License-Identifier: MIT

//! The bar on the offscreen host: where the keyboard goes when an edit ends.

use std::{cell::Cell, rc::Rc};

use gio::prelude::{FileExt, ObjectExt};
use rune::{Cursor, Key, KeyEvent, Mods, PointerButton, Tx};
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
        send_key, view,
    },
};

const MODULE: &str = "location::tests";

fn act<T>(host: &mut Offscreen, act: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut said = None;
    host.runtime().update(|app, tx| said = Some(act(app, tx)));
    idle(host);
    said.expect("the update ran")
}

fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.runtime().settle_all();
    }
}

fn focused(host: &mut Offscreen) -> Option<String> {
    act(host, |_, tx| tx.focused().map(str::to_owned))
}

/// Opens a folder and waits until the bar names it.
fn open(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = folder_of(&["one.txt"]);
    host.app().open(Location::local(folder.path()));
    let named = host.run_until(PATIENCE, |host| host.app().location.shown.is_some());
    assert!(named, "the bar never named the folder");
    idle(host);
    folder
}

/// Ctrl+L's command, and the entry with the keyboard.
fn edit(host: &mut Offscreen) {
    let ran = act(host, |app, tx| {
        commands::run(app, "location", On::Focus, tx)
    });
    assert_eq!(ran, Outcome::Ran);
    let state = &host.app().location.state;
    assert!(state.entry_focused(), "the entry did not take the keyboard");
}

#[test]
fn a_press_elsewhere_leaves_the_keyboard_there_and_escape_gives_it_to_the_view() {
    hosted(
        MODULE,
        "a_press_elsewhere_leaves_the_keyboard_there_and_escape_gives_it_to_the_view",
        |mut host| {
            let _folder = open(&mut host);

            edit(&mut host);
            act(&mut host, |_, tx| tx.focus("header-search", true));
            assert!(!host.app().location.state.editing(), "the edit stayed open");
            assert_eq!(focused(&mut host).as_deref(), Some("header-search"));

            edit(&mut host);
            let escape = KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            };
            send_key(&mut host, escape);
            idle(&mut host);
            assert!(
                !host.app().location.state.editing(),
                "Escape left the edit open"
            );
            let view = shell::view_focus(host.app()).map(str::to_owned);
            assert_eq!(focused(&mut host), view);
        },
    );
}

/// The name of the first dialog in the tree.
fn dialog_name(node: &serde_json::Value) -> Option<String> {
    if node["role"] == "dialog" {
        return node["name"].as_str().map(str::to_owned);
    }
    let children = node["children"].as_array().map_or(&[][..], Vec::as_slice);
    children.iter().find_map(dialog_name)
}

#[test]
fn a_typed_location_refused_at_once_is_reported() {
    hosted(
        MODULE,
        "a_typed_location_refused_at_once_is_reported",
        |mut host| {
            let _folder = open(&mut host);
            edit(&mut host);
            act(&mut host, |app, _| {
                let mut typed = rune::TextEdit::new("not/absolute");
                typed.focused = true;
                app.location.state.edit = typed;
            });

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );

            let reported = host.run_until(PATIENCE, |host| dialog_name(&host.tree()).is_some());
            assert!(reported, "no dialog");
            let name = dialog_name(&host.tree());
            assert_eq!(name.as_deref(), Some("Unable to open location"));
            // The dialog holds the keyboard; it goes back where it was, the view, once closed.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            let closed = host.run_until(PATIENCE, |host| dialog_name(&host.tree()).is_none());
            assert!(closed, "the dialog stayed");
            idle(&mut host);
            let view = shell::view_focus(host.app()).map(str::to_owned);
            assert_eq!(focused(&mut host), view, "the keyboard back on the view");
        },
    );
}

/// The middle of the element keyed `key`, with the pointer moved there.
fn hover(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let elements = host.runtime().elements();
    let target = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key));
    let [x, y, w, h] = target.unwrap_or_else(|| panic!("{key} is drawn")).visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    idle(host);
    (x, y)
}

/// Presses at the middle of the element keyed `key`.
fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = hover(host, key);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

#[test]
fn a_press_on_the_strip_but_on_a_crumb_opens_the_entry() {
    hosted(
        MODULE,
        "a_press_on_the_strip_but_on_a_crumb_opens_the_entry",
        |mut host| {
            let _folder = open(&mut host);
            let tree = host.tree();
            let ancestors = view::all(&tree, &|node| {
                view::text(node, "key").starts_with("location-crumb-")
            });
            let current = format!("location-item-{}", ancestors.len());
            let keys = [
                "location-gap-1",
                "location-sep-1",
                current.as_str(),
                "location-crumbs-space",
            ];
            for key in keys {
                click(&mut host, key);
                let state = &host.app().location.state;
                assert!(state.entry_focused(), "a press on {key} opened the entry");
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Escape,
                        mods: Mods::default(),
                    },
                );
                idle(&mut host);
                assert!(
                    !host.app().location.state.entry_focused(),
                    "Escape closed it"
                );
            }

            click(&mut host, "location-copy");
            let state = &host.app().location.state;
            assert!(!state.entry_focused(), "Copy path takes its own press");
        },
    );
}

#[test]
fn the_strip_shows_a_text_cursor_and_its_buttons_a_pointer() {
    hosted(
        MODULE,
        "the_strip_shows_a_text_cursor_and_its_buttons_a_pointer",
        |mut host| {
            let _folder = open(&mut host);
            let tree = host.tree();
            let ancestors = view::all(&tree, &|node| {
                view::text(node, "key").starts_with("location-crumb-")
            });
            let current = format!("location-item-{}", ancestors.len());
            let shapes = [
                ("location-gap-1", Cursor::Text),
                ("location-sep-1", Cursor::Text),
                (current.as_str(), Cursor::Text),
                ("location-crumbs-space", Cursor::Text),
                ("location-crumb-1", Cursor::Pointer),
                ("location-copy", Cursor::Pointer),
            ];
            for (key, shape) in shapes {
                hover(&mut host, key);
                assert_eq!(host.runtime().cursor(), shape, "the pointer over {key}");
            }
        },
    );
}

fn press(host: &mut Offscreen, key: Key) {
    let event = KeyEvent {
        key,
        mods: Mods::default(),
    };
    send_key(host, event);
    idle(host);
}

/// Ctrl+L, `text` in the entry, and Enter.
fn submit(host: &mut Offscreen, text: &str) {
    edit(host);
    let text = text.to_owned();
    act(host, move |app, _| {
        let mut typed = rune::TextEdit::new(&text);
        typed.focused = true;
        app.location.state.edit = typed;
    });
    press(host, Key::Enter);
}

/// Escape on the error dialog.
fn dismiss(host: &mut Offscreen) {
    let shown = host.run_until(PATIENCE, |host| dialog_name(&host.tree()).is_some());
    assert!(shown, "no dialog");
    press(host, Key::Escape);
    let closed = host.run_until(PATIENCE, |host| dialog_name(&host.tree()).is_none());
    assert!(closed, "the dialog stayed");
}

/// The entry's text on the next Ctrl+L, with the edit then cancelled.
fn reopened(host: &mut Offscreen) -> String {
    edit(host);
    let text = host.app().location.state.edit.text.clone();
    press(host, Key::Escape);
    text
}

#[test]
fn rejected_and_in_place_revealed_locations_restore_active_folder_on_next_edit() {
    hosted(
        MODULE,
        "rejected_and_in_place_revealed_locations_restore_active_folder_on_next_edit",
        |mut host| {
            let folder = open(&mut host);
            let inner = folder.path().join("inner");
            let report = folder.path().join("report.md");
            std::fs::create_dir(&inner).expect("the inner folder");
            std::fs::write(&report, "notes\n").expect("report file");
            let path = |path: &std::path::Path| path.display().to_string();
            let folder_path = path(folder.path());
            let missing = path(&folder.path().join("missing"));

            // Non-existent local path rejected asynchronously clears `typed`.
            submit(&mut host, &missing);
            dismiss(&mut host);
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "rejected local path is not kept for the next Ctrl+L"
            );

            // Wait for report.md to be listed, then reveal it in place inside the open folder.
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().with_column_entries(0, |entries| {
                        entries.iter().any(|e| e.display_name == "report.md")
                    }) == Some(true)
                }),
                "report.md should appear in the open folder"
            );
            submit(&mut host, &path(&report));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .selected_entries()
                        .iter()
                        .any(|entry| entry.location == Location::local(&report))
                }),
                "in-place file reveal should select report.md"
            );
            idle(&mut host);
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "in-place reveal clears typed file path"
            );

            // Revealing a freshly created file that forces a column reload also clears `typed`.
            let fresh = folder.path().join("fresh.txt");
            std::fs::write(&fresh, "fresh\n").expect("fresh file");
            submit(&mut host, &path(&fresh));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .selected_entries()
                        .iter()
                        .any(|entry| entry.location == Location::local(&fresh))
                }),
                "reload-assisted in-place reveal should select fresh.txt"
            );
            idle(&mut host);
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "reload-assisted in-place reveal clears typed file path"
            );

            // Navigating to another folder and immediately refused input both restore active path.
            submit(&mut host, &format!("{}/", path(&inner)));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().location.shown == Some(Location::local(&inner))
                }),
                "inner folder opened"
            );
            idle(&mut host);
            assert_eq!(reopened(&mut host), path(&inner), "opened folder: not kept");

            submit(&mut host, "not/absolute");
            dismiss(&mut host);
            assert_eq!(
                reopened(&mut host),
                path(&inner),
                "refused at once: not kept"
            );
        },
    );
}

#[test]
fn the_hierarchy_menu_holds_the_keyboard_while_it_is_open() {
    hosted(
        MODULE,
        "the_hierarchy_menu_holds_the_keyboard_while_it_is_open",
        |mut host| {
            let _folder = open(&mut host);
            let holds = |host: &Offscreen| {
                let app = host.app();
                let parts = shell::parts(app);
                let holds: Vec<_> = parts
                    .active()
                    .filter_map(|part| (part.keyboard)(app))
                    .collect();
                holds
            };
            assert_eq!(holds(&host), []);

            let (x, y) = hover(&mut host, "location-crumbs");
            host.runtime().secondary_down(x, y);
            host.turn();
            host.runtime().secondary_up(x, y);
            idle(&mut host);

            assert!(
                host.app().location.state.menu().is_some(),
                "the menu opened"
            );
            assert_eq!(holds(&host), [commands::Holds::Menu]);
        },
    );
}

#[test]
fn typed_location_strips_outer_quotes_from_uris_and_passes_local_paths_through() {
    assert_eq!(
        super::intents::typed(" 'smb://alice:secret@host/share' "),
        Ok("smb://alice@host/share".to_owned())
    );
    assert_eq!(
        super::intents::typed(r#" "file:///tmp/my%20docs" "#),
        Ok("file:///tmp/my%20docs".to_owned())
    );
    assert_eq!(
        super::intents::typed(r"/tmp/my\ docs"),
        Ok(r"/tmp/my\ docs".to_owned())
    );
}

#[test]
fn pasted_shell_paths_and_file_uris_open_from_the_location_bar() {
    hosted(
        MODULE,
        "pasted_shell_paths_and_file_uris_open_from_the_location_bar",
        |mut host| {
            let folder = open(&mut host);
            let target = folder.path().join("my docs");
            std::fs::create_dir(&target).expect("target folder");
            let target_loc = Location::local(&target);
            let escaped = format!("{}/my\\ docs", folder.path().display());
            let quoted = format!("'{}'", target.display());
            let uri = gio::File::for_path(&target).uri().to_string();

            for pasted in [escaped, quoted, uri] {
                host.app().open(Location::local(folder.path()));
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().location.shown == Some(Location::local(folder.path()))
                }));
                idle(&mut host);

                submit(&mut host, &pasted);
                assert!(
                    host.run_until(PATIENCE, |h| h.app().location.shown.as_ref()
                        == Some(&target_loc)),
                    "location bar opened {pasted}"
                );
                idle(&mut host);
            }

            submit(&mut host, "file://other-host/tmp");
            dismiss(&mut host);
            assert_eq!(host.app().location.shown.as_ref(), Some(&target_loc));
        },
    );
}

#[test]
fn reopening_active_location_from_location_bar_clears_pending_credentials() {
    let source = RemoteFileSource::new();
    let share_uri = "smb://alice@nas.example/share";
    source.mark_mounted(share_uri);
    hosted_with_source(
        MODULE,
        "reopening_active_location_from_location_bar_clears_pending_credentials",
        move || Rc::new(source),
        move |mut host| {
            let share = Location::uri(share_uri);
            host.app().open(share.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().location.shown.as_ref() == Some(&share)
            }));
            idle(&mut host);

            submit(&mut host, "smb://alice:secret@nas.example/share");
            assert!(!open_failed::has_pending_credentials(host.app()));
            assert!(!reopened(&mut host).contains("secret"));
        },
    );
}

fn missing_file_source(share_uri: &str, missing_uris: &[&str]) -> RemoteFileSource {
    let source = RemoteFileSource::new();
    let notes_uri = format!("{share_uri}/notes.txt");
    source.mark_mounted(share_uri);
    source.set_listing(
        share_uri,
        vec![remote_file_entry(Location::uri(&notes_uri), "notes.txt")],
    );
    for uri in missing_uris {
        source.set_validation_error(&Location::uri(*uri), LocationValidationError::NotDirectory);
    }
    source
}

fn assert_reveal_failed_dialog(host: &mut Offscreen, expected_path: &str) {
    let shown = host.run_until(PATIENCE, |h| dialog_name(&h.tree()).is_some());
    assert!(shown, "reveal failure dialog did not open");
    assert_eq!(
        dialog_name(&host.tree()).as_deref(),
        Some("Unable to select file")
    );
    let (_, _, title, _, message) =
        error_dialog::shown_details(host.app()).expect("error dialog details");
    assert_eq!(title, "Unable to select file");
    assert_eq!(
        message,
        format!("{expected_path} is not available in the loaded folder.")
    );
    assert_eq!(host.app().location.typed, None);
}

#[test]
fn missing_file_target_shows_reveal_error_clears_typed_and_leaves_parent_usable() {
    let share_uri = "smb://alice@nas.example/share";
    let vanish_uri = "smb://alice@nas.example/share/vanish.txt";
    let ghost_uri = "smb://alice@nas.example/share/ghost.txt";
    let source = missing_file_source(share_uri, &[vanish_uri, ghost_uri]);

    hosted_with_source(
        MODULE,
        "missing_file_target_shows_reveal_error_clears_typed_and_leaves_parent_usable",
        move || Rc::new(source),
        move |mut host| {
            let _start = open(&mut host);
            let share = Location::uri(share_uri);

            // Navigating from another folder to a file omitted from its parent listing.
            submit(&mut host, vanish_uri);
            assert_reveal_failed_dialog(&mut host, vanish_uri);

            dismiss(&mut host);
            let view = shell::view_focus(host.app()).map(str::to_owned);
            assert_eq!(focused(&mut host), view, "focus returns to the view");
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&share)
            );
            assert_eq!(host.app().location.shown.as_ref(), Some(&share));
            assert_eq!(
                host.app().browser().with_column_entries(0, <[_]>::len),
                Some(1)
            );
            assert_eq!(reopened(&mut host), share_uri);

            // Submitting another missing file (with credentials) while the parent folder
            // is already open refreshes in place and still clears `typed` and credentials.
            submit(&mut host, "smb://alice:secret@nas.example/share/ghost.txt");
            assert_reveal_failed_dialog(&mut host, ghost_uri);
            assert!(!open_failed::has_pending_credentials(host.app()));

            dismiss(&mut host);
            assert_eq!(focused(&mut host), view, "focus returns to the view");
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&share)
            );
            assert_eq!(reopened(&mut host), share_uri);
        },
    );
}

fn mount_outcome_runner(started: Rc<Cell<usize>>) -> open_failed::MountRunner {
    Rc::new(move |location, _strategy, op| {
        started.set(started.get() + 1);
        let uri = location.uri_value().unwrap_or_default().to_owned();
        Box::pin(async move {
            if uri.contains("slow") {
                std::future::pending::<()>().await;
                unreachable!()
            }
            if uri.contains("prompt-cancel") {
                let reply = next_reply(&op);
                let flags = gio::AskPasswordFlags::NEED_PASSWORD;
                op.emit_by_name::<()>("ask-password", &[&"Password required", &"", &"", &flags]);
                assert_eq!(reply.await, gio::MountOperationResult::Aborted);
                return Err(glib::Error::new(gio::IOErrorEnum::Cancelled, "Cancelled"));
            }
            if uri.contains("auth-retry") {
                return Err(glib::Error::new(
                    gio::IOErrorEnum::PermissionDenied,
                    "Authentication failed",
                ));
            }
            Err(glib::Error::new(
                gio::IOErrorEnum::HostNotFound,
                "Name or service not known",
            ))
        })
    })
}

fn open_two_file_folder(host: &mut Offscreen) -> (tempfile::TempDir, String) {
    let folder = folder_of(&["alpha.txt", "beta.txt"]);
    let loc = Location::local(folder.path());
    host.app().open(loc.clone());
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().location.shown.as_ref() == Some(&loc)
                && h.app().browser().with_column_entries(0, <[_]>::len) == Some(2)
        }),
        "two-file folder should load"
    );
    idle(host);
    let path = folder.path().display().to_string();
    (folder, path)
}

#[test]
fn in_flight_remote_mount_keeps_sanitized_typed_across_selection_and_replacement_until_cancelled() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "in_flight_remote_mount_keeps_sanitized_typed_across_selection_and_replacement_until_cancelled",
        move || Rc::new(source),
        move |mut host| {
            let (_folder, folder_path) = open_two_file_folder(&mut host);
            let started = Rc::new(Cell::new(0usize));
            let runner = mount_outcome_runner(Rc::clone(&started));
            act(&mut host, move |app, _| {
                open_failed::set_mount_runner(app, Some(runner));
            });

            // Slow remote mount keeps sanitized URI while in flight, even after unrelated selection.
            submit(&mut host, "smb://alice:secret@slow-one.example/share");
            assert!(
                host.run_until(PATIENCE, |_| started.get() == 1),
                "first mount should start"
            );
            act(&mut host, |app, _| app.browser.select(0, 1));
            assert_eq!(
                reopened(&mut host),
                "smb://alice@slow-one.example/share",
                "in-flight mount preserves sanitized typed URI across unrelated selection"
            );
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "Escape on Ctrl+L clears typed even while mount is still pending"
            );

            // Submitting a second slow mount cancels the first without wiping the second's typed URI.
            submit(&mut host, "smb://bob:pw@slow-two.example/share");
            assert!(
                host.run_until(PATIENCE, |_| started.get() == 2),
                "second mount should replace the first"
            );
            idle(&mut host);
            assert_eq!(
                host.app().location.typed.as_deref(),
                Some("smb://bob@slow-two.example/share"),
                "replacing an in-flight mount keeps the new mount's sanitized URI"
            );

            // Cancelling the active mount clears `typed` so Ctrl+L restores the active folder.
            act(&mut host, |app, _| {
                open_failed::cancel_active_mount(app);
            });
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "cancelling an active mount clears typed"
            );
        },
    );
}

#[test]
fn remote_mount_failure_and_prompt_cancellations_restore_active_folder_on_next_edit() {
    let source = RemoteFileSource::new();
    hosted_with_source(
        MODULE,
        "remote_mount_failure_and_prompt_cancellations_restore_active_folder_on_next_edit",
        move || Rc::new(source),
        move |mut host| {
            let (_folder, folder_path) = open_two_file_folder(&mut host);
            let started = Rc::new(Cell::new(0usize));
            let runner = mount_outcome_runner(Rc::clone(&started));
            act(&mut host, move |app, _| {
                open_failed::set_mount_runner(app, Some(runner));
            });

            // 1. Transport failure clears `typed` and reports "Unable to connect".
            submit(&mut host, "sftp://missing.invalid/home");
            assert!(
                host.run_until(PATIENCE, |h| {
                    dialog_name(&h.tree()).as_deref() == Some("Unable to connect")
                }),
                "transport failure dialog should open"
            );
            dismiss(&mut host);
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "transport failure clears typed"
            );

            // 2. Cancelling the GVfs password prompt during mount stays quiet and clears `typed`.
            submit(&mut host, "smb://alice@prompt-cancel.example/share");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().mount_prompts.prompt.password_form().is_some()
                }),
                "GVfs password prompt should open"
            );
            press(&mut host, Key::Escape);
            assert!(
                host.run_until(PATIENCE, |h| !h.app().mount_prompts.prompt.is_open()),
                "GVfs password prompt should close on Escape"
            );
            idle(&mut host);
            assert!(dialog_name(&host.tree()).is_none(), "cancel stays quiet");
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "cancelling GVfs password prompt clears typed"
            );

            // 3. Cancelling the post-auth-failure retry prompt stays quiet and clears `typed`.
            submit(&mut host, "smb://alice:wrong@auth-retry.example/private");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().mount_prompts.prompt.password_form().is_some()
                }),
                "auth-retry password prompt should open"
            );
            press(&mut host, Key::Escape);
            assert!(
                host.run_until(PATIENCE, |h| !h.app().mount_prompts.prompt.is_open()),
                "auth-retry prompt should close on Escape"
            );
            idle(&mut host);
            assert!(
                dialog_name(&host.tree()).is_none(),
                "abandoning auth retry stays quiet"
            );
            assert_eq!(
                reopened(&mut host),
                folder_path,
                "cancelling auth-retry prompt clears typed"
            );
        },
    );
}

#[test]
fn browser_ancestor_crumb_middle_click_opens_new_tab() {
    hosted(
        MODULE,
        "browser_ancestor_crumb_middle_click_opens_new_tab",
        |mut host| {
            let folder = open(&mut host);
            let sub = folder.path().join("child");
            std::fs::create_dir(&sub).expect("child folder");
            let sub_loc = Location::local(&sub);
            host.app().open(sub_loc.clone());
            assert!(
                host.run_until(PATIENCE, |h| h.app().location.shown.as_ref()
                    == Some(&sub_loc)),
                "location bar named child folder"
            );
            idle(&mut host);

            let last_ancestor_index = host.app().location.crumbs.len() - 2;
            let crumb_key = format!("location-crumb-{last_ancestor_index}");
            let (x, y) = hover(&mut host, &crumb_key);
            host.runtime().button_down(x, y, PointerButton::Middle);
            host.turn();
            host.runtime().button_up(x, y, PointerButton::Middle);
            idle(&mut host);

            assert_eq!(
                shell::tabs::tabs(host.app()).len(),
                2,
                "middle-clicking an ancestor crumb in the browser opens a new tab"
            );
            assert_eq!(
                host.app().browser().active_location(),
                Some(Location::local(folder.path())),
                "the new tab opens at the middle-clicked ancestor folder"
            );
        },
    );
}

#[test]
fn chooser_ancestor_crumb_omits_middle_handler() {
    in_own_process(
        &format!("{MODULE}::chooser_ancestor_crumb_omits_middle_handler"),
        &[],
        || {
            let root = tempfile::tempdir().expect("tempdir");
            let deep = root
                .path()
                .join("segment_one_long_name")
                .join("segment_two_long_name")
                .join("segment_three_long_name")
                .join("segment_four_long_name")
                .join("leaf_directory_name");
            std::fs::create_dir_all(&deep).expect("deep directory");

            let ui = UiThread::claim().expect("UI thread");
            let settings = startup::load_settings();
            let request = ChooserRequest {
                token: "location-open-in-new-chooser-test".into(),
                title: "Choose".into(),
                accept_label: "Accept".into(),
                modal: true,
                parent: None,
                parent_size_hint: None,
                initial_directory: deep.clone(),
                kind: ChooserKind::Open {
                    multiple: false,
                    directory: false,
                },
                filters: Vec::new(),
                current_filter: None,
                choices: Vec::new(),
            };
            let app = App::new_chooser(
                &ui,
                settings,
                (
                    request,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let mut chooser = Offscreen::from_app(ui, app, (640.0, 480.0));
            let deep_loc = Location::local(&deep);
            chooser.app().open(deep_loc.clone());
            assert!(
                chooser.run_until(PATIENCE, |h| h.app().location.shown.as_ref()
                    == Some(&deep_loc)),
                "chooser location bar named deep folder"
            );
            idle(&mut chooser);
            assert!(chooser.app().browser().is_chooser_mode());

            // Pick an ancestor crumb currently inside the overflowing breadcrumb strip.
            let crumb_key = chooser
                .runtime()
                .elements()
                .into_iter()
                .rev()
                .find(|el| {
                    !el.exiting
                        && el
                            .key
                            .as_deref()
                            .is_some_and(|k| k.starts_with("location-crumb-"))
                        && el.visible[2] > 4.0
                })
                .and_then(|el| el.key)
                .expect("visible ancestor crumb in chooser");

            let (x, y) = hover(&mut chooser, &crumb_key);
            assert_eq!(chooser.runtime().cursor(), Cursor::Pointer);
            chooser.runtime().button_down(x, y, PointerButton::Middle);
            chooser.turn();
            // Without an `on_middle_press` handler (`open_in_new(false)`), Rune hands the middle
            // press over to horizontal autoscroll on the overflowing strip instead of capturing it.
            assert!(
                matches!(chooser.runtime().cursor(), Cursor::Image(_)),
                "chooser ancestor crumb must omit on_middle_press (cursor: {:?})",
                chooser.runtime().cursor()
            );
            chooser.runtime().button_up(x, y, PointerButton::Middle);
            idle(&mut chooser);
            assert_eq!(
                shell::tabs::tabs(chooser.app()).len(),
                1,
                "chooser never opens a new tab on middle click"
            );
        },
    );
}
