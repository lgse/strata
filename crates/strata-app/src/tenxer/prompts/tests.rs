// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;

use super::PromptKind;
use crate::{
    App, clipboard,
    host::offscreen::Offscreen,
    mount_prompts::operation::credentials_from_location_input,
    open_failed, shell,
    tenxer::tests::{char_key, node_name, tap},
    test_support::{
        PATIENCE, hosted, hosted_after, hosted_with_source,
        remote::{RemoteFileSource, next_reply},
        view::{all, idle, text},
    },
};

const MODULE: &str = "tenxer::prompts::tests";

fn type_text(host: &mut Offscreen, typed: &str) {
    for character in typed.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(character.to_string()),
            mods: Mods::default(),
        });
    }
    while host.turn() {}
}

fn press(host: &mut Offscreen, key: Key) {
    tap(host, key, Mods::default());
}

/// A capital letter, as a layout sends it with Shift held.
fn shifted(host: &mut Offscreen, capital: &str) {
    let mods = Mods {
        shift: true,
        ..Mods::default()
    };
    tap(host, char_key(capital), mods);
}

/// A 10xer window on a new folder of `files` and `folders`, the keyboard in its listing.
fn tenxer_on(host: &mut Offscreen, files: &[&str], folders: &[&str]) -> tempfile::TempDir {
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| settings.tenxer_mode = true);
    });
    let root = tempfile::tempdir().expect("folder");
    for name in files {
        std::fs::write(root.path().join(name), name).expect("file");
    }
    for name in folders {
        std::fs::create_dir(root.path().join(name)).expect("folder");
    }
    host.app().open(Location::local(root.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
    root
}

fn cursor(host: &Offscreen) -> Option<usize> {
    host.app().browser().focused_item().map(|(_, at, _)| at)
}

fn flash(host: &Offscreen) -> Option<String> {
    node_name(host, "footer-flash")
}

fn prompt(host: &Offscreen) -> Option<(PromptKind, String)> {
    let state = &host.app().tenxer.prompt;
    state.kind().map(|kind| (kind, state.text().to_owned()))
}

fn dialog(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    all(&tree, &|node| node["role"] == "dialog")
        .first()
        .map(|node| text(node, "name"))
}

fn shows_hits(host: &Offscreen) -> bool {
    let app = host.app();
    app.columns.shows_hits(0) || app.filter.pane.shows()
}

fn wait_on_disk(host: &mut Offscreen, path: &Path) {
    assert!(
        host.run_until(PATIENCE, |_| path.exists()),
        "{} never appeared",
        path.display()
    );
}

#[test]
fn find_moves_only_the_cursor_and_n_repeats_both_ways() {
    hosted(
        MODULE,
        "find_moves_only_the_cursor_and_n_repeats_both_ways",
        |mut host| {
            let names = ["alpha.txt", "alphabet.md", "beta.txt", "gamma.txt"];
            let _root = tenxer_on(&mut host, &names, &[]);
            press(&mut host, char_key("n"));
            assert_eq!(flash(&host).as_deref(), Some("No previous find"));

            host.app().browser().select(0, 2);
            while host.turn() {}
            press(&mut host, char_key("/"));
            assert_eq!(prompt(&host).map(|(kind, _)| kind), Some(PromptKind::Find));
            type_text(&mut host, "ALPHA");
            press(&mut host, Key::Enter);
            assert_eq!(prompt(&host), None, "Enter closes the prompt");
            assert_eq!(cursor(&host), Some(0), "the next match wraps past the end");

            press(&mut host, char_key("n"));
            assert_eq!(cursor(&host), Some(1));
            press(&mut host, char_key("n"));
            assert_eq!(cursor(&host), Some(0), "n wraps");
            shifted(&mut host, "N");
            assert_eq!(cursor(&host), Some(1), "N searches backward");
            assert_eq!(host.app().browser().selected_positions(0), vec![2]);

            press(&mut host, char_key("/"));
            type_text(&mut host, "zz");
            press(&mut host, Key::Enter);
            assert_eq!(cursor(&host), Some(1), "a miss keeps the cursor");
            assert_eq!(
                flash(&host).as_deref(),
                Some("No matches for \u{201c}zz\u{201d}")
            );
        },
    );
}

#[test]
fn a_slash_in_the_filter_enters_the_settled_folder_and_filters_it_anew() {
    hosted(
        MODULE,
        "a_slash_in_the_filter_enters_the_settled_folder_and_filters_it_anew",
        |mut host| {
            let root = tenxer_on(&mut host, &["readme.md"], &["documents"]);
            press(&mut host, char_key("f"));
            type_text(&mut host, "documents");
            assert_eq!(dialog(&host), None, "the prompt keeps d and its verbs");
            type_text(&mut host, "/");
            let inside = Location::local(root.path().join("documents"));
            let entered = host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&inside)
            });
            assert!(entered, "the settled folder match opens");
            while host.turn() {}
            assert_eq!(prompt(&host), Some((PromptKind::Filter, String::new())));
        },
    );
}

#[test]
fn create_and_rename_take_typed_paths_relative_to_the_listing() {
    hosted(
        MODULE,
        "create_and_rename_take_typed_paths_relative_to_the_listing",
        |mut host| {
            let root = tenxer_on(&mut host, &["alpha.txt"], &["sub"]);
            press(&mut host, char_key("a"));
            type_text(&mut host, "made/");
            press(&mut host, Key::Enter);
            wait_on_disk(&mut host, &root.path().join("made"));
            assert!(
                root.path().join("made").is_dir(),
                "a trailing / makes a folder"
            );

            press(&mut host, char_key("a"));
            type_text(&mut host, "note.txt");
            press(&mut host, Key::Enter);
            wait_on_disk(&mut host, &root.path().join("note.txt"));
            assert!(root.path().join("note.txt").is_file());

            let alpha = Location::local(root.path().join("alpha.txt"));
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let id = shell::id_of(app, &alpha);
                let view = shell::shown_view(app).expect("a view");
                (view.rows.select_only)(app, (0, id), tx);
            });
            while host.turn() {}
            press(&mut host, char_key("r"));
            let opened = prompt(&host).expect("the rename prompt");
            assert_eq!(opened, (PromptKind::Rename, "alpha.txt".to_owned()));
            type_text(&mut host, "sub/beta");
            press(&mut host, Key::Enter);
            wait_on_disk(&mut host, &root.path().join("sub/beta.txt"));
            assert!(
                !root.path().join("alpha.txt").exists(),
                "the stem was replaced"
            );
        },
    );
}

#[test]
fn d_confirms_a_trash_dialog_but_never_a_permanent_delete() {
    hosted(
        MODULE,
        "d_confirms_a_trash_dialog_but_never_a_permanent_delete",
        |mut host| {
            let root = tenxer_on(&mut host, &["alpha.txt"], &[]);
            let alpha = root.path().join("alpha.txt");
            host.app().browser().select(0, 0);
            while host.turn() {}

            shifted(&mut host, "D");
            let permanent = dialog(&host).expect("the permanent delete dialog");
            assert!(permanent.starts_with("Permanently delete"), "{permanent}");
            press(&mut host, char_key("d"));
            assert_eq!(dialog(&host), Some(permanent), "d leaves it open");
            assert!(alpha.exists());
            press(&mut host, Key::Escape);
            assert!(host.run_until(PATIENCE, |h| dialog(h).is_none()));

            press(&mut host, char_key("d"));
            let trash = dialog(&host).expect("the trash dialog");
            assert!(trash.ends_with("to Trash?"), "{trash}");
            press(&mut host, char_key("d"));
            assert!(
                host.run_until(PATIENCE, |_| !alpha.exists()),
                "the second d trashes"
            );
        },
    );
}

#[test]
fn yank_fills_the_clipboard_unyank_empties_it_and_an_empty_paste_says_so() {
    hosted(
        MODULE,
        "yank_fills_the_clipboard_unyank_empties_it_and_an_empty_paste_says_so",
        |mut host| {
            let _root = tenxer_on(&mut host, &["alpha.txt"], &[]);
            press(&mut host, char_key("p"));
            assert_eq!(flash(&host).as_deref(), Some("Nothing to paste"));

            host.app().browser().select(0, 0);
            while host.turn() {}
            press(&mut host, char_key("y"));
            assert!(
                host.run_until(PATIENCE, |h| clipboard::has_files(h.app())),
                "y copies the files"
            );
            shifted(&mut host, "Y");
            assert!(!clipboard::has_files(host.app()), "Y releases them");

            shifted(&mut host, "R");
            assert_eq!(
                flash(&host).as_deref(),
                Some("Only items in Trash can be restored")
            );
        },
    );
}

#[test]
fn leaving_tenxer_mode_closes_the_prompt_and_its_filter() {
    hosted(
        MODULE,
        "leaving_tenxer_mode_closes_the_prompt_and_its_filter",
        |mut host| {
            let _root = tenxer_on(&mut host, &["alpha.txt", "beta.txt"], &[]);
            press(&mut host, char_key("f"));
            type_text(&mut host, "al");
            press(&mut host, Key::Enter);
            assert!(shows_hits(&host), "Enter commits the filter");
            press(&mut host, char_key("f"));
            assert_eq!(prompt(&host), Some((PromptKind::Filter, "al".to_owned())));

            let toggle = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };
            tap(&mut host, Key::Command('m'), toggle);
            assert!(!shell::preferences(host.app()).tenxer_mode);
            assert_eq!(prompt(&host), None);
            assert!(!shows_hits(&host), "10xer's filter goes too");
        },
    );
}

/// In List, where no preview follows the selection, so each Escape has one thing to dismiss.
#[test]
fn escape_dismisses_the_find_highlight_before_the_selection() {
    hosted_after(
        MODULE,
        "escape_dismisses_the_find_highlight_before_the_selection",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            std::fs::write(file, "browser_mode = \"list\"\n").expect("settings");
        },
        |mut host| {
            let _root = tenxer_on(&mut host, &["alpha.txt", "beta.txt", "gamma.txt"], &[]);
            let selected = |host: &Offscreen| host.app().browser().selected_positions(0);
            host.app().browser().select(0, 2);
            while host.turn() {}
            press(&mut host, char_key("/"));
            type_text(&mut host, "alpha");
            press(&mut host, Key::Enter);
            press(&mut host, Key::Escape);
            assert_eq!(
                selected(&host),
                vec![2],
                "the first Escape takes the highlight"
            );
            press(&mut host, Key::Escape);
            assert!(
                selected(&host).is_empty(),
                "the second clears the selection"
            );

            host.app().browser().select(0, 2);
            while host.turn() {}
            press(&mut host, char_key("n"));
            press(&mut host, Key::Escape);
            assert_eq!(selected(&host), vec![2], "n highlights the matches again");

            press(&mut host, char_key("n"));
            press(&mut host, char_key("/"));
            press(&mut host, Key::Escape);
            assert_eq!(prompt(&host), None, "Escape closes the find prompt");
            press(&mut host, Key::Escape);
            assert!(
                selected(&host).is_empty(),
                "the prompt's Escape took the highlight"
            );
        },
    );
}

#[test]
fn restore_verb_launches_restore_for_top_level_trash_and_refuses_nested_or_empty() {
    use std::{fs, rc::Rc};

    use strata_core::model::{EntryKind, FileEntry, MetadataValue};

    use crate::test_support::{hosted_with_source, remote::RemoteFileSource};

    let fixture = tempfile::tempdir().expect("fixture");
    let trash = fixture
        .path()
        .join(format!(".Trash-{}", rustix::process::getuid().as_raw()));
    fs::create_dir_all(trash.join("files")).expect("trash files");
    fs::create_dir_all(trash.join("info")).expect("trash info");
    let dest = fixture.path().join("restored-by-r.txt");
    let physical = trash.join("files").join("restored-by-r.txt");
    fs::write(&physical, b"tenxer").expect("payload");
    fs::write(
        trash.join("info").join("restored-by-r.txt.trashinfo"),
        format!("[Trash Info]\nPath={}\n", dest.display()),
    )
    .expect("trashinfo");

    let make_entry =
        |uri: &str, name: &str, kind: EntryKind, thumb: Option<std::path::PathBuf>| FileEntry {
            location: Location::uri(uri),
            thumbnail_path: thumb,
            native_name: name.into(),
            display_name: name.to_owned(),
            kind,
            size: MetadataValue::Unknown,
            modified_unix_seconds: MetadataValue::Unknown,
            created_unix_seconds: MetadataValue::Unknown,
            recent_unix_seconds: MetadataValue::Unknown,
            recent_uri: None,
            mode: MetadataValue::Unknown,
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Unknown,
            is_hidden: false,
        };

    let top = make_entry(
        "trash:///restored-by-r.txt",
        "restored-by-r.txt",
        EntryKind::File,
        Some(physical.clone()),
    );
    let nested = make_entry(
        "trash:///folder/child.txt",
        "child.txt",
        EntryKind::File,
        None,
    );

    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing("trash:///", vec![top]);
    source.mark_mounted("trash:///folder");
    source.set_listing("trash:///folder", vec![nested]);
    source.mark_mounted("trash:///empty");
    source.set_listing("trash:///empty", Vec::new());
    let file_source = source.clone();

    hosted_with_source(
        MODULE,
        "restore_verb_launches_restore_for_top_level_trash_and_refuses_nested_or_empty",
        move || Rc::new(file_source),
        |mut host| {
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                shell::saved(app).change(|settings| settings.tenxer_mode = true);
            });
            while host.turn() {}

            let open_and_focus = |host: &mut Offscreen, uri: &str, expected_count: usize| {
                host.app().open(Location::uri(uri));
                assert!(host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == expected_count)
                }));
                while host.turn() {}
                host.runtime().update(|app: &mut App, tx: &mut Tx| {
                    let view = shell::view_focus(app).expect("a view").to_owned();
                    tx.focus(view, true);
                });
                while host.turn() {}
            };

            // Empty listing refuses with "Nothing to restore".
            open_and_focus(&mut host, "trash:///empty", 0);
            shifted(&mut host, "R");
            assert_eq!(flash(&host).as_deref(), Some("Nothing to restore"));
            assert_eq!(dialog(&host), None);

            // Nested Trash item refuses with "Only items in Trash can be restored".
            open_and_focus(&mut host, "trash:///folder", 1);
            host.app().browser().select(0, 0);
            while host.turn() {}
            shifted(&mut host, "R");
            assert_eq!(
                flash(&host).as_deref(),
                Some("Only items in Trash can be restored")
            );
            assert_eq!(dialog(&host), None);

            // Top-level Trash item opens restore confirmation and restores on Enter.
            open_and_focus(&mut host, "trash:///", 1);
            host.app().browser().select(0, 0);
            while host.turn() {}
            shifted(&mut host, "R");
            assert!(
                host.run_until(PATIENCE, |h| dialog(h).as_deref()
                    == Some("Restore 1 item?")),
                "10xer R must open restore confirmation, got {:?}",
                dialog(&host)
            );
            press(&mut host, Key::Enter);
            wait_on_disk(&mut host, &dest);
            assert!(!physical.exists());
        },
    );
}

fn submit_go_prompt(host: &mut Offscreen, input: &str) {
    press(host, char_key("g"));
    press(host, char_key(" "));
    assert_eq!(prompt(host).map(|(kind, _)| kind), Some(PromptKind::Go));
    type_text(host, input);
    press(host, Key::Enter);
}

fn focused_entry_location(host: &Offscreen) -> Option<Location> {
    let (depth, pos, _) = host.app().browser().focused_item()?;
    host.app()
        .browser()
        .with_column_entries(depth, |entries| {
            entries.get(pos).map(|entry| entry.location.clone())
        })
        .flatten()
}

#[test]
fn go_prompt_resolves_relative_file_and_parent_paths_from_active_folder() {
    hosted(
        MODULE,
        "go_prompt_resolves_relative_file_and_parent_paths_from_active_folder",
        |mut host| {
            let root = tenxer_on(&mut host, &[], &["documents", "sibling"]);
            let documents = root.path().join("documents");
            let notes = documents.join("notes.txt");
            let sibling = root.path().join("sibling");
            std::fs::write(&notes, "notes").expect("notes file");
            std::fs::write(sibling.join("other.txt"), "other").expect("sibling file");

            submit_go_prompt(&mut host, "documents/notes.txt");
            let documents_loc = Location::local(&documents);
            let notes_loc = Location::local(&notes);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&documents_loc)
                        && focused_entry_location(h).as_ref() == Some(&notes_loc)
                }),
                "relative file path should open parent folder and select the file"
            );
            assert_eq!(dialog(&host), None);

            submit_go_prompt(&mut host, "../sibling");
            let sibling_loc = Location::local(&sibling);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&sibling_loc)
                }),
                "relative parent path should resolve from the active folder"
            );
            assert_eq!(dialog(&host), None);

            // In Columns view, a relative path resolves from the focused column.
            let root_loc = Location::local(root.path());
            host.app().open(root_loc.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&root_loc)
                    && h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}
            host.runtime().update({
                let documents_loc = documents_loc.clone();
                move |app: &mut App, _| app.browser.descend(0, documents_loc)
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().location_at(1).as_ref() == Some(&documents_loc)
                    && h.app().browser().active_depth() == Some(1)
            }));
            while host.turn() {}
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                let view = shell::view_focus(app).expect("a view").to_owned();
                tx.focus(view, true);
            });
            while host.turn() {}

            submit_go_prompt(&mut host, "../sibling");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&sibling_loc)
                }),
                "relative path from a descended column should resolve against that column"
            );
            assert_eq!(dialog(&host), None);
        },
    );
}

type RecordedMount = (String, String, String, gio::PasswordSave);

fn credential_capture_runner(
    source: RemoteFileSource,
    recorded: Rc<RefCell<Vec<RecordedMount>>>,
) -> open_failed::MountRunner {
    Rc::new(move |location, _strategy, op| {
        let uri = location.uri_value().unwrap_or_default().to_owned();
        let source = source.clone();
        let recorded = Rc::clone(&recorded);
        Box::pin(async move {
            let reply = next_reply(&op);
            let flags = gio::AskPasswordFlags::NEED_USERNAME | gio::AskPasswordFlags::NEED_PASSWORD;
            op.emit_by_name::<()>("ask-password", &[&"Enter credentials", &"", &"", &flags]);
            assert_eq!(reply.await, gio::MountOperationResult::Handled);
            recorded.borrow_mut().push((
                uri.clone(),
                op.username().map(String::from).unwrap_or_default(),
                op.password().map(String::from).unwrap_or_default(),
                op.password_save(),
            ));
            source.mark_mounted(&uri);
            Ok(None)
        })
    })
}

#[test]
fn go_prompt_forwards_uri_credentials_to_mount_and_clears_them_on_reopen_or_failure() {
    let source = RemoteFileSource::new();
    let test_source = source.clone();
    hosted_with_source(
        MODULE,
        "go_prompt_forwards_uri_credentials_to_mount_and_clears_them_on_reopen_or_failure",
        move || Rc::new(source),
        move |mut host| {
            let _root = tenxer_on(&mut host, &["note.txt"], &[]);
            let recorded: Rc<RefCell<Vec<RecordedMount>>> = Rc::default();
            let runner = credential_capture_runner(test_source, Rc::clone(&recorded));
            host.runtime()
                .update(move |app, _| open_failed::set_mount_runner(app, Some(runner)));

            submit_go_prompt(&mut host, "sftp://alice:secret@host.example/share");
            let share = Location::uri("sftp://alice@host.example/share");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&share)
                }),
                "sanitized remote URI should mount with embedded credentials and open"
            );
            assert_eq!(
                recorded.borrow().as_slice(),
                &[(
                    "sftp://alice@host.example/share".to_owned(),
                    "alice".to_owned(),
                    "secret".to_owned(),
                    gio::PasswordSave::Never,
                )]
            );
            assert!(!open_failed::has_pending_credentials(host.app()));
            assert!(!host.app().mount_prompts.prompt.is_open());
            assert_eq!(dialog(&host), None);

            // Reopening the active location with embedded credentials clears them instead of caching.
            submit_go_prompt(&mut host, "sftp://alice:secret@host.example/share");
            idle(&mut host);
            assert!(!open_failed::has_pending_credentials(host.app()));
            assert_eq!(dialog(&host), None);

            // On a non-local active folder, a relative path is rejected and leaves no pending credentials.
            submit_go_prompt(&mut host, "documents/notes.txt");
            assert!(host.run_until(PATIENCE, |h| {
                dialog(h).as_deref() == Some("Unable to open location")
            }));
            assert!(!open_failed::has_pending_credentials(host.app()));
            press(&mut host, Key::Escape);
            assert!(host.run_until(PATIENCE, |h| dialog(h).is_none()));
            idle(&mut host);

            // A synchronous validation failure clears any prior pending credentials instead of leaking them.
            let (_, stale) = credentials_from_location_input("sftp://bob:stale@other.example/pub")
                .expect("valid credentials");
            host.runtime().update(move |app, _| {
                open_failed::set_pending_credentials(
                    app,
                    Location::uri("sftp://bob@other.example/pub"),
                    stale,
                );
            });
            assert!(open_failed::has_pending_credentials(host.app()));

            submit_go_prompt(&mut host, "gphoto2://user:pass@[usb:001,004]/");
            assert!(host.run_until(PATIENCE, |h| {
                dialog(h).as_deref() == Some("Unable to open location")
            }));
            assert!(!open_failed::has_pending_credentials(host.app()));
        },
    );
}

fn prompt_hint(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    let field = all(&tree, &|node| node["key"] == "prompt-field")
        .into_iter()
        .next()?;
    let description = text(field, "description");
    (!description.is_empty()).then_some(description)
}

fn prompt_option_count(host: &Offscreen) -> usize {
    let tree = host.tree();
    all(&tree, &|node| {
        node["key"]
            .as_str()
            .is_some_and(|key| key.starts_with("prompt-option-"))
    })
    .len()
}

fn wait_prompt_hint(host: &mut Offscreen, expected: Option<&str>) {
    assert!(
        host.run_until(PATIENCE, |h| {
            !h.app().tenxer.prompt.pending() && prompt_hint(h).as_deref() == expected
        }),
        "expected prompt hint {expected:?}, got {:?} ({} options)",
        prompt_hint(host),
        prompt_option_count(host),
    );
}

fn assert_folder_picker_position_cycle(
    host: &mut Offscreen,
    expected_kind: PromptKind,
    expected_total: usize,
) {
    assert_eq!(prompt(host), Some((expected_kind, String::new())));
    assert_eq!(prompt_hint(host), None);

    type_text(host, "./");
    let first = format!("1 of {expected_total}");
    let second = format!("2 of {expected_total}");
    let last = format!("{expected_total} of {expected_total}");
    wait_prompt_hint(host, Some(&first));
    assert_eq!(prompt_option_count(host), expected_total);

    press(host, Key::Down);
    assert_eq!(prompt_hint(host).as_deref(), Some(second.as_str()));

    press(host, Key::Up);
    assert_eq!(prompt_hint(host).as_deref(), Some(first.as_str()));

    press(host, Key::Up);
    assert_eq!(prompt_hint(host).as_deref(), Some(last.as_str()));

    press(host, Key::Down);
    assert_eq!(prompt_hint(host).as_deref(), Some(first.as_str()));

    type_text(host, "gamma");
    assert!(
        host.run_until(PATIENCE, |h| {
            !h.app().tenxer.prompt.pending() && prompt_option_count(h) == 1
        }),
        "narrowing to 'gamma' should leave 1 candidate, got {}",
        prompt_option_count(host),
    );
    assert_eq!(
        prompt_hint(host),
        None,
        "a single matching candidate should hide N of M",
    );

    press(host, Key::Escape);
    assert_eq!(prompt(host), None);
}

#[test]
fn folder_picker_prompts_show_and_update_candidate_position() {
    hosted(
        MODULE,
        "folder_picker_prompts_show_and_update_candidate_position",
        |mut host| {
            let root = tenxer_on(&mut host, &["archive.zip"], &["alpha", "beta", "gamma"]);
            std::fs::create_dir(root.path().join("alpha/one")).expect("sub1");
            std::fs::create_dir(root.path().join("alpha/two")).expect("sub2");

            // `go ›`: current folder + 5 folders below it = 6 candidates.
            press(&mut host, char_key("g"));
            press(&mut host, char_key(" "));
            assert_folder_picker_position_cycle(&mut host, PromptKind::Go, 6);

            // `Tab` completes into `alpha/` and updates the position readout for its subfolders.
            press(&mut host, char_key("g"));
            press(&mut host, char_key(" "));
            type_text(&mut host, "alp");
            wait_prompt_hint(&mut host, Some("1 of 3"));
            press(&mut host, Key::Tab);
            assert_eq!(prompt(&host), Some((PromptKind::Go, "./alpha/".to_owned())));
            wait_prompt_hint(&mut host, Some("1 of 3"));
            press(&mut host, Key::Down);
            assert_eq!(prompt_hint(&host).as_deref(), Some("2 of 3"));
            type_text(&mut host, "zzz");
            wait_prompt_hint(&mut host, Some("No matching folders"));
            press(&mut host, Key::Escape);
            assert_eq!(prompt(&host), None);

            // Select the archive for `move to ›`, `copy to ›`, and `extract to ›`.
            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["archive.zip".to_owned()])
            );
            while host.turn() {}

            // `move to ›` refuses the current parent folder, leaving the 5 folders below it.
            shifted(&mut host, "M");
            assert_folder_picker_position_cycle(&mut host, PromptKind::MoveTo, 5);

            // `copy to ›` includes the current folder plus the 5 folders below it.
            shifted(&mut host, "C");
            assert_folder_picker_position_cycle(&mut host, PromptKind::CopyTo, 6);

            // `extract to ›` includes the current folder plus the 5 folders below it.
            press(&mut host, char_key(";"));
            shifted(&mut host, "E");
            assert_folder_picker_position_cycle(&mut host, PromptKind::ExtractTo, 6);
        },
    );
}
