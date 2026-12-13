// SPDX-License-Identifier: MIT

use std::{cell::RefCell, fs, os::unix::fs::PermissionsExt, path::Path, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx, accesskit::Role};
use strata_components::{
    contract::{EntryKind, OwnedGlyph},
    thumbnails::GLYPH,
};
use strata_core::{
    i18n::file_size,
    model::{FolderColor, FolderColorValue, Location},
    util::{DateDisplay, DateFormat, modified_date_for_seconds, set_date_format},
};
use strata_desktop::keys::bindings::ACTIONS_SIZE;
use strata_fs::adapters::{bookmarks, directory_summary::DirectorySummary};
use strata_preview::sandbox::raw_metadata::RawMetadata;

use super::{
    Dialog, Properties,
    actions::{self, PinAction, pin_action_for},
    drive_space::DriveSpace,
    items::ItemSize,
    measure::{directory_counts_label, measurement_warning_text, size_label},
};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    commands::{self, Holds, On, Outcome},
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest, PortalError, SelectedResult},
    raw_details, shell,
    sidebar::PinState,
    slots::Part,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted, hosted_with_env, in_own_process, send_key,
        view::{all, idle, text},
    },
};

const MODULE: &str = "properties::tests";

fn open_fixture(h: &mut Offscreen, root: &Path) {
    h.app().open(Location::local(root));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
}
fn center(h: &mut Offscreen, k: &str) -> (f32, f32) {
    assert!(h.run_until(PATIENCE, |h| {
        h.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(k))
    }));
    let [x, y, w, bh] = h
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .unwrap()
        .visible;
    (x + w / 2.0, y + bh / 2.0)
}
fn click(h: &mut Offscreen, k: &str) {
    let (x, y) = center(h, k);
    h.runtime().pointer_move(x, y);
    h.runtime().pointer_down(x, y);
    h.turn();
    h.runtime().pointer_up(x, y);
    idle(h);
}
fn press(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    while h.turn() {}
}
fn run_on(h: &mut Offscreen, on: On) -> Outcome {
    let mut out = Outcome::Declined;
    h.runtime()
        .update(|app: &mut App, tx: &mut Tx| out = commands::run(app, "properties", on, tx));
    idle(h);
    out
}
fn open_row(h: &mut Offscreen, path: &Path) -> u64 {
    assert_eq!(
        run_on(
            h,
            On::Row((0, shell::id_of(h.app(), &Location::local(path))))
        ),
        Outcome::Ran
    );
    h.app().properties.opened
}
fn find_a11y<'a>(
    n: &'a serde_json::Value,
    role: &str,
    name: &str,
) -> Option<&'a serde_json::Value> {
    if n["role"].as_str() == Some(role) && n["name"].as_str() == Some(name) {
        return Some(n);
    }
    n["children"]
        .as_array()?
        .iter()
        .find_map(|c| find_a11y(c, role, name))
}
fn row_val(h: &Offscreen, heading: &str) -> rune::ElementInfo {
    let els = h.elements();
    let lbl = els
        .iter()
        .find(|e| !e.exiting && e.label.as_deref() == Some(heading))
        .unwrap();
    els.iter()
        .find(|e| {
            !e.exiting
                && e.parent == lbl.parent
                && e.label.as_deref() != Some(heading)
                && e.text.is_some()
        })
        .unwrap()
        .clone()
}
fn drag_sel(h: &mut Offscreen, el: &rune::ElementInfo) {
    let [x, y, w, bh] = el.visible;
    let my = y + bh * 0.5;
    h.runtime().pointer_move(x + 1.0, my);
    h.runtime().pointer_down(x + 1.0, my);
    h.runtime().pointer_move(x + w - 1.0, my);
    h.runtime().pointer_up(x + w - 1.0, my);
    idle(h);
}
fn resize(h: &mut Offscreen, size: (f32, f32)) {
    h.runtime().set_viewport(size, 1.0);
    h.runtime().frame(0.016);
    h.runtime().frame(0.016);
    idle(h);
}

#[test]
fn summary_and_pin_helpers() {
    let mut sum = DirectorySummary {
        total_size: 18,
        item_count: 7,
        visible_file_count: 4,
        visible_folder_count: 3,
        ..DirectorySummary::default()
    };
    assert!(
        size_label(&sum) == "18 B"
            && directory_counts_label(&sum) == "4 files, 3 folders"
            && measurement_warning_text(&sum).is_none()
    );
    sum.issues.unreadable = true;
    sum.issues.depth_limited = true;
    let w = measurement_warning_text(&sum).unwrap();
    assert!(
        size_label(&sum) == "≥ 18 B"
            && directory_counts_label(&sum) == "≥ 4 files, ≥ 3 folders"
            && w.contains("couldn't be read.")
            && w.contains("64-level")
    );
    let (folder, trash) = (
        Location::local(Path::new("/tmp/x")),
        Location::uri("trash:///"),
    );
    for (loc, dir, st, exp) in [
        (&folder, true, PinState::Available, Some(PinAction::Pin)),
        (&folder, true, PinState::Pinned, Some(PinAction::Unpin)),
        (&folder, false, PinState::Available, None),
        (&trash, true, PinState::Available, None),
    ] {
        assert_eq!(pin_action_for(loc, dir, st), exp);
    }
}

#[test]
fn properties_lifecycle_sizing_permissions_metadata_dates_warning_and_clamping() {
    struct Restore(std::path::PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }
    const FULL: &str = "Allow executing file as a program (+x)";
    const COMPACT: &str = "Executable (+x)";
    const LONG: &str = "super-long-filename-that-should-wrap-or-truncate-cleanly-across-columns-list-icons-and-properties-dialog-0123456789-abcdefghijklmnopqrstuvwxyz-end.txt";
    let no_apps = tempfile::tempdir().unwrap();
    hosted_with_env(
        (
            MODULE,
            "properties_lifecycle_sizing_permissions_metadata_dates_warning_and_clamping",
        ),
        &[("XDG_DATA_DIRS", no_apps.path().as_os_str())],
        |mut host| {
            let board = rune::clipboard::memory();
            host.runtime().use_clipboard(&board);
            let folder = fixture();
            let root = folder.path();
            let (sized, docs, todo, prog, long_f, unread) = (
                root.join("sized-folder"),
                root.join("documents"),
                root.join("todo.txt"),
                root.join("tool.bin"),
                root.join(LONG),
                root.join("unreadable-dir"),
            );
            fs::create_dir_all(sized.join("nested")).unwrap();
            fs::create_dir_all(sized.join(".hidden/visible")).unwrap();
            fs::write(sized.join("top.txt"), b"abc").unwrap();
            fs::write(sized.join("nested/child.txt"), b"12345").unwrap();
            fs::write(sized.join("nested/.hidden.txt"), b"1234567").unwrap();
            fs::write(sized.join(".hidden/visible/file.txt"), b"123").unwrap();
            std::os::unix::fs::symlink(&sized, sized.join("nested/loop")).unwrap();
            std::os::unix::fs::symlink(&todo, sized.join("outside")).unwrap();
            fs::set_permissions(&todo, fs::Permissions::from_mode(0o644)).unwrap();
            fs::write(&prog, b"\x7fELF").unwrap();
            fs::set_permissions(&prog, fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(&long_f, b"hello").unwrap();
            fs::create_dir(&unread).unwrap();
            fs::set_permissions(&unread, fs::Permissions::from_mode(0o000)).unwrap();
            let _r = Restore(unread.clone());
            let is_root = fs::read_dir(&unread).is_ok();
            open_fixture(&mut host, root);

            // Shortcut, routing (row/column/place/virtual), directory & multi-selection sizing.
            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["todo.txt".into()])
            );
            while host.turn() {}
            press(
                &mut host,
                Key::Enter,
                Mods {
                    alt: true,
                    ..Mods::default()
                },
            );
            assert!(
                host.app().properties.open
                    && <Properties as Part>::keyboard(host.app())
                        == Some(Holds::Modal { field: false })
            );
            press(&mut host, Key::Escape, Mods::default());

            let doc_loc = Location::local(&docs);
            open_row(&mut host, &root.join("readme.md"));
            assert!(
                matches!(&host.app().properties.dialog, Some(Dialog::Single(s)) if s.name == "readme.md" && !s.is_directory)
            );
            assert_eq!(run_on(&mut host, On::Column(0)), Outcome::Ran);
            assert!(
                matches!(&host.app().properties.dialog, Some(Dialog::Single(s)) if s.is_directory && s.entry.is_none())
            );
            assert_eq!(run_on(&mut host, On::Place(doc_loc.clone())), Outcome::Ran);
            assert!(
                matches!(&host.app().properties.dialog, Some(Dialog::Single(s)) if s.name == "documents")
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                run_on(&mut host, On::Place(Location::uri("recent:///"))) == Outcome::Ran
                    && !host.app().properties.open
            );

            open_row(&mut host, &sized);
            assert!(host.run_until(
                PATIENCE,
                |h| matches!(&h.app().properties.dialog, Some(Dialog::Single(s)) if !s.spinning)
            ));
            assert!(
                matches!(&host.app().properties.dialog, Some(Dialog::Single(s)) if s.size == "18 B" && s.contains.as_deref() == Some("4 files, 1 folder") && s.warning.is_none())
            );
            press(&mut host, Key::Escape, Mods::default());

            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["sized-folder".into(), "todo.txt".into()])
            );
            while host.turn() {}
            assert_eq!(run_on(&mut host, On::Focus), Outcome::Ran);
            assert!(host.run_until(
                PATIENCE,
                |h| matches!(&h.app().properties.dialog, Some(Dialog::Selection(s)) if !s.spinning)
            ));
            assert!(
                matches!(&host.app().properties.dialog, Some(Dialog::Selection(s)) if s.title == "2 items selected" && s.contains == "5 files, 1 folder")
            );
            press(&mut host, Key::Escape, Mods::default());

            // Permissions (+x bit, compact label + a11y name) and executable Open confirmation.
            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["todo.txt".into()])
            );
            while host.turn() {}
            let o = open_row(&mut host, &todo);
            assert!(host.run_until(PATIENCE, |h| matches!(&h.app().properties.dialog, Some(Dialog::Single(s)) if s.permissions.sensitive())));
            let exec_lbl = |h: &Offscreen| {
                h.elements()
                    .into_iter()
                    .find(|e| {
                        !e.exiting
                            && e.path.contains(&format!("/properties-{o}-executable/"))
                            && e.key.as_deref() == Some("label")
                    })
                    .and_then(|e| e.text)
                    .unwrap()
            };
            assert_eq!(exec_lbl(&host), FULL);
            click(&mut host, &format!("properties-{o}-bit-owner-x"));
            assert!(host.run_until(
                PATIENCE,
                |_| fs::metadata(&todo).unwrap().permissions().mode() & 0o100 != 0
            ));
            click(&mut host, &format!("properties-{o}-executable"));
            assert!(host.run_until(
                PATIENCE,
                |_| fs::metadata(&todo).unwrap().permissions().mode() & 0o111 == 0
            ));
            resize(&mut host, (360.0, 760.0));
            assert!(
                exec_lbl(&host) == COMPACT
                    && find_a11y(&host.tree(), "check-box", FULL).is_some()
                    && find_a11y(&host.tree(), "check-box", COMPACT).is_none()
            );
            click(&mut host, &format!("properties-{o}-executable"));
            assert!(host.run_until(
                PATIENCE,
                |_| fs::metadata(&todo).unwrap().permissions().mode() & 0o111 != 0
            ));
            resize(&mut host, (1200.0, 800.0));

            let o = open_row(&mut host, &prog);
            let (x, y) = center(&mut host, &format!("properties-{o}-open"));
            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            host.runtime().frame(1.0 / 60.0);
            host.runtime().pointer_up(x, y);
            host.runtime().frame(1.0 / 60.0);
            assert!(
                !host.app().properties.open
                    && !host.app().has_queued_changes()
                    && host.run_until(PATIENCE, |h| find_a11y(
                        &h.tree(),
                        "dialog",
                        "Run this program?"
                    )
                    .is_some())
            );
            press(&mut host, Key::Escape, Mods::default());

            // Customizations, selectable Media/RAW metadata, live date_format, copy/pin/rename.
            let red = FolderColorValue::Preset(FolderColor::Red);
            host.runtime().update(|app, _| {
                shell::change_customization(app, |s| {
                    s.set_item_colors(std::slice::from_ref(&docs), Some(&red));
                    s.set_item_icon(&docs, Some("strata-terminal"));
                })
            });
            idle(&mut host);
            let hdr = |h: &Offscreen| match &h.app().properties.dialog {
                Some(Dialog::Single(s)) => s.header_icon.clone(),
                _ => panic!(),
            };
            let o = open_row(&mut host, &docs);
            assert!(
                hdr(&host).kind == EntryKind::Folder
                    && hdr(&host).color == crate::slots::color_of(&red)
                    && hdr(&host).glyph == Some(OwnedGlyph::Icon("strata-terminal".into()))
                    && host.elements().iter().any(|e| !e.exiting
                        && e.path.contains(&format!("/properties-{o}-dialog/"))
                        && e.key.as_deref() == Some(GLYPH))
            );
            host.runtime().update(|app, _| {
                shell::change_customization(app, |s| s.set_item_icon(&docs, Some("emoji:🚀")))
            });
            idle(&mut host);
            assert_eq!(hdr(&host).glyph, Some(OwnedGlyph::Emoji("🚀".into())));
            host.runtime().update(|app, _| {
                shell::change_customization(app, |s| s.clear_item_customization(&docs))
            });
            idle(&mut host);
            assert!(hdr(&host).color.is_none() && hdr(&host).glyph.is_none());

            let cmd = Mods {
                cmd: true,
                ..Mods::default()
            };
            for (sec, heading, exp) in [
                (
                    super::media::Section::Media(vec![("VIDEO CODEC", "h264".into())]),
                    "VIDEO CODEC",
                    "h264",
                ),
                (
                    super::media::Section::Raw(Box::new(raw_details::rows(&RawMetadata {
                        gps: Some((-12.5, -45.25)),
                        ..RawMetadata::default()
                    }))),
                    "GPS COORDINATES",
                    "-12.500000, -45.250000",
                ),
            ] {
                host.runtime().update(move |app, _| {
                    if let Some(Dialog::Single(s)) = app.properties.dialog.as_mut() {
                        s.media = sec;
                    }
                });
                idle(&mut host);
                let el = row_val(&host, heading);
                drag_sel(&mut host, &el);
                press(&mut host, Key::Command('c'), cmd);
                assert_eq!(board.text().as_deref().map(String::as_str), Some(exp));
            }
            let el = row_val(&host, "HIDDEN");
            drag_sel(&mut host, &el);
            assert_eq!(host.runtime().selected_text(), None);

            let smod = |h: &Offscreen| match &h.app().properties.dialog {
                Some(Dialog::Single(s)) => (s.modified_unix_seconds, s.modified.clone()),
                _ => panic!(),
            };
            assert!(host.run_until(PATIENCE, |h| smod(h).0.is_some()));
            let secs = smod(&host).0.unwrap();
            for f in [DateFormat::Iso8601, DateFormat::Relative] {
                host.runtime().update(move |app, tx| {
                    shell::saved(app).change(|s| s.date_format = f.as_str().into());
                    shell::sync_live_preferences(app, tx);
                });
                idle(&mut host);
                let exp = modified_date_for_seconds(secs, DateDisplay::Full);
                assert_eq!(
                    (
                        smod(&host).1.as_str(),
                        row_val(&host, "MODIFIED").label.as_deref()
                    ),
                    (exp.as_str(), Some(exp.as_str()))
                );
            }
            click(&mut host, &format!("properties-{o}-copy-path"));
            assert!(matches!(&host.app().properties.dialog, Some(Dialog::Single(s)) if s.copied));
            click(&mut host, &format!("properties-{o}-pin"));
            assert!(
                host.run_until(PATIENCE, |h| h.app().sidebar.pin_state(&doc_loc)
                    == PinState::Pinned)
            );
            press(&mut host, Key::Escape, Mods::default());
            set_date_format(DateFormat::Relative);
            assert!(!super::sync_date_format(host.app_mut()));

            let o = open_row(&mut host, &root.join("readme.md"));
            click(&mut host, &format!("properties-{o}-rename"));
            assert!(!host.app().properties.open && host.app().rename.state.has_keyboard());
            press(&mut host, Key::Escape, Mods::default());

            // Unreadable folder warning a11y + hover tooltip, and narrow viewport title truncation.
            let o = open_row(&mut host, &unread);
            assert!(host.run_until(
                PATIENCE,
                |h| matches!(&h.app().properties.dialog, Some(Dialog::Single(s)) if !s.spinning)
            ));
            if is_root {
                host.runtime().update(|app, _| {
                    if let Some(Dialog::Single(s)) = app.properties.dialog.as_mut() {
                        s.warning = Some("Unreadable.".into());
                    }
                });
                idle(&mut host);
            }
            let w1 = match &host.app().properties.dialog {
                Some(Dialog::Single(s)) => s.warning.clone().unwrap(),
                _ => panic!(),
            };
            let wk = format!("properties-{o}-warning");
            let node = host
                .runtime()
                .accessibility_tree()
                .nodes
                .into_iter()
                .find(|(_, n)| n.author_id() == Some(wk.as_str()))
                .map(|(_, n)| {
                    (
                        n.role(),
                        n.label().map(str::to_owned),
                        n.description().map(str::to_owned),
                    )
                });
            assert_eq!(node, Some((Role::Image, Some(w1.clone()), None)));
            let (x, y) = center(&mut host, &wk);
            host.runtime().pointer_move(x, y);
            host.runtime().frame(1.0 / 60.0);
            let d = host.runtime().help_delay + 0.1;
            host.runtime().frame(d);
            assert_eq!(
                host.runtime().help_tooltip().map(|(t, _)| t.to_owned()),
                Some(w1)
            );

            press(&mut host, Key::Escape, Mods::default());
            let o = open_row(&mut host, &long_f);
            resize(&mut host, (360.0, 320.0));
            let els = host.elements();
            let title = els
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(&format!("properties-{o}-title")))
                .unwrap();
            assert!(
                find_a11y(&host.tree(), "dialog", LONG).is_some()
                    && title.truncate
                    && title.text_cut
            );
        },
    );
}

#[test]
fn chooser_properties_hides_open_and_pin_and_blocks_premature_accept() {
    in_own_process(
        &format!("{MODULE}::chooser_properties_hides_open_and_pin_and_blocks_premature_accept"),
        &[],
        || {
            let folder = fixture();
            let pinned_dir = folder.path().join("pinned-folder");
            fs::create_dir(&pinned_dir).unwrap();
            let pinned_loc = Location::local(&pinned_dir);
            let bp = bookmarks::pinned_places_path();
            fs::create_dir_all(bp.parent().unwrap()).unwrap();
            fs::write(
                &bp,
                bookmarks::serialize_pinned_places(&[(pinned_loc.clone(), "pinned-folder".into())]),
            )
            .unwrap();

            let ui = UiThread::claim().unwrap();
            let chosen: Rc<RefCell<Option<Result<SelectedResult, PortalError>>>> =
                Rc::new(RefCell::new(None));
            let slot = chosen.clone();
            let req = ChooserRequest {
                token: "prop-chooser".into(),
                title: "Choose".into(),
                accept_label: "Open".into(),
                modal: true,
                parent: None,
                parent_size_hint: None,
                initial_directory: folder.path().to_path_buf(),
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
                startup::load_settings(),
                (
                    req,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(move |r| *slot.borrow_mut() = Some(r)),
                ),
            );
            let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
            open_fixture(&mut host, folder.path());

            let doc_loc = Location::local(folder.path().join("documents"));
            for (path, title) in [
                (folder.path().join("todo.txt"), "todo.txt"),
                (folder.path().join("documents"), "documents"),
                (pinned_dir, "pinned-folder"),
            ] {
                let o = open_row(&mut host, &path);
                let tree = host.tree();
                let dlg = find_a11y(&tree, "dialog", title).unwrap();
                assert!(
                    ["Open", "Pin", "Unpin"]
                        .iter()
                        .all(|b| find_a11y(dlg, "button", b).is_none())
                );
                assert!(host.elements().iter().all(|e| e.key.as_deref()
                    != Some(&format!("properties-{o}-open"))
                    && e.key.as_deref() != Some(&format!("properties-{o}-pin"))));
                host.runtime().update(|app, tx| {
                    actions::open_clicked(app, tx);
                    actions::pin_clicked(app);
                    actions::unpin_clicked(app);
                });
                idle(&mut host);
                assert!(host.app().properties.open && chosen.borrow().is_none());
            }
            assert!(
                host.app().sidebar.pin_state(&doc_loc) == PinState::Available
                    && host.app().sidebar.pin_state(&pinned_loc) == PinState::Pinned
            );
        },
    );
}

fn size_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (folder, file, bytes) in [("alpha", "a.bin", 400), ("beta", "b.bin", 600)] {
        fs::create_dir(root.path().join(folder)).unwrap();
        fs::write(root.path().join(folder).join(file), vec![1u8; bytes]).unwrap();
    }
    fs::write(root.path().join("notes.txt"), vec![3u8; 250]).unwrap();
    root
}
fn focus_view(h: &mut Offscreen) {
    h.runtime().update(|a, tx| {
        if let Some(view) = shell::view_focus(a) {
            tx.focus(view, true);
        }
    });
    idle(h);
}
fn enable_tenxer(h: &mut Offscreen) {
    h.runtime().update(|a, _| {
        shell::saved(a).change(|s| s.tenxer_mode = true);
        shell::live_keys(a).follow(shell::preferences(a));
    });
    idle(h);
}
fn type_keys(h: &mut Offscreen, keys: &str) {
    for key in keys.chars() {
        press(h, Key::Text(key.to_string()), Mods::default());
    }
}
fn wait_sized(h: &mut Offscreen) {
    assert!(h.run_until(PATIENCE, |h| {
        let state = &h.app().properties;
        state.open
            && match &state.dialog {
                Some(Dialog::Single(single)) => {
                    !single.spinning && single.drive_space != Some(DriveSpace::Pending)
                }
                Some(Dialog::Selection(selection)) => !selection.spinning,
                None => false,
            }
    }));
    idle(h);
}
fn shown_text(h: &Offscreen, key_end: &str) -> Option<String> {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref().is_some_and(|key| key.ends_with(key_end)))
        .and_then(|e| e.text)
}

#[test]
fn size_chord_opens_the_current_folder_with_free_space_when_nothing_is_filled() {
    hosted(
        MODULE,
        "size_chord_opens_the_current_folder_with_free_space_when_nothing_is_filled",
        |mut h| {
            let root = size_fixture();
            enable_tenxer(&mut h);
            open_fixture(&mut h, root.path());
            focus_view(&mut h);

            type_keys(&mut h, ";s");
            wait_sized(&mut h);
            let Some(Dialog::Single(single)) = &h.app().properties.dialog else {
                panic!("the current folder's Properties should be open");
            };
            assert_eq!(single.location, Location::local(root.path()));
            assert!(single.entry.is_none());
            assert_eq!(single.size, file_size(1250));
            let Some(DriveSpace::Known { total, available }) = single.drive_space else {
                panic!("the folder's drive should report its space");
            };
            assert!(total > 0);
            assert_eq!(row_val(&h, "FREE SPACE").text, Some(file_size(available)));
            assert!(h.elements().iter().any(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.ends_with("-capacity-bar"))
            }));
        },
    );
}

#[test]
fn size_chord_lists_each_filled_item_and_opens_a_lone_fill_as_itself() {
    hosted(
        MODULE,
        "size_chord_lists_each_filled_item_and_opens_a_lone_fill_as_itself",
        |mut h| {
            let root = size_fixture();
            enable_tenxer(&mut h);
            open_fixture(&mut h, root.path());
            focus_view(&mut h);

            // Space fills the row under the cursor and moves down.
            type_keys(&mut h, "   ;s");
            wait_sized(&mut h);
            let Some(Dialog::Selection(selection)) = &h.app().properties.dialog else {
                panic!("the filled items' Properties should be open");
            };
            assert_eq!(selection.size, file_size(1250));
            let sizes: Vec<_> = selection
                .items
                .iter()
                .map(|item| (item.name.as_str(), item.size))
                .collect();
            let known = |bytes| ItemSize::Known {
                bytes,
                truncated: false,
            };
            assert_eq!(
                sizes,
                [
                    ("alpha", known(400)),
                    ("beta", known(600)),
                    ("notes.txt", known(250)),
                ]
            );
            assert_eq!(shown_text(&h, "-item-1-size"), Some(file_size(600)));
            press(&mut h, Key::Escape, Mods::default());

            // Back at `alpha`: unfill it and `beta`, leaving only `notes.txt`.
            type_keys(&mut h, "kk  ;s");
            wait_sized(&mut h);
            let Some(Dialog::Single(single)) = &h.app().properties.dialog else {
                panic!("the one filled file's Properties should be open");
            };
            assert_eq!(single.name, "notes.txt");
            assert_eq!(single.size, file_size(250));
            assert_eq!(single.drive_space, None);
        },
    );
}

#[test]
fn size_command_runs_in_regular_mode_once_bound() {
    hosted(
        MODULE,
        "size_command_runs_in_regular_mode_once_bound",
        |mut h| {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join("only.bin"), vec![7u8; 512]).unwrap();
            open_fixture(&mut h, root.path());
            focus_view(&mut h);
            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.keymap.default.insert(
                        ACTIONS_SIZE.id().into(),
                        toml::Value::Array(vec![toml::Value::String("<Control><Alt>s".into())]),
                    );
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            idle(&mut h);

            // The load cursor on `only.bin` is not a selection.
            press(
                &mut h,
                Key::Text("s".into()),
                Mods {
                    ctrl: true,
                    alt: true,
                    ..Mods::default()
                },
            );
            wait_sized(&mut h);
            let Some(Dialog::Single(single)) = &h.app().properties.dialog else {
                panic!("the current folder's Properties should be open");
            };
            assert_eq!(single.location, Location::local(root.path()));
            assert_eq!(single.size, file_size(512));
        },
    );
}

#[test]
fn size_chord_in_recent_flashes_instead_of_opening() {
    hosted(
        MODULE,
        "size_chord_in_recent_flashes_instead_of_opening",
        |mut h| {
            let recent = Location::uri("recent:///");
            enable_tenxer(&mut h);
            h.app().open(recent.clone());
            assert!(h.run_until(PATIENCE, |h| {
                h.app().browser().location_at(0) == Some(recent.clone())
            }));
            idle(&mut h);
            focus_view(&mut h);

            type_keys(&mut h, ";s");
            assert!(!h.app().properties.open);
            let flash = all(&h.tree(), &|n| n["key"] == "footer-flash")
                .first()
                .map(|n| text(n, "name"));
            assert_eq!(flash.as_deref(), Some("Can’t calculate size here"));
        },
    );
}
