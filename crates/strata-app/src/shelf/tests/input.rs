// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, Mods};
use strata_components::shelf_drawer::LIST_KEY;
use strata_core::model::Location;

use super::{
    chord, chord_labels, copied_or_cut, drawn, flash, focus_entry, focus_folder, focused,
    hosted_tenxer_in, idle, in_files, key, names, press, previews, prompt_hint, prompt_kind,
    show_or_hide, type_path,
};
use crate::{
    chooser::floating,
    commands::{self, On},
    host::offscreen::Offscreen,
    shell,
    tenxer::{self, PromptKind},
    test_support::{
        PATIENCE, fixture,
        remote::remote_file_entry,
        view::{hosted_in, hosted_with},
    },
};

const MODULE: &str = "shelf::tests::input";

fn hosted_tenxer(name: &str, run: impl FnOnce(Offscreen)) {
    hosted_tenxer_in(MODULE, name, run);
}

fn dir_names(path: &Path) -> Vec<String> {
    let mut entries: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
}

fn assert_new_folder_stays_out_of_drawer(tenxer: bool, test_name: &str) {
    let settings = if tenxer {
        "tenxer_mode = true\n".into()
    } else {
        String::new()
    };
    hosted_with(MODULE, "list", settings, test_name, |mut host| {
        let root = fixture();
        let documents = root.path().join("documents");
        focus_folder(&mut host, &documents);
        focus_entry(&mut host, "notes.txt");
        let ctrl_shift = Mods {
            ctrl: true,
            shift: true,
            ..Mods::default()
        };
        if tenxer {
            chord(&mut host, "b b");
            chord(&mut host, "b l");
        } else {
            press(&mut host, Key::Command('s'), ctrl_shift);
            show_or_hide(&mut host);
        }
        assert!(super::super::is_open(host.app()));
        assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

        let before = dir_names(&documents);
        press(&mut host, Key::Command('n'), ctrl_shift);
        idle(&mut host);
        assert!(!host.app().new_item.is_pending());
        assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));
        assert_eq!(dir_names(&documents), before);

        if tenxer {
            key(&mut host, "h");
        } else {
            press(&mut host, Key::Left, Mods::default());
        }
        assert!(in_files(&host));
        press(&mut host, Key::Command('n'), ctrl_shift);
        assert!(host.app().new_item.is_pending());
        assert!(host.run_until(PATIENCE, |_| documents.join("new folder").is_dir()));
    });
}

#[test]
fn new_folder_ignores_the_drawer_in_the_default_map() {
    assert_new_folder_stays_out_of_drawer(
        false,
        "new_folder_ignores_the_drawer_in_the_default_map",
    );
}

#[test]
fn new_folder_ignores_the_drawer_in_the_tenxer_map() {
    assert_new_folder_stays_out_of_drawer(true, "new_folder_ignores_the_drawer_in_the_tenxer_map");
}

fn add_focused_to_shelf(host: &mut Offscreen) {
    let add = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    press(host, Key::Command('s'), add);
}

fn run_context_preview(host: &mut Offscreen, path: &Path) {
    let id = shell::id_of(host.app(), &Location::local(path));
    host.runtime().update(|app, tx| {
        let outcome = commands::run(app, "preview", On::Row((0, id)), tx);
        assert_eq!(outcome, commands::Outcome::Ran);
    });
    idle(host);
}

#[test]
fn context_menu_quick_preview_closes_the_shelf_and_shows_the_file() {
    hosted_in(
        MODULE,
        "list",
        "context_menu_quick_preview_closes_the_shelf_and_shows_the_file",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            add_focused_to_shelf(&mut host);
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| super::super::is_open(h.app())
                && drawn(h, LIST_KEY)));

            run_context_preview(&mut host, &root.path().join("todo.txt"));
            assert!(!super::super::is_open(host.app()));
            assert!(host.run_until(PATIENCE, |h| {
                previews(h, "todo.txt") && !drawn(h, LIST_KEY)
            }));
        },
    );
}

#[test]
fn context_menu_quick_preview_replaces_a_covered_preview_and_closes_the_shelf() {
    hosted_in(
        MODULE,
        "list",
        "context_menu_quick_preview_replaces_a_covered_preview_and_closes_the_shelf",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| previews(h, "todo.txt")));

            add_focused_to_shelf(&mut host);
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                super::super::is_open(h.app()) && drawn(h, LIST_KEY) && !drawn(h, "preview-drawer")
            }));

            run_context_preview(&mut host, &root.path().join("readme.md"));
            assert!(!super::super::is_open(host.app()));
            assert!(host.run_until(PATIENCE, |h| {
                previews(h, "readme.md") && !drawn(h, LIST_KEY)
            }));
        },
    );
}

#[test]
fn automatic_preview_request_leaves_the_shelf_open() {
    hosted_in(
        MODULE,
        "list",
        "automatic_preview_request_leaves_the_shelf_open",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            add_focused_to_shelf(&mut host);
            show_or_hide(&mut host);
            assert!(host.run_until(PATIENCE, |h| super::super::is_open(h.app())
                && drawn(h, LIST_KEY)));

            let entry = host.app().browser().focused_entry().unwrap();
            host.app().browser().request_automatic_preview(entry);
            idle(&mut host);

            assert!(super::super::is_open(host.app()));
            assert!(drawn(&host, LIST_KEY));
            assert!(!drawn(&host, "preview-drawer"));
        },
    );
}

#[test]
fn shelf_copy_here_from_preview_control_does_not_paste_cut_file() {
    hosted_tenxer(
        "shelf_copy_here_from_preview_control_does_not_paste_cut_file",
        |mut host| {
            let root = tempfile::tempdir().unwrap();
            let inbox = root.path().join("inbox");
            let archive = root.path().join("archive");
            fs::create_dir(&inbox).unwrap();
            fs::create_dir(&archive).unwrap();
            let cut = inbox.join("cut.txt");
            let shelf_file = root.path().join("shelf.txt");
            let view = archive.join("view.txt");
            fs::write(&cut, "cut").unwrap();
            fs::write(&shelf_file, "shelf").unwrap();
            fs::write(&view, "preview").unwrap();

            // Cut inbox/cut.txt and stage shelf.txt.
            focus_folder(&mut host, &inbox);
            focus_entry(&mut host, "cut.txt");
            key(&mut host, "x");
            assert!(copied_or_cut(&host, &cut));

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "shelf.txt");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["shelf.txt"]);

            // Open archive/ and preview view.txt with `l`.
            focus_folder(&mut host, &archive);
            focus_entry(&mut host, "view.txt");
            key(&mut host, "l");
            assert!(host.run_until(PATIENCE, |h| {
                previews(h, "view.txt") && focused(h).as_deref() == Some("preview-code")
            }));

            // From the preview body, `b` arms in place without leaving the preview.
            key(&mut host, "b");
            assert_eq!(focused(&host).as_deref(), Some("preview-code"));
            assert!(chord_labels(&host).contains(&("p".to_owned(), "Copy shelf here".to_owned())));
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(focused(&host).as_deref(), Some("preview-code"));

            // From the preview divider (a control), `b` hands focus to the listing so `p` copies
            // the shelf instead of canceling the chord and pasting the cut file.
            press(&mut host, Key::Function(8), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                focused(h).as_deref() == Some("preview-grip")
            }));
            key(&mut host, "b");
            assert!(in_files(&host));
            assert!(chord_labels(&host).contains(&("p".to_owned(), "Copy shelf here".to_owned())));
            key(&mut host, "p");
            assert!(host.run_until(PATIENCE, |_| archive.join("shelf.txt").exists()));
            idle(&mut host);
            assert!(cut.exists(), "cut file must stay in inbox/");
            assert!(
                !archive.join("cut.txt").exists(),
                "cut file must not move into archive/"
            );
        },
    );
}

fn navigate_to(host: &mut Offscreen, folder: &Path) {
    let location = Location::local(folder);
    host.app().browser().navigate(location.clone());
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.active_location().as_ref() == Some(&location)
            && browser.column_snapshot(0).is_some_and(|c| !c.loading)
    }));
    idle(host);
}

fn focus_key(host: &mut Offscreen, target: &'static str) {
    host.runtime().update(|_, tx| tx.focus(target, true));
    idle(host);
    assert_eq!(focused(host).as_deref(), Some(target));
}

fn assert_left_leaves(host: &mut Offscreen, target: &'static str) {
    press(host, Key::Left, Mods::default());
    assert!(in_files(host), "Left from {target} must focus files");
    assert!(
        super::super::is_open(host.app()),
        "Left from {target} must keep shelf open"
    );
}

#[test]
fn in_the_default_map_left_leaves_drawer_buttons_and_alt_left_goes_back() {
    hosted_in(
        MODULE,
        "list",
        "in_the_default_map_left_leaves_drawer_buttons_and_alt_left_goes_back",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let root_loc = Location::local(root.path());

            focus_folder(&mut host, root.path());
            navigate_to(&mut host, &pictures);
            focus_entry(&mut host, "photo.txt");
            let add = Mods {
                ctrl: true,
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('s'), add);
            assert_eq!(names(&host), ["photo.txt"]);

            show_or_hide(&mut host);
            assert!(super::super::is_open(host.app()));
            assert_eq!(focused(&host).as_deref(), Some(LIST_KEY));

            for target in [
                LIST_KEY,
                "shelf-take-out",
                "shelf-empty",
                "shelf-copy-here",
                "shelf-move-here",
            ] {
                focus_key(&mut host, target);
                assert_left_leaves(&mut host, target);
            }

            // Alt+Left from a drawer button is not swallowed as shelf-leave.
            focus_key(&mut host, "shelf-copy-here");
            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            press(&mut host, Key::Left, alt);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&root_loc)
                }),
                "Alt+Left from shelf-copy-here must navigate back"
            );
            assert_eq!(focused(&host).as_deref(), Some("shelf-copy-here"));
            assert!(super::super::is_open(host.app()));

            // Removing the last item focuses shelf-close; Left still returns to files.
            focus_key(&mut host, LIST_KEY);
            press(&mut host, Key::Delete, Mods::default());
            assert_eq!(names(&host), Vec::<String>::new());
            assert_eq!(focused(&host).as_deref(), Some("shelf-close"));
            assert_left_leaves(&mut host, "shelf-close");
        },
    );
}

#[test]
fn b_shift_c_and_m_flash_empty_without_opening_prompt_or_chooser() {
    hosted_tenxer(
        "b_shift_c_and_m_flash_empty_without_opening_prompt_or_chooser",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());

            for keys in ["b C", "b M"] {
                chord(&mut host, keys);
                assert_eq!(
                    flash(&host).as_deref(),
                    Some("The shelf is empty"),
                    "{keys}"
                );
                assert_eq!(prompt_kind(&host), None, "{keys}");
                assert!(floating::take(host.app_mut()).is_none(), "{keys}");
            }
        },
    );
}

#[test]
fn b_shift_c_and_m_use_the_footer_prompt_instead_of_a_chooser() {
    hosted_tenxer(
        "b_shift_c_and_m_use_the_footer_prompt_instead_of_a_chooser",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let copied = root.path().join("copied");
            let moved = root.path().join("moved");
            fs::create_dir(&copied).unwrap();
            fs::create_dir(&moved).unwrap();

            focus_folder(&mut host, &documents);
            focus_entry(&mut host, "notes.txt");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["notes.txt"]);

            // `b C` opens the footer CopyTo prompt (no floating chooser), copies, and keeps shelf.
            chord(&mut host, "b C");
            assert_eq!(prompt_kind(&host), Some(PromptKind::CopyTo));
            assert!(floating::take(host.app_mut()).is_none());
            type_path(&mut host, &copied);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |_| copied.join("notes.txt").exists()));
            assert!(host.run_until(PATIENCE, |h| prompt_kind(h).is_none()));
            assert_eq!(names(&host), ["notes.txt"]);
            assert!(documents.join("notes.txt").exists());

            // `b M` to the same parent keeps the MoveTo prompt open with the error hint.
            chord(&mut host, "b M");
            assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
            assert!(floating::take(host.app_mut()).is_none());
            type_path(&mut host, &documents);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                prompt_hint(h).as_deref() == Some("Already in this folder")
            }));
            assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(prompt_kind(&host), None);
            assert_eq!(names(&host), ["notes.txt"]);

            // `b M` to another folder moves the file and removes it from the shelf.
            chord(&mut host, "b M");
            assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
            assert!(floating::take(host.app_mut()).is_none());
            type_path(&mut host, &moved);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                moved.join("notes.txt").exists() && h.app().shelf.items.is_empty()
            }));
            assert!(host.run_until(PATIENCE, |h| prompt_kind(h).is_none()));
            assert!(!documents.join("notes.txt").exists());
        },
    );
}

#[test]
fn b_shift_m_refuses_unremovable_shelf_items_without_prompt_or_chooser() {
    hosted_tenxer(
        "b_shift_m_refuses_unremovable_shelf_items_without_prompt_or_chooser",
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, root.path());
            host.runtime().update(|app, _| {
                let location = Location::uri("trash:///");
                let entry = remote_file_entry(location.clone(), "Trash");
                let listed = shell::id_of(app, &location);
                let item = super::super::Item::new(shell::fresh_id(app), listed, entry);
                app.shelf.items.push(item);
                app.shelf.changed();
            });
            idle(&mut host);

            chord(&mut host, "b M");
            assert_eq!(
                flash(&host).as_deref(),
                Some("Can\u{2019}t move these items")
            );
            assert_eq!(prompt_kind(&host), None);
            assert!(floating::take(host.app_mut()).is_none());
        },
    );
}

#[cfg(unix)]
#[test]
fn directory_symlink_on_shelf_is_not_treated_as_inside_itself() {
    hosted_tenxer(
        "directory_symlink_on_shelf_is_not_treated_as_inside_itself",
        |mut host| {
            let root = fixture();
            let target = root.path().join("target");
            let link = root.path().join("link_dir");
            fs::create_dir(&target).unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();

            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "link_dir");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["link_dir"]);

            chord(&mut host, "b M");
            assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
            type_path(&mut host, &link);
            press(&mut host, Key::Enter, Mods::default());

            // `validate_and_transfer` must not reject a directory symlink as a folder tree.
            // (`paste_plan::transfer_is_noop` still skips lexical `source == destination` moves.)
            assert!(host.run_until(PATIENCE, |h| prompt_kind(h).is_none()));
            assert!(link.symlink_metadata().is_ok());

            // By contrast, a real folder staged on the shelf is still rejected as inside itself.
            chord(&mut host, "b X");
            focus_entry(&mut host, "target");
            chord(&mut host, "b b");
            chord(&mut host, "b M");
            type_path(&mut host, &target);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                prompt_hint(h).as_deref() == Some("Can\u{2019}t put a folder inside itself")
            }));
            assert_eq!(prompt_kind(&host), Some(PromptKind::MoveTo));
        },
    );
}

#[test]
fn opening_shelf_transfer_over_an_open_folder_prompt_keeps_shelf_targets() {
    hosted_tenxer(
        "opening_shelf_transfer_over_an_open_folder_prompt_keeps_shelf_targets",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let dest = root.path().join("dest");
            fs::create_dir(&dest).unwrap();

            focus_folder(&mut host, &documents);
            focus_entry(&mut host, "notes.txt");
            chord(&mut host, "b b");
            assert_eq!(names(&host), ["notes.txt"]);

            // Open a listing CopyTo prompt for report.md, then replace it with a shelf CopyTo.
            focus_entry(&mut host, "report.md");
            key(&mut host, "C");
            assert_eq!(prompt_kind(&host), Some(PromptKind::CopyTo));

            host.runtime()
                .update(|app, tx| tenxer::open_shelf_transfer(app, false, tx));
            idle(&mut host);
            assert_eq!(prompt_kind(&host), Some(PromptKind::CopyTo));

            type_path(&mut host, &dest);
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |_| dest.join("notes.txt").exists()));
            assert!(host.run_until(PATIENCE, |h| prompt_kind(h).is_none()));
            assert!(!dest.join("report.md").exists());
            assert_eq!(names(&host), ["notes.txt"]);
        },
    );
}
