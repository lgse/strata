// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Key, KeyEvent, Modifier, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::keys::{Key as XkbKey, KeyPress, KeyPressParts, Modifiers, Typed};
use strata_fs::adapters::{FsOp, FsQuirks, Quirks};

use crate::{
    App, archive,
    host::offscreen::Offscreen,
    preview, shell,
    startup::{UiThread, load_settings},
    test_support::{
        PATIENCE, folder_of,
        held::HeldExtractions,
        hosted, hosted_after, in_own_process, send_key,
        view::{all, text},
    },
};

const MODULE: &str = "tenxer::tests";

fn mods(ctrl: bool, shift: bool) -> Mods {
    let mut m = Mods::default();
    (m.ctrl, m.cmd, m.shift) = (ctrl, ctrl, shift);
    m
}
pub(super) fn tap(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    while h.turn() {}
}
pub(super) fn k(h: &mut Offscreen, ch: &str) {
    tap(h, char_key(ch), Mods::default());
}
pub(super) fn key(h: &mut Offscreen, key: Key) {
    tap(h, key, Mods::default());
}
pub(super) fn char_key(ch: &str) -> Key {
    Key::Text(ch.to_owned())
}
pub(super) fn has_key(h: &Offscreen, key: &str) -> bool {
    !all(&h.tree(), &|n| n["key"] == key).is_empty()
}
pub(super) fn node_name(h: &Offscreen, key: &str) -> Option<String> {
    all(&h.tree(), &|n| n["key"] == key)
        .first()
        .map(|n| text(n, "name"))
}
pub(super) fn flash(h: &Offscreen) -> Option<String> {
    node_name(h, "footer-flash")
}
pub(super) fn pill(h: &Offscreen) -> Option<String> {
    node_name(h, "footer-chord-pill")
}
pub(super) fn wait_loc(h: &mut Offscreen, target: &Location) {
    let want = Some(target.clone());
    assert!(h.run_until(PATIENCE, |h| h.app().browser().active_location() == want));
    while h.turn() {}
}
pub(super) fn open_and_focus(h: &mut Offscreen) -> tempfile::TempDir {
    open_names_and_focus(h, &["alpha.txt", "beta.txt", "gamma.txt"])
}
pub(super) fn open_names_and_focus(h: &mut Offscreen, names: &[&str]) -> tempfile::TempDir {
    let folder = folder_of(names);
    h.app().open(Location::local(folder.path()));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    focus_listing(h);
    folder
}
pub(super) fn save_bookmark(letter: char, path: &std::path::Path) {
    glib::MainContext::default()
        .block_on(strata_fs::services::letter_bookmarks::set(
            letter,
            path.to_path_buf(),
        ))
        .expect("save bookmark");
}
pub(super) fn focus_listing(h: &mut Offscreen) {
    h.runtime().update(|a: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(a).expect("view").to_owned(), true);
    });
    while h.turn() {}
}
pub(super) fn wait_for_probe_completion(
    h: &mut Offscreen,
    target: &std::path::Path,
    gate: &strata_test_support::Gate,
) {
    let done = Rc::new(std::cell::Cell::new(false));
    let (flag, later, p) = (Rc::clone(&done), h.app().later(), target.to_path_buf());
    glib::MainContext::default().spawn_local(async move {
        let _ = strata_fs::adapters::probes::folder(&p).await;
        later.then(move |_, _| {
            flag.set(true);
            false
        });
    });
    gate.release();
    assert!(h.run_until(PATIENCE, |_| done.get()));
    while h.turn() {}
}
fn rect(h: &mut Offscreen, key: &str) -> [f32; 4] {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap()
        .target
}

#[test]
fn delete_explains_a_mixed_trash_and_local_selection() {
    use crate::test_support::{
        hosted_with_source,
        remote::{RemoteFileSource, remote_file_entry},
    };

    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing(
        "trash:///",
        vec![remote_file_entry(
            Location::uri("trash:///old.txt"),
            "old.txt",
        )],
    );
    hosted_with_source(
        MODULE,
        "delete_explains_a_mixed_trash_and_local_selection",
        move || Rc::new(source),
        |mut h| {
            h.runtime().update(|a, tx| super::set_mode(a, true, tx));
            let _local = open_and_focus(&mut h);
            k(&mut h, " ");
            let trash = Location::uri("trash:///");
            h.app().open(trash.clone());
            wait_loc(&mut h, &trash);
            focus_listing(&mut h);
            k(&mut h, " ");
            k(&mut h, "d");
            assert_eq!(
                flash(&h).as_deref(),
                Some("Some selected items are already in Trash")
            );
            assert!(all(&h.tree(), &|n| n["role"] == "dialog").is_empty());
        },
    );
}

#[test]
fn tenxer_toggle_chords_navigation_sidebar_and_revisit() {
    in_own_process(
        &format!("{MODULE}::tenxer_toggle_chords_navigation_sidebar_and_revisit"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();

            // 1. Columns: toggle, chords, ru layout, preview l/Right, sidebar, compress target.
            {
                let mut h = Offscreen::new(ui, load_settings());
                let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
                std::fs::write(home.join("a.txt"), "a").unwrap();
                let _folder = open_and_focus(&mut h);
                assert!(has_key(&h, "header-search") && !has_key(&h, "footer-tenxer"));

                tap(&mut h, Key::Command('m'), mods(true, true));
                assert!(
                    shell::preferences(h.app()).tenxer_mode
                        && !has_key(&h, "header-search")
                        && has_key(&h, "footer-tenxer")
                );
                h.app().browser().select(0, 0);
                while h.turn() {}
                k(&mut h, "v");
                assert_eq!(
                    node_name(&h, "footer-range").as_deref(),
                    Some("Visual select")
                );
                k(&mut h, "g");
                assert_eq!(pill(&h).as_deref(), Some("g-"));
                tap(&mut h, Key::Command('m'), mods(true, true));
                assert!(
                    !shell::preferences(h.app()).tenxer_mode
                        && !has_key(&h, "footer-chord-pill")
                        && !has_key(&h, "footer-range")
                );

                tap(&mut h, Key::Command('m'), mods(true, true));
                h.runtime()
                    .update(|a, _| shell::saved(a).change(|s| s.single_click_previews = false));
                h.app().browser().select(0, 2);
                while h.turn() {}
                k(&mut h, "g");
                let labels: Vec<&str> = h
                    .app()
                    .tenxer
                    .chord
                    .armed()
                    .unwrap()
                    .options
                    .iter()
                    .map(|o| o.label.as_str())
                    .collect();
                for want in ["First item", "Trash", "Network", "Pin / unpin folder"] {
                    assert!(labels.contains(&want));
                }
                k(&mut h, "g");
                assert_eq!(h.app().browser().focused_item().map(|(_, p, _)| p), Some(0));
                assert_eq!(h.app().browser().selected_positions(0), [2]);

                // Physical KeyJ typing Cyrillic 'о' moves cursor preserving selection.
                h.app().browser().select(0, 0);
                while h.turn() {}
                h.runtime().key_with(
                    KeyEvent {
                        key: char_key("о"),
                        mods: Mods::default(),
                    },
                    rune::PhysicalKeyCode::KeyJ,
                    Some('о'),
                );
                while h.turn() {}
                assert_eq!(h.app().browser().focused_item().map(|(_, p, _)| p), Some(1));
                assert_eq!(h.app().browser().selected_positions(0), [0]);

                // `l`/`Right` keeps preview open; `c n`, `; e`/`; E`/`; c`, `t n` + Ctrl+PageUp.
                k(&mut h, "l");
                assert!(preview::panel_pressed(h.app()));
                k(&mut h, "l");
                key(&mut h, Key::Right);
                assert!(has_key(&h, "preview-close"));
                focus_listing(&mut h);
                k(&mut h, "i");

                h.app().browser().select(0, 1);
                while h.turn() {}
                k(&mut h, "c");
                k(&mut h, "n");
                assert_eq!(crate::clipboard::fallback_text(h.app()), Some("beta.txt"));
                k(&mut h, ";");
                k(&mut h, "e");
                assert_eq!(flash(&h).as_deref(), Some("Not an archive"));
                k(&mut h, ";");
                k(&mut h, "c");
                assert!(has_key(&h, "compress-1-name"));
                key(&mut h, Key::Escape);

                k(&mut h, "t");
                k(&mut h, "n");
                assert_eq!(shell::tabs::tabs(h.app()).len(), 2);
                k(&mut h, "g");
                tap(&mut h, Key::PageUp, mods(true, false));
                assert!(pill(&h).is_none());

                // Sidebar: Escape clears selection, Ctrl+B swallowed, `g` focuses listing, `l` activates.
                assert!(h.run_until(PATIENCE, |h| has_key(h, "sidebar-place-home")));
                h.app().browser().select(0, 1);
                while h.turn() {}
                h.runtime()
                    .update(|_, tx| tx.focus("sidebar-place-home", true));
                while h.turn() {}
                key(&mut h, Key::Escape);
                assert!(h.app().browser().selected_positions(0).is_empty());
                tap(&mut h, Key::Command('b'), mods(true, false));
                assert!(shell::preferences(h.app()).sidebar_expanded);
                k(&mut h, "g");
                assert_eq!(pill(&h).as_deref(), Some("g-"));
                key(&mut h, Key::Escape);
                h.runtime()
                    .update(|_, tx| tx.focus("sidebar-place-home", true));
                while h.turn() {}
                k(&mut h, "l");
                wait_loc(&mut h, &Location::local(&home));
                assert!(h.app().browser().selected_positions(0).is_empty());

                // Compress chord targets keyboard-focused column over hovered column.
                let root = folder_of(&["root.txt"]);
                let child = root.path().join("sub");
                std::fs::create_dir(&child).unwrap();
                std::fs::write(child.join("nested.txt"), "nested").unwrap();
                h.app().open(Location::local(root.path()));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(0)
                        .is_some_and(|c| c.total == 2)
                }));
                while h.turn() {}
                focus_listing(&mut h);
                k(&mut h, "l");
                assert!(h.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .column_entry_counts(1)
                        .is_some_and(|c| c.total == 1)
                        && h.app().columns.active_depth() == 1
                }));
                h.runtime().update(|a, _| a.columns.hold_header(Some(0)));
                while h.turn() {}
                k(&mut h, ";");
                k(&mut h, "c");
                let tree = h.tree();
                let field = all(&tree, &|n| {
                    n["key"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("compress-") && s.ends_with("-name"))
                });
                assert_eq!(text(field[0], "value"), "nested.txt");
                key(&mut h, Key::Escape);
                assert_mirrored_column_enter(&mut h);
            }

            // 2. List revisit restores the Space selection alongside the cursor.
            {
                std::fs::write(
                    &file,
                    "browser_mode = \"list\"\ntenxer_mode = true\ntype_to_search = false\n",
                )
                .unwrap();
                let mut h = Offscreen::new(ui, load_settings());
                let root = tempfile::tempdir().unwrap();
                for name in ["aaa", "bbb"] {
                    let d = root.path().join("pictures").join(name);
                    std::fs::create_dir_all(&d).unwrap();
                    std::fs::write(d.join("inside.txt"), name).unwrap();
                }
                h.app().open(Location::local(root.path()));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().column_entry_counts(0).is_some()
                }));
                while h.turn() {}
                focus_listing(&mut h);
                let named = |h: &Offscreen| {
                    h.app()
                        .browser()
                        .focused_item()
                        .map(|(_, _, e)| e.display_name)
                };
                let pics = Location::local(root.path().join("pictures"));
                k(&mut h, "l");
                wait_loc(&mut h, &pics);
                k(&mut h, " ");
                assert_eq!(named(&h).as_deref(), Some("bbb"));
                k(&mut h, "h");
                assert!(h.run_until(PATIENCE, |h| named(h).as_deref() == Some("pictures")));
                k(&mut h, "l");
                wait_loc(&mut h, &pics);

                use crate::single::SinglePane;
                let app = h.app();
                let vcur = crate::list::List::single(app)
                    .pane
                    .collection()
                    .selection
                    .cursor();
                let bcur = app
                    .browser()
                    .focused_item()
                    .map(|(_, _, e)| shell::id_of(app, &e.location));
                assert_eq!(vcur, bcur);
                assert_eq!(named(&h).as_deref(), Some("aaa"));
                assert_eq!(app.browser().filled_entries(0)[0].display_name, "aaa");
                key(&mut h, Key::Escape);
                k(&mut h, "h");
                assert!(h.run_until(PATIENCE, |h| named(h).as_deref() == Some("pictures")));
                k(&mut h, "l");
                wait_loc(&mut h, &pics);
                assert!(h.app().browser().selection_is_load_cursor());
                tap(&mut h, Key::Command('1'), mods(true, false));
                assert!(h.app().browser().column_entry_counts(1).is_none());
            }
        },
    );
}

fn assert_mirrored_column_enter(h: &mut Offscreen) {
    let mirrored = folder_of(&["readme.txt"]);
    let items = mirrored.path().join("items");
    std::fs::create_dir(&items).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(items.join(name), name).unwrap();
    }
    h.app().open(Location::local(mirrored.path()));
    assert!(h.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|c| c.total == 2)
    }));
    while h.turn() {}
    focus_listing(h);
    let focused_name = |h: &Offscreen| {
        h.app()
            .browser()
            .focused_item()
            .map(|(_, _, e)| e.display_name)
    };
    let mirror_child = |h: &mut Offscreen| {
        k(h, "j");
        k(h, "k");
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().active_depth() == Some(0)
                && h.app()
                    .browser()
                    .column_entry_counts(1)
                    .is_some_and(|c| c.total == 3)
                && h.app().browser().selected_positions(1).is_empty()
        }));
        while h.turn() {}
    };
    let mut selected = false;
    for enter_key in [
        Key::Text("l".into()),
        Key::Right,
        Key::Enter,
        Key::Text("o".into()),
    ] {
        mirror_child(h);
        key(h, enter_key);
        assert!(h.run_until(PATIENCE, |h| {
            h.app().columns.active_depth() == 1 && focused_name(h).as_deref() == Some("a.txt")
        }));
        assert_eq!(h.app().browser().selection_is_load_cursor(), !selected);
        let before = if selected { vec![1] } else { vec![] };
        assert_eq!(h.app().browser().filled_entries(1).len(), before.len());
        k(h, "j");
        assert_eq!(focused_name(h).as_deref(), Some("b.txt"));
        assert_eq!(h.app().browser().selected_positions(1), before);
        assert!(!h.app().browser().selection_is_load_cursor());
        k(h, " ");
        assert_eq!(focused_name(h).as_deref(), Some("c.txt"));
        selected = !selected;
        let after = if selected { vec![1] } else { vec![] };
        assert_eq!(h.app().browser().selected_positions(1), after);
        k(h, "h");
        assert!(h.run_until(PATIENCE, |h| {
            h.app().columns.active_depth() == 0 && h.app().browser().location_at(1).is_none()
        }));
    }
    mirror_child(h);
    k(h, "l");
    assert!(h.run_until(PATIENCE, |h| h.app().columns.active_depth() == 1));
    k(h, " ");
    assert_eq!(focused_name(h).as_deref(), Some("b.txt"));
    assert_eq!(h.app().browser().selected_positions(1), [0]);
    key(h, Key::Escape);

    k(h, "h");
    for enter_key in ["l", "o"] {
        assert!(h.run_until(PATIENCE, |h| h.app().columns.active_depth() == 0));
        mirror_child(h);
        k(h, "v");
        assert!(super::active_range(h.app()).is_some());
        k(h, enter_key);
        assert!(h.run_until(PATIENCE, |h| h.app().columns.active_depth() == 1));
        k(h, "h");
        assert!(h.run_until(PATIENCE, |h| h.app().columns.active_depth() == 0));
        assert!(super::active_range(h.app()).is_none());
        key(h, Key::Escape);
    }
}

#[test]
fn tenxer_bookmarks_pending_jump_and_viewport_containment() {
    hosted(
        MODULE,
        "tenxer_bookmarks_pending_jump_and_viewport_containment",
        |mut h| {
            h.runtime()
                .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = true));
            let origin = open_and_focus(&mut h);
            let second = folder_of(&["other.txt"]);
            assert!(h.run_until(PATIENCE, |h| has_key(h, "sidebar-place-home")));

            // 1. 640x480 @ 33px: footer & single-col `g` panel stay inside viewport.
            k(&mut h, "g");
            h.runtime().update(|a, tx| {
                shell::saved(a)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(33));
                shell::follow_look_tx(a, tx);
            });
            h.runtime().set_viewport((640.0, 480.0), 1.0);
            while h.turn() {}
            let (footer, panel) = (rect(&mut h, "footer"), rect(&mut h, "footer-chord-panel"));
            assert!(footer[0] >= -0.5 && footer[0] + footer[2] <= 640.5);
            assert!(
                panel[0] >= -0.5 && panel[0] + panel[2] <= 640.5 && panel[1] + panel[3] <= 480.5
            );
            h.runtime().update(|a, tx| {
                shell::saved(a)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::default());
                shell::follow_look_tx(a, tx);
            });
            h.runtime().set_viewport((1200.0, 760.0), 1.0);
            key(&mut h, Key::Escape);

            // 2. `m a`/`' a` save & jump; pending jump cancels on focus loss & completes when kept.
            k(&mut h, "m");
            k(&mut h, "a");
            assert!(h.run_until(PATIENCE, |h| flash(h).as_deref()
                == Some("Saved bookmark a")));
            h.app().open(Location::local(second.path()));
            wait_loc(&mut h, &Location::local(second.path()));
            k(&mut h, "'");
            k(&mut h, "a");
            wait_loc(&mut h, &Location::local(origin.path()));

            let tree = tempfile::tempdir().unwrap();
            let target = tree.path().join("target");
            std::fs::create_dir(&target).unwrap();
            save_bookmark('a', &target);

            for loss in ["sidebar", "location"] {
                focus_listing(&mut h);
                let gate = strata_test_support::Gate::default();
                let _q = FsQuirks::install(
                    tree.path(),
                    Quirks {
                        before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                        ..Quirks::default()
                    },
                );
                let gen0 = h.app().browser().navigation_generation();
                k(&mut h, "'");
                k(&mut h, "a");
                assert!(h.run_until(PATIENCE, |_| gate.reached()));
                if loss == "sidebar" {
                    h.runtime()
                        .update(|_, tx| tx.focus("sidebar-place-home", true));
                } else {
                    let r = rect(&mut h, "location-crumbs-space");
                    let (cx, cy) = (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
                    h.runtime().pointer_down(cx, cy);
                    while h.turn() {}
                    h.runtime().pointer_up(cx, cy);
                }
                while h.turn() {}
                assert!(!h.app().tenxer.bookmark_pending);
                focus_listing(&mut h);
                wait_for_probe_completion(&mut h, &target, &gate);
                assert_eq!(h.app().browser().navigation_generation(), gen0);
            }

            focus_listing(&mut h);
            let gate = strata_test_support::Gate::default();
            let _q = FsQuirks::install(
                tree.path(),
                Quirks {
                    before: vec![(FsOp::FolderStamp, "target", 0, gate.racer())],
                    ..Quirks::default()
                },
            );
            k(&mut h, "'");
            k(&mut h, "a");
            assert!(h.run_until(PATIENCE, |_| gate.reached()));
            gate.release();
            wait_loc(&mut h, &Location::local(&target));
            assert!(!h.app().tenxer.bookmark_pending);
        },
    );
}

#[test]
fn tenxer_numbered_actions_extract_and_void_keys() {
    let ran = || strata_core::storage::config_directory().join("ran.txt");
    hosted_after(
        MODULE,
        "tenxer_numbered_actions_extract_and_void_keys",
        move || {
            let dir = strata_core::storage::config_directory().join("actions/record");
            std::fs::create_dir_all(&dir).unwrap();
            let body = format!(
                "schema_version = 1\nid = \"record\"\nname = \"Record\"\nmenu = \"top\"\n\
                 [when]\nextensions = [\"txt\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\n\
                 args = [\"-c\", \"printf '%s\\\\n' \\\"$@\\\" >> '{}'\", \"sh\", \"{{paths}}\"]\n",
                ran().display()
            );
            std::fs::write(dir.join("action.toml"), body).unwrap();
        },
        move |mut h| {
            h.runtime()
                .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = true));
            let folder = open_names_and_focus(
                &mut h,
                &["a.zip", "b.zip", "c.tar.xz", "alpha.txt", "beta.txt"],
            );
            let sel = |h: &mut Offscreen, names: &[&str]| {
                assert!(h.app().browser().select_entries_by_name_at(
                    0,
                    &names.iter().map(|s| (*s).into()).collect::<Vec<_>>()
                ));
                while h.turn() {}
            };

            // 1. Extract chords: mixed refuses, multi `; E` refuses, multi `; e` starts batch (1, 2).
            let held = Rc::new(HeldExtractions::default());
            h.app().browser().set_operation_provider(held.clone());
            sel(&mut h, &["a.zip", "alpha.txt"]);
            k(&mut h, ";");
            k(&mut h, "e");
            assert_eq!(flash(&h).as_deref(), Some("Can’t extract these items"));
            sel(&mut h, &["a.zip", "c.tar.xz"]);
            k(&mut h, ";");
            tap(&mut h, char_key("E"), mods(false, true));
            assert_eq!(flash(&h).as_deref(), Some("Extract one archive at a time"));
            assert_eq!(held.asked(), 0);
            k(&mut h, ";");
            k(&mut h, "e");
            assert_eq!(held.asked(), 1);
            assert_eq!(
                archive::batch_position(h.app(), shell::tabs::shown_tab(h.app())),
                Some((1, 2))
            );

            // 2. Void & modifier keys preserve armed chords; real text & VoidSymbol+Char cancel.
            h.runtime().update(|a, _| a.tenxer.flash.clear());
            h.app().browser().select(0, 2);
            while h.turn() {}
            k(&mut h, "g");
            for ig in [
                Key::Modifier {
                    modifier: Modifier::Fn,
                    pressed: true,
                },
                Key::Function(25),
                Key::Text(String::new()),
            ] {
                key(&mut h, ig);
                assert_eq!((pill(&h).as_deref(), flash(&h)), (Some("g-"), None));
            }
            k(&mut h, "g");
            assert_eq!(h.app().browser().focused_item().map(|(_, p, _)| p), Some(0));

            k(&mut h, "g");
            k(&mut h, "z");
            assert_eq!(
                (pill(&h), flash(&h).as_deref()),
                (None, Some("Unknown chord"))
            );
            h.runtime().update(|a, _| a.tenxer.flash.clear());
            while h.turn() {}
            k(&mut h, "g");
            let kp = |key, typed| {
                KeyPress::from_parts(KeyPressParts {
                    key,
                    modifiers: Modifiers::empty(),
                    held: Modifiers::empty(),
                    typed,
                    digit: None,
                    fallback: false,
                })
            };
            h.runtime().update(|app, tx| {
                assert_eq!(
                    super::chords::handle_armed_chord(
                        app,
                        &kp(XkbKey::VoidSymbol, Typed::Nothing),
                        tx
                    ),
                    crate::commands::Outcome::Declined
                );
                assert_eq!(app.tenxer.armed, Some(super::ChordKind::Go));
                assert_eq!(
                    super::chords::handle_armed_chord(
                        app,
                        &kp(XkbKey::VoidSymbol, Typed::Character('é')),
                        tx
                    ),
                    crate::commands::Outcome::Ran
                );
                assert_eq!(app.tenxer.armed, None);
            });
            while h.turn() {}
            assert_eq!(flash(&h).as_deref(), Some("Unknown chord"));

            // 3. Numbered actions: selection change aborts, missing slot flashes, valid slot runs.
            sel(&mut h, &["alpha.txt"]);
            k(&mut h, ";");
            sel(&mut h, &["beta.txt"]);
            k(&mut h, "1");
            assert_eq!(flash(&h).as_deref(), Some("Selection changed"));
            k(&mut h, ";");
            k(&mut h, "2");
            assert_eq!(flash(&h).as_deref(), Some("No action 2"));
            assert!(!ran().exists());
            k(&mut h, ";");
            k(&mut h, "1");
            assert!(h.run_until(PATIENCE, |_| ran().exists()));
            assert_eq!(
                std::fs::read_to_string(ran()).unwrap(),
                format!("{}\n", folder.path().join("beta.txt").display())
            );
        },
    );
}
