// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, Mods};
use strata_core::{i18n::file_size, model::Location};

use crate::{
    chooser::floating,
    clipboard,
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    portal::{PortalError, SelectedResult, local_uri},
    shell::{self, tabs},
    test_support::{
        PATIENCE, fixture,
        view::{hosted_with, idle, press},
    },
};

const MODULE: &str = "basket::tests";

fn listing(host: &mut Offscreen, folder: &Path, tab: bool) {
    let loc = Location::local(folder);
    if tab {
        let target = loc.clone();
        host.runtime().update(move |app, tx| {
            tabs::open(app, Some(target), 1, tx);
        });
    } else {
        host.app().open(loc.clone());
    }
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.active_location().as_ref() == Some(&loc)
            && browser.column_snapshot(0).is_some_and(|c| !c.loading)
    }));
    idle(host);
}

fn hosted_tenxer(name: &str, run: impl FnOnce(Offscreen)) {
    hosted_with(MODULE, "list", "tenxer_mode = true\n".into(), name, run);
}

fn mark(host: &mut Offscreen, name: &str) {
    focus_entry(host, name);
    key(host, " ");
    assert!(host.app().basket.measurement.is_none());
}

fn click(host: &mut Offscreen, key: &str) {
    idle(host);
    let [x, y, w, h] = host
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("Missing {key}"))
        .visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn select_all(host: &mut Offscreen) {
    press(
        host,
        Key::Command('a'),
        Mods {
            ctrl: true,
            ..Default::default()
        },
    );
}

fn move_to(host: &mut Offscreen, folder: &Path) {
    click(host, "header-basket");
    click(host, "basket-review-secondary");
    let req = floating::take(host.app_mut()).unwrap();
    (req.completion)(Ok(SelectedResult {
        uris: vec![local_uri(folder).unwrap()],
        ..Default::default()
    }));
}

#[test]
fn cancelling_a_move_conflict_keeps_the_whole_selection() {
    hosted_tenxer(
        "cancelling_a_move_conflict_keeps_the_whole_selection",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let dest = root.path().join("archive");
            fs::write(dest.join("photo.txt"), "original").unwrap();
            focus_folder(&mut host, &pictures);
            select_all(&mut host);
            assert_eq!(host.app().basket.items.len(), 2);
            move_to(&mut host, &dest);
            assert!(host.run_until(PATIENCE, |h| crate::conflict_dialog::is_open(h.app())));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!crate::conflict_dialog::is_open(host.app()));
            assert_eq!(host.app().basket.items.len(), 2);
            assert_eq!(
                fs::read_to_string(dest.join("photo.txt")).unwrap(),
                "original"
            );
            assert!(!dest.join("diagram.txt").exists());
            for name in ["photo.txt", "diagram.txt"] {
                assert_eq!(
                    fs::read_to_string(pictures.join(name)).unwrap(),
                    format!("pictures/{name}")
                );
            }
        },
    );
}

#[test]
fn move_across_tabs_preserves_clipboard_and_only_consumes_moved_items() {
    hosted_tenxer(
        "move_across_tabs_preserves_clipboard_and_only_consumes_moved_items",
        |mut host| {
            let root = fixture();
            let folder = root.path();
            let todo = folder.join("todo.txt");
            let notes = folder.join("documents/notes.txt");
            focus_folder(&mut host, folder);
            host.app_mut().clipboard.write_text("keep this");
            mark(&mut host, "todo.txt");
            listing(&mut host, &folder.join("documents"), true);
            host.runtime()
                .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
            idle(&mut host);
            mark(&mut host, "notes.txt");
            assert_eq!(host.app().basket.items.len(), 2);
            count(&host, 2);
            assert_eq!(clipboard::fallback_text(host.app()), Some("keep this"));

            click(&mut host, "header-basket");
            click(&mut host, "basket-review-secondary");
            let req = floating::take(host.app_mut()).unwrap();
            (req.completion)(Err(PortalError::Cancelled("cancel".into())));
            idle(&mut host);
            assert!(todo.exists() && notes.exists());
            assert_eq!(host.app().basket.items.len(), 2);

            // One source already lives in the destination and is skipped by the transfer.
            move_to(&mut host, folder);
            assert!(host.run_until(PATIENCE, |h| h.app().basket.items.len() == 1));
            count(&host, 1);
            assert_eq!(
                host.app().basket.items[0].entry.location,
                Location::local(&todo)
            );
            assert!(todo.exists() && !notes.exists());
            assert_eq!(
                fs::read_to_string(folder.join("notes.txt")).unwrap(),
                "documents/notes.txt"
            );
            assert_eq!(clipboard::fallback_text(host.app()), Some("keep this"));
        },
    );
}

#[test]
fn staged_folders_show_direct_counts_and_include_nested_sizes_once() {
    hosted_tenxer(
        "staged_folders_show_direct_counts_and_include_nested_sizes_once",
        |mut host| {
            let root = fixture();
            let folder = root.path();
            let pictures = folder.join("pictures");
            fs::create_dir(pictures.join("nested")).unwrap();
            fs::write(pictures.join("nested/leaf"), "leaf").unwrap();
            focus_folder(&mut host, &pictures);
            mark(&mut host, "diagram.txt");
            assert_eq!(host.app().basket.items.len(), 1);
            count(&host, 1);
            listing(&mut host, folder, true);
            host.runtime()
                .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
            idle(&mut host);
            mark(&mut host, "pictures");
            mark(&mut host, "todo.txt");
            mark(&mut host, "archive");
            count(&host, 3);
            assert!(host.app().basket.measurement.is_none());

            // Close before the event loop can finish the scan.
            super::open(host.app_mut());
            assert!(host.app().basket.measurement.is_some());
            super::close(host.app_mut());
            assert!(host.app().basket.measurement.is_none());

            press(
                &mut host,
                Key::Text("b".into()),
                Mods {
                    ctrl: true,
                    alt: true,
                    ..Default::default()
                },
            );
            assert!(host.app().basket.open);
            assert!(host.run_until(PATIENCE, |h| h.app().basket.measurement.is_none()));
            let total = "pictures/diagram.txtpictures/photo.txttodo.txtleaf".len();
            assert_eq!(host.app().basket.size_label(), file_size(total as u64));
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                let counts = crate::test_support::view::all(&tree, &|n| n["key"] == "child-count");
                counts.iter().any(|n| n["name"] == "3 items")
                    && counts.iter().any(|n| n["name"] == "No items")
            }));
            let first_id = host.app().basket.items[0].id;
            click(&mut host, &format!("basket-remove-{first_id}"));
            assert_eq!(host.app().basket.size_label(), file_size(8));
            click(&mut host, "basket-review-clear");
            count(&host, 0);
            assert!(pictures.join("diagram.txt").exists() && folder.join("todo.txt").exists());
        },
    );
}

#[test]
fn reopening_the_basket_refreshes_staged_file_sizes() {
    hosted_tenxer(
        "reopening_the_basket_refreshes_staged_file_sizes",
        |mut host| {
            let root = fixture();
            let todo = root.path().join("todo.txt");
            focus_folder(&mut host, root.path());
            mark(&mut host, "todo.txt");
            click(&mut host, "header-basket");
            assert!(host.run_until(PATIENCE, |h| h.app().basket.measurement.is_none()));
            assert_eq!(host.app().basket.size_label(), file_size(8));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().basket.open);

            let updated = "a longer list of tasks";
            fs::write(todo, updated).unwrap();
            click(&mut host, "header-basket");
            assert!(host.run_until(PATIENCE, |h| h.app().basket.measurement.is_none()));
            let expected = file_size(updated.len() as u64);
            assert_eq!(host.app().basket.size_label(), expected);
        },
    );
}

fn key(host: &mut Offscreen, key: &str) {
    press(host, Key::Text(key.to_owned()), Mods::default());
}

fn focus_folder(host: &mut Offscreen, folder: &Path) {
    listing(host, folder, false);
    host.runtime()
        .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
    idle(host);
}

fn count(host: &Offscreen, expected: usize) {
    let tree = host.tree();
    let nodes = crate::test_support::view::all(&tree, &|n| n["key"] == "header-basket");
    if expected == 0 {
        assert!(nodes.is_empty());
    } else {
        assert_eq!(
            nodes[0]["name"],
            format!("Basket · {}", strata_core::i18n::count("items", expected))
        );
    }
}

#[test]
fn space_revisits_toggles_and_yanks_across_folders() {
    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\n".into(),
        "space_revisits_toggles_and_yanks_across_folders",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let documents = root.path().join("documents");
            let archive = root.path().join("archive");
            focus_folder(&mut host, &pictures);
            key(&mut host, " ");
            count(&host, 1);
            assert_eq!(
                host.app().browser().focused_entry().unwrap().display_name,
                "photo.txt"
            );
            focus_folder(&mut host, &documents);
            key(&mut host, " ");
            count(&host, 2);
            let other = host.app().browser().filled_entries(0)[0]
                .display_name
                .clone();
            focus_folder(&mut host, &pictures);
            assert_eq!(
                host.app().browser().filled_entries(0)[0].display_name,
                "diagram.txt"
            );
            key(&mut host, " ");
            count(&host, 1);
            key(&mut host, " ");
            count(&host, 2);
            key(&mut host, "y");
            count(&host, 0);
            focus_folder(&mut host, &archive);
            key(&mut host, "p");
            assert!(
                host.run_until(PATIENCE, |_| archive.join("photo.txt").exists()
                    && archive.join(&other).exists())
            );
            assert!(!archive.join("diagram.txt").exists());
            assert!(pictures.join("photo.txt").exists() && documents.join(other).exists());
        },
    );
}

#[test]
fn space_escape_and_cut_in_icons() {
    hosted_with(
        MODULE,
        "icons",
        "tenxer_mode = true\n".into(),
        "space_escape_and_cut_in_icons",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let documents = root.path().join("documents");
            focus_folder(&mut host, &pictures);
            key(&mut host, " ");
            focus_folder(&mut host, &documents);
            press(&mut host, Key::Escape, Mods::default());
            count(&host, 0);
            key(&mut host, " ");
            let first = host.app().browser().filled_entries(0)[0].location.clone();
            focus_folder(&mut host, &pictures);
            key(&mut host, " ");
            let second = host.app().browser().filled_entries(0)[0].location.clone();
            count(&host, 2);
            key(&mut host, "x");
            assert!(clipboard::is_cut_match(host.app(), &[first, second]));
            count(&host, 0);
        },
    );
}

#[test]
fn space_across_tabs_keeps_unmarked_menu_targets_local() {
    hosted_with(
        MODULE,
        "columns",
        "tenxer_mode = true\nsingle_click_previews = false\n".into(),
        "space_across_tabs_keeps_unmarked_menu_targets_local",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let documents = root.path().join("documents");
            focus_folder(&mut host, &pictures);
            key(&mut host, " ");
            let first = shell::id_of(host.app(), &Location::local(pictures.join("diagram.txt")));
            let tab = tabs::shown_tab(host.app());
            listing(&mut host, &documents, true);
            host.runtime()
                .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
            idle(&mut host);
            key(&mut host, " ");
            let second = shell::id_of(host.app(), &Location::local(documents.join("notes.txt")));
            let other = shell::id_of(host.app(), &Location::local(documents.join("report.md")));
            count(&host, 2);
            click(&mut host, "header-basket");
            assert!(host.app().basket.open);
            press(&mut host, Key::Escape, Mods::default());
            host.runtime().update(move |app, tx| {
                assert_eq!(
                    commands::run(app, "copy", On::Row((0, other)), tx),
                    Outcome::Ran
                );
            });
            idle(&mut host);
            assert!(clipboard::marks(host.app(), other).copied);
            assert!(!clipboard::marks(host.app(), first).copied);
            count(&host, 2);
            press(
                &mut host,
                Key::Command('c'),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Default::default()
                },
            );
            count(&host, 0);
            assert!(
                clipboard::marks(host.app(), first).copied
                    && clipboard::marks(host.app(), second).copied
            );
            assert!(!clipboard::marks(host.app(), other).copied);
            host.runtime().update(move |app, tx| {
                tabs::show(app, tab, tx);
            });
            idle(&mut host);
            assert!(host.app().browser().filled_entries(0).is_empty());
        },
    );
}

#[test]
fn selecting_a_parent_clears_child_highlights_in_another_tab() {
    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\n".into(),
        "selecting_a_parent_clears_child_highlights_in_another_tab",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            for use_select_all in [false, true] {
                focus_folder(&mut host, &pictures);
                focus_entry(&mut host, "diagram.txt");
                key(&mut host, " ");
                let first = host.app().browser().clone();
                listing(&mut host, root.path(), true);
                host.runtime()
                    .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
                idle(&mut host);
                focus_entry(&mut host, "pictures");
                assert_eq!(first.filled_entries(0)[0].display_name, "diagram.txt");

                if use_select_all {
                    select_all(&mut host);
                } else {
                    key(&mut host, " ");
                }
                let items = &host.app().basket.items;
                let parent = Location::local(&pictures);
                let child = Location::local(pictures.join("diagram.txt"));
                assert!(items.iter().any(|item| item.entry.location == parent));
                assert!(items.iter().all(|item| item.entry.location != child));
                assert!(first.filled_entries(0).is_empty());
                press(&mut host, Key::Escape, Mods::default());
            }
        },
    );
}

#[test]
fn non_space_selection_edits_ancestor_sync_menu_properties_and_single_indicator() {
    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\n".into(),
        "non_space_selection_edits_ancestor_sync_menu_properties_and_single_indicator",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let documents = root.path().join("documents");
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Default::default()
            };

            focus_folder(&mut host, &pictures);
            count(&host, 0);
            key(&mut host, " ");
            assert!(super::counter(host.app()).is_some());
            count(&host, 1);

            // 2. Ctrl+R (invert) reconciles the current folder's items so basket stays in sync.
            press(&mut host, Key::Text("r".into()), ctrl);
            idle(&mut host);
            assert_eq!(host.app().basket.items.len(), 1);
            assert_eq!(
                host.app().basket.items[0].entry.location,
                Location::local(pictures.join("photo.txt"))
            );

            // 3. Cross-folder Space selection + context_entries & Properties (; s).
            focus_folder(&mut host, &documents);
            key(&mut host, " ");
            count(&host, 2);
            let notes_id = shell::id_of(host.app(), &Location::local(documents.join("notes.txt")));
            let (_, menu_entries) =
                crate::menus::context_entries(host.app(), 0, notes_id).expect("selected row");
            assert_eq!(menu_entries.len(), 2);

            // `; s` opens Selection Properties for the cross-folder group.
            key(&mut host, ";");
            key(&mut host, "s");
            assert!(host.run_until(PATIENCE, |h| {
                h.tree().to_string().contains("2 items selected")
            }));
            press(&mut host, Key::Escape, Mods::default());

            // `; b` opens the file basket via the 10xer action chord.
            key(&mut host, ";");
            let tree = host.tree();
            let panel =
                crate::test_support::view::all(&tree, &|n| n["key"] == "footer-chord-panel");
            assert!(
                panel
                    .iter()
                    .any(|n| n.to_string().contains("Open file basket")),
                "action chord panel should advertise the basket shortcut: {panel:?}"
            );
            key(&mut host, "b");
            assert!(host.app().basket.open);
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().basket.open);

            // 4. Space-selecting a child of an already-selected ancestor folder drops the child highlight.
            press(&mut host, Key::Escape, Mods::default());
            count(&host, 0);
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "pictures");
            key(&mut host, " ");
            count(&host, 1);
            focus_folder(&mut host, &pictures);
            key(&mut host, " ");
            count(&host, 1);
            assert!(
                host.app().browser().filled_entries(0).is_empty(),
                "child of selected ancestor folder must not stay highlighted"
            );

            click(&mut host, "header-basket");
            assert!(host.run_until(PATIENCE, |h| {
                !crate::test_support::view::all(&h.tree(), &|n| {
                    n["key"] == "child-count" && n["name"] == "2 items"
                })
                .is_empty()
            }));
            press(&mut host, Key::Escape, Mods::default());

            // 5. Exiting 10xer mode clears transient Space selection cleanly.
            host.runtime()
                .update(|app, tx| crate::tenxer::set_mode(app, false, tx));
            idle(&mut host);
            assert!(host.app().basket.items.is_empty());
            assert!(host.app().basket.measurement.is_none());
        },
    );
}

fn focus_entry(host: &mut Offscreen, name: &str) {
    key(host, "g");
    key(host, "g");
    for _ in 0..16 {
        if host
            .app()
            .browser()
            .focused_entry()
            .is_some_and(|e| e.display_name == name)
        {
            return;
        }
        key(host, "j");
    }
    panic!("entry {name:?} not found");
}

#[test]
fn columns_clear_hidden_filter_and_cross_folder_action_guards() {
    hosted_with(
        MODULE,
        "columns",
        "tenxer_mode = true\nsingle_click_previews = false\n".into(),
        "columns_clear_hidden_filter_and_cross_folder_action_guards",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let documents = root.path().join("documents");
            fs::write(pictures.join(".secret"), "hidden").unwrap();

            // 1. Columns: Esc from deeper column clears col 0 fill without snapping active column back.
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "todo.txt");
            key(&mut host, " ");
            count(&host, 1);
            focus_entry(&mut host, "pictures");
            key(&mut host, "l");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_depth() == Some(1)
                    && h.app()
                        .browser()
                        .column_snapshot(1)
                        .is_some_and(|c| !c.loading)
            }));
            idle(&mut host);
            press(&mut host, Key::Escape, Mods::default());
            count(&host, 0);
            assert_eq!(host.app().browser().active_depth(), Some(1));
            assert_eq!(host.app().columns.active_depth(), 1);
            assert!(host.app().browser().filled_entries(0).is_empty());

            // 1b. Columns: Esc clears only basket-owned panes, preserving unrelated column 0 fills.
            host.app().browser().sync_pane_fill(0, &[0]);
            idle(&mut host);
            key(&mut host, " ");
            count(&host, 1);
            press(&mut host, Key::Escape, Mods::default());
            count(&host, 0);
            assert!(host.app().browser().filled_entries(1).is_empty());
            assert_eq!(host.app().browser().filled_entries(0).len(), 1);
            host.app().browser().sync_pane_fill(0, &[]);
            idle(&mut host);

            // 2. Hidden item stays in basket when hidden files are toggled off and cursor moves.
            // Still focused in `pictures` at depth 1.
            key(&mut host, ".");
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(1)
                    .is_some_and(|c| c.total == 3)
            }));
            idle(&mut host);
            focus_entry(&mut host, ".secret");
            key(&mut host, " ");
            count(&host, 1);
            key(&mut host, ".");
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(1)
                    .is_some_and(|c| c.total == 2)
            }));
            idle(&mut host);
            key(&mut host, "j");
            count(&host, 1);
            press(&mut host, Key::Escape, Mods::default());

            // 3. In-place filter preserves filtered-out basket items and restores highlight on Esc.
            focus_entry(&mut host, "diagram.txt");
            key(&mut host, " ");
            count(&host, 1);
            key(&mut host, "f");
            for ch in "photo".chars() {
                key(&mut host, &ch.to_string());
            }
            press(&mut host, Key::Enter, Mods::default());
            count(&host, 1);
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .filled_entries(1)
                    .iter()
                    .any(|e| e.display_name == "diagram.txt")
            }));

            // 4. Single cross-folder Properties omits dead Rename; multi-folder refuses Compress/Duplicate.
            focus_folder(&mut host, &documents);
            key(&mut host, ";");
            key(&mut host, "s");
            assert!(host.run_until(PATIENCE, |h| h.tree().to_string().contains("diagram.txt")));
            let tree = host.tree();
            let rename = crate::test_support::view::all(&tree, &|n| n["name"] == "Rename");
            assert!(
                !rename.is_empty()
                    && rename.iter().all(|n| {
                        n["states"]
                            .as_array()
                            .is_some_and(|states| states.iter().any(|state| state == "disabled"))
                    }),
                "Properties for an item from another folder must disable Rename: {rename:?}"
            );
            press(&mut host, Key::Escape, Mods::default());

            // Distinct names across folders allow Compress; duplicate names or Duplicate/Group refuse.
            key(&mut host, " ");
            count(&host, 2);
            host.runtime().update(|app, tx| {
                assert_eq!(
                    commands::run(app, "duplicate", On::Focus, tx),
                    Outcome::Declined
                );
            });
            let notes_id = shell::id_of(host.app(), &Location::local(documents.join("notes.txt")));
            let (entry, entries) =
                crate::menus::context_entries(host.app(), 0, notes_id).expect("selected row");
            let model = crate::menus::entry(&crate::menus::EntryTarget {
                entry: &entry,
                entries: &entries,
                folder: Some(&Location::local(&documents)),
                filtering: false,
                can_create: true,
                can_trash: Some(true),
                can_delete: Some(true),
                restorable_leftover: false,
                pin_state: crate::sidebar::PinState::Available,
                typing: crate::menus::Hints::of(shell::preferences(host.app())),
            });
            let ids: Vec<&str> = model
                .sections
                .iter()
                .flat_map(|s| s.items.iter().map(|i| i.action.as_ref()))
                .collect();
            assert!(!ids.contains(&"duplicate"));
            assert!(ids.contains(&"compress"));
            assert!(!ids.contains(&"group"));

            fs::write(pictures.join("notes.txt"), "pictures/notes").unwrap();
            focus_folder(&mut host, &pictures);
            focus_entry(&mut host, "notes.txt");
            key(&mut host, " ");
            assert_eq!(
                crate::compress::open_for_focus(host.app_mut()),
                crate::compress::CompressAttempt::Refused
            );
        },
    );
}

#[test]
fn mode_exit_clears_basket_and_preserves_symlink_and_untouched_tabs() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "mode_exit_clears_basket_and_preserves_symlink_and_untouched_tabs",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let link_dir = root.path().join("pic-link");
            std::os::unix::fs::symlink(&pictures, &link_dir).unwrap();

            // 1. Default mode does not open or expose the basket; Ctrl+Alt+B no longer opens it in 10xer mode either.
            focus_folder(&mut host, &pictures);
            super::open(host.app_mut());
            assert!(!host.app().basket.open);
            assert!(super::counter(host.app()).is_none());

            host.runtime()
                .update(|app, tx| crate::tenxer::set_mode(app, true, tx));
            idle(&mut host);
            press(
                &mut host,
                Key::Text("b".into()),
                Mods {
                    ctrl: true,
                    cmd: true,
                    alt: true,
                    ..Default::default()
                },
            );
            assert!(!host.app().basket.open);
            count(&host, 0);
            assert!(host.app().basket.items.is_empty());

            // 2. Untouched tab with independent selection survives Space-select + Esc in another tab.
            let untouched_tab = tabs::shown_tab(host.app());
            host.app().browser().select(0, 0);
            listing(&mut host, &pictures, true);
            host.runtime()
                .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
            idle(&mut host);
            key(&mut host, " ");
            count(&host, 1);
            press(&mut host, Key::Escape, Mods::default());
            count(&host, 0);
            let untouched_count = tabs::tab_browser(host.app(), untouched_tab)
                .map(|b| b.filled_entries(0).len())
                .unwrap_or(0);
            assert_eq!(untouched_count, 1);

            // Visiting replaces local marks with the window selection without adopting them.
            key(&mut host, " ");
            let marked = host.app().basket.items[0].entry.location.clone();
            host.runtime().update(move |app, tx| {
                tabs::show(app, untouched_tab, tx);
            });
            idle(&mut host);
            let filled = host.app().browser().filled_entries(0);
            assert_eq!(filled.len(), 1);
            assert_eq!(filled[0].location, marked);
            press(&mut host, Key::Escape, Mods::default());

            // 3. Space-deselecting a directory symlink keeps a separately staged child reached via it.
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "pic-link");
            key(&mut host, " ");
            focus_folder(&mut host, &link_dir);
            focus_entry(&mut host, "diagram.txt");
            key(&mut host, " ");
            count(&host, 2);
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "pic-link");
            key(&mut host, " ");
            count(&host, 1);
            assert_eq!(
                host.app().basket.items[0].entry.location,
                Location::local(link_dir.join("diagram.txt"))
            );

            // 4. Leaving 10xer clears the basket and closes an open (even empty) review dialog.
            host.runtime()
                .update(|app, tx| crate::tenxer::set_mode(app, false, tx));
            idle(&mut host);
            count(&host, 0);
            assert!(host.app().basket.items.is_empty());

            host.runtime()
                .update(|app, tx| crate::tenxer::set_mode(app, true, tx));
            idle(&mut host);
            super::open(host.app_mut());
            assert!(host.app().basket.open);
            host.runtime()
                .update(|app, tx| crate::tenxer::set_mode(app, false, tx));
            idle(&mut host);
            assert!(!host.app().basket.open);
        },
    );
}

fn queue_selection_edit(host: &mut Offscreen, key: Key) {
    crate::test_support::send_key(
        host,
        rune::KeyEvent {
            key,
            mods: Mods {
                ctrl: true,
                cmd: true,
                ..Default::default()
            },
        },
    );
}

fn with_cross_folder_marks(name: &str, check: impl FnOnce(&mut Offscreen, &Path)) {
    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\n".into(),
        name,
        |mut host| {
            let root = fixture();
            focus_folder(&mut host, &root.path().join("documents"));
            key(&mut host, " ");
            focus_folder(&mut host, &root.path().join("pictures"));
            key(&mut host, " ");
            count(&host, 2);
            check(&mut host, root.path());
        },
    );
}

fn with_queued_inversion(name: &str, check: impl FnOnce(&mut Offscreen, &Path)) {
    with_cross_folder_marks(name, |host, root| {
        // Invert diagram.txt to photo.txt and deliver the next input before poll.
        queue_selection_edit(host, Key::Text("r".into()));
        check(host, root);
    });
}

fn assert_trash_targets(host: &Offscreen, expected: &[&str]) {
    let tree = host.tree();
    let dialogs = crate::test_support::view::all(&tree, &|n| n["role"] == "dialog");
    assert_eq!(dialogs.len(), 1);
    let items = strata_core::i18n::count("items", expected.len());
    assert_eq!(dialogs[0]["name"], format!("Move {items} to Trash?"));
    let text = dialogs[0].to_string();
    for name in expected {
        assert!(text.contains(name), "missing {name} in {text}");
    }
}

#[test]
fn queued_inversion_then_space_unmarks_the_new_selection() {
    with_queued_inversion(
        "queued_inversion_then_space_unmarks_the_new_selection",
        |host, _| {
            key(host, " ");
            assert!(host.app().browser().filled_entries(0).is_empty());
            key(host, "d");
            assert_trash_targets(host, &["notes.txt"]);
        },
    );
}

#[test]
fn queued_inversion_reaches_keyboard_menu_copy() {
    with_queued_inversion(
        "queued_inversion_reaches_keyboard_menu_copy",
        |host, root| {
            press(host, Key::Function(10), crate::test_support::view::shift());
            crate::test_support::view::choose(host, "Copy");
            for (file, copied) in [
                ("pictures/photo.txt", true),
                ("pictures/diagram.txt", false),
                ("documents/notes.txt", true),
            ] {
                let id = shell::id_of(host.app(), &Location::local(root.join(file)));
                assert_eq!(clipboard::marks(host.app(), id).copied, copied, "{file}");
            }
        },
    );
}

#[test]
fn queued_inversion_survives_keyboard_menu_dismissal() {
    with_queued_inversion(
        "queued_inversion_survives_keyboard_menu_dismissal",
        |host, _| {
            press(host, Key::Function(10), crate::test_support::view::shift());
            assert!(crate::menus::targets_entry(host.app()));
            press(host, Key::Escape, Mods::default());
            key(host, "d");
            assert_trash_targets(host, &["notes.txt", "photo.txt"]);
        },
    );
}

#[test]
fn queued_inversion_reaches_keyboard_menu_trash() {
    with_queued_inversion("queued_inversion_reaches_keyboard_menu_trash", |host, _| {
        press(host, Key::Function(10), crate::test_support::view::shift());
        crate::test_support::view::choose(host, "Move to Trash");
        assert_trash_targets(host, &["notes.txt", "photo.txt"]);
    });
}

fn trash_by_right_click(host: &mut Offscreen, name: &str) {
    let at = list_row_center(host, name);
    crate::test_support::view::right_click_at(host, at);
    crate::test_support::view::choose(host, "Move to Trash");
}

#[test]
fn queued_inversion_right_click_on_unmarked_row_trashes_only_that_row() {
    with_queued_inversion(
        "queued_inversion_right_click_on_unmarked_row_trashes_only_that_row",
        |host, _| {
            trash_by_right_click(host, "diagram.txt");
            assert_trash_targets(host, &["diagram.txt"]);
        },
    );
}

#[test]
fn queued_inversion_right_click_on_marked_row_trashes_the_group() {
    with_queued_inversion(
        "queued_inversion_right_click_on_marked_row_trashes_the_group",
        |host, _| {
            trash_by_right_click(host, "photo.txt");
            assert_trash_targets(host, &["notes.txt", "photo.txt"]);
        },
    );
}

#[test]
fn queued_select_all_after_menu_dismissal_extends_the_group() {
    with_cross_folder_marks(
        "queued_select_all_after_menu_dismissal_extends_the_group",
        |host, _| {
            let at = list_row_center(host, "photo.txt");
            crate::test_support::view::right_click_at(host, at);
            assert!(crate::menus::targets_entry(host.app()));
            crate::test_support::send_key(host, rune::KeyEvent::from(Key::Escape));
            select_all(host);
            key(host, "d");
            assert_trash_targets(host, &["diagram.txt", "notes.txt", "photo.txt"]);
        },
    );
}

#[test]
fn queued_selection_edits_reach_trash_and_copy_before_poll() {
    use crate::test_support::send_key;
    use rune::KeyEvent;

    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\n".into(),
        "queued_selection_edits_reach_trash_and_copy_before_poll",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            let queued = |host: &mut Offscreen, edit: Key, command: &str| {
                queue_selection_edit(host, edit);
                key(host, command);
            };
            focus_folder(&mut host, &pictures);
            key(&mut host, " ");
            queued(&mut host, Key::Text("r".into()), "d");
            assert_trash_targets(&host, &["photo.txt"]);
            press(&mut host, Key::Escape, Mods::default());
            let diagram = shell::id_of(host.app(), &Location::local(pictures.join("diagram.txt")));
            let photo = shell::id_of(host.app(), &Location::local(pictures.join("photo.txt")));
            queued(&mut host, Key::Text("r".into()), "y");
            assert!(clipboard::marks(host.app(), diagram).copied);
            assert!(!clipboard::marks(host.app(), photo).copied);
            focus_entry(&mut host, "diagram.txt");
            key(&mut host, " ");
            queue_selection_edit(&mut host, Key::Text("r".into()));
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("b".into()),
                    mods: Mods {
                        ctrl: true,
                        alt: true,
                        cmd: true,
                        ..Default::default()
                    },
                },
            );
            idle(&mut host);
            assert!(host.app().basket.open);
            assert_eq!(host.app().basket.items.len(), 1);
            assert_eq!(host.app().basket.items[0].entry.display_name, "photo.txt");
            press(&mut host, Key::Escape, Mods::default());
            queued(&mut host, Key::Command('a'), "y");
            assert!(clipboard::marks(host.app(), diagram).copied);
            assert!(clipboard::marks(host.app(), photo).copied);
            // Same-turn right-click + Escape on an unmarked List row must not adopt it.
            assert_list_unmarked_right_click(&mut host, &root.path().join("documents"));
        },
    );
}

fn assert_list_unmarked_right_click(host: &mut Offscreen, documents: &Path) {
    use crate::test_support::send_key;
    use rune::KeyEvent;

    focus_entry(host, "diagram.txt");
    key(host, " ");
    focus_folder(host, documents);
    key(host, " ");
    let (x, y) = list_row_center(host, "report.md");
    host.runtime().secondary_down(x, y);
    host.runtime().secondary_up(x, y);
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    idle(host);
    let staged: Vec<_> = host
        .app()
        .basket
        .items
        .iter()
        .map(|i| i.entry.display_name.as_str())
        .collect();
    assert_eq!(staged, ["diagram.txt", "notes.txt"]);
    crate::test_support::view::right_click_at(host, (x, y));
    crate::test_support::view::choose(host, "Move to Trash");
    let tree = host.tree();
    let dialogs = crate::test_support::view::all(&tree, &|n| {
        n["role"] == "dialog" && n["name"] == "Move 1 item to Trash?"
    });
    assert_eq!(dialogs.len(), 1);
    assert!(dialogs[0].to_string().contains("report.md"));
    assert!(!dialogs[0].to_string().contains("diagram.txt"));
    press(host, Key::Escape, Mods::default());
}

fn list_row_center(host: &Offscreen, name: &str) -> (f32, f32) {
    let tree = host.tree();
    let row =
        crate::test_support::view::all(&tree, &|n| n["role"] == "list-item" && n["name"] == name);
    let b = &row.first().expect("list row")["bounds"];
    let at = |i: usize| b[i].as_f64().expect("bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32)
}

#[test]
fn inactive_search_leaves_basket_commands_in_the_focused_column() {
    hosted_with(
        MODULE,
        "columns",
        "tenxer_mode = true\nsingle_click_previews = false\n".into(),
        "inactive_search_leaves_basket_commands_in_the_focused_column",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            focus_folder(&mut host, root.path());
            focus_entry(&mut host, "pictures");
            key(&mut host, "l");
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_snapshot(1)
                    .is_some_and(|c| !c.loading)
            }));
            idle(&mut host);
            key(&mut host, " ");
            for ch in "fphoto".chars() {
                key(&mut host, &ch.to_string());
            }
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                crate::filter::targets::under_cursor(h.app())
                    .is_some_and(|(depth, e)| depth == 1 && e.display_name == "photo.txt")
            }));
            idle(&mut host);
            let confirm = |h: &mut Offscreen, name: &str| {
                key(h, "d");
                let tree = h.tree();
                let dialog =
                    crate::test_support::view::all(&tree, &|node| node["role"] == "dialog");
                assert!(dialog[0].to_string().contains(name), "{name}");
                press(h, Key::Escape, Mods::default());
            };
            confirm(&mut host, "photo.txt");
            let header = format!("{}-header", host.app().columns.column_key(0).unwrap());
            click(&mut host, &header);
            assert_eq!(host.app().columns.active_depth(), 0);
            assert!(crate::filter::targets::showing_at(host.app(), 1));
            confirm(&mut host, "diagram.txt");
            // 10xer Rename (`r`) and F2 must target the focused parent column, not the inactive hit.
            key(&mut host, "r");
            let rename_value = crate::test_support::view::field(&host).map(|(v, _)| v);
            assert_eq!(rename_value.as_deref(), Some("pictures"));
            press(&mut host, Key::Escape, Mods::default());
            press(&mut host, Key::Function(2), Mods::default());
            let inline_value = crate::test_support::view::field(&host).map(|(v, _)| v);
            assert_eq!(inline_value.as_deref(), Some("pictures"));
            press(&mut host, Key::Escape, Mods::default());
            // Copy path (`c c`) must target the basket, not be overridden by the inactive search.
            key(&mut host, "c");
            key(&mut host, "c");
            assert!(
                clipboard::fallback_text(host.app())
                    .is_some_and(|text| text.contains("diagram.txt"))
            );
            key(&mut host, "j");
            key(&mut host, " ");
            count(&host, 2);
            key(&mut host, "y");
            let diagram = shell::id_of(host.app(), &Location::local(pictures.join("diagram.txt")));
            let photo = shell::id_of(host.app(), &Location::local(pictures.join("photo.txt")));
            assert!(clipboard::marks(host.app(), diagram).copied);
            assert!(!clipboard::marks(host.app(), photo).copied);
        },
    );
}

#[test]
fn failed_remeasurement_drops_the_previous_folder_count() {
    hosted_tenxer(
        "failed_remeasurement_drops_the_previous_folder_count",
        |mut host| {
            let root = fixture();
            let pictures = root.path().join("pictures");
            focus_folder(&mut host, root.path());
            mark(&mut host, "pictures");
            click(&mut host, "header-basket");
            assert!(host.run_until(PATIENCE, |h| h.app().basket.measurement.is_none()));
            let counts = |h: &Offscreen| {
                let tree = h.tree();
                crate::test_support::view::all(&tree, &|n| n["key"] == "child-count")
                    .into_iter()
                    .map(|n| n["name"].clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(counts(&host), ["2 items"]);
            press(&mut host, Key::Escape, Mods::default());
            // Replace the folder outside the monitored listing so enumeration fails even as root.
            let other = fixture();
            listing(&mut host, other.path(), false);
            fs::rename(&pictures, root.path().join("old")).unwrap();
            fs::write(&pictures, "no longer a folder").unwrap();
            click(&mut host, "header-basket");
            assert!(host.run_until(PATIENCE, |h| h.app().basket.measurement.is_none()));
            assert!(host.app().basket.total.incomplete);
            assert!(counts(&host).is_empty());
        },
    );
}

#[test]
fn moving_via_alias_keeps_the_skipped_parent_in_the_basket() {
    hosted_tenxer(
        "moving_via_alias_keeps_the_skipped_parent_in_the_basket",
        |mut host| {
            let root = fixture();
            let links = tempfile::tempdir().unwrap();
            let alias = links.path().join("alias");
            std::os::unix::fs::symlink(root.path(), &alias).unwrap();
            let destination = root.path().join("pictures/inner");
            fs::create_dir(&destination).unwrap();
            focus_folder(&mut host, &alias);
            mark(&mut host, "pictures");
            mark(&mut host, "todo.txt");
            move_to(&mut host, &destination);
            assert!(host.run_until(PATIENCE, |h| {
                destination.join("todo.txt").exists()
                    && !h.app().browser().has_foreground_operation()
            }));
            idle(&mut host);
            assert!(!alias.join("todo.txt").exists());
            assert!(alias.join("pictures").is_dir());
            let (_, records) = host.app().browser().pending_undo_move().unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].original, Location::local(alias.join("todo.txt")));
            assert_eq!(
                records[0].current,
                Location::local(destination.join("todo.txt"))
            );
            assert_eq!(host.app().basket.items.len(), 1);
            assert_eq!(
                host.app().basket.items[0].entry.location,
                Location::local(alias.join("pictures"))
            );
        },
    );
}

fn open_uri(host: &mut Offscreen, uri: &str) {
    let loc = Location::uri(uri);
    host.app().open(loc.clone());
    assert!(host.run_until(PATIENCE, |h| {
        let browser = h.app().browser();
        browser.active_location().as_ref() == Some(&loc)
            && browser.column_snapshot(0).is_some_and(|c| !c.loading)
    }));
    host.runtime()
        .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
    idle(host);
}

#[test]
fn cross_tab_delete_respects_other_tabs_capabilities() {
    use std::rc::Rc;

    use crate::test_support::{
        hosted_with_source,
        remote::{RemoteFileSource, remote_file_entry},
    };

    let src = RemoteFileSource::new();
    for (dir, file, name, caps) in [
        (
            "sftp://server/locked",
            "sftp://server/locked/locked.txt",
            "locked.txt",
            (Some(false), Some(false)),
        ),
        (
            "admin:///etc",
            "admin:///etc/hosts",
            "hosts",
            (Some(false), Some(false)),
        ),
        (
            "sftp://server/remote",
            "sftp://server/remote/data.txt",
            "data.txt",
            (Some(false), Some(true)),
        ),
        (
            "gphoto2://cam",
            "gphoto2://cam/store_00010001/DCIM/IMG_0001.JPG",
            "IMG_0001.JPG",
            (Some(false), Some(false)),
        ),
    ] {
        src.mark_mounted(dir);
        src.set_listing(dir, vec![remote_file_entry(Location::uri(file), name)]);
        src.set_capabilities(dir, caps.0, caps.1);
    }
    let remote = src.clone();
    let source = move || -> Rc<dyn strata_fs::services::FileSource> { Rc::new(src) };
    hosted_with_source(
        MODULE,
        "cross_tab_delete_respects_other_tabs_capabilities",
        source,
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let pictures = root.path().join("pictures");
            host.runtime()
                .update(|app, tx| crate::tenxer::set_mode(app, true, tx));
            idle(&mut host);

            let dialogs = |h: &Offscreen| {
                let tree = h.tree();
                crate::test_support::view::all(&tree, &|n| n["role"] == "dialog")
                    .into_iter()
                    .map(|n| {
                        (
                            n["name"].as_str().unwrap_or_default().to_owned(),
                            n.to_string(),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            let show_tab = |h: &mut Offscreen, tab| {
                h.runtime().update(move |app, tx| {
                    tabs::show(app, tab, tx);
                });
                idle(h);
                h.runtime()
                    .update(|app, tx| tx.focus(shell::view_focus(app).unwrap(), true));
                idle(h);
            };

            // 1. Trailing-slash restricted remote tab (can_trash=false, can_delete=false) + local.
            open_uri(&mut host, "sftp://server/locked/");
            let remote_tab = tabs::shown_tab(host.app());
            key(&mut host, " ");
            listing(&mut host, &documents, true);
            let local_tab = tabs::shown_tab(host.app());
            show_tab(&mut host, local_tab);
            key(&mut host, " ");
            count(&host, 2);
            key(&mut host, "d");
            assert!(dialogs(&host).is_empty());
            key(&mut host, "D");
            assert!(dialogs(&host).is_empty());

            // Navigating the restricted tab away must retain the staged item's restrictions.
            show_tab(&mut host, remote_tab);
            listing(&mut host, &pictures, false);
            show_tab(&mut host, local_tab);
            count(&host, 2);
            let clear_basket = |h: &mut Offscreen| {
                h.runtime().update(|app, _| {
                    crate::basket::clear_selection(app);
                });
                idle(h);
                count(h, 0);
            };
            key(&mut host, "d");
            assert!(dialogs(&host).is_empty());
            key(&mut host, "D");
            assert!(dialogs(&host).is_empty());
            clear_basket(&mut host);

            // 2. Admin entry whose backend reports can_delete=false must still be refused.
            show_tab(&mut host, remote_tab);
            open_uri(&mut host, "admin:///etc");
            key(&mut host, " ");
            show_tab(&mut host, local_tab);
            key(&mut host, " ");
            count(&host, 2);
            key(&mut host, "d");
            assert!(dialogs(&host).is_empty());
            key(&mut host, "D");
            assert!(dialogs(&host).is_empty());
            clear_basket(&mut host);

            // 3. Flattened camera photo root restrictions apply to nested photo URIs.
            show_tab(&mut host, remote_tab);
            open_uri(&mut host, "gphoto2://cam");
            key(&mut host, " ");
            show_tab(&mut host, local_tab);
            key(&mut host, " ");
            count(&host, 2);
            key(&mut host, "d");
            assert!(dialogs(&host).is_empty());
            key(&mut host, "D");
            assert!(dialogs(&host).is_empty());
            clear_basket(&mut host);

            // 4. Reloading with stricter capabilities updates retained cache before leaving.
            show_tab(&mut host, remote_tab);
            open_uri(&mut host, "sftp://server/remote");
            key(&mut host, " ");
            show_tab(&mut host, local_tab);
            key(&mut host, " ");
            count(&host, 2);
            key(&mut host, "d");
            let shown = dialogs(&host);
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].0, "Permanently delete 2 items?");
            assert!(shown[0].1.contains("doesn't support Trash"));
            press(&mut host, Key::Escape, Mods::default());

            remote.set_capabilities("sftp://server/remote", Some(false), Some(false));
            show_tab(&mut host, remote_tab);
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().can_delete_at(0) == Some(false)
            }));
            idle(&mut host);
            listing(&mut host, &pictures, false);
            show_tab(&mut host, local_tab);
            key(&mut host, "d");
            assert!(dialogs(&host).is_empty());
            key(&mut host, "D");
            assert!(dialogs(&host).is_empty());
        },
    );
}

#[test]
fn pointer_clicks_preserve_marks_in_tenxer_mode() {
    hosted_with(
        MODULE,
        "list",
        "tenxer_mode = true\nsingle_click_previews = true\n".into(),
        "pointer_clicks_preserve_marks_in_tenxer_mode",
        |mut host| {
            let root = fixture();
            let documents = root.path().join("documents");
            let pictures = root.path().join("pictures");
            let click_row = |h: &mut Offscreen, name: &str, mods: Mods| {
                let (x, y) = list_row_center(h, name);
                h.runtime()
                    .physical_input(rune::PhysicalInput::Modifiers(mods));
                h.runtime().pointer_move(x, y);
                h.runtime().pointer_down(x, y);
                h.turn();
                h.runtime().pointer_up(x, y);
                h.runtime()
                    .physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
                idle(h);
            };
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Default::default()
            };

            focus_folder(&mut host, &documents);
            mark(&mut host, "notes.txt");
            mark(&mut host, "report.md");
            focus_folder(&mut host, &pictures);
            mark(&mut host, "diagram.txt");
            count(&host, 3);

            // Plain click on unmarked row previews/focuses without clearing marks.
            click_row(&mut host, "photo.txt", Mods::default());
            assert_eq!(
                host.app().browser().focused_entry().map(|e| e.display_name),
                Some("photo.txt".to_owned())
            );
            count(&host, 3);

            // Plain click on a marked row keeps the full group intact.
            click_row(&mut host, "diagram.txt", Mods::default());
            count(&host, 3);

            // Middle-click on an unmarked file moves focus without wiping marks.
            let (px, py) = list_row_center(&host, "photo.txt");
            host.runtime().pointer_move(px, py);
            host.runtime()
                .button_down(px, py, rune::PointerButton::Middle);
            host.turn();
            host.runtime()
                .button_up(px, py, rune::PointerButton::Middle);
            idle(&mut host);
            assert_eq!(
                host.app().browser().focused_entry().map(|e| e.display_name),
                Some("photo.txt".to_owned())
            );
            count(&host, 3);

            // Ctrl+click explicitly toggles a mark into and out of the basket.
            click_row(&mut host, "photo.txt", ctrl);
            count(&host, 4);
            click_row(&mut host, "photo.txt", ctrl);
            count(&host, 3);

            // Marquee drag from blank space across rows commits into the basket on release.
            let (bx, by) = (px, py + 80.0);
            host.runtime().pointer_move(bx, by);
            host.runtime().pointer_down(bx, by);
            host.turn();
            host.runtime().pointer_move(px, py);
            host.turn();
            host.runtime().pointer_up(px, py);
            idle(&mut host);
            // Replace marquee selected photo.txt (replacing diagram.txt in pictures/); documents/ marks remain.
            count(&host, 3);
            let snapshot_names: Vec<_> = host
                .app()
                .basket
                .items
                .iter()
                .map(|item| item.entry.display_name.clone())
                .collect();
            assert!(
                snapshot_names.contains(&"notes.txt".to_owned())
                    && snapshot_names.contains(&"report.md".to_owned())
                    && snapshot_names.contains(&"photo.txt".to_owned())
                    && !snapshot_names.contains(&"diagram.txt".to_owned()),
                "unexpected basket entries after marquee: {snapshot_names:?}"
            );

            // Restoring diagram.txt and unmarking photo.txt keeps `d` verification below identical.
            click_row(&mut host, "diagram.txt", ctrl);
            click_row(&mut host, "photo.txt", ctrl);
            count(&host, 3);

            // `d` confirms only the 3 marked files, never the unmarked focused file.
            key(&mut host, "d");
            let tree = host.tree();
            let dialogs = crate::test_support::view::all(&tree, &|n| {
                n["role"] == "dialog" && n["name"] == "Move 3 items to Trash?"
            });
            assert_eq!(dialogs.len(), 1);
            let body = dialogs[0].to_string();
            assert!(
                body.contains("notes.txt")
                    && body.contains("report.md")
                    && body.contains("diagram.txt")
                    && !body.contains("photo.txt")
            );
            press(&mut host, Key::Escape, Mods::default());
            count(&host, 3);
        },
    );
}
