// SPDX-License-Identifier: MIT

use std::{cell::RefCell, fs, path::Path, rc::Rc};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use strata_core::model::{FileEntry, Location};

use super::PromptKind;
use crate::{
    clipboard,
    host::offscreen::Offscreen,
    mount_prompts::operation::credentials_from_location_input,
    open_failed, shell,
    startup::{UiThread, load_settings},
    tenxer::tests::{char_key, flash, focus_listing, k, key, tap, wait_loc},
    test_support::{
        PATIENCE, hosted, hosted_with_source, in_own_process,
        remote::{RemoteFileSource, next_reply, remote_file_entry},
        view::{all, idle, text},
    },
};

const MODULE: &str = "tenxer::prompts::tests";

fn type_text(h: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        h.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    while h.turn() {}
}
fn shifted(h: &mut Offscreen, cap: &str) {
    let m = Mods {
        shift: true,
        ..Default::default()
    };
    tap(h, char_key(cap), m);
}
fn tenxer_on(h: &mut Offscreen, files: &[&str], folders: &[&str]) -> tempfile::TempDir {
    h.runtime()
        .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = true));
    let root = tempfile::tempdir().unwrap();
    for f in files {
        fs::write(root.path().join(f), f).unwrap();
    }
    for d in folders {
        fs::create_dir(root.path().join(d)).unwrap();
    }
    h.app().open(Location::local(root.path()));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    focus_listing(h);
    root
}
fn prompt(h: &Offscreen) -> Option<(PromptKind, String)> {
    let s = &h.app().tenxer.prompt;
    s.kind().map(|k| (k, s.text().to_owned()))
}
fn dialog(h: &Offscreen) -> Option<String> {
    all(&h.tree(), &|n| n["role"] == "dialog")
        .first()
        .map(|n| text(n, "name"))
}
/// The operation outlives the file it puts there, and keys do not reach the listing until it ends.
fn wait_disk(h: &mut Offscreen, path: &Path) {
    assert!(
        h.run_until(PATIENCE, |h| path.exists()
            && !h.app().browser().has_foreground_operation()),
        "{} missing",
        path.display()
    );
    while h.turn() {}
}
fn run_p(h: &mut Offscreen, trig: &str, input: &str) {
    k(h, trig);
    type_text(h, input);
    key(h, Key::Enter);
}
fn submit_go(h: &mut Offscreen, input: &str) {
    k(h, "g");
    k(h, " ");
    assert_eq!(prompt(h).map(|(k, _)| k), Some(PromptKind::Go));
    type_text(h, input);
    key(h, Key::Enter);
}

#[test]
fn find_filter_create_rename_delete_yank_and_escape_lifecycle() {
    in_own_process(
        &format!("{MODULE}::find_filter_create_rename_delete_yank_and_escape_lifecycle"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");

            // 1. Columns: find, create/rename, yank/paste, delete confirms, filter `/` descent, exit 10xer.
            {
                let mut h = Offscreen::new(ui, load_settings());
                let root = tenxer_on(
                    &mut h,
                    &["alpha.txt", "alphabet.md", "beta.txt", "gamma.txt"],
                    &["documents", "sub"],
                );
                let cur = |h: &Offscreen| h.app().browser().focused_item().map(|(_, p, _)| p);

                k(&mut h, "n");
                assert_eq!(flash(&h).as_deref(), Some("No previous find"));
                h.app().browser().select(0, 4);
                while h.turn() {}
                run_p(&mut h, "/", "ALPHA");
                let p1 = cur(&h).unwrap();
                k(&mut h, "n");
                let p2 = cur(&h).unwrap();
                assert_ne!(p1, p2);
                k(&mut h, "n");
                assert_eq!(cur(&h), Some(p1));
                shifted(&mut h, "N");
                assert_eq!(
                    (cur(&h), h.app().browser().selected_positions(0)),
                    (Some(p2), vec![4])
                );
                run_p(&mut h, "/", "zz");
                assert_eq!(cur(&h), Some(p2));
                assert_eq!(
                    flash(&h).as_deref(),
                    Some("No matches for \u{201c}zz\u{201d}")
                );

                run_p(&mut h, "a", "made/");
                wait_disk(&mut h, &root.path().join("made"));
                assert!(root.path().join("made").is_dir());
                run_p(&mut h, "a", "note.txt");
                wait_disk(&mut h, &root.path().join("note.txt"));

                let alpha = Location::local(root.path().join("alpha.txt"));
                h.runtime().update(move |a, tx| {
                    let id = shell::id_of(a, &alpha);
                    (shell::shown_view(a).unwrap().rows.select_only)(a, (0, id), tx);
                });
                while h.turn() {}
                k(&mut h, "r");
                assert_eq!(prompt(&h), Some((PromptKind::Rename, "alpha.txt".into())));
                type_text(&mut h, "sub/moved");
                key(&mut h, Key::Enter);
                wait_disk(&mut h, &root.path().join("sub/moved.txt"));
                assert!(!root.path().join("alpha.txt").exists());

                k(&mut h, "p");
                assert_eq!(flash(&h).as_deref(), Some("Nothing to paste"));
                assert!(
                    h.app()
                        .browser()
                        .select_entries_by_name_at(0, &["gamma.txt".into()])
                );
                while h.turn() {}
                k(&mut h, "y");
                assert!(h.run_until(PATIENCE, |h| clipboard::has_files(h.app())));
                shifted(&mut h, "Y");
                assert!(!clipboard::has_files(h.app()));
                shifted(&mut h, "R");
                assert_eq!(
                    flash(&h).as_deref(),
                    Some("Only items in Trash can be restored")
                );

                let gamma = root.path().join("gamma.txt");
                shifted(&mut h, "D");
                let perm = dialog(&h).unwrap();
                assert!(perm.starts_with("Permanently delete"));
                k(&mut h, "d");
                assert!(dialog(&h) == Some(perm) && gamma.exists());
                key(&mut h, Key::Escape);
                assert!(h.run_until(PATIENCE, |h| dialog(h).is_none()));
                k(&mut h, "d");
                assert!(dialog(&h).unwrap().ends_with("to Trash?"));
                k(&mut h, "d");
                assert!(h.run_until(PATIENCE, |_| !gamma.exists()));

                k(&mut h, "f");
                type_text(&mut h, "documents/");
                wait_loc(&mut h, &Location::local(root.path().join("documents")));
                assert_eq!(prompt(&h), Some((PromptKind::Filter, String::new())));
                key(&mut h, Key::Escape);

                h.app().open(Location::local(root.path()));
                wait_loc(&mut h, &Location::local(root.path()));
                run_p(&mut h, "f", "be");
                assert!(h.app().columns.shows_hits(0));
                k(&mut h, "f");
                let mut cs = Mods::default();
                (cs.ctrl, cs.cmd, cs.shift) = (true, true, true);
                tap(&mut h, Key::Command('m'), cs);
                assert!(!shell::preferences(h.app()).tenxer_mode);
                assert!(prompt(&h).is_none() && !h.app().columns.shows_hits(0));
            }

            // 2. List: Escape dismisses find highlight before selection.
            {
                let file = strata_core::storage::config_directory().join("settings.toml");
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, "browser_mode = \"list\"\n").unwrap();
                let mut h = Offscreen::new(ui, load_settings());
                let _r = tenxer_on(&mut h, &["alpha.txt", "beta.txt", "gamma.txt"], &[]);
                let sel = |h: &Offscreen| h.app().browser().selected_positions(0);
                h.app().browser().select(0, 2);
                while h.turn() {}
                run_p(&mut h, "/", "alpha");
                key(&mut h, Key::Escape);
                assert_eq!(sel(&h), [2]);
                key(&mut h, Key::Escape);
                assert!(sel(&h).is_empty());

                h.app().browser().select(0, 2);
                while h.turn() {}
                k(&mut h, "n");
                key(&mut h, Key::Escape);
                assert_eq!(sel(&h), [2]);
            }
        },
    );
}

#[test]
fn restore_verb_and_go_prompt_uri_credentials() {
    type Rec = (String, String, String, gio::PasswordSave);
    let fixture = tempfile::tempdir().unwrap();
    let trash = fixture
        .path()
        .join(format!(".Trash-{}", rustix::process::getuid().as_raw()));
    fs::create_dir_all(trash.join("files")).unwrap();
    fs::create_dir_all(trash.join("info")).unwrap();
    let (dest, phys) = (
        fixture.path().join("restored-by-r.txt"),
        trash.join("files/restored-by-r.txt"),
    );
    fs::write(&phys, b"tenxer").unwrap();
    fs::write(
        trash.join("info/restored-by-r.txt.trashinfo"),
        format!("[Trash Info]\nPath={}\n", dest.display()),
    )
    .unwrap();

    let entry = |uri: &str, name: &str, thumb| FileEntry {
        thumbnail_path: thumb,
        ..remote_file_entry(Location::uri(uri), name)
    };
    let source = RemoteFileSource::new();
    for (u, items) in [
        (
            "trash:///",
            vec![entry(
                "trash:///restored-by-r.txt",
                "restored-by-r.txt",
                Some(phys.clone()),
            )],
        ),
        (
            "trash:///folder",
            vec![entry("trash:///folder/child.txt", "child.txt", None)],
        ),
        ("trash:///empty", vec![]),
    ] {
        source.mark_mounted(u);
        source.set_listing(u, items);
    }
    let test_source = source.clone();

    hosted_with_source(
        MODULE,
        "restore_verb_and_go_prompt_uri_credentials",
        move || Rc::new(source),
        move |mut h| {
            h.runtime()
                .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = true));
            while h.turn() {}
            let open = |h: &mut Offscreen, uri: &str, n: usize| {
                h.app().open(Location::uri(uri));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == n)
                }));
                while h.turn() {}
                focus_listing(h);
            };

            open(&mut h, "trash:///empty", 0);
            shifted(&mut h, "R");
            assert_eq!(
                (flash(&h).as_deref(), dialog(&h)),
                (Some("Nothing to restore"), None)
            );

            open(&mut h, "trash:///folder", 1);
            h.app().browser().select(0, 0);
            while h.turn() {}
            shifted(&mut h, "R");
            assert_eq!(
                (flash(&h).as_deref(), dialog(&h)),
                (Some("Only items in Trash can be restored"), None)
            );

            open(&mut h, "trash:///", 1);
            h.app().browser().select(0, 0);
            while h.turn() {}
            shifted(&mut h, "R");
            assert!(h.run_until(PATIENCE, |h| dialog(h).as_deref()
                == Some("Restore 1 item?")));
            key(&mut h, Key::Enter);
            wait_disk(&mut h, &dest);
            assert!(!phys.exists());

            // URI credentials forward on mount and clear on reopen / non-local relative / validation failure.
            let rec: Rc<RefCell<Vec<Rec>>> = Rc::default();
            let rec2 = Rc::clone(&rec);
            let runner: open_failed::MountRunner = Rc::new(move |loc, _, op| {
                let uri = loc.uri_value().unwrap_or_default().to_owned();
                let (src, rec) = (test_source.clone(), Rc::clone(&rec2));
                Box::pin(async move {
                    let reply = next_reply(&op);
                    let flags =
                        gio::AskPasswordFlags::NEED_USERNAME | gio::AskPasswordFlags::NEED_PASSWORD;
                    op.emit_by_name::<()>(
                        "ask-password",
                        &[&"Enter credentials", &"", &"", &flags],
                    );
                    assert_eq!(reply.await, gio::MountOperationResult::Handled);
                    rec.borrow_mut().push((
                        uri.clone(),
                        op.username().map(String::from).unwrap_or_default(),
                        op.password().map(String::from).unwrap_or_default(),
                        op.password_save(),
                    ));
                    src.mark_mounted(&uri);
                    Ok(None)
                })
            });
            h.runtime()
                .update(move |a, _| open_failed::set_mount_runner(a, Some(runner)));

            submit_go(&mut h, "sftp://alice:secret@host.example/share");
            wait_loc(&mut h, &Location::uri("sftp://alice@host.example/share"));
            assert_eq!(
                rec.borrow().as_slice(),
                &[(
                    "sftp://alice@host.example/share".into(),
                    "alice".into(),
                    "secret".into(),
                    gio::PasswordSave::Never
                )]
            );
            assert!(
                !open_failed::has_pending_credentials(h.app())
                    && !h.app().mount_prompts.prompt.is_open()
            );

            submit_go(&mut h, "sftp://alice:secret@host.example/share");
            idle(&mut h);
            assert!(!open_failed::has_pending_credentials(h.app()) && dialog(&h).is_none());

            submit_go(&mut h, "alpha/notes.txt");
            assert!(h.run_until(PATIENCE, |h| dialog(h).as_deref()
                == Some("Unable to open location")));
            assert!(!open_failed::has_pending_credentials(h.app()));
            key(&mut h, Key::Escape);
            assert!(h.run_until(PATIENCE, |h| dialog(h).is_none()));

            let (_, stale) =
                credentials_from_location_input("sftp://bob:stale@other.example/pub").unwrap();
            h.runtime().update(move |a, _| {
                open_failed::set_pending_credentials(
                    a,
                    Location::uri("sftp://bob@other.example/pub"),
                    stale,
                )
            });
            submit_go(&mut h, "gphoto2://user:pass@[usb:001,004]/");
            assert!(h.run_until(PATIENCE, |h| dialog(h).as_deref()
                == Some("Unable to open location")));
            assert!(!open_failed::has_pending_credentials(h.app()));
        },
    );
}

#[test]
fn go_prompt_relative_paths_and_folder_picker_positions() {
    hosted(
        MODULE,
        "go_prompt_relative_paths_and_folder_picker_positions",
        |mut h| {
            let root = tenxer_on(&mut h, &["archive.zip"], &["alpha", "beta", "gamma"]);
            fs::create_dir(root.path().join("alpha/one")).unwrap();
            fs::create_dir(root.path().join("alpha/two")).unwrap();
            let notes = root.path().join("alpha/notes.txt");
            fs::write(&notes, "notes").unwrap();
            fs::write(root.path().join("beta/other.txt"), "other").unwrap();

            let hint = |h: &Offscreen| -> Option<String> {
                let desc = text(
                    all(&h.tree(), &|n| n["key"] == "prompt-field")
                        .into_iter()
                        .next()?,
                    "description",
                );
                (!desc.is_empty()).then_some(desc)
            };
            let opts = |h: &Offscreen| {
                all(&h.tree(), &|n| {
                    n["key"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("prompt-option-"))
                })
                .len()
            };
            let wait_hint = |h: &mut Offscreen, want: Option<&str>| {
                assert!(h.run_until(PATIENCE, |h| !h.app().tenxer.prompt.pending()
                    && hint(h).as_deref() == want));
            };
            let cycle = |h: &mut Offscreen, kind: PromptKind, n: usize| {
                assert!(prompt(h) == Some((kind, String::new())) && hint(h).is_none());
                type_text(h, "./");
                let (f, s, l) = (
                    format!("1 of {n}"),
                    format!("2 of {n}"),
                    format!("{n} of {n}"),
                );
                wait_hint(h, Some(&f));
                assert_eq!(opts(h), n);
                for (kk, want) in [(Key::Down, &s), (Key::Up, &f), (Key::Up, &l)] {
                    key(h, kk);
                    assert_eq!(hint(h).as_deref(), Some(want.as_str()));
                }
                type_text(h, "gamma");
                assert!(h.run_until(PATIENCE, |h| !h.app().tenxer.prompt.pending()
                    && opts(h) == 1));
                assert_eq!(hint(h), None);
                key(h, Key::Escape);
            };

            // 1. Folder picker position cycles + Tab completion + Move/Copy/Extract-to counts.
            k(&mut h, "g");
            k(&mut h, " ");
            cycle(&mut h, PromptKind::Go, 6);

            k(&mut h, "g");
            k(&mut h, " ");
            type_text(&mut h, "alp");
            wait_hint(&mut h, Some("1 of 3"));
            key(&mut h, Key::Tab);
            assert_eq!(prompt(&h), Some((PromptKind::Go, "./alpha/".into())));
            wait_hint(&mut h, Some("1 of 3"));
            key(&mut h, Key::Down);
            assert_eq!(hint(&h).as_deref(), Some("2 of 3"));
            type_text(&mut h, "zzz");
            wait_hint(&mut h, Some("No matching folders"));
            key(&mut h, Key::Escape);

            assert!(
                h.app()
                    .browser()
                    .select_entries_by_name_at(0, &["archive.zip".into()])
            );
            while h.turn() {}
            shifted(&mut h, "M");
            cycle(&mut h, PromptKind::MoveTo, 5);
            shifted(&mut h, "C");
            cycle(&mut h, PromptKind::CopyTo, 6);

            // 2. Relative file, parent, and descended-column paths.
            let (alpha_loc, notes_loc, beta_loc, root_loc) = (
                Location::local(root.path().join("alpha")),
                Location::local(&notes),
                Location::local(root.path().join("beta")),
                Location::local(root.path()),
            );
            submit_go(&mut h, "alpha/notes.txt");
            assert!(h.run_until(PATIENCE, |h| {
                let f = h.app().browser().focused_item().and_then(|(d, p, _)| {
                    h.app()
                        .browser()
                        .with_column_entries(d, |e| e.get(p).map(|x| x.location.clone()))
                        .flatten()
                });
                h.app().browser().active_location().as_ref() == Some(&alpha_loc)
                    && f.as_ref() == Some(&notes_loc)
            }));
            submit_go(&mut h, "../beta");
            wait_loc(&mut h, &beta_loc);

            h.app().open(root_loc.clone());
            wait_loc(&mut h, &root_loc);
            let a2 = alpha_loc.clone();
            h.runtime().update(move |a, _| a.browser.descend(0, a2));
            assert!(h.run_until(PATIENCE, |h| {
                h.app().browser().location_at(1).as_ref() == Some(&alpha_loc)
                    && h.app().browser().active_depth() == Some(1)
            }));
            focus_listing(&mut h);
            submit_go(&mut h, "../beta");
            wait_loc(&mut h, &beta_loc);
            assert_eq!(dialog(&h), None);
        },
    );
}
