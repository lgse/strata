// SPDX-License-Identifier: MIT

use std::{collections::HashSet, path::Path, time::Duration};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::OperationRequestId;

use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, held, hosted, send_key},
};

const MODULE: &str = "trash::tests";

pub(super) fn open_dir(host: &mut Offscreen, path: &Path, expected: usize) {
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == expected)
    }));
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
    host.runtime().update(move |app: &mut App, tx| {
        let id = crate::shell::id_of(app, &loc);
        let view = crate::shell::shown_view(app).expect("view");
        (view.rows.select_only)(app, (0, id), tx);
    });
    while host.turn() {}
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
    let mut buttons = Vec::new();
    let mut focused = None;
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
    assert!(
        host.run_until(PATIENCE, |h| dialog_info(h)
            .is_some_and(|d| d.title == expected)),
        "expected dialog {expected:?}, got {:?}",
        dialog_info(host).map(|d| d.title)
    );
    dialog_info(host).expect("dialog")
}

pub(super) fn wait_no_dialog(host: &mut Offscreen) {
    assert!(
        host.run_until(PATIENCE, |h| dialog_info(h).is_none()),
        "dialog stayed: {:?}",
        dialog_info(host).map(|d| d.title)
    );
}

pub(super) fn click_el(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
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
    let key = found
        .iter()
        .find(|n| n["name"] == label)
        .and_then(|n| n["key"].as_str())
        .unwrap_or_else(|| panic!("missing {label:?}"))
        .to_owned();
    click_el(host, &key);
}

pub(super) fn file_entry(
    name: &str,
    location: Location,
    thumb: Option<std::path::PathBuf>,
) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: thumb,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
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
    }
}

fn listed(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    folder
}

fn trashed_count() -> usize {
    std::fs::read_dir(glib::user_data_dir().join("Trash/files")).map_or(0, Iterator::count)
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    host.runtime()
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
    super::delete_error::completed_with_errors(
        app,
        Some(req),
        super::delete_error::Failed {
            message: format!("{name}: This location doesn't support Trash."),
            retryable: vec![loc],
            others_failed: false,
            blocker: None,
        },
    );
}

struct WalkGuard;
impl WalkGuard {
    fn hold() -> Self {
        super::sizes::reset_test_directory_walks();
        super::sizes::hold_test_directory_walks(true);
        Self
    }
}
impl Drop for WalkGuard {
    fn drop(&mut self) {
        super::sizes::hold_test_directory_walks(false);
        super::sizes::reset_test_directory_walks();
    }
}

#[test]
fn delete_trash_undo_list_guard_open_folder_and_docked_job() {
    hosted(
        MODULE,
        "delete_trash_undo_list_guard_open_folder_and_docked_job",
        run_trash_basics,
    );
}

fn run_trash_basics(mut host: Offscreen) {
    let folder = listed(&mut host);
    let todo = folder.path().join("todo.txt");
    let todo_loc = Location::local(&todo);

    // 1. Delete in rename field trashes nothing; outside moves to Trash; Ctrl+Z undoes.
    select(&mut host, &todo_loc);
    key(&mut host, Key::Function(2), Mods::default());
    assert!(host.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
    key(&mut host, Key::Delete, Mods::default());
    assert!(todo.exists());
    key(&mut host, Key::Escape, Mods::default());

    key(&mut host, Key::Delete, Mods::default());
    assert!(host.run_until(PATIENCE, |_| !todo.exists()) && trashed_count() == 1);
    key(
        &mut host,
        Key::Command('z'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    assert!(host.run_until(PATIENCE, |h| {
        todo.exists()
            && !h
                .app()
                .browser()
                .entries_named(&HashSet::from(["todo.txt".into()]))
                .is_empty()
    }));

    // 2. Outside Columns (List mode), Delete with cleared selection trashes nothing.
    host.runtime().update(|app: &mut App, tx| {
        let _ = crate::shell::show_view(app, "list", tx);
    });
    while host.turn() {}
    select(&mut host, &todo_loc);
    host.runtime().update(|app: &mut App, _| {
        app.browser.clear_active_selection();
    });
    while host.turn() {}
    assert!(host.app().browser().selected_entries().is_empty());
    key(&mut host, Key::Delete, Mods::default());
    host.run_until(Duration::from_millis(200), |_| false);
    assert!(todo.exists());

    // 3. Trashing an open folder from its row moves focus back to column 0 then next folder.
    host.runtime().update(|app: &mut App, tx| {
        let _ = crate::shell::show_view(app, "columns", tx);
    });
    while host.turn() {}
    let archive = Location::local(folder.path().join("archive"));
    let target = archive.clone();
    host.runtime().update(move |app: &mut App, _| {
        let id = crate::shell::id_of(app, &target);
        let pos = (crate::shell::shown_view(app).expect("view").rows.position)(app, (0, id))
            .expect("row");
        app.browser.activate(0, pos);
    });
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().location_at(1).as_ref()
            == Some(&archive))
    );
    host.runtime()
        .update(|app: &mut App, _| app.browser.set_active_column(1));
    while host.turn() {}

    let mut out = None;
    host.runtime().update(|app: &mut App, tx| {
        out = Some(run(
            app,
            "trash",
            On::Row((0, crate::shell::id_of(app, &archive))),
            tx,
        ));
        assert_eq!(app.browser.active_depth(), Some(0));
        assert_eq!(
            app.browser.focused_entry().map(|e| e.location).as_ref(),
            Some(&archive)
        );
    });
    assert_eq!(out, Some(Outcome::Ran));
    assert!(host.run_until(PATIENCE, |_| !folder.path().join("archive").exists()));
    let docs = Location::local(folder.path().join("documents"));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .focused_entry()
            .is_some_and(|e| e.location == docs)
    }));

    // 4. Running delete docks as its own background job.
    select(&mut host, &todo_loc);
    host.runtime()
        .update(|app: &mut App, _| held::hold_deletes(app.browser()));
    key(&mut host, Key::Delete, Mods::default());
    assert!(
        host.app().browser().has_background_operations()
            && !host.app().browser().has_foreground_operation()
    );
}

#[test]
fn permanent_delete_confirmation_keyboard_menu_queue_and_retry_safety() {
    hosted(
        MODULE,
        "permanent_delete_confirmation_keyboard_menu_queue_and_retry_safety",
        run_perm_delete,
    );
}

fn esc_close(host: &mut Offscreen) {
    key(host, Key::Escape, Mods::default());
    wait_no_dialog(host);
}

fn run_perm_delete(mut host: Offscreen) {
    let folder = listed(&mut host);
    let (todo, readme) = (
        folder.path().join("todo.txt"),
        folder.path().join("readme.md"),
    );
    let (todo_loc, readme_loc) = (Location::local(&todo), Location::local(&readme));
    let view = crate::shell::view_focus(host.app())
        .expect("view")
        .to_owned();

    // 1. Shift+Delete has no default-button, focuses primary, Escape restores listing focus; context menu too.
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
    host.runtime().update(move |app: &mut App, tx| {
        let req = crate::menus::Request {
            depth: 0,
            entry: Some(crate::shell::id_of(app, &menu_loc)),
            anchor: strata_components::contract::Rect::new(60.0, 60.0, 0.0, 0.0),
        };
        crate::menus::open(app, req, tx);
    });
    while host.turn() {}
    click_role_named(&mut host, &["menu-item"], "Permanently delete");
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    esc_close(&mut host);
    assert_eq!(focused_key(&mut host).as_deref(), Some(view.as_str()));

    // 2. Queued retry waits while open & races confirm without clobbering; retry for just-deleted skips.
    select(&mut host, &todo_loc);
    key(&mut host, Key::Delete, shift());
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    let (r1, r2) = (readme_loc.clone(), readme_loc.clone());
    host.runtime()
        .update(move |app: &mut App, _| trigger_refused_trash(app, "readme.md", r1));
    while host.turn() {}
    assert_eq!(
        dialog_info(&host).and_then(|d| d.focused).as_deref(),
        Some("Permanently delete 1 item")
    );

    host.runtime().update(move |app: &mut App, _| {
        super::confirmed(app);
        trigger_refused_trash(app, "readme.md", r2);
    });
    while host.turn() {}
    assert!(host.run_until(PATIENCE, |_| !todo.exists()) && trashed_count() == 0);
    assert!(host.run_until(PATIENCE, |h| {
        dialog_info(h).is_some_and(|d| d.focused.as_deref() == Some("Cancel"))
    }));
    key(&mut host, Key::Enter, Mods::default());
    wait_no_dialog(&mut host);
    assert!(readme.exists());

    select(&mut host, &readme_loc);
    key(&mut host, Key::Delete, shift());
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    host.runtime().update(move |app: &mut App, _| {
        trigger_refused_trash(app, "readme.md", readme_loc);
        super::confirmed(app);
    });
    while host.turn() {}
    assert!(host.run_until(PATIENCE, |_| !readme.exists()));
    wait_no_dialog(&mut host);
    host.run_until(Duration::from_millis(150), |_| false);
    assert!(
        dialog_info(&host).is_none() && focused_key(&mut host).as_deref() == Some(view.as_str())
    );
}

#[test]
fn confirmation_sizing_symlinks_directory_walks_and_stale_generations() {
    hosted(
        MODULE,
        "confirmation_sizing_symlinks_directory_walks_and_stale_generations",
        run_sizing,
    );
}

fn run_sizing(mut host: Offscreen) {
    let _guard = WalkGuard::hold();
    let folder = tempfile::tempdir().expect("tempdir");
    let (target, link, link_b, sub) = (
        folder.path().join("target.txt"),
        folder.path().join("link.txt"),
        folder.path().join("link_b.txt"),
        folder.path().join("sub_dir"),
    );
    std::fs::write(&target, vec![b'a'; 4096]).expect("target");
    std::os::unix::fs::symlink("target.txt", &link).expect("link");
    std::os::unix::fs::symlink("longer_target_b.txt", &link_b).expect("link_b");
    std::fs::create_dir(&sub).expect("sub");
    std::fs::write(sub.join("nested.bin"), vec![b'b'; 2048]).expect("nested");

    open_dir(&mut host, folder.path(), 4);
    let get = |n: &str| {
        host.app()
            .browser()
            .entries_named(&HashSet::from([n.into()]))
            .pop()
            .expect(n)
    };
    let (dir_e, link_e, link_b_e, target_e) = (
        get("sub_dir"),
        get("link.txt"),
        get("link_b.txt"),
        get("target.txt"),
    );
    assert_eq!(
        (dir_e.kind, link_e.kind),
        (EntryKind::Directory, EntryKind::FileSymbolicLink)
    );
    let sym_sz = |p: &Path| {
        super::sizes::size_text(&MetadataValue::Known(
            std::fs::symlink_metadata(p).expect("sym").len(),
        ))
    };
    let (exp_link, exp_link_b) = (sym_sz(&link), sym_sz(&link_b));
    let exp_total =
        strata_core::i18n::file_size(std::fs::symlink_metadata(&link).expect("l").len() + 2048);

    // 1. Kind::Trash resolves visible file symlink size without walking directories; hidden past MAX_ROWS skips sizing.
    let sel = vec![dir_e.clone(), link_e.clone()];
    host.runtime().update(move |app: &mut App, _| {
        super::show(app, sel, super::Kind::Trash);
        let c = app.trash.confirm.as_ref().expect("confirm");
        assert!(!c.sizing && c.subtitle == "2 items" && c.metadata == vec!["Folder", "—"]);
    });
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .trash
            .confirm
            .as_ref()
            .is_some_and(|c| c.metadata.get(1) == Some(&exp_link))
    }));
    assert_eq!(super::sizes::test_directory_walks(), 0);
    esc_close(&mut host);

    let mut hidden = vec![target_e; super::dialog::MAX_ROWS];
    hidden.push(link_e.clone());
    host.runtime().update(move |app: &mut App, _| {
        super::show(app, hidden, super::Kind::Trash);
        assert!(app.trash.sizing.is_none());
    });
    esc_close(&mut host);

    // 2. Kind::Permanent streams symlink size before directory walk finishes.
    super::sizes::reset_test_directory_walks();
    super::sizes::hold_test_directory_walks(true);
    let sel = vec![link_e.clone(), dir_e.clone()];
    host.runtime()
        .update(move |app: &mut App, _| super::show(app, sel, super::Kind::Permanent));
    assert!(host.run_until(PATIENCE, |h| {
        super::sizes::test_directory_walks() == 1
            && h.app()
                .trash
                .confirm
                .as_ref()
                .is_some_and(|c| c.metadata.first() == Some(&exp_link))
    }));
    assert!(
        host.app()
            .trash
            .confirm
            .as_ref()
            .is_some_and(|c| c.sizing && c.subtitle == "2 items")
    );
    super::sizes::hold_test_directory_walks(false);
    assert!(host.run_until(PATIENCE, |h| {
        h.app().trash.confirm.as_ref().is_some_and(|c| !c.sizing)
    }));
    let c = host.app().trash.confirm.as_ref().expect("confirm");
    assert!(
        c.subtitle.contains("2 items")
            && c.subtitle.contains(&exp_total)
            && c.subtitle.contains("will be permanently deleted")
    );
    esc_close(&mut host);

    // 3. Stale generation link size updates are discarded after close and reopen.
    super::sizes::reset_test_directory_walks();
    super::sizes::hold_test_directory_walks(true);
    let first = vec![link_e, dir_e];
    host.runtime()
        .update(move |app: &mut App, _| super::show(app, first, super::Kind::Permanent));
    assert!(host.run_until(PATIENCE, |_| super::sizes::test_directory_walks() == 1));
    let stale_gen = host.app().trash.confirm.as_ref().expect("c").generation;
    esc_close(&mut host);

    let second = vec![link_b_e];
    host.runtime().update(move |app: &mut App, _| {
        super::show(app, second, super::Kind::Trash);
        super::publish_link_size(
            &app.trash.later,
            stale_gen,
            0,
            &MetadataValue::Known(999_999),
        );
    });
    super::sizes::hold_test_directory_walks(false);
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .trash
            .confirm
            .as_ref()
            .is_some_and(|c| c.metadata.first() == Some(&exp_link_b))
    }));
    while host.turn() {}
    assert_eq!(
        host.app().trash.confirm.as_ref().expect("c").metadata,
        vec![exp_link_b]
    );
}

#[test]
fn shift_delete_respects_can_delete_capability_on_readonly_and_writable_folders() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    hosted(
        MODULE,
        "shift_delete_respects_can_delete_capability_on_readonly_and_writable_folders",
        run_can_delete,
    );
}

fn run_can_delete(mut host: Offscreen) {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().expect("tempdir");
    let (ro_dir, rw_dir) = (
        root.path().join("readonly-dir"),
        root.path().join("writable-dir"),
    );
    std::fs::create_dir(&ro_dir).expect("ro_dir");
    std::fs::create_dir(&rw_dir).expect("rw_dir");
    let (locked, ro_file) = (ro_dir.join("locked.txt"), rw_dir.join("readonly-file.txt"));
    std::fs::write(&locked, b"locked").expect("locked");
    std::fs::write(&ro_file, b"readonly").expect("ro_file");
    std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).expect("0555");
    std::fs::set_permissions(&ro_file, std::fs::Permissions::from_mode(0o444)).expect("0444");

    open_dir(&mut host, &ro_dir, 1);
    assert_eq!(host.app().browser().can_delete_at(0), Some(false));
    select(&mut host, &Location::local(&locked));
    key(&mut host, Key::Delete, shift());
    assert!(dialog_info(&host).is_none() && !host.app().trash.open);
    host.runtime().update(|app: &mut App, _| {
        let entry = app.browser.entry_at(0, 0).expect("entry");
        super::request_confirmed_delete(app, vec![entry], true);
    });
    while host.turn() {}
    assert!(dialog_info(&host).is_none() && !host.app().trash.open);

    open_dir(&mut host, &rw_dir, 1);
    assert_eq!(host.app().browser().can_delete_at(0), Some(true));
    select(&mut host, &Location::local(&ro_file));
    key(&mut host, Key::Delete, shift());
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    key(&mut host, Key::Escape, Mods::default());
    wait_no_dialog(&mut host);

    std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).expect("0755");
    std::fs::set_permissions(&ro_file, std::fs::Permissions::from_mode(0o644)).expect("0644");
}
