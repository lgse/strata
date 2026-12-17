// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};
use strata_components::{
    context_menu::{Item, MenuIcon, MenuModel},
    contract::{EntryId, Rect},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_kit::icons::IconName;

use super::{ChooserEntryTarget, EntryTarget, FolderTarget, Hints, ROWS, Request};
use crate::{
    commands,
    host::offscreen::Offscreen,
    shell,
    sidebar::PinState,
    test_support::{PATIENCE, fixture, hosted, hosted_after, remote::remote_file_entry, send_key},
};

fn entry(t: &EntryTarget<'_>) -> MenuModel {
    crate::startup::install_key_library().unwrap();
    super::entry(t)
}
fn folder(t: &FolderTarget<'_>) -> MenuModel {
    crate::startup::install_key_library().unwrap();
    super::folder(t)
}
fn chooser_entry(t: &ChooserEntryTarget<'_>) -> MenuModel {
    crate::startup::install_key_library().unwrap();
    super::chooser_entry(t)
}
fn file(name: &str) -> FileEntry {
    FileEntry {
        mode: MetadataValue::Known(0o644),
        listable: MetadataValue::Unknown,
        ..remote_file_entry(Location::local(format!("/tmp/menus/{name}")), name)
    }
}
fn directory(name: &str) -> FileEntry {
    FileEntry {
        kind: EntryKind::Directory,
        ..file(name)
    }
}
fn trash_entry(uri: &str, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        location: Location::uri(uri),
        kind,
        ..file(name)
    }
}
fn of(e: &FileEntry, es: &[FileEntry], typing: bool) -> EntryTarget<'static> {
    EntryTarget {
        entry: Box::leak(Box::new(e.clone())),
        entries: Box::leak(es.to_vec().into_boxed_slice()),
        folder: e.location.parent().map(|p| &*Box::leak(Box::new(p))),
        filtering: false,
        can_create: true,
        can_trash: None,
        can_delete: None,
        can_stage: true,
        restorable_leftover: false,
        pin_state: PinState::Available,
        typing: Hints::default_map(typing),
    }
}
fn one(e: &FileEntry, typing: bool) -> EntryTarget<'static> {
    of(e, std::slice::from_ref(e), typing)
}
fn items(m: &MenuModel) -> impl Iterator<Item = &Item> {
    m.sections.iter().flat_map(|s| s.items.iter())
}
fn labels(m: &MenuModel) -> Vec<String> {
    items(m).map(|i| i.label.clone()).collect()
}
fn item_of<'a>(m: &'a MenuModel, label: &str) -> &'a Item {
    items(m)
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("missing {label}"))
}
fn hint<'a>(m: &'a MenuModel, label: &str) -> Option<&'a str> {
    item_of(m, label).shortcut.as_deref()
}
fn sections(m: &MenuModel) -> Vec<Vec<&str>> {
    m.sections
        .iter()
        .filter(|s| !s.items.is_empty())
        .map(|s| s.items.iter().map(|i| i.label.as_str()).collect())
        .collect()
}
fn id_of(h: &Offscreen, dir: &Path, name: &str) -> EntryId {
    shell::id_of(h.app(), &Location::local(dir.join(name)))
}
fn send_esc(h: &mut Offscreen) {
    send_key(h, KeyEvent::from(Key::Escape));
    while h.turn() {}
}

fn click(h: &mut Offscreen, key: &str, right: bool) {
    while h.turn() {}
    let [x, y, w, bh] = h
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .visible;
    let (cx, cy) = (x + w / 2.0, y + bh / 2.0);
    h.runtime().pointer_move(cx, cy);
    if right {
        h.runtime().secondary_down(cx, cy);
        h.runtime().secondary_up(cx, cy);
    } else {
        h.runtime().pointer_down(cx, cy);
        h.runtime().pointer_up(cx, cy);
    }
    h.turn();
    h.turn();
}
fn click_menu_label(h: &mut Offscreen, label: &str) {
    let key = h
        .runtime()
        .elements()
        .into_iter()
        .find_map(|e| {
            (e.label.as_deref() == Some(label) && e.key.as_deref()?.starts_with("menu-"))
                .then(|| e.key.unwrap())
        })
        .unwrap();
    click(h, &key, false);
}
fn wait_el(h: &mut Offscreen, key: &str) {
    assert!(h.run_until(PATIENCE, |h| {
        h.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }));
}
fn el_text(h: &mut Offscreen, key: &str) -> String {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_default()
}
fn focus_key(h: &mut Offscreen) -> Option<String> {
    let mut f = None;
    h.runtime()
        .update(|_, tx| f = tx.focused().map(str::to_owned));
    f
}
fn run_cmd(h: &mut Offscreen, id: &'static str) {
    h.runtime().update(move |app, tx| {
        commands::run(app, id, commands::On::Focus, tx);
    });
    while h.turn() {}
}
fn type_str(h: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        h.runtime().key(KeyEvent::from(Key::Text(ch.to_string())));
    }
    h.turn();
}

#[test]
fn group_removal_checks_each_parent_including_hidden_tabs() {
    use crate::test_support::{hosted_with_source, remote::RemoteFileSource};

    let source = RemoteFileSource::new();
    let remote = remote_file_entry(Location::uri("sftp://host/locked/note"), "note");
    source.mark_mounted("sftp://host/locked");
    source.set_listing("sftp://host/locked", vec![remote.clone()]);
    hosted_with_source(
        "menus::tests",
        "group_removal_checks_each_parent_including_hidden_tabs",
        move || std::rc::Rc::new(source),
        |mut host| {
            host.app().open(remote.location.parent().unwrap());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().can_delete_at(0) == Some(false)
            }));
            let folder = fixture();
            let local =
                remote_file_entry(Location::local(folder.path().join("todo.txt")), "todo.txt");
            let target = Location::local(folder.path());
            host.runtime().update(move |app, tx| {
                shell::tabs::open(app, Some(target), 1, tx);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().can_delete_at(0) == Some(true)
            }));
            let caps =
                |entries: &[FileEntry]| crate::trash::removal_capabilities(host.app(), entries);
            let unknown = file("uncached");
            assert_eq!(caps(std::slice::from_ref(&local)).1, Some(true));
            assert_eq!(caps(&[local.clone(), unknown.clone()]).1, None);
            assert_eq!(caps(&[local, unknown, remote]), (Some(false), Some(false)));
        },
    );
}

#[test]
fn entry_folder_archive_selection_pin_hints_and_trash_models() {
    let (todo, docs, arch) = (file("todo.txt"), directory("documents"), file("photos.zip"));
    let (fm, dm) = (entry(&one(&todo, true)), entry(&one(&docs, true)));
    assert!(
        fm.header == ["todo.txt", "/tmp/menus/todo.txt"]
            && item_of(&fm, "Permanently delete").danger
    );
    assert!(
        labels(&dm)[3..7] == ["Open", "Open With…", "Open in Terminal", "Open in…"]
            && !labels(&dm).iter().any(|l| l == "Quick preview")
    );
    let sub: Vec<_> = item_of(&dm, "Open in…").submenu.as_ref().unwrap()[0]
        .items
        .iter()
        .map(|i| (i.label.as_str(), i.shortcut.as_deref()))
        .collect();
    assert_eq!(
        sub,
        [
            ("New Tab", Some("Ctrl+Enter")),
            ("New Window", Some("Shift+Enter"))
        ]
    );

    let prog = FileEntry {
        mode: MetadataValue::Known(0o755),
        ..file("run.sh")
    };
    assert_eq!(
        sections(&entry(&one(&arch, true)))[2],
        [
            "Open",
            "Open With…",
            "Quick preview",
            "Extract here",
            "Extract to…"
        ]
    );
    assert_eq!(
        sections(&entry(&one(&prog, true)))[2],
        ["Open", "Open With…", "Quick preview", "Run"]
    );
    let archs = [
        arch,
        file("b.tar.gz"),
        file("c.tar.xz"),
        file("e.tar.zst"),
        file("d.xz"),
    ];
    for (extra, exp) in [
        (None, vec!["Open With…", "Extract here"]),
        (Some(file("n.txt")), vec!["Open With…"]),
        (Some(directory("f.zip")), vec!["Open With…", "Open in…"]),
    ] {
        let list: Vec<_> = archs.iter().cloned().chain(extra).collect();
        assert_eq!(sections(&entry(&of(&list[0], &list, true)))[2], exp);
    }

    let four = [file("a.txt"), directory("b"), file("c.txt"), file("d.txt")];
    let multi = entry(&of(&four[0], &four, true));
    assert!(
        multi.header == ["4 items selected", "a.txt, b, c.txt, …"]
            && sections(&multi)[6] == ["Copy paths", "Copy names", "Properties"]
    );
    for (st, en) in [
        (PinState::Available, true),
        (PinState::Pinned, false),
        (PinState::Unavailable, false),
    ] {
        assert_eq!(
            item_of(
                &entry(&EntryTarget {
                    pin_state: st,
                    ..one(&docs, false)
                }),
                "Pin to sidebar"
            )
            .enabled,
            en
        );
    }

    let dir = Location::local("/tmp/menus");
    let mk_pane = |e, p, t, h| {
        folder(&FolderTarget {
            location: &dir,
            has_entries: e,
            can_paste: p,
            can_open_terminal: t,
            hidden_shown: h,
            administrator_access: false,
            typing: Hints::default_map(true),
        })
    };
    let empty = mk_pane(false, false, false, true);
    let pane = mk_pane(true, true, true, false);
    assert!(
        !item_of(&mk_pane(true, false, true, false), "Paste").enabled
            && item_of(&pane, "Paste").enabled
    );
    assert_eq!(
        sections(&pane)[1],
        vec!["Open With…", "Open in Terminal", "Open in New Tab"]
    );
    assert_eq!(hint(&pane, "Open in New Tab"), None);
    assert!(
        !item_of(&empty, "Select All").enabled
            && !item_of(&empty, "Open in Terminal").enabled
            && item_of(&empty, "Open in New Tab").enabled
            && labels(&empty).iter().any(|l| l == "Hide Hidden Files")
    );

    let (tf, td, nt) = (
        trash_entry("trash:///a.txt", "a.txt", EntryKind::File),
        trash_entry("trash:///d", "d", EntryKind::Directory),
        trash_entry("trash:///d/c.txt", "c.txt", EntryKind::File),
    );
    let s_tr = entry(&one(&tf, false));
    assert!(
        &*item_of(&s_tr, "Restore").action == "restore"
            && item_of(&s_tr, "Restore").icon == Some(MenuIcon::Named(IconName::Undo))
    );
    assert!(
        labels(&entry(&of(&tf, &[tf.clone(), td], false)))
            .iter()
            .any(|l| l == "Restore items")
    );
    for t in [
        one(&todo, false),
        one(&nt, false),
        of(&tf, &[tf.clone(), nt.clone()], false),
        of(&tf, &[tf.clone(), todo.clone()], false),
        of(&tf, &[], false),
    ] {
        assert!(
            !labels(&entry(&t))
                .iter()
                .any(|l| l == "Restore" || l == "Restore items")
        );
    }

    let keys = entry(&one(&docs, false));
    assert_eq!(
        (
            hint(&dm, "Rename"),
            hint(&dm, "Copy path"),
            hint(&keys, "Copy path"),
            hint(&keys, "Pin to sidebar")
        ),
        (Some("F2 / Ctrl+R"), None, Some("y"), Some("p"))
    );
    assert!(
        ROWS.iter()
            .all(|r| rust_i18n::t!(r.label, locale = "de") != r.label)
    );
}

#[test]
fn saved_keymap_and_tenxer_hints() {
    hosted_after(
        "menus::tests",
        "saved_keymap_and_tenxer_hints",
        || {
            let f = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "[keymap.default]\nrename = [\"<Control>e\"]\ntoggle_hidden_files = [\"<Control>j\"]\n").unwrap();
        },
        |mut host| {
            use strata_desktop::keys::{Keys, bindings as key, label};
            let dir = Location::local("/tmp/menus");
            let m = entry(&one(&file("todo.txt"), true));
            let p = folder(&FolderTarget {
                location: &dir,
                has_entries: true,
                can_paste: false,
                can_open_terminal: true,
                hidden_shown: false,
                administrator_access: false,
                typing: Hints::default_map(true),
            });
            assert_eq!(
                (
                    hint(&m, "Rename"),
                    hint(&p, "Show Hidden Files"),
                    hint(&m, "Copy")
                ),
                (Some("Ctrl+E"), Some("Ctrl+J"), Some("Ctrl+C"))
            );
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}
            let shows = |s: strata_desktop::keys::Shown| Some(label(&Keys::One(s)));
            let tx = |e: &FileEntry| {
                entry(&EntryTarget {
                    typing: Hints::TENXER,
                    ..one(e, false)
                })
            };
            let (on_f, on_d) = (tx(&file("todo.txt")), tx(&directory("documents")));
            let pair = [file("todo.txt"), file("notes.txt")];
            let multi = entry(&EntryTarget {
                typing: Hints::TENXER,
                ..of(&pair[0], &pair, false)
            });
            assert!(items(&m).any(|row| row.label == "Add to basket"));
            for menu in [&on_f, &on_d, &multi] {
                assert!(!items(menu).any(|row| row.label == "Add to basket"));
            }
            for (lbl, exp) in [
                ("Quick preview", shows(key::PREVIEW.shown())),
                ("Cut", shows(key::YANK_CUT.shown())),
                ("Copy", shows(key::YANK.shown())),
                ("Duplicate", None),
            ] {
                assert_eq!(hint(&on_f, lbl).map(str::to_owned), exp, "{lbl}");
            }
            assert!(
                hint(&on_d, "Pin to sidebar").is_none()
                    && hint(&on_d, "Open in Terminal").is_none()
                    && hint(
                        &tx(&trash_entry("trash:///a.txt", "a.txt", EntryKind::File)),
                        "Restore"
                    )
                    .map(str::to_owned)
                        == shows(key::RESTORE.shown())
            );
        },
    );
}

#[test]
fn browser_retargeting_submenu_filter_and_field_context_menus() {
    hosted(
        "menus::tests",
        "browser_retargeting_submenu_filter_and_field_context_menus",
        |mut host| {
            let board = rune::clipboard::memory();
            host.runtime().use_clipboard(&board);
            let folder = fixture();
            let (sub_d, sub_f) = (
                folder.path().join("alpha-folder"),
                folder.path().join("alpha-folder/note-b.md"),
            );
            std::fs::create_dir_all(&sub_d).unwrap();
            std::fs::write(&sub_f, "hello").unwrap();
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 6)
            }));

            let (todo, docs) = (
                id_of(&host, folder.path(), "todo.txt"),
                id_of(&host, folder.path(), "documents"),
            );
            let docs_loc = Location::local(folder.path().join("documents"));
            let t = docs_loc.clone();
            host.runtime().update(move |app, _| {
                let pos = (shell::shown_view(app).unwrap().rows.position)(
                    app,
                    (0, shell::id_of(app, &t)),
                )
                .unwrap();
                app.browser.activate(0, pos);
            });
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().location_at(1).as_ref()
                    == Some(&docs_loc))
            );
            host.runtime()
                .update(|_, tx| tx.focus("header-appearance", false));
            while host.turn() {}

            let rk = strata_components::collection::element::row_key;
            let pic_row = rk(id_of(&host, folder.path(), "pictures"));
            click(&mut host, &pic_row, true);
            assert!(
                host.app().menu.state.is_open() && host.app().browser().active_depth() == Some(0)
            );
            send_esc(&mut host);
            assert_eq!(
                focus_key(&mut host).as_deref(),
                shell::view_focus(host.app())
            );

            click(&mut host, &rk(todo), true);
            assert!(
                host.app().menu.state.is_open()
                    && host.runtime().find("menu-item-open-in").is_none()
            );
            click(&mut host, &rk(docs), true);
            assert!(
                host.app().menu.state.is_open()
                    && host.runtime().find("menu-item-open-in").is_some()
                    && host.app().browser().selected_entries()[0].display_name == "documents"
            );

            let (ox, oy) = host.runtime().find("menu-item-open-in").unwrap();
            host.runtime().pointer_move(ox, oy);
            let _ = host.step_virtual(0.5);
            assert!(
                host.runtime()
                    .find("menu-item-open-in-sub-item-open-in-tab")
                    .is_some()
                    && host
                        .runtime()
                        .find("menu-item-open-in-sub-item-open-in-window")
                        .is_some()
            );
            let (cx, cy) = host.runtime().find("menu-item-copy").unwrap();
            host.runtime().pointer_move(cx, cy);
            let _ = host.step_virtual(0.5);
            assert!(host.app().menu.state.submenu().is_empty());
            send_esc(&mut host);

            // Field context menus: location bar, settings spin-input, inline rename (columns + list).
            let cut_paste = |h: &mut Offscreen,
                             key: &str,
                             text: &str,
                             read: &dyn Fn(&mut Offscreen) -> String| {
                click(h, key, true);
                assert!(
                    h.runtime().popup_menu().is_none()
                        && h.runtime().find("field-menu-menu").is_some()
                );
                click(h, "field-menu-item-select-all", false);
                send_key(h, KeyEvent::from(Key::ContextMenu));
                h.turn();
                h.turn();
                click(h, "field-menu-item-cut", false);
                assert_eq!(
                    (
                        read(h).as_str(),
                        board.text().as_deref().map(String::as_str)
                    ),
                    ("", Some(text))
                );
                click(h, key, true);
                click(h, "field-menu-item-paste", false);
                h.turn();
                assert_eq!(read(h), text);
                click(h, key, true);
                send_esc(h);
                assert!(h.runtime().find("field-menu-menu").is_none());
            };

            run_cmd(&mut host, "location");
            let orig = host.app().location.state().edit.text.clone();
            cut_paste(&mut host, "location-field", &orig, &|h| {
                h.app().location.state().edit.text.clone()
            });
            assert!(
                host.app().location.state().editing()
                    && host.app().location.state().entry_focused()
            );
            send_esc(&mut host);

            run_cmd(&mut host, "settings");
            wait_el(&mut host, "settings-search-field");
            click(&mut host, "settings-search-field", false);
            type_str(&mut host, "Thumbnail workers");
            wait_el(&mut host, "settings-thumbnail-workers-input");
            let init_w = shell::preferences(host.app()).thumbnail_workers;
            let typed = if init_w == 9 { "7" } else { "9" };
            click(&mut host, "settings-thumbnail-workers-input", false);
            for k in [
                Key::End,
                Key::Backspace,
                Key::Backspace,
                Key::Text(typed.into()),
            ] {
                host.runtime().key(KeyEvent::from(k));
            }
            host.turn();
            click(&mut host, "settings-thumbnail-workers-input", true);
            assert!(
                host.runtime().find("field-menu-menu").is_some()
                    && shell::preferences(host.app()).thumbnail_workers == init_w
            );
            send_esc(&mut host);
            assert_eq!(
                el_text(&mut host, "settings-thumbnail-workers-input"),
                typed
            );
            click(&mut host, "settings-close", false);

            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["todo.txt".into()])
            );
            while host.turn() {}
            run_cmd(&mut host, "rename");
            wait_el(&mut host, "rename-field");
            cut_paste(&mut host, "rename-field", "todo.txt", &|h| {
                el_text(h, "rename-field")
            });
            click(&mut host, "rename-field", true);
            click(&mut host, "header-appearance", false);
            assert!(
                host.app().rename.state.is_open()
                    && host.runtime().presented_focus_key() == Some("rename-field")
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('a'),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            type_str(&mut host, "todo-renamed.txt");
            click(&mut host, "header-appearance", false);
            assert!(host.run_until(PATIENCE, |h| !h.app().rename.state.is_open()
                && folder.path().join("todo-renamed.txt").exists()));
            send_esc(&mut host);

            // Filter focus preservation & Open file location, plus list-view inline rename menu.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("f".into()),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            while host.turn() {}
            type_str(&mut host, "note-b");
            let hit_id = id_of(&host, &sub_d, "note-b.md");
            assert!(host.run_until(PATIENCE, |h| {
                crate::filter::targets::at(h.app(), 0, hit_id).is_some()
            }));
            let ff = focus_key(&mut host).unwrap();
            host.runtime().update(|app, tx| {
                super::open(
                    app,
                    Request {
                        depth: 0,
                        entry: None,
                        anchor: Rect::new(10.0, 10.0, 0.0, 0.0),
                    },
                    tx,
                )
            });
            while host.turn() {}
            send_esc(&mut host);
            assert!(
                ff.starts_with("filter-") && focus_key(&mut host).as_deref() == Some(ff.as_str())
            );
            click(&mut host, &rk(hit_id), true);
            click_menu_label(&mut host, "Open file location");
            let (td, tf) = (Location::local(&sub_d), Location::local(&sub_f));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&td)
                    && h.app()
                        .browser()
                        .selected_entries()
                        .iter()
                        .any(|e| e.location == tf)
            }));

            run_cmd(&mut host, "view-list");
            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["note-b.md".into()])
            );
            while host.turn() {}
            run_cmd(&mut host, "rename");
            wait_el(&mut host, "rename-field");
            click(&mut host, "rename-field", true);
            assert!(
                host.runtime().find("field-menu-menu").is_some()
                    && host.app().rename.state.is_open()
            );
        },
    );
}

mod field_menus;
mod gating;
mod send_to;
