// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc};

use rune::{Key, Mods, Tx};
use strata_core::model::Location;
use strata_fs::app::BrowserEvent;

use crate::{
    App, clipboard, filter,
    host::offscreen::Offscreen,
    preview, shell,
    tenxer::{
        ChordKind, PromptKind,
        tests::{char_key, node_name, open_names_and_focus, tap},
    },
    test_support::{PATIENCE, hosted, hosted_after},
};

const MODULE: &str = "tenxer::preview_keys::tests";

fn focused_key(host: &Offscreen) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|el| el.focused && !el.exiting)
        .and_then(|el| el.key)
}

fn has_el(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn enable_tenxer(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = true;
            settings.single_click_previews = false;
        });
        shell::live_keys(app).follow(shell::preferences(app));
    });
    while host.turn() {}
}

fn wait_focused(host: &mut Offscreen, key: &str) {
    let landed = host.run_until(PATIENCE, |h| focused_key(h).as_deref() == Some(key));
    assert!(
        landed,
        "expected focus on {key:?}, got {:?}",
        focused_key(host)
    );
    while host.turn() {}
}

fn focus_element(host: &mut Offscreen, key: &str) {
    let key_owned = key.to_owned();
    host.runtime().update(move |_: &mut App, tx: &mut Tx| {
        tx.focus(key_owned.clone(), true);
    });
    while host.turn() {}
    wait_focused(host, key);
}

fn focus_preview_via_l(host: &mut Offscreen, expected_focus: &str) {
    tap(host, char_key("l"), Mods::default());
    wait_focused(host, expected_focus);
}

fn tiny_png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 128, 255, 255]));
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .expect("encode png");
    bytes
}

fn open_folder_with_files(host: &mut Offscreen, folder: &Path) {
    host.app().open(Location::local(folder));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
}

fn select_entry(host: &mut Offscreen, path: &Path) {
    let loc = Location::local(path);
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        let id = shell::id_of(app, &loc);
        let view = shell::shown_view(app).expect("a view");
        (view.rows.select_only)(app, (0, id), tx);
    });
    while host.turn() {}
}

#[test]
fn focused_code_preview_hands_listing_commands_back_and_keeps_preview_open() {
    hosted(
        MODULE,
        "focused_code_preview_hands_listing_commands_back_and_keeps_preview_open",
        |mut host| {
            enable_tenxer(&mut host);
            let folder = open_names_and_focus(&mut host, &["alpha.txt", "beta.txt", ".secret.txt"]);
            select_entry(&mut host, &folder.path().join("alpha.txt"));

            focus_preview_via_l(&mut host, "preview-code");
            assert!(preview::is_open(host.app()));

            // Searchable code preview keeps `/` for Preview Find and `g` for PreviewTop.
            tap(&mut host, char_key("/"), Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| preview::is_find_focused_for_test(h.app())),
                "/ on searchable code preview focuses Preview Find"
            );
            assert_eq!(host.app().tenxer.prompt.kind(), None);
            tap(&mut host, Key::Escape, Mods::default());
            wait_focused(&mut host, "preview-code");

            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(host.app().tenxer.armed, Some(ChordKind::PreviewTop));
            assert_eq!(focused_key(&host).as_deref(), Some("preview-code"));
            tap(&mut host, Key::Escape, Mods::default());

            // `d` opens delete confirmation while keeping the preview open.
            tap(&mut host, char_key("d"), Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| has_el(h, "delete-confirm-1-dialog")),
                "d from focused preview opens delete confirmation"
            );
            assert!(preview::is_open(host.app()));
            tap(&mut host, Key::Escape, Mods::default());
            wait_focused(&mut host, "columns");

            // `y` yanks the file, returns focus to the listing, and keeps the preview open.
            focus_preview_via_l(&mut host, "preview-code");
            let alpha_id = shell::id_of(
                host.app(),
                &Location::local(folder.path().join("alpha.txt")),
            );
            tap(&mut host, char_key("y"), Mods::default());
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(
                clipboard::marks(host.app(), alpha_id).copied,
                "y from focused preview yanks the focused file"
            );

            // `r`, `f`, and `s` open their footer prompts while keeping the preview open.
            for (key, expected) in [
                ("r", PromptKind::Rename),
                ("f", PromptKind::Filter),
                ("s", PromptKind::Search),
            ] {
                focus_preview_via_l(&mut host, "preview-code");
                tap(&mut host, char_key(key), Mods::default());
                assert_eq!(
                    host.app().tenxer.prompt.kind(),
                    Some(expected),
                    "{key} from focused preview opens {expected:?}"
                );
                assert!(preview::is_open(host.app()));
                wait_focused(&mut host, "prompt-field");
                tap(&mut host, Key::Escape, Mods::default());
                wait_focused(&mut host, "columns");
            }

            // `,` and `;` return focus to the listing and arm their chords while keeping preview open.
            for (key, expected, pill) in
                [(",", ChordKind::Sort, ",-"), (";", ChordKind::Action, ";-")]
            {
                focus_preview_via_l(&mut host, "preview-code");
                tap(&mut host, char_key(key), Mods::default());
                wait_focused(&mut host, "columns");
                assert_eq!(host.app().tenxer.armed, Some(expected));
                assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some(pill));
                assert!(preview::is_open(host.app()));
                tap(&mut host, Key::Escape, Mods::default());
            }

            // `O` hands off to Open With while keeping the preview open.
            focus_preview_via_l(&mut host, "preview-code");
            tap(
                &mut host,
                char_key("O"),
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().open_with.is_open() || node_name(h, "footer-flash").is_some()
                }),
                "O from focused preview invokes Open With"
            );
            assert!(preview::is_open(host.app()));
            if host.app().open_with.is_open() {
                tap(&mut host, Key::Escape, Mods::default());
            }
            wait_focused(&mut host, "columns");

            // `.` toggles hidden files, returns focus to the listing, and keeps preview open.
            let hidden_before = host.app().browser().preferences().show_hidden;
            focus_preview_via_l(&mut host, "preview-code");
            tap(&mut host, char_key("."), Mods::default());
            wait_focused(&mut host, "columns");
            assert_eq!(
                host.app().browser().preferences().show_hidden,
                !hidden_before
            );
            assert!(preview::is_open(host.app()));
        },
    );
}

#[test]
fn focused_image_and_archive_previews_route_slash_and_g_by_capability() {
    hosted(
        MODULE,
        "focused_image_and_archive_previews_route_slash_and_g_by_capability",
        |mut host| {
            enable_tenxer(&mut host);
            let folder = tempfile::tempdir().expect("tempdir");
            std::fs::write(folder.path().join("alpha.txt"), "hello").expect("write text");
            std::fs::write(folder.path().join("pic.png"), tiny_png()).expect("write png");
            std::fs::write(folder.path().join("bundle.zip"), b"PK\x03\x04fixture")
                .expect("write zip");
            open_folder_with_files(&mut host, folder.path());

            // Select pic.png and show its image preview.
            let pic_loc = Location::local(folder.path().join("pic.png"));
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let id = shell::id_of(app, &pic_loc);
                let view = shell::shown_view(app).expect("a view");
                (view.rows.select_only)(app, (0, id), tx);
            });
            while host.turn() {}
            let png = tiny_png();
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                preview::show_image_for_test(app, png.clone(), tx);
            });
            while host.turn() {}
            focus_element(&mut host, "preview-image-picture");
            assert!(!preview::is_searchable(host.app()));
            assert!(!preview::has_top(host.app()));

            // `/` on a focused image preview hands off to listing `find ›` and keeps preview open.
            tap(&mut host, char_key("/"), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Find));
            wait_focused(&mut host, "prompt-field");
            assert!(preview::is_open(host.app()));
            tap(&mut host, Key::Escape, Mods::default());
            wait_focused(&mut host, "columns");

            // `g` on a focused image preview hands off to listing `Go` chord and keeps preview open.
            focus_element(&mut host, "preview-image-picture");
            tap(&mut host, char_key("g"), Mods::default());
            wait_focused(&mut host, "columns");
            assert_eq!(host.app().tenxer.armed, Some(ChordKind::Go));
            assert_eq!(node_name(&host, "footer-chord-pill").as_deref(), Some("g-"));
            assert!(preview::is_open(host.app()));
            tap(&mut host, Key::Escape, Mods::default());

            // Select bundle.zip: non-searchable (`/` -> listing find), but top-capable (`g` -> PreviewTop).
            let zip_loc = Location::local(folder.path().join("bundle.zip"));
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let id = shell::id_of(app, &zip_loc);
                let view = shell::shown_view(app).expect("a view");
                (view.rows.select_only)(app, (0, id), tx);
            });
            while host.turn() {}
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_archive_for_test(app, tx);
            });
            while host.turn() {}
            focus_element(&mut host, "preview-archive");
            assert!(!preview::is_searchable(host.app()));
            assert!(preview::has_top(host.app()));

            tap(&mut host, char_key("/"), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Find));
            wait_focused(&mut host, "prompt-field");
            assert!(preview::is_open(host.app()));
            tap(&mut host, Key::Escape, Mods::default());
            wait_focused(&mut host, "columns");

            focus_element(&mut host, "preview-archive");
            tap(&mut host, char_key("g"), Mods::default());
            assert_eq!(host.app().tenxer.armed, Some(ChordKind::PreviewTop));
            assert_eq!(focused_key(&host).as_deref(), Some("preview-archive"));
            tap(&mut host, Key::Escape, Mods::default());

            tap(&mut host, char_key("f"), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Filter));
            wait_focused(&mut host, "prompt-field");
            assert!(preview::is_open(host.app()));
        },
    );
}

#[test]
fn focused_message_preview_routes_slash_and_g_to_listing() {
    hosted(
        MODULE,
        "focused_message_preview_routes_slash_and_g_to_listing",
        |mut host| {
            enable_tenxer(&mut host);
            let _folder = open_names_and_focus(&mut host, &["alpha.txt", "beta.txt"]);
            host.app().browser().select(0, 0);
            while host.turn() {}

            focus_preview_via_l(&mut host, "preview-code");
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_message_for_test(app, false, tx);
            });
            while host.turn() {}
            wait_focused(&mut host, "preview-message");

            tap(&mut host, char_key("/"), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Find));
            wait_focused(&mut host, "prompt-field");
            assert!(preview::is_open(host.app()));
            tap(&mut host, Key::Escape, Mods::default());
            wait_focused(&mut host, "columns");

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_message_for_test(app, false, tx);
            });
            while host.turn() {}
            wait_focused(&mut host, "preview-message");

            tap(&mut host, char_key("g"), Mods::default());
            wait_focused(&mut host, "columns");
            assert_eq!(host.app().tenxer.armed, Some(ChordKind::Go));
            assert!(preview::is_open(host.app()));
        },
    );
}

#[test]
fn preview_text_inputs_isolate_typing_from_listing_handoff() {
    hosted(
        MODULE,
        "preview_text_inputs_isolate_typing_from_listing_handoff",
        |mut host| {
            enable_tenxer(&mut host);
            let _folder = open_names_and_focus(&mut host, &["alpha.txt", "beta.txt"]);
            host.app().browser().select(0, 0);
            while host.turn() {}

            // 1. Preview Find field keeps all listing-command characters.
            focus_preview_via_l(&mut host, "preview-code");
            tap(&mut host, char_key("/"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| preview::is_find_focused_for_test(h.app())));

            let hidden_before = host.app().browser().preferences().show_hidden;
            for ch in ["d", "y", "f", "/", ",", "g", "."] {
                tap(&mut host, char_key(ch), Mods::default());
            }
            assert_eq!(preview::find_query_for_test(host.app()), "dyf/,g.");
            assert!(preview::is_find_focused_for_test(host.app()));
            assert!(!has_el(&host, "delete-confirm-1-dialog"));
            assert_eq!(host.app().tenxer.prompt.kind(), None);
            assert_eq!(host.app().tenxer.armed, None);
            assert_eq!(
                host.app().browser().preferences().show_hidden,
                hidden_before
            );

            // 2. Archive password input keeps all listing-command characters.
            tap(&mut host, Key::Escape, Mods::default());
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_archive_prompt_for_test(app, tx);
            });
            while host.turn() {}
            wait_focused(&mut host, "input");

            for ch in ["d", "y", "f", "/", ","] {
                tap(&mut host, char_key(ch), Mods::default());
            }
            assert_eq!(
                preview::archive_prompt_text_for_test(host.app()),
                Some("dyf/,")
            );
            assert_eq!(focused_key(&host).as_deref(), Some("input"));
            assert!(!has_el(&host, "delete-confirm-1-dialog"));
            assert_eq!(host.app().tenxer.prompt.kind(), None);
            assert_eq!(host.app().tenxer.armed, None);

            // 3. PDF page-number input keeps typing and never hands off or opens Preview Find on `/`.
            let png = tiny_png();
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                preview::show_pdf_for_test(app, &png);
            });
            while host.turn() {}
            let page_key =
                preview::pdf_page_input_key_for_test(host.app()).expect("pdf page input key");
            focus_element(&mut host, &page_key);

            for ch in ["d", "y", "f", "/", ","] {
                tap(&mut host, char_key(ch), Mods::default());
            }
            assert_eq!(focused_key(&host).as_deref(), Some(page_key.as_str()));
            assert!(!has_el(&host, "preview-find-field"));
            assert!(!has_el(&host, "delete-confirm-1-dialog"));
            assert_eq!(host.app().tenxer.prompt.kind(), None);
            assert_eq!(host.app().tenxer.armed, None);
        },
    );
}

#[test]
fn focused_preview_control_button_keeps_enter_while_handing_other_listing_verbs() {
    hosted(
        MODULE,
        "focused_preview_control_button_keeps_enter_while_handing_other_listing_verbs",
        |mut host| {
            enable_tenxer(&mut host);
            let _folder = open_names_and_focus(&mut host, &["alpha.txt", "beta.txt"]);
            host.app().browser().select(0, 0);
            while host.turn() {}

            focus_preview_via_l(&mut host, "preview-code");
            focus_element(&mut host, "preview-wrap");

            let wrap_before = shell::preferences(host.app()).preview_text_wrap;
            tap(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                shell::preferences(host.app()).preview_text_wrap,
                !wrap_before,
                "Enter activates the focused preview-wrap button instead of handing off"
            );
            assert_eq!(focused_key(&host).as_deref(), Some("preview-wrap"));

            // Other listing verbs still hand off from a focused preview control.
            tap(&mut host, char_key(","), Mods::default());
            wait_focused(&mut host, "columns");
            assert_eq!(host.app().tenxer.armed, Some(ChordKind::Sort));
            assert!(preview::is_open(host.app()));
            tap(&mut host, Key::Escape, Mods::default());

            // Enter on preview-close activates Close rather than opening the listing file.
            focus_element(&mut host, "preview-close");
            tap(&mut host, Key::Enter, Mods::default());
            assert!(
                !preview::is_open(host.app()),
                "Enter activates the focused preview-close button"
            );
        },
    );
}

#[test]
fn remapped_tenxer_listing_command_hands_off_from_focused_preview() {
    hosted_after(
        MODULE,
        "remapped_tenxer_listing_command_hands_off_from_focused_preview",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("settings dir")).expect("create dir");
            let saved = concat!(
                "tenxer_mode = true\n",
                "single_click_previews = false\n",
                "[keymap.tenxer]\n",
                "rename = [\"w\"]\n",
                "context_menu = [\"F9\"]\n",
            );
            std::fs::write(file, saved).expect("write settings");
        },
        |mut host| {
            let folder = open_names_and_focus(&mut host, &["alpha.txt", "beta.txt"]);
            select_entry(&mut host, &folder.path().join("alpha.txt"));

            focus_preview_via_l(&mut host, "preview-code");

            // Original `r` is no longer bound to rename, so it does not hand off.
            tap(&mut host, char_key("r"), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), None);
            assert_eq!(focused_key(&host).as_deref(), Some("preview-code"));

            // Remapped `w` hands off to listing and opens Rename while keeping preview open.
            tap(&mut host, char_key("w"), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Rename));
            wait_focused(&mut host, "prompt-field");
            assert!(preview::is_open(host.app()));
            tap(&mut host, Key::Escape, Mods::default());
            wait_focused(&mut host, "columns");

            // Remapped `F9` replays the actual event to open the listing context menu.
            focus_preview_via_l(&mut host, "preview-code");
            tap(&mut host, Key::Function(9), Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| h.app().menu.state.is_open()),
                "remapped context_menu key from focused preview opens the listing context menu"
            );
            assert!(preview::is_open(host.app()));
        },
    );
}

#[test]
fn enter_from_focused_preview_activates_active_search_hit_not_underlying_folder() {
    hosted(
        MODULE,
        "enter_from_focused_preview_activates_active_search_hit_not_underlying_folder",
        |mut host| {
            enable_tenxer(&mut host);
            let folder = tempfile::tempdir().expect("tempdir");
            let alpha = folder.path().join("alpha.txt");
            let sub = folder.path().join("sub");
            let target = sub.join("target.txt");
            std::fs::create_dir_all(&sub).expect("create sub");
            std::fs::write(&alpha, "underlying folder file").expect("write alpha");
            std::fs::write(&target, "nested search hit").expect("write target");
            open_folder_with_files(&mut host, folder.path());

            // Select alpha.txt in the underlying folder so activating it would be distinguishable.
            select_entry(&mut host, &alpha);

            let opened: Rc<RefCell<Vec<Location>>> = Rc::new(RefCell::new(Vec::new()));
            let seen = opened.clone();
            host.app().browser().observe(move |event| {
                if let BrowserEvent::OpenRequested { location } = event {
                    seen.borrow_mut().push(location.clone());
                }
            });

            // Open subfolder search (`s`), search for `target`, and commit to the results list.
            tap(&mut host, char_key("s"), Mods::default());
            assert_eq!(host.app().tenxer.prompt.kind(), Some(PromptKind::Search));
            wait_focused(&mut host, "prompt-field");
            for ch in ["t", "a", "r", "g", "e", "t"] {
                tap(&mut host, char_key(ch), Mods::default());
            }
            assert!(
                host.run_until(PATIENCE, |h| filter::results_shown(h.app())),
                "search results show target.txt"
            );
            tap(&mut host, Key::Enter, Mods::default());
            wait_focused(&mut host, "columns");

            // Focus preview for the search hit `sub/target.txt`, then press Enter.
            focus_preview_via_l(&mut host, "preview-code");
            assert_eq!(
                preview::current_entry(host.app()).map(|e| &e.location),
                Some(&Location::local(&target)),
                "preview shows the search hit"
            );

            tap(&mut host, Key::Enter, Mods::default());
            assert!(
                host.run_until(PATIENCE, |_| !opened.borrow().is_empty()),
                "Enter from focused preview activates the search hit"
            );
            assert_eq!(
                opened.borrow().as_slice(),
                &[Location::local(&target)],
                "Enter must activate the previewed search hit, not the underlying folder entry"
            );
            assert!(preview::is_open(host.app()));
        },
    );
}

fn toggle_tenxer_mode(host: &mut Offscreen) {
    tap(
        host,
        Key::Command('m'),
        Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Mods::default()
        },
    );
}

#[test]
fn leaving_tenxer_mode_returns_focus_from_preview_surfaces_and_keeps_drawer_open() {
    hosted(
        MODULE,
        "leaving_tenxer_mode_returns_focus_from_preview_surfaces_and_keeps_drawer_open",
        |mut host| {
            enable_tenxer(&mut host);
            let folder = tempfile::tempdir().expect("tempdir");
            let alpha = folder.path().join("alpha.txt");
            let pic = folder.path().join("pic.png");
            let zip = folder.path().join("bundle.zip");
            std::fs::write(&alpha, "hello world\nsecond line\n").expect("write text");
            std::fs::write(&pic, tiny_png()).expect("write png");
            std::fs::write(&zip, b"PK\x03\x04fixture").expect("write zip");
            open_folder_with_files(&mut host, folder.path());

            // 1. Code preview body.
            select_entry(&mut host, &alpha);
            focus_preview_via_l(&mut host, "preview-code");
            toggle_tenxer_mode(&mut host);
            assert!(!shell::preferences(host.app()).tenxer_mode);
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::owns_focus(host.app()));

            // 2. Preview Find input.
            enable_tenxer(&mut host);
            focus_preview_via_l(&mut host, "preview-code");
            tap(&mut host, char_key("/"), Mods::default());
            assert!(host.run_until(PATIENCE, |h| preview::is_find_focused_for_test(h.app())));
            toggle_tenxer_mode(&mut host);
            assert!(!shell::preferences(host.app()).tenxer_mode);
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::is_find_focused_for_test(host.app()));
            assert!(!preview::owns_focus(host.app()));

            // 3. Preview header control button.
            enable_tenxer(&mut host);
            focus_element(&mut host, "preview-wrap");
            toggle_tenxer_mode(&mut host);
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::owns_focus(host.app()));

            // 4. Image preview.
            enable_tenxer(&mut host);
            select_entry(&mut host, &pic);
            let png = tiny_png();
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                preview::show_image_for_test(app, png.clone(), tx);
            });
            while host.turn() {}
            focus_element(&mut host, "preview-image-picture");
            toggle_tenxer_mode(&mut host);
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::owns_focus(host.app()));

            // 5. Archive tree (Ctrl+Shift+M and preference update as from a sibling window).
            enable_tenxer(&mut host);
            select_entry(&mut host, &zip);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_archive_for_test(app, tx);
            });
            while host.turn() {}
            focus_element(&mut host, "preview-archive");
            toggle_tenxer_mode(&mut host);
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));

            enable_tenxer(&mut host);
            focus_element(&mut host, "preview-archive");
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app).change(|settings| settings.tenxer_mode = false);
                shell::settle(app, tx);
            });
            while host.turn() {}
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::owns_focus(host.app()));

            // 6. Archive password input (inner key `"input"`).
            enable_tenxer(&mut host);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_archive_prompt_for_test(app, tx);
            });
            while host.turn() {}
            wait_focused(&mut host, "input");
            toggle_tenxer_mode(&mut host);
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::owns_focus(host.app()));

            // 7. PDF page-number input.
            enable_tenxer(&mut host);
            let pdf_png = tiny_png();
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                preview::show_pdf_for_test(app, &pdf_png);
            });
            while host.turn() {}
            let page_key =
                preview::pdf_page_input_key_for_test(host.app()).expect("pdf page input key");
            focus_element(&mut host, &page_key);
            toggle_tenxer_mode(&mut host);
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::owns_focus(host.app()));
        },
    );
}

#[test]
fn disabling_tenxer_mode_from_settings_keeps_focus_in_settings() {
    hosted(
        MODULE,
        "disabling_tenxer_mode_from_settings_keeps_focus_in_settings",
        |mut host| {
            enable_tenxer(&mut host);
            let folder = open_names_and_focus(&mut host, &["alpha.txt", "beta.txt"]);
            select_entry(&mut host, &folder.path().join("alpha.txt"));

            focus_preview_via_l(&mut host, "preview-code");
            assert!(preview::is_open(host.app()));

            // Open Settings via Ctrl+, while the preview is focused.
            tap(
                &mut host,
                char_key(","),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            assert!(host.app().settings_dialog.is_open());

            // Focus and toggle the 10xer mode switch in Settings to disable it.
            focus_element(&mut host, "settings-switch-tenxer");
            tap(&mut host, char_key(" "), Mods::default());
            assert!(!shell::preferences(host.app()).tenxer_mode);
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(
                focused_key(&host).as_deref(),
                Some("settings-switch-tenxer"),
                "disabling 10xer mode in Settings must not steal focus from Settings"
            );
            assert!(preview::is_open(host.app()));

            // Closing Settings returns focus to the file listing, keeping the preview open.
            tap(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            wait_focused(&mut host, "columns");
            assert!(preview::is_open(host.app()));
            assert!(!preview::owns_focus(host.app()));
        },
    );
}
