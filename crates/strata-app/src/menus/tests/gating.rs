// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};
use strata_components::context_menu::MenuIcon;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_kit::icons::IconName;

use super::{
    ChooserEntryTarget, EntryTarget, FolderTarget, Hints, center_of, chooser_entry, click_element,
    directory, entry, file, folder, hint, id_of, items, labels, listed, of, one, sections,
    trash_entry,
};
use crate::test_support::{PATIENCE, fixture, hosted, send_key};

fn uri_entry(uri: &str, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        location: Location::uri(uri),
        kind,
        ..file(name)
    }
}

fn folder_at(location: &Location) -> FolderTarget<'_> {
    FolderTarget {
        location,
        has_entries: true,
        can_paste: true,
        can_open_terminal: crate::terminal::can_open(location),
        hidden_shown: false,
        typing: Hints::default_map(true),
    }
}

#[test]
fn trash_top_level_and_nested_item_menus_gate_actions_and_delete_rows() {
    let top_exec = FileEntry {
        mode: MetadataValue::Known(0o755),
        ..trash_entry("trash:///run.sh", "run.sh", EntryKind::File)
    };
    let top_dir = trash_entry("trash:///folder", "folder", EntryKind::Directory);
    let nested_file = trash_entry("trash:///folder/child.txt", "child.txt", EntryKind::File);
    let nested_dir = trash_entry("trash:///folder/sub", "sub", EntryKind::Directory);

    let top_menu = entry(&EntryTarget {
        can_create: false,
        ..one(&top_exec, true)
    });
    let top_labels = labels(&top_menu);
    for forbidden in [
        "New Folder",
        "New File",
        "New Folder with Selection",
        "Rename",
        "Compress…",
        "Customize…",
        "Run",
        "Pin to sidebar",
        "Open file location",
        "Move to Trash",
        "Delete without Trash",
    ] {
        assert!(
            !top_labels.contains(&forbidden),
            "top-level Trash must hide {forbidden}: {top_labels:?}"
        );
    }
    assert!(top_labels.contains(&"Restore"));
    assert!(top_labels.contains(&"Cut"));
    assert!(top_labels.contains(&"Move to…"));
    let delete_rows: Vec<_> = items(&top_menu)
        .filter(|item| item.label == "Permanently delete")
        .collect();
    assert_eq!(delete_rows.len(), 1, "single Permanently delete row");
    assert!(delete_rows[0].danger);
    assert_eq!(
        delete_rows[0].icon,
        Some(MenuIcon::Named(IconName::CircleX))
    );
    assert_eq!(hint(&top_menu, "Permanently delete"), Some("Delete"));

    let top_dir_menu = entry(&EntryTarget {
        can_create: false,
        ..one(&top_dir, true)
    });
    assert!(!labels(&top_dir_menu).contains(&"Pin to sidebar"));
    assert!(!labels(&top_dir_menu).contains(&"Open in Terminal"));

    let nested_menu = entry(&EntryTarget {
        can_create: false,
        ..one(&nested_file, true)
    });
    let nested_labels = labels(&nested_menu);
    for forbidden in [
        "New Folder",
        "New File",
        "New Folder with Selection",
        "Cut",
        "Rename",
        "Move to…",
        "Compress…",
        "Customize…",
        "Restore",
        "Move to Trash",
        "Permanently delete",
        "Delete without Trash",
    ] {
        assert!(
            !nested_labels.contains(&forbidden),
            "nested Trash must hide {forbidden}: {nested_labels:?}"
        );
    }
    assert!(nested_labels.contains(&"Copy"));
    assert!(nested_labels.contains(&"Copy to…"));

    // Multi-selection containing a nested Trash item hides GROUP, Cut, Move to…, and delete rows
    // even when can_create is forced true.
    let mixed = [top_exec.clone(), nested_dir.clone()];
    let mixed_menu = entry(&EntryTarget {
        can_create: true,
        ..of(&mixed[0], &mixed, true)
    });
    let mixed_labels = labels(&mixed_menu);
    for forbidden in [
        "New Folder with Selection",
        "Cut",
        "Move to…",
        "Compress…",
        "Restore items",
        "Move to Trash",
        "Permanently delete",
    ] {
        assert!(
            !mixed_labels.contains(&forbidden),
            "selection with nested Trash must hide {forbidden}: {mixed_labels:?}"
        );
    }
}

#[test]
fn administrator_item_menus_omit_open_with_compress_customize_and_move_to_trash() {
    let hosts = uri_entry("admin:///etc/hosts", "hosts", EntryKind::File);
    let fstab = uri_entry("admin:///etc/fstab", "fstab", EntryKind::File);

    let single_menu = entry(&one(&hosts, true));
    let single_labels = labels(&single_menu);
    for forbidden in ["Open With…", "Compress…", "Customize…", "Move to Trash"] {
        assert!(
            !single_labels.contains(&forbidden),
            "admin:// single menu must hide {forbidden}: {single_labels:?}"
        );
    }
    assert!(single_labels.contains(&"Permanently delete"));
    assert!(!single_labels.contains(&"Delete without Trash"));
    assert_eq!(
        hint(&single_menu, "Permanently delete"),
        Some("Shift+Delete")
    );

    let pair = [hosts, fstab];
    let multi_menu = entry(&of(&pair[0], &pair, true));
    let multi_labels = labels(&multi_menu);
    for forbidden in ["Open With…", "Compress…", "Move to Trash"] {
        assert!(
            !multi_labels.contains(&forbidden),
            "admin:// multi menu must hide {forbidden}: {multi_labels:?}"
        );
    }
    assert!(multi_labels.contains(&"Permanently delete"));
    assert!(!multi_labels.contains(&"Delete without Trash"));
}

#[test]
fn remote_item_menus_hide_compress_and_customize_and_use_delete_without_trash() {
    let remote_a = uri_entry("sftp://server/share/a.txt", "a.txt", EntryKind::File);
    let remote_b = uri_entry("sftp://server/share/b.txt", "b.txt", EntryKind::File);
    let local_a = file("a.txt");

    let single_menu = entry(&EntryTarget {
        can_trash: Some(false),
        can_delete: Some(true),
        ..one(&remote_a, true)
    });
    let single_labels = labels(&single_menu);
    for forbidden in [
        "Compress…",
        "Customize…",
        "Move to Trash",
        "Permanently delete",
    ] {
        assert!(
            !single_labels.contains(&forbidden),
            "remote single menu must hide {forbidden}: {single_labels:?}"
        );
    }
    let delete = items(&single_menu)
        .find(|item| item.label == "Delete without Trash")
        .expect("Delete without Trash row");
    assert!(delete.danger);
    assert_eq!(&*delete.action, "delete");
    assert_eq!(delete.icon, Some(MenuIcon::Named(IconName::CircleX)));

    let remote_pair = [remote_a.clone(), remote_b];
    let multi_menu = entry(&EntryTarget {
        can_trash: Some(false),
        can_delete: Some(true),
        ..of(&remote_pair[0], &remote_pair, true)
    });
    let multi_labels = labels(&multi_menu);
    assert!(!multi_labels.contains(&"Compress…"));
    assert!(!multi_labels.contains(&"Move to Trash"));
    assert!(multi_labels.contains(&"Delete without Trash"));
    assert!(!multi_labels.contains(&"Permanently delete"));

    // Mixed native + remote selection still hides Compress…, and uses the stronger local wording.
    let mixed = [local_a, remote_a];
    let mixed_menu = entry(&EntryTarget {
        can_trash: Some(false),
        can_delete: Some(true),
        ..of(&mixed[0], &mixed, true)
    });
    let mixed_labels = labels(&mixed_menu);
    assert!(!mixed_labels.contains(&"Compress…"));
    assert!(mixed_labels.contains(&"Permanently delete"));
    assert!(!mixed_labels.contains(&"Delete without Trash"));
}

#[test]
fn background_folder_menu_follows_trash_recent_admin_and_remote_locations() {
    let trash_root = Location::uri("trash:///");
    let trash_nested = Location::uri("trash:///folder");
    for loc in [&trash_root, &trash_nested] {
        let menu = folder(&folder_at(loc));
        assert_eq!(
            sections(&menu),
            [
                vec!["Select All", "Refresh", "Show Hidden Files"],
                vec!["Properties"],
            ],
            "Trash background menu for {loc:?}"
        );
    }

    let recent = Location::uri("recent:///");
    let recent_menu = folder(&folder_at(&recent));
    assert_eq!(
        sections(&recent_menu),
        [vec!["Select All", "Refresh", "Show Hidden Files"]],
        "Recent background menu omits directory actions, Customize…, and Properties"
    );

    let admin = Location::uri("admin:///etc");
    let admin_menu = folder(&folder_at(&admin));
    assert_eq!(
        sections(&admin_menu),
        [
            vec!["New Folder", "New File", "Paste"],
            vec!["Open in Terminal"],
            vec!["Select All", "Refresh", "Show Hidden Files"],
            vec!["Properties"],
        ]
    );
    let admin_terminal = items(&admin_menu)
        .find(|item| item.label == "Open in Terminal")
        .expect("Open in Terminal row");
    assert!(!admin_terminal.enabled);

    let remote = Location::uri("sftp://server/share");
    let remote_menu = folder(&folder_at(&remote));
    assert_eq!(
        sections(&remote_menu),
        [
            vec!["New Folder", "New File", "Paste"],
            vec!["Open With…", "Open in Terminal"],
            vec!["Select All", "Refresh", "Show Hidden Files"],
            vec!["Properties"],
        ]
    );
    let remote_terminal = items(&remote_menu)
        .find(|item| item.label == "Open in Terminal")
        .expect("Open in Terminal row");
    assert!(!remote_terminal.enabled);
}

#[test]
fn chooser_entry_menu_gates_rename_compress_and_delete_rows_by_location() {
    let local_a = file("a.txt");
    let local_b = file("b.txt");
    let remote = uri_entry("sftp://server/share/b.txt", "b.txt", EntryKind::File);
    let admin = uri_entry("admin:///etc/hosts", "hosts", EntryKind::File);
    let top_trash = trash_entry("trash:///note.txt", "note.txt", EntryKind::File);
    let nested_trash = trash_entry("trash:///dir/child.txt", "child.txt", EntryKind::File);

    let top_trash_menu = chooser_entry(&ChooserEntryTarget {
        entry: &top_trash,
        entries: std::slice::from_ref(&top_trash),
        in_trash: true,
        can_trash: Some(false),
        can_delete: Some(false),
        typing: Hints::default_map(true),
    });
    assert_eq!(
        labels(&top_trash_menu),
        ["Quick preview", "Properties", "Permanently delete"]
    );
    assert_eq!(hint(&top_trash_menu, "Permanently delete"), Some("Delete"));

    let nested_trash_menu = chooser_entry(&ChooserEntryTarget {
        entry: &nested_trash,
        entries: std::slice::from_ref(&nested_trash),
        in_trash: true,
        can_trash: Some(false),
        can_delete: Some(false),
        typing: Hints::default_map(true),
    });
    assert_eq!(labels(&nested_trash_menu), ["Quick preview", "Properties"]);

    let remote_menu = chooser_entry(&ChooserEntryTarget {
        entry: &remote,
        entries: std::slice::from_ref(&remote),
        in_trash: false,
        can_trash: Some(false),
        can_delete: Some(true),
        typing: Hints::default_map(true),
    });
    assert_eq!(
        labels(&remote_menu),
        [
            "Rename",
            "Quick preview",
            "Properties",
            "Delete without Trash"
        ]
    );

    // Mixed native + remote selection hides Compress… even when the clicked entry is native.
    let mixed = [local_a.clone(), remote];
    let mixed_menu = chooser_entry(&ChooserEntryTarget {
        entry: &local_a,
        entries: &mixed,
        in_trash: false,
        can_trash: Some(false),
        can_delete: Some(true),
        typing: Hints::default_map(true),
    });
    assert_eq!(
        labels(&mixed_menu),
        ["Rename", "Properties", "Permanently delete"]
    );
    let rename = items(&mixed_menu)
        .find(|item| item.label == "Rename")
        .expect("Rename row");
    assert!(!rename.enabled, "multi-selection disables Rename");

    let native_pair = [local_a.clone(), local_b];
    let native_multi = chooser_entry(&ChooserEntryTarget {
        entry: &local_a,
        entries: &native_pair,
        in_trash: false,
        can_trash: None,
        can_delete: None,
        typing: Hints::default_map(true),
    });
    assert!(labels(&native_multi).contains(&"Compress…"));

    let admin_menu = chooser_entry(&ChooserEntryTarget {
        entry: &admin,
        entries: std::slice::from_ref(&admin),
        in_trash: false,
        can_trash: None,
        can_delete: None,
        typing: Hints::default_map(true),
    });
    assert_eq!(
        labels(&admin_menu),
        [
            "Rename",
            "Quick preview",
            "Properties",
            "Permanently delete"
        ]
    );
}

#[test]
fn quick_preview_row_uses_entry_supports_quick_preview() {
    let local_pdf = file("report.pdf");
    let remote_pdf = uri_entry(
        "sftp://server/share/report.pdf",
        "report.pdf",
        EntryKind::File,
    );

    assert!(labels(&entry(&one(&local_pdf, true))).contains(&"Quick preview"));
    assert!(
        !labels(&entry(&one(&remote_pdf, true))).contains(&"Quick preview"),
        "remote PDF is not quick-previewable"
    );
}

#[test]
fn open_file_location_row_gates_on_filter_different_folder_file_and_non_trash() {
    let local = file("note-b.md");
    let sub_file = FileEntry {
        location: Location::local("/tmp/menus/alpha/note-b.md"),
        ..file("note-b.md")
    };
    let dir = directory("alpha");
    let trashed = trash_entry("trash:///note-b.md", "note-b.md", EntryKind::File);
    let root = Location::local("/tmp/menus");
    let recent = Location::uri("recent:///");

    assert!(!labels(&entry(&one(&local, true))).contains(&"Open file location"));
    assert!(
        labels(&entry(&EntryTarget {
            filtering: true,
            ..one(&local, true)
        }))
        .contains(&"Open file location")
    );
    assert!(
        labels(&entry(&EntryTarget {
            folder: Some(&root),
            ..one(&sub_file, true)
        }))
        .contains(&"Open file location")
    );
    assert!(
        labels(&entry(&EntryTarget {
            folder: Some(&recent),
            can_create: false,
            ..one(&local, true)
        }))
        .contains(&"Open file location")
    );
    assert!(
        !labels(&entry(&EntryTarget {
            filtering: true,
            ..one(&dir, true)
        }))
        .contains(&"Open file location")
    );
    assert!(
        !labels(&entry(&EntryTarget {
            filtering: true,
            ..one(&trashed, true)
        }))
        .contains(&"Open file location")
    );
}

#[test]
fn open_file_location_from_recursive_filter_hit_navigates_to_parent_and_selects_entry() {
    hosted(
        "menus::tests::gating",
        "open_file_location_from_recursive_filter_hit_navigates_to_parent_and_selects_entry",
        |mut host| {
            let folder = fixture();
            let nested_dir = folder.path().join("alpha-folder");
            let nested_file = nested_dir.join("note-b.md");
            std::fs::create_dir_all(&nested_dir).expect("nested dir");
            std::fs::write(&nested_file, "hello").expect("nested file");
            listed(&mut host, folder.path(), 6);

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("f".to_owned()),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            while host.turn() {}
            for ch in "note-b".chars() {
                host.runtime().key(KeyEvent {
                    key: Key::Text(ch.to_string()),
                    mods: Mods::default(),
                });
            }
            let hit_id = id_of(&host, &nested_dir, "note-b.md");
            let hit_shown = host.run_until(PATIENCE, |h| {
                crate::filter::targets::at(h.app(), 0, hit_id).is_some()
            });
            assert!(hit_shown, "recursive filter hit note-b.md shown");

            let row = strata_components::collection::element::row_key(hit_id);
            let (x, y) = center_of(&mut host, &row);
            host.runtime().pointer_move(x, y);
            host.runtime().secondary_down(x, y);
            host.turn();
            host.runtime().secondary_up(x, y);
            while host.turn() {}

            let model = host
                .app()
                .menu
                .state
                .model()
                .expect("context menu open on recursive hit");
            let menu_labels = labels(model);
            assert!(
                menu_labels.contains(&"Open file location"),
                "recursive filter hit offers Open file location: {menu_labels:?}"
            );
            assert!(
                !menu_labels.contains(&"New Folder"),
                "filter hit hides creation rows: {menu_labels:?}"
            );

            let open_loc_key = host
                .runtime()
                .elements()
                .into_iter()
                .find_map(|el| {
                    let key = el.key?;
                    (el.label.as_deref() == Some("Open file location") && key.starts_with("menu-"))
                        .then_some(key)
                })
                .expect("Open file location menu item");
            click_element(&mut host, &open_loc_key);

            let target_dir = Location::local(&nested_dir);
            let target_file = Location::local(&nested_file);
            let revealed = host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&target_dir)
                    && h.app()
                        .browser()
                        .selected_entries()
                        .iter()
                        .any(|entry| entry.location == target_file)
            });
            assert!(
                revealed,
                "Open file location navigated to parent folder and selected note-b.md"
            );
        },
    );
}

fn recent_file(path: &std::path::Path, name: &str, recent_uri: Option<&str>) -> FileEntry {
    FileEntry {
        location: Location::local(path),
        native_name: name.into(),
        display_name: name.to_owned(),
        recent_uri: recent_uri.map(str::to_owned),
        ..file(name)
    }
}

#[test]
fn remove_from_recent_row_gates_on_recent_folder_and_recent_uri() {
    let recent = Location::uri("recent:///");
    let local = Location::local("/tmp/menus");
    let trash = Location::uri("trash:///");
    let remote = Location::uri("sftp://server/share");

    let recent_a = FileEntry {
        recent_uri: Some("recent:///alpha".to_owned()),
        ..file("alpha.zip")
    };
    let recent_b = FileEntry {
        recent_uri: Some("recent:///beta".to_owned()),
        ..file("beta.txt")
    };
    let no_uri = file("gamma.txt");

    let single_menu = entry(&EntryTarget {
        folder: Some(&recent),
        can_create: false,
        ..one(&recent_a, true)
    });
    let remove = items(&single_menu)
        .find(|item| item.label == "Remove from Recent")
        .expect("single Recent item offers Remove from Recent");
    assert_eq!(&*remove.action, "remove-from-recent");
    assert_eq!(remove.icon, Some(MenuIcon::Named(IconName::Recent)));
    assert_eq!(remove.shortcut, None);
    let open_section = &sections(&single_menu)[0];
    let remove_pos = open_section
        .iter()
        .position(|label| *label == "Remove from Recent")
        .expect("Remove from Recent in open section");
    let extract_pos = open_section
        .iter()
        .position(|label| *label == "Extract here")
        .expect("Extract here in open section");
    assert!(
        remove_pos < extract_pos,
        "Remove from Recent precedes Extract here: {open_section:?}"
    );

    let pair = [recent_a.clone(), recent_b.clone()];
    let multi_menu = entry(&EntryTarget {
        folder: Some(&recent),
        can_create: false,
        ..of(&pair[0], &pair, true)
    });
    assert!(
        labels(&multi_menu).contains(&"Remove from Recent"),
        "multi-selection in recent:/// with recent_uri offers Remove from Recent"
    );

    let mixed = [recent_a.clone(), no_uri.clone()];
    for (case, target) in [
        (
            "single recent item without recent_uri",
            EntryTarget {
                folder: Some(&recent),
                can_create: false,
                ..one(&no_uri, true)
            },
        ),
        (
            "mixed multi-selection with missing recent_uri",
            EntryTarget {
                folder: Some(&recent),
                can_create: false,
                ..of(&mixed[0], &mixed, true)
            },
        ),
        (
            "empty selection in recent:///",
            EntryTarget {
                folder: Some(&recent),
                can_create: false,
                ..of(&recent_a, &[], true)
            },
        ),
        (
            "local folder even with recent_uri",
            EntryTarget {
                folder: Some(&local),
                ..one(&recent_a, true)
            },
        ),
        (
            "trash folder even with recent_uri",
            EntryTarget {
                folder: Some(&trash),
                can_create: false,
                ..one(&recent_a, true)
            },
        ),
        (
            "remote folder even with recent_uri",
            EntryTarget {
                folder: Some(&remote),
                ..one(&recent_a, true)
            },
        ),
    ] {
        let menu = entry(&target);
        assert!(
            !labels(&menu).contains(&"Remove from Recent"),
            "{case} must hide Remove from Recent: {:?}",
            labels(&menu)
        );
    }

    let chooser_menu = chooser_entry(&ChooserEntryTarget {
        entry: &recent_a,
        entries: std::slice::from_ref(&recent_a),
        in_trash: false,
        can_trash: None,
        can_delete: None,
        typing: Hints::default_map(true),
    });
    assert!(
        !labels(&chooser_menu).contains(&"Remove from Recent"),
        "chooser mode must hide Remove from Recent"
    );
}

fn open_and_click_remove_from_recent(host: &mut crate::host::offscreen::Offscreen, loc: &Location) {
    use strata_components::contract::Rect;

    let target = loc.clone();
    host.runtime().update(move |app: &mut crate::App, tx| {
        let id = crate::shell::id_of(app, &target);
        crate::menus::open(
            app,
            crate::menus::Request {
                depth: 0,
                entry: Some(id),
                anchor: Rect::new(40.0, 40.0, 0.0, 0.0),
            },
            tx,
        );
    });
    while host.turn() {}
    let key = host
        .runtime()
        .elements()
        .into_iter()
        .find_map(|el| {
            let key = el.key?;
            (el.label.as_deref() == Some("Remove from Recent") && key.starts_with("menu-"))
                .then_some(key)
        })
        .expect("Remove from Recent item in context menu");
    click_element(host, &key);
}

#[test]
fn remove_from_recent_context_menu_action_removes_selected_uris_without_touching_files_or_confirming()
 {
    use std::{cell::RefCell, rc::Rc};

    use crate::{
        App, commands, shell,
        test_support::{hosted_with_source, remote::RemoteFileSource},
    };

    let disk = tempfile::tempdir().expect("temp files");
    let alpha_path = disk.path().join("alpha.txt");
    let beta_path = disk.path().join("beta.txt");
    let gamma_path = disk.path().join("gamma.txt");
    for path in [&alpha_path, &beta_path, &gamma_path] {
        std::fs::write(path, "keep me").expect("write target file");
    }

    let entries = vec![
        recent_file(&alpha_path, "alpha.txt", Some("recent:///alpha")),
        recent_file(&beta_path, "beta.txt", Some("recent:///beta")),
        recent_file(&gamma_path, "gamma.txt", Some("recent:///gamma")),
    ];
    let source = RemoteFileSource::new();
    source.mark_mounted("recent:///");
    source.set_listing("recent:///", entries.clone());
    let file_source = source.clone();

    hosted_with_source(
        "menus::tests::gating",
        "remove_from_recent_context_menu_action_removes_selected_uris_without_touching_files_or_confirming",
        move || Rc::new(file_source),
        move |mut host| {
            let removed: Rc<RefCell<Vec<String>>> = Rc::default();
            let removed_sink = Rc::clone(&removed);
            let source_for_delete = source.clone();
            let remaining = Rc::new(RefCell::new(entries.clone()));
            let remaining_for_delete = Rc::clone(&remaining);
            shell::recent_removal(host.app()).set_test_handler(move |uri| {
                removed_sink.borrow_mut().push(uri.to_owned());
                remaining_for_delete
                    .borrow_mut()
                    .retain(|entry| entry.recent_uri.as_deref() != Some(uri));
                source_for_delete.set_listing("recent:///", remaining_for_delete.borrow().clone());
                Ok(())
            });

            host.app().open(Location::uri("recent:///"));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 3)
                }),
                "recent:/// listing loads"
            );
            while host.turn() {}

            // Single-selection removal via the real context menu.
            open_and_click_remove_from_recent(&mut host, &Location::local(&alpha_path));
            assert!(
                host.run_until(PATIENCE, |_| removed.borrow().len() == 1),
                "single recent removal executed asynchronously"
            );
            assert_eq!(removed.borrow().as_slice(), ["recent:///alpha"]);
            assert!(alpha_path.exists(), "target file on disk must stay intact");
            assert!(
                !host
                    .runtime()
                    .elements()
                    .iter()
                    .any(|el| el.role == "dialog"),
                "Remove from Recent must not open any confirmation or error dialog"
            );

            // Refresh the mock listing so the remaining two entries are shown, then select both.
            host.app().browser().retry_column(0);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 2)
                }),
                "recent:/// listing reflects removal"
            );
            host.runtime().update(|app: &mut App, tx| {
                commands::run(app, "select-all", commands::On::Column(0), tx);
            });
            while host.turn() {}

            open_and_click_remove_from_recent(&mut host, &Location::local(&beta_path));
            assert!(
                host.run_until(PATIENCE, |_| removed.borrow().len() == 3),
                "multi-selection recent removal executed for every selected URI"
            );
            let mut got = removed.borrow().clone();
            got.sort();
            assert_eq!(
                got,
                ["recent:///alpha", "recent:///beta", "recent:///gamma"]
            );
            for path in [&alpha_path, &beta_path, &gamma_path] {
                assert!(path.exists(), "file on disk must stay intact: {path:?}");
            }
            assert!(
                !host
                    .runtime()
                    .elements()
                    .iter()
                    .any(|el| el.role == "dialog"),
                "multi-selection Remove from Recent must not open any dialog"
            );

            // Command declines outside recent:///, even when an entry carries recent_uri.
            source.mark_mounted("sftp://server/share");
            source.set_listing(
                "sftp://server/share",
                vec![recent_file(
                    &alpha_path,
                    "alpha.txt",
                    Some("recent:///alpha"),
                )],
            );
            host.app().open(Location::uri("sftp://server/share"));
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .active_location()
                        .as_ref()
                        .is_some_and(|loc| loc == &Location::uri("sftp://server/share"))
                        && h.app()
                            .browser()
                            .column_entry_counts(0)
                            .is_some_and(|c| c.total == 1)
                }),
                "remote listing loads"
            );
            let outcome = Rc::new(RefCell::new(None));
            let outcome_out = Rc::clone(&outcome);
            let alpha_loc = Location::local(&alpha_path);
            host.runtime().update(move |app: &mut App, tx| {
                let id = shell::id_of(app, &alpha_loc);
                *outcome_out.borrow_mut() = Some(commands::run(
                    app,
                    "remove-from-recent",
                    commands::On::Row((0, id)),
                    tx,
                ));
            });
            while host.turn() {}
            assert_eq!(*outcome.borrow(), Some(commands::Outcome::Declined));
            assert_eq!(
                removed.borrow().len(),
                3,
                "no removal ran outside recent:///"
            );
        },
    );
}
