// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc};

use rune::{Key, Mods};
use strata_core::model::Location;
use strata_fs::app::BrowserEvent;

use crate::{
    clipboard, filter,
    host::offscreen::Offscreen,
    preview, shell,
    startup::{UiThread, load_settings},
    tenxer::{
        ChordKind, PromptKind,
        tests::{char_key, k, key, pill, tap},
    },
    test_support::{PATIENCE, hosted, in_own_process},
};

const MODULE: &str = "tenxer::preview_keys::tests";

fn mods(ctrl: bool, shift: bool) -> Mods {
    let mut m = Mods::default();
    (m.ctrl, m.cmd, m.shift) = (ctrl, ctrl, shift);
    m
}
fn focused(h: &Offscreen) -> Option<String> {
    h.elements()
        .into_iter()
        .find(|e| e.focused && !e.exiting)
        .and_then(|e| e.key)
}
fn has_el(h: &Offscreen, name: &str) -> bool {
    h.elements()
        .iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(name))
}
fn set_tenxer(h: &mut Offscreen, on: bool) {
    h.runtime().update(move |a, _| {
        shell::saved(a).change(|s| {
            s.tenxer_mode = on;
            s.single_click_previews = false;
        });
        shell::live_keys(a).follow(shell::preferences(a));
    });
    while h.turn() {}
}
fn wait_f(h: &mut Offscreen, name: &str) {
    assert!(
        h.run_until(PATIENCE, |h| focused(h).as_deref() == Some(name)),
        "want {name:?}"
    );
    while h.turn() {}
}
fn focus_el(h: &mut Offscreen, name: &str) {
    let owned = name.to_owned();
    h.runtime()
        .update(move |_, tx| tx.focus(owned.clone(), true));
    while h.turn() {}
    wait_f(h, name);
}
fn focus_code(h: &mut Offscreen) {
    k(h, "l");
    wait_f(h, "preview-code");
}
fn tiny_png() -> Vec<u8> {
    let mut b = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 128, 255, 255]))
        .write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png)
        .unwrap();
    b
}
fn open_dir(h: &mut Offscreen, dir: &Path) {
    h.app().open(Location::local(dir));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    h.runtime()
        .update(|a, tx| tx.focus(shell::view_focus(a).unwrap().to_owned(), true));
    while h.turn() {}
}
fn select_entry(h: &mut Offscreen, path: &Path) {
    let loc = Location::local(path);
    h.runtime().update(move |a, tx| {
        let id = shell::id_of(a, &loc);
        (shell::shown_view(a).unwrap().rows.select_only)(a, (0, id), tx);
    });
    while h.turn() {}
}
fn install_noop_text_handler() {
    let apps = std::path::PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("data"))
        .join("applications");
    let cfg = std::path::PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").expect("cfg"));
    std::fs::create_dir_all(&apps).expect("apps");
    std::fs::create_dir_all(&cfg).expect("cfg");
    std::fs::write(
        apps.join("strata-test-noop.desktop"),
        "[Desktop Entry]\nType=Application\nName=Noop\nExec=/bin/true %U\nMimeType=text/plain;\n",
    )
    .expect("desktop");
    std::fs::write(
        cfg.join("mimeapps.list"),
        "[Default Applications]\ntext/plain=strata-test-noop.desktop;\n",
    )
    .expect("mimeapps");
}

#[test]
fn preview_command_handoff_capability_routing_inputs_and_controls() {
    hosted(
        MODULE,
        "preview_command_handoff_capability_routing_inputs_and_controls",
        |mut h| {
            install_noop_text_handler();
            set_tenxer(&mut h, true);
            let dir = tempfile::tempdir().unwrap();
            let (alpha, pic, zip) = (
                dir.path().join("alpha.txt"),
                dir.path().join("pic.png"),
                dir.path().join("bundle.zip"),
            );
            std::fs::write(&alpha, "hello").unwrap();
            std::fs::write(dir.path().join(".secret.txt"), "s").unwrap();
            std::fs::write(&pic, tiny_png()).unwrap();
            std::fs::write(&zip, b"PK\x03\x04fixture").unwrap();
            open_dir(&mut h, dir.path());

            let opened: Rc<RefCell<Vec<Location>>> = Rc::default();
            let seen = opened.clone();
            h.app().browser().observe(move |ev| {
                if let BrowserEvent::OpenRequested { location } = ev {
                    seen.borrow_mut().push(location.clone());
                }
            });

            // 1. Code preview: `/` find + typing isolation, `g` PreviewTop, listing handoffs & preview buttons.
            select_entry(&mut h, &alpha);
            focus_code(&mut h);
            assert!(h.app().preview.is_enabled_for_test());
            k(&mut h, "/");
            assert!(h.run_until(PATIENCE, |h| preview::is_find_focused_for_test(h.app())));
            let h0 = h.app().browser().preferences().show_hidden;
            for ch in ["d", "y", "f", "/", ",", "g", "."] {
                k(&mut h, ch);
            }
            assert_eq!(preview::find_query_for_test(h.app()), "dyf/,g.");
            assert!(!has_el(&h, "delete-confirm-1-dialog"));
            key(&mut h, Key::Escape);
            wait_f(&mut h, "preview-code");

            k(&mut h, "g");
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
            key(&mut h, Key::Escape);

            k(&mut h, "d");
            assert!(h.run_until(PATIENCE, |h| has_el(h, "delete-confirm-1-dialog")));
            key(&mut h, Key::Escape);
            wait_f(&mut h, "columns");

            focus_code(&mut h);
            let alpha_id = shell::id_of(h.app(), &Location::local(&alpha));
            k(&mut h, "y");
            wait_f(&mut h, "columns");
            assert!(preview::is_open(h.app()) && clipboard::marks(h.app(), alpha_id).copied);

            for (ch, kind) in [
                ("r", PromptKind::Rename),
                ("f", PromptKind::Filter),
                ("s", PromptKind::Search),
            ] {
                focus_code(&mut h);
                k(&mut h, ch);
                assert_eq!(h.app().tenxer.prompt.kind(), Some(kind));
                key(&mut h, Key::Escape);
                wait_f(&mut h, "columns");
            }
            for (ch, kind, p) in [(",", ChordKind::Sort, ",-"), (";", ChordKind::Action, ";-")] {
                focus_code(&mut h);
                k(&mut h, ch);
                wait_f(&mut h, "columns");
                assert_eq!(
                    (h.app().tenxer.armed, pill(&h).as_deref()),
                    (Some(kind), Some(p))
                );
                key(&mut h, Key::Escape);
            }
            focus_code(&mut h);
            k(&mut h, ".");
            wait_f(&mut h, "columns");
            assert_eq!(h.app().browser().preferences().show_hidden, !h0);

            focus_code(&mut h);
            focus_el(&mut h, "preview-wrap");
            let w0 = shell::preferences(h.app()).preview_text_wrap;
            key(&mut h, Key::Enter);
            assert_eq!(shell::preferences(h.app()).preview_text_wrap, !w0);
            k(&mut h, ",");
            wait_f(&mut h, "columns");
            key(&mut h, Key::Escape);

            // 2. Message preview: `/` & `g` hand off; open button nav/trap/activation in 10xer & Default.
            h.runtime()
                .update(|a, tx| preview::show_message_for_test(a, false, tx));
            while h.turn() {}
            wait_f(&mut h, "preview-message");
            k(&mut h, "/");
            assert_eq!(h.app().tenxer.prompt.kind(), Some(PromptKind::Find));
            key(&mut h, Key::Escape);
            h.runtime()
                .update(|a, tx| preview::show_message_for_test(a, false, tx));
            while h.turn() {}
            wait_f(&mut h, "preview-message");
            k(&mut h, "g");
            wait_f(&mut h, "columns");
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::Go));
            key(&mut h, Key::Escape);

            for enter_k in [char_key("j"), Key::Down] {
                h.runtime()
                    .update(|a, tx| preview::show_message_body_for_test(a, true, tx));
                while h.turn() {}
                wait_f(&mut h, "preview-message");
                key(&mut h, enter_k);
                wait_f(&mut h, "preview-open-external");
            }
            for trap in [char_key("j"), char_key("k"), Key::Right] {
                key(&mut h, trap);
                assert_eq!(focused(&h).as_deref(), Some("preview-open-external"));
            }
            key(&mut h, Key::Enter);
            assert_eq!(opened.borrow().as_slice(), &[Location::local(&alpha)]);
            assert_eq!(focused(&h).as_deref(), Some("preview-open-external"));
            k(&mut h, " ");
            assert_eq!(
                opened.borrow().as_slice(),
                &[Location::local(&alpha), Location::local(&alpha)]
            );
            assert_eq!(focused(&h).as_deref(), Some("preview-open-external"));
            k(&mut h, "h");
            wait_f(&mut h, "columns");
            focus_el(&mut h, "preview-open-external");
            key(&mut h, Key::Left);
            wait_f(&mut h, "columns");

            set_tenxer(&mut h, false);
            h.runtime()
                .update(|a, tx| preview::show_message_body_for_test(a, true, tx));
            while h.turn() {}
            wait_f(&mut h, "preview-message");
            key(&mut h, Key::Down);
            wait_f(&mut h, "preview-open-external");
            key(&mut h, Key::Left);
            wait_f(&mut h, "columns");
            set_tenxer(&mut h, true);

            // 3. Image (non-searchable, non-top), Archive (top-capable), password & PDF inputs, close button.
            select_entry(&mut h, &pic);
            let png = tiny_png();
            h.runtime()
                .update(move |a, tx| preview::show_image_for_test(a, png.clone(), tx));
            while h.turn() {}
            focus_el(&mut h, "preview-image-picture");
            assert!(!preview::is_searchable(h.app()) && !preview::has_top(h.app()));

            select_entry(&mut h, &zip);
            h.runtime().update(preview::show_archive_for_test);
            while h.turn() {}
            focus_el(&mut h, "preview-archive");
            assert!(!preview::is_searchable(h.app()) && preview::has_top(h.app()));
            k(&mut h, "/");
            assert_eq!(h.app().tenxer.prompt.kind(), Some(PromptKind::Find));
            key(&mut h, Key::Escape);
            focus_el(&mut h, "preview-archive");
            k(&mut h, "g");
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
            key(&mut h, Key::Escape);

            h.runtime().update(preview::show_archive_prompt_for_test);
            while h.turn() {}
            wait_f(&mut h, "input");
            for ch in ["d", "y", "f", "/", ","] {
                k(&mut h, ch);
            }
            assert_eq!(
                preview::archive_prompt_text_for_test(h.app()),
                Some("dyf/,")
            );

            let png = tiny_png();
            h.runtime()
                .update(move |a, _| preview::show_pdf_for_test(a, &png));
            while h.turn() {}
            let pk = preview::pdf_page_input_key_for_test(h.app()).unwrap();
            focus_el(&mut h, &pk);
            for ch in ["d", "/", ","] {
                k(&mut h, ch);
            }
            assert_eq!(focused(&h).as_deref(), Some(pk.as_str()));
            assert!(!has_el(&h, "preview-find-field"));

            focus_el(&mut h, "preview-close");
            key(&mut h, Key::Enter);
            assert!(!preview::is_open(h.app()) && !h.app().preview.is_enabled_for_test());
        },
    );
}

#[test]
fn leaving_tenxer_from_preview_surfaces_settings_and_archive_edge_keys() {
    use strata_fs::services::{ArchiveDirectory, ArchiveNode, ArchivePreviewTree};

    hosted(
        MODULE,
        "leaving_tenxer_from_preview_surfaces_settings_and_archive_edge_keys",
        |mut h| {
            set_tenxer(&mut h, true);
            let dir = tempfile::tempdir().unwrap();
            let (alpha, zip) = (dir.path().join("alpha.txt"), dir.path().join("bundle.zip"));
            std::fs::write(&alpha, "hello\nsecond\n").unwrap();
            std::fs::write(&zip, b"PK\x03\x04fixture").unwrap();
            open_dir(&mut h, dir.path());

            let leave = |h: &mut Offscreen| {
                tap(h, Key::Command('m'), mods(true, true));
                wait_f(h, "columns");
                assert!(preview::is_open(h.app()) && !preview::owns_focus(h.app()));
            };

            // 1. Leaving 10xer from code, find, archive (sibling pref), password, and PDF.
            select_entry(&mut h, &alpha);
            focus_code(&mut h);
            leave(&mut h);

            set_tenxer(&mut h, true);
            focus_code(&mut h);
            k(&mut h, "/");
            assert!(h.run_until(PATIENCE, |h| preview::is_find_focused_for_test(h.app())));
            leave(&mut h);
            assert!(!preview::is_find_focused_for_test(h.app()));

            set_tenxer(&mut h, true);
            select_entry(&mut h, &zip);
            h.runtime().update(preview::show_archive_for_test);
            while h.turn() {}
            focus_el(&mut h, "preview-archive");
            h.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.tenxer_mode = false);
                shell::settle(a, tx);
            });
            while h.turn() {}
            wait_f(&mut h, "columns");

            set_tenxer(&mut h, true);
            h.runtime().update(preview::show_archive_prompt_for_test);
            while h.turn() {}
            wait_f(&mut h, "input");
            leave(&mut h);

            set_tenxer(&mut h, true);
            let png = tiny_png();
            h.runtime()
                .update(move |a, _| preview::show_pdf_for_test(a, &png));
            while h.turn() {}
            let pk = preview::pdf_page_input_key_for_test(h.app()).unwrap();
            focus_el(&mut h, &pk);
            leave(&mut h);

            // 2. Disabling 10xer from Settings keeps focus in Settings; Escape returns to listing.
            set_tenxer(&mut h, true);
            select_entry(&mut h, &alpha);
            focus_code(&mut h);
            let c = Mods {
                ctrl: true,
                ..Default::default()
            };
            tap(&mut h, char_key(","), c);
            focus_el(&mut h, "settings-switch-tenxer");
            k(&mut h, " ");
            assert!(!shell::preferences(h.app()).tenxer_mode);
            assert_eq!(focused(&h).as_deref(), Some("settings-switch-tenxer"));
            key(&mut h, Key::Escape);
            wait_f(&mut h, "columns");

            // 3. Archive tree `G`/`gg`, live-rebound first/last, and password input isolation.
            set_tenxer(&mut h, true);
            select_entry(&mut h, &zip);
            let tree = ArchivePreviewTree {
                root: ArchiveDirectory {
                    name: String::new(),
                    children: vec![
                        ArchiveNode::File {
                            name: "a.txt".into(),
                            size: 1,
                        },
                        ArchiveNode::File {
                            name: "top.txt".into(),
                            size: 3,
                        },
                    ],
                },
                file_count: 2,
            };
            h.runtime()
                .update(move |a, tx| preview::show_archive_tree_for_test(a, tree, tx));
            while h.turn() {}
            wait_f(&mut h, "preview-archive");
            let cur = |h: &Offscreen| preview::archive_cursor_name_for_test(h.app());
            tap(&mut h, char_key("G"), mods(false, true));
            assert_eq!(cur(&h).as_deref(), Some("top.txt"));
            k(&mut h, "g");
            k(&mut h, "g");
            assert_eq!(cur(&h).as_deref(), Some("a.txt"));

            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.keymap
                        .tenxer
                        .insert("first_item".into(), vec!["bracketleft".to_string()].into());
                    s.keymap
                        .tenxer
                        .insert("last_item".into(), vec!["bracketright".to_string()].into());
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            while h.turn() {}
            tap(&mut h, char_key("G"), mods(false, true));
            assert_eq!(cur(&h).as_deref(), Some("a.txt"));
            k(&mut h, "]");
            assert_eq!(cur(&h).as_deref(), Some("top.txt"));
            k(&mut h, "[");
            assert_eq!(cur(&h).as_deref(), Some("a.txt"));

            h.runtime().update(preview::show_archive_prompt_for_test);
            while h.turn() {}
            wait_f(&mut h, "input");
            tap(&mut h, char_key("G"), mods(false, true));
            k(&mut h, "[");
            k(&mut h, "]");
            assert_eq!(preview::archive_prompt_text_for_test(h.app()), Some("G[]"));
            key(&mut h, Key::Escape);
            assert!(!preview::is_open(h.app()));
        },
    );
}

#[test]
fn remapped_preview_keys_default_override_and_search_hit_activation() {
    in_own_process(
        &format!("{MODULE}::remapped_preview_keys_default_override_and_search_hit_activation"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            install_noop_text_handler();
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();

            // Remapped 10xer rename/context_menu hand off, default-table override F7 inert, Ctrl+H in place, Enter activates search hit.
            std::fs::write(
                &file,
                "tenxer_mode = true\nsingle_click_previews = false\n[keymap.default]\ntoggle_hidden_files = [\"<Control>h\", \"F7\"]\n[keymap.tenxer]\nrename = [\"w\"]\ncontext_menu = [\"F9\"]\n",
            )
            .unwrap();
            let mut h = Offscreen::new(ui, load_settings());
            let dir = tempfile::tempdir().unwrap();
            let alpha = dir.path().join("alpha.txt");
            std::fs::write(&alpha, "underlying").unwrap();
            open_dir(&mut h, dir.path());
            select_entry(&mut h, &alpha);

            focus_code(&mut h);
            let h0 = h.app().browser().preferences().show_hidden;
            key(&mut h, Key::Function(7));
            assert_eq!(h.app().browser().preferences().show_hidden, h0);
            tap(&mut h, Key::Command('h'), mods(true, false));
            assert_eq!(h.app().browser().preferences().show_hidden, !h0);
            assert_eq!(focused(&h).as_deref(), Some("preview-code"));
            k(&mut h, ".");
            wait_f(&mut h, "columns");
            assert_eq!(h.app().browser().preferences().show_hidden, h0);

            focus_code(&mut h);
            k(&mut h, "r");
            assert_eq!(h.app().tenxer.prompt.kind(), None);
            k(&mut h, "w");
            assert_eq!(h.app().tenxer.prompt.kind(), Some(PromptKind::Rename));
            key(&mut h, Key::Escape);
            wait_f(&mut h, "columns");

            focus_code(&mut h);
            key(&mut h, Key::Function(9));
            assert!(h.run_until(PATIENCE, |h| h.app().menu.state.is_open()));
            key(&mut h, Key::Escape);
            wait_f(&mut h, "columns");

            let sub = dir.path().join("sub");
            let target = sub.join("target.txt");
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(&target, "nested").unwrap();

            let opened: Rc<RefCell<Vec<Location>>> = Rc::default();
            let seen = opened.clone();
            h.app().browser().observe(move |ev| {
                if let BrowserEvent::OpenRequested { location } = ev {
                    seen.borrow_mut().push(location.clone());
                }
            });
            k(&mut h, "s");
            for ch in ["t", "a", "r", "g", "e", "t"] {
                k(&mut h, ch);
            }
            let tloc = Location::local(&target);
            assert!(h.run_until(PATIENCE, |h| {
                filter::results_shown(h.app())
                    && filter::targets::displayed_at(h.app(), 0)
                        .is_some_and(|e| e.len() == 1 && e[0].location == tloc)
            }));
            key(&mut h, Key::Enter);
            wait_f(&mut h, "columns");
            focus_code(&mut h);
            assert_eq!(
                preview::current_entry(h.app()).map(|e| &e.location),
                Some(&tloc)
            );
            key(&mut h, Key::Enter);
            assert!(h.run_until(PATIENCE, |_| !opened.borrow().is_empty()));
            assert_eq!(opened.borrow().as_slice(), &[tloc]);
        },
    );
}

#[test]
fn preview_go_chord_shows_sidebar_keycaps_and_clears_on_cancel_or_completion() {
    use strata_fs::services::{ArchiveDirectory, ArchiveNode, ArchivePreviewTree};

    hosted(
        MODULE,
        "preview_go_chord_shows_sidebar_keycaps_and_clears_on_cancel_or_completion",
        |mut h| {
            set_tenxer(&mut h, true);
            assert!(h.run_until(PATIENCE, |h| h.app().sidebar.is_started()));
            let dir = tempfile::tempdir().unwrap();
            let (alpha, zip) = (dir.path().join("alpha.txt"), dir.path().join("bundle.zip"));
            std::fs::write(&alpha, "hello\n").unwrap();
            std::fs::write(&zip, b"PK\x03\x04fixture").unwrap();
            open_dir(&mut h, dir.path());

            assert!(!h.app().sidebar.keycaps_shown());

            // 1. Code preview: `g` shows sidebar keycaps, Escape clears them and keeps preview focus.
            select_entry(&mut h, &alpha);
            focus_code(&mut h);
            k(&mut h, "g");
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
            assert!(h.app().sidebar.keycaps_shown());
            assert!(
                h.app()
                    .sidebar
                    .places()
                    .iter()
                    .any(|p| p.id == "home" && p.keycap.as_deref() == Some("h"))
            );
            key(&mut h, Key::Escape);
            assert_eq!(h.app().tenxer.armed, None);
            assert!(!h.app().sidebar.keycaps_shown());
            assert_eq!(focused(&h).as_deref(), Some("preview-code"));

            // Non-go chord does not enable sidebar keycaps.
            k(&mut h, ",");
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::Sort));
            assert!(!h.app().sidebar.keycaps_shown());
            key(&mut h, Key::Escape);

            // 2. Archive preview: `g` shows sidebar keycaps; `gg` jumps to top and clears them.
            select_entry(&mut h, &zip);
            let tree = ArchivePreviewTree {
                root: ArchiveDirectory {
                    name: String::new(),
                    children: vec![
                        ArchiveNode::File {
                            name: "a.txt".into(),
                            size: 1,
                        },
                        ArchiveNode::File {
                            name: "z.txt".into(),
                            size: 1,
                        },
                    ],
                },
                file_count: 2,
            };
            h.runtime()
                .update(move |a, tx| preview::show_archive_tree_for_test(a, tree, tx));
            while h.turn() {}
            wait_f(&mut h, "preview-archive");
            tap(&mut h, char_key("G"), mods(false, true));
            assert_eq!(
                preview::archive_cursor_name_for_test(h.app()).as_deref(),
                Some("z.txt")
            );
            k(&mut h, "g");
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
            assert!(h.app().sidebar.keycaps_shown());
            k(&mut h, "g");
            assert_eq!(h.app().tenxer.armed, None);
            assert!(!h.app().sidebar.keycaps_shown());
            assert_eq!(
                preview::archive_cursor_name_for_test(h.app()).as_deref(),
                Some("a.txt")
            );
            assert_eq!(focused(&h).as_deref(), Some("preview-archive"));

            // 3. Completing a sidebar go-chord (`g h`) from preview navigates, returns focus, and clears keycaps.
            k(&mut h, "h");
            wait_f(&mut h, "columns");
            select_entry(&mut h, &alpha);
            focus_code(&mut h);
            k(&mut h, "g");
            assert!(h.app().sidebar.keycaps_shown());
            k(&mut h, "h");
            wait_f(&mut h, "columns");
            assert_eq!(h.app().tenxer.armed, None);
            assert!(!h.app().sidebar.keycaps_shown());
            let home = Location::local(crate::launch::home_directory());
            assert!(
                h.run_until(PATIENCE, |h| h.app().browser().active_location()
                    == Some(home.clone()))
            );
        },
    );
}
