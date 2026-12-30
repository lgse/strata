// SPDX-License-Identifier: MIT

use std::{collections::HashSet, path::Path};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::model::{FileEntry, Location, MetadataValue};
use strata_fs::services::OperationRequestId;

use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, held, hosted, hosted_after, remote::remote_file_entry, send_key,
    },
};

const MODULE: &str = "trash::tests";

pub(super) fn open_dir(host: &mut Offscreen, path: &Path, expected: usize) {
    let target = Location::local(path);
    host.app().open(target.clone());
    wait(host, |h| {
        h.app().browser().location_at(0).as_ref() == Some(&target)
            && h.app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|s| !s.loading && s.count == expected)
    });
    while host.turn() {}
}
pub(super) fn key(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}
pub(super) fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}
pub(super) fn select(host: &mut Offscreen, location: &Location) {
    let loc = location.clone();
    upd(host, move |app, tx| {
        let id = crate::shell::id_of(app, &loc);
        (crate::shell::shown_view(app)
            .expect("view")
            .rows
            .select_only)(app, (0, id), tx);
    });
}
pub(super) fn nodes<'a>(node: &'a Value, role: &str, out: &mut Vec<&'a Value>) {
    for c in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if c["role"] == role {
            out.push(c);
        }
        nodes(c, role, out);
    }
}
fn collect_text(node: &Value, out: &mut Vec<String>) {
    for f in ["name", "description"] {
        if let Some(v) = node[f].as_str()
            && !v.is_empty()
        {
            out.push(v.to_owned());
        }
    }
    for c in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        collect_text(c, out);
    }
}
pub(super) struct DialogInfo {
    pub title: String,
    pub buttons: Vec<String>,
    pub focused: Option<String>,
    pub texts: Vec<String>,
    pub count: usize,
}
pub(super) fn dialog_info(host: &Offscreen) -> Option<DialogInfo> {
    let tree = host.tree();
    let mut dialogs = Vec::new();
    nodes(&tree, "dialog", &mut dialogs);
    let d = dialogs.first()?;
    let mut btns = Vec::new();
    nodes(d, "button", &mut btns);
    nodes(d, "default-button", &mut btns);
    let (mut buttons, mut focused) = (Vec::new(), None);
    for b in btns {
        let name = b["name"].as_str().unwrap_or_default().to_owned();
        if b["states"]
            .as_array()
            .is_some_and(|s| s.iter().any(|x| x == "focused"))
        {
            focused = Some(name.clone());
        }
        buttons.push(name);
    }
    let mut texts = Vec::new();
    collect_text(d, &mut texts);
    Some(DialogInfo {
        title: d["name"].as_str().unwrap_or_default().to_owned(),
        buttons,
        focused,
        texts,
        count: dialogs.len(),
    })
}
pub(super) fn wait_dialog_title(host: &mut Offscreen, expected: &str) -> DialogInfo {
    wait(host, |h| {
        dialog_info(h).is_some_and(|d| d.title == expected)
    });
    dialog_info(host).expect("dialog")
}
pub(super) fn wait_no_dialog(host: &mut Offscreen) {
    wait(host, |h| dialog_info(h).is_none());
}
pub(super) fn click_el(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    while host.turn() {}
}
pub(super) fn click_role_named(host: &mut Offscreen, roles: &[&str], label: &str) {
    while host.turn() {
        host.runtime().settle_all();
    }
    let tree = host.tree();
    let mut found = Vec::new();
    for &r in roles {
        nodes(&tree, r, &mut found);
    }
    let k = found
        .iter()
        .find(|n| n["name"] == label)
        .and_then(|n| n["key"].as_str())
        .unwrap()
        .to_owned();
    click_el(host, &k);
}
pub(super) fn file_entry(
    name: &str,
    location: Location,
    thumb: Option<std::path::PathBuf>,
) -> FileEntry {
    FileEntry {
        thumbnail_path: thumb,
        ..remote_file_entry(location, name)
    }
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}
fn upd(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut rune::Tx)) {
    h.runtime().update(f);
    while h.turn() {}
}
fn k0(h: &mut Offscreen, k: Key) {
    key(h, k, Mods::default());
}
fn trashed_count() -> usize {
    std::fs::read_dir(glib::user_data_dir().join("Trash/files")).map_or(0, Iterator::count)
}
fn focused_key(h: &mut Offscreen) -> Option<String> {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| e.focused && !e.exiting)
        .and_then(|e| e.key)
}
fn trigger_refused_trash(app: &mut App, name: &str, loc: Location) {
    let req = OperationRequestId(1);
    app.trash.foreground_trashing = Some((
        req,
        app.browser.entries_named(&HashSet::from([name.into()])),
    ));
    let failed = super::delete_error::Failed {
        message: format!("{name}: This location doesn't support Trash."),
        retryable: vec![loc],
        others_failed: false,
        blocker: None,
    };
    super::delete_error::completed_with_errors(app, Some(req), failed);
}
fn esc_close(h: &mut Offscreen) {
    k0(h, Key::Escape);
    wait_no_dialog(h);
}

struct WalkGuard;
impl Drop for WalkGuard {
    fn drop(&mut self) {
        super::sizes::hold_test_directory_walks(false);
        super::sizes::reset_test_directory_walks();
    }
}

#[test]
fn trash_undo_open_folder_permanent_delete_focus_queue_and_docked_job() {
    hosted(
        MODULE,
        "trash_undo_open_folder_permanent_delete_focus_queue_and_docked_job",
        run_trash_and_perm_delete,
    );
}
fn run_trash_and_perm_delete(mut host: Offscreen) {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    wait(&mut host, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    });
    while host.turn() {}
    let (todo, readme) = (
        folder.path().join("todo.txt"),
        folder.path().join("readme.md"),
    );
    let (todo_loc, readme_loc) = (Location::local(&todo), Location::local(&readme));
    let view = crate::shell::view_focus(host.app()).unwrap().to_owned();

    select(&mut host, &todo_loc);
    k0(&mut host, Key::Function(2));
    wait(&mut host, |h| h.app().rename.state.is_open());
    k0(&mut host, Key::Delete);
    assert!(todo.exists());
    k0(&mut host, Key::Escape);

    k0(&mut host, Key::Delete);
    // The file leaves the disk before the finished operation makes it undoable.
    wait(&mut host, |h| {
        !todo.exists() && h.app().browser().pending_undo_trash().is_some()
    });
    assert_eq!(trashed_count(), 1);
    key(
        &mut host,
        Key::Command('z'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    wait(&mut host, |h| {
        todo.exists()
            && !h
                .app()
                .browser()
                .entries_named(&HashSet::from(["todo.txt".into()]))
                .is_empty()
    });

    let archive = Location::local(folder.path().join("archive"));
    let target = archive.clone();
    upd(&mut host, move |a, _| {
        let id = crate::shell::id_of(a, &target);
        let pos = (crate::shell::shown_view(a).unwrap().rows.position)(a, (0, id)).unwrap();
        a.browser.activate(0, pos);
    });
    wait(&mut host, |h| {
        h.app().browser().location_at(1).as_ref() == Some(&archive)
    });
    upd(&mut host, |a, _| a.browser.set_active_column(1));
    upd(&mut host, |a, tx| {
        let id = crate::shell::id_of(a, &archive);
        assert!(
            run(a, "trash", On::Row((0, id)), tx) == Outcome::Ran
                && a.browser.active_depth() == Some(0)
        );
        assert_eq!(
            a.browser.focused_entry().map(|e| e.location),
            Some(archive.clone())
        );
    });
    let docs = Location::local(folder.path().join("documents"));
    wait(&mut host, |h| {
        !folder.path().join("archive").exists()
            && h.app()
                .browser()
                .focused_entry()
                .is_some_and(|e| e.location == docs)
    });

    select(&mut host, &todo_loc);
    key(&mut host, Key::Delete, shift());
    let d = wait_dialog_title(&mut host, "Permanently delete 1 item?");
    assert_eq!(d.focused.as_deref(), Some("Permanently delete 1 item"));
    let tree = host.tree();
    let mut defaults = Vec::new();
    nodes(&tree, "default-button", &mut defaults);
    assert!(defaults.is_empty());
    esc_close(&mut host);
    assert!(todo.exists() && focused_key(&mut host).as_deref() == Some(view.as_str()));

    let menu_loc = todo_loc.clone();
    upd(&mut host, move |a, tx| {
        let req = crate::menus::Request {
            depth: 0,
            entry: Some(crate::shell::id_of(a, &menu_loc)),
            anchor: strata_components::contract::Rect::new(60.0, 60.0, 0.0, 0.0),
        };
        crate::menus::open(a, req, tx);
    });
    click_role_named(&mut host, &["menu-item"], "Permanently delete");
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    esc_close(&mut host);
    assert_eq!(focused_key(&mut host).as_deref(), Some(view.as_str()));

    select(&mut host, &todo_loc);
    key(&mut host, Key::Delete, shift());
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    let (r1, r2) = (readme_loc.clone(), readme_loc.clone());
    upd(&mut host, move |a, _| {
        trigger_refused_trash(a, "readme.md", r1)
    });
    assert_eq!(
        dialog_info(&host).and_then(|d| d.focused).as_deref(),
        Some("Permanently delete 1 item")
    );
    upd(&mut host, move |a, _| {
        super::confirmed(a);
        trigger_refused_trash(a, "readme.md", r2);
    });
    wait(&mut host, |h| {
        !todo.exists() && dialog_info(h).is_some_and(|d| d.focused.as_deref() == Some("Cancel"))
    });
    k0(&mut host, Key::Enter);
    wait_no_dialog(&mut host);
    assert!(readme.exists());

    select(&mut host, &readme_loc);
    key(&mut host, Key::Delete, shift());
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    upd(&mut host, move |a, _| {
        trigger_refused_trash(a, "readme.md", readme_loc);
        super::confirmed(a);
    });
    wait(&mut host, |_| !readme.exists());
    wait_no_dialog(&mut host);
    assert!(
        dialog_info(&host).is_none() && focused_key(&mut host).as_deref() == Some(view.as_str())
    );

    select(&mut host, &docs);
    upd(&mut host, |a, _| held::hold_deletes(a.browser()));
    k0(&mut host, Key::Delete);
    assert!(
        host.app().browser().has_background_operations()
            && !host.app().browser().has_foreground_operation()
    );
}

#[test]
fn confirmation_sizing_symlinks_walks_stale_generations_and_can_delete() {
    hosted(
        MODULE,
        "confirmation_sizing_symlinks_walks_stale_generations_and_can_delete",
        run_sizing_and_perms,
    );
}
fn run_sizing_and_perms(mut host: Offscreen) {
    super::sizes::reset_test_directory_walks();
    super::sizes::hold_test_directory_walks(true);
    let _guard = WalkGuard;
    let folder = tempfile::tempdir().unwrap();
    let (target, link, target_b, link_b, sub) = (
        folder.path().join("target.txt"),
        folder.path().join("link.txt"),
        folder.path().join("longer_target_b.txt"),
        folder.path().join("link_b.txt"),
        folder.path().join("sub_dir"),
    );
    std::fs::write(&target, vec![b'a'; 4096]).unwrap();
    std::os::unix::fs::symlink("target.txt", &link).unwrap();
    std::fs::write(&target_b, vec![b'c'; 512]).unwrap();
    std::os::unix::fs::symlink("longer_target_b.txt", &link_b).unwrap();
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("nested.bin"), vec![b'b'; 2048]).unwrap();

    open_dir(&mut host, folder.path(), 5);
    let get = |n: &str| {
        host.app()
            .browser()
            .entries_named(&HashSet::from([n.into()]))
            .pop()
            .unwrap()
    };
    let (dir_e, link_e, link_b_e) = (get("sub_dir"), get("link.txt"), get("link_b.txt"));
    let sym_sz = |p: &Path| {
        super::sizes::size_text(&MetadataValue::Known(
            std::fs::symlink_metadata(p).unwrap().len(),
        ))
    };
    let (exp_link, exp_link_b) = (sym_sz(&link), sym_sz(&link_b));
    let exp_total =
        strata_core::i18n::file_size(std::fs::symlink_metadata(&link).unwrap().len() + 2048);

    let sel = vec![dir_e.clone(), link_e.clone()];
    upd(&mut host, move |a, _| {
        super::show(a, sel, super::Kind::Trash);
        let c = a.trash.confirm.as_ref().unwrap();
        assert!(!c.sizing && c.subtitle == "2 items" && c.metadata == vec!["Folder", "—"]);
    });
    wait(&mut host, |h| {
        h.app()
            .trash
            .confirm
            .as_ref()
            .is_some_and(|c| c.metadata.get(1) == Some(&exp_link))
    });
    assert_eq!(super::sizes::test_directory_walks(), 0);
    esc_close(&mut host);

    let sel = vec![link_e, dir_e];
    upd(&mut host, move |a, _| {
        super::show(a, sel, super::Kind::Permanent)
    });
    wait(&mut host, |h| {
        super::sizes::test_directory_walks() == 1
            && h.app()
                .trash
                .confirm
                .as_ref()
                .is_some_and(|c| c.sizing && c.metadata.first() == Some(&exp_link))
    });
    let stale_gen = host.app().trash.confirm.as_ref().unwrap().generation;
    super::sizes::hold_test_directory_walks(false);
    wait(&mut host, |h| {
        h.app().trash.confirm.as_ref().is_some_and(|c| !c.sizing)
    });
    let c = host.app().trash.confirm.as_ref().unwrap();
    assert!(c.subtitle.contains("2 items") && c.subtitle.contains(&exp_total));
    esc_close(&mut host);

    let second = vec![link_b_e];
    upd(&mut host, move |a, _| {
        super::show(a, second, super::Kind::Trash);
        super::publish_link_size(&a.trash.later, stale_gen, 0, &MetadataValue::Known(999_999));
    });
    wait(&mut host, |h| {
        h.app()
            .trash
            .confirm
            .as_ref()
            .is_some_and(|c| c.metadata.first() == Some(&exp_link_b))
    });
    assert_eq!(
        host.app().trash.confirm.as_ref().unwrap().metadata,
        [exp_link_b]
    );
    esc_close(&mut host);

    if rustix::process::geteuid().is_root() {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let (ro_dir, rw_dir) = (
        root.path().join("readonly-dir"),
        root.path().join("writable-dir"),
    );
    std::fs::create_dir(&ro_dir).unwrap();
    std::fs::create_dir(&rw_dir).unwrap();
    let (locked, ro_file) = (ro_dir.join("locked.txt"), rw_dir.join("readonly-file.txt"));
    std::fs::write(&locked, b"locked").unwrap();
    std::fs::write(&ro_file, b"readonly").unwrap();
    std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    std::fs::set_permissions(&ro_file, std::fs::Permissions::from_mode(0o444)).unwrap();

    open_dir(&mut host, &ro_dir, 1);
    assert_eq!(host.app().browser().can_delete_at(0), Some(false));
    select(&mut host, &Location::local(&locked));
    key(&mut host, Key::Delete, shift());
    upd(&mut host, |a, _| {
        let e = a.browser.entry_at(0, 0).unwrap();
        super::request_confirmed_delete(a, vec![e], true);
    });
    assert!(dialog_info(&host).is_none() && !host.app().trash.open);

    open_dir(&mut host, &rw_dir, 1);
    assert_eq!(host.app().browser().can_delete_at(0), Some(true));
    select(&mut host, &Location::local(&ro_file));
    key(&mut host, Key::Delete, shift());
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    esc_close(&mut host);

    std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&ro_file, std::fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn outside_columns_delete_with_nothing_selected_trashes_nothing() {
    hosted_after(
        MODULE,
        "outside_columns_delete_with_nothing_selected_trashes_nothing",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = "mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"list\"\n";
            std::fs::write(file, saved).expect("settings");
        },
        |mut host| {
            let folder = fixture();
            host.app().open(Location::local(folder.path()));
            wait(&mut host, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            });
            while host.turn() {}
            let todo = folder.path().join("todo.txt");
            select(&mut host, &Location::local(&todo));
            k0(&mut host, Key::Escape);
            assert!(
                host.app().browser().selected_entries().is_empty(),
                "Escape cleared the selection"
            );

            k0(&mut host, Key::Delete);

            let readme = folder.path().join("readme.md");
            select(&mut host, &Location::local(&readme));
            k0(&mut host, Key::Delete);
            wait(&mut host, |_| !readme.exists());
            assert!(todo.exists(), "Delete trashed the cursor's entry");
            assert_eq!(trashed_count(), 1);
        },
    );
}

#[test]
fn not_again_keeps_only_entries_not_being_deleted() {
    let entry = |name: &str| file_entry(name, Location::local(format!("/x/{name}")), None);
    fn kept<'a>(asked: &'a mut Vec<FileEntry>, deleting: &[FileEntry]) -> Vec<&'a str> {
        super::not_again(asked, deleting);
        asked.iter().map(|e| e.display_name.as_str()).collect()
    }
    let mut asked = vec![entry("a.txt"), entry("b.txt"), entry("c.txt")];
    assert_eq!(
        kept(&mut asked, &[entry("c.txt"), entry("a.txt")]),
        ["b.txt"]
    );
    let mut asked = vec![entry("a.txt"), entry("b.txt")];
    assert_eq!(kept(&mut asked, &[]), ["a.txt", "b.txt"]);
    let mut asked = vec![entry("a.txt"), entry("a.txt"), entry("b.txt")];
    assert_eq!(
        kept(&mut asked, &[entry("a.txt"), entry("a.txt")]),
        ["b.txt"]
    );
}
