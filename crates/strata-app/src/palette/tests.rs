// SPDX-License-Identifier: MIT

use rune::{Key, Mods, PointerButton, Tx};

use crate::{
    App,
    commands::{Holds, Situation},
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture,
        view::{self, hosted_in, idle, press},
    },
};

const MODULE: &str = "palette::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

/// Three folders under Home whose names start `nav-`, and the fixture opened in Columns.
fn ready(host: &mut Offscreen) -> tempfile::TempDir {
    let home = crate::launch::home_directory();
    for name in ["nav-alpha", "nav-beta", "nav-gamma"] {
        std::fs::create_dir_all(home.join(name)).expect("a folder under Home");
    }
    let folder = fixture();
    host.app()
        .open(strata_core::model::Location::local(folder.path()));
    let listed = host.run_until(PATIENCE, |host| host.app().columns.listed(0));
    assert!(listed, "the fixture was not listed");
    folder
}

/// Ctrl+K, then `query` typed, and its three results.
fn searched(host: &mut Offscreen, query: &str) {
    press(host, Key::Text("k".to_owned()), ctrl());
    assert!(
        host.app().palette.state.is_open(),
        "Ctrl+K opened the palette"
    );
    for character in query.chars() {
        press(host, Key::Text(character.to_string()), Mods::default());
    }
    // Every result, and the index read to its end: no later batch reorders them.
    let found = host.run_until(PATIENCE, |host| {
        let state = &host.app().palette.state;
        state.items().len() == 3 && !state.busy()
    });
    assert!(
        found,
        "the three results did not come: {:?}",
        host.app().palette.state.items()
    );
    idle(host);
}

fn focused(host: &mut Offscreen) -> Option<String> {
    let mut said = None;
    host.runtime()
        .update(|_: &mut App, tx: &mut Tx| said = tx.focused().map(str::to_owned));
    idle(host);
    said
}

fn holds(host: &mut Offscreen) -> Option<Holds> {
    let mut held = None;
    host.runtime()
        .update(|app: &mut App, tx: &mut Tx| held = Situation::of(app, tx).holds());
    held
}

/// The middle of the element keyed `key`, in window points.
fn middle_of(host: &Offscreen, key: &str) -> (f32, f32) {
    let element = host
        .elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no element {key}"));
    let [x, y, w, h] = element.visible;
    (x + w / 2.0, y + h / 2.0)
}

fn highlighted(host: &Offscreen) -> Option<String> {
    let state = &host.app().palette.state;
    state.highlighted_item().map(|item| item.id.clone())
}

#[test]
fn ctrl_k_searches_home_and_escape_closes_it() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_k_searches_home_and_escape_closes_it",
        |mut host| {
            let _folder = ready(&mut host);
            searched(&mut host, "nav-");
            assert_eq!(holds(&mut host), Some(Holds::Modal { field: true }));
            assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));

            press(&mut host, Key::Escape, Mods::default());
            let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
            assert!(closed, "Escape closed the palette");
            assert_eq!(holds(&mut host), None);
            assert_eq!(focused(&mut host).as_deref(), Some(crate::columns::VIEW));
        },
    );
}

#[test]
fn a_results_menu_holds_the_keyboard_and_gives_it_back_to_the_field() {
    hosted_in(
        MODULE,
        "columns",
        "a_results_menu_holds_the_keyboard_and_gives_it_back_to_the_field",
        |mut host| {
            let _folder = ready(&mut host);
            searched(&mut host, "nav-");
            let second = host.app().palette.state.items()[1].id.clone();
            let (x, y) = middle_of(&host, "palette-option-1");
            host.runtime().secondary_down(x, y);
            host.runtime().secondary_up(x, y);
            idle(&mut host);
            let row = highlighted(&host);
            assert_eq!(
                row.as_deref(),
                Some(second.as_str()),
                "the right-click highlights"
            );
            assert!(
                host.app().palette.menu.is_open(),
                "the result's menu opened"
            );
            assert_eq!(holds(&mut host), Some(Holds::Modal { field: false }));
            assert!(
                focused(&mut host).is_some_and(|key| key.starts_with("palette-menu")),
                "the menu has the keyboard"
            );

            press(&mut host, Key::Text("k".to_owned()), ctrl());
            assert!(
                host.app().palette.menu.is_open(),
                "Ctrl+K leaves the menu open, as on GTK"
            );
            assert!(host.app().palette.state.is_open(), "and the palette");
            press(&mut host, Key::Command('k'), ctrl_shift());
            assert!(
                host.app().palette.menu.is_open() && host.app().palette.state.is_open(),
                "Ctrl+Shift+K leaves both open, as on GTK"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().palette.menu.is_open(), "Escape closed the menu");
            assert!(host.app().palette.state.is_open(), "the palette stays open");
            assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));
            assert_eq!(holds(&mut host), Some(Holds::Modal { field: true }));
            assert_eq!(highlighted(&host), row, "the highlight stays");
        },
    );
}

#[test]
fn a_middle_click_on_a_result_leaves_the_palette_open() {
    hosted_in(
        MODULE,
        "columns",
        "a_middle_click_on_a_result_leaves_the_palette_open",
        |mut host| {
            let _folder = ready(&mut host);
            searched(&mut host, "nav-");
            let before = highlighted(&host);
            let location = host.app().browser().location_at(0);
            let (x, y) = middle_of(&host, "palette-option-2");
            host.runtime().button_down(x, y, PointerButton::Middle);
            host.runtime().button_up(x, y, PointerButton::Middle);
            idle(&mut host);
            let state = &host.app().palette.state;
            assert!(state.is_open(), "the palette stays open");
            assert_eq!(state.edit.text, "nav-", "its query stays");
            assert_eq!(highlighted(&host), before, "its highlight stays");
            assert_eq!(host.app().browser().location_at(0), location);
            assert_eq!(host.app().browser().location_at(1), None, "nothing opened");
        },
    );
}

#[test]
fn the_search_button_opens_the_palette_and_closes_it() {
    hosted_in(
        MODULE,
        "columns",
        "the_search_button_opens_the_palette_and_closes_it",
        |mut host| {
            let _folder = ready(&mut host);
            let click = |host: &mut Offscreen| {
                let (x, y) = middle_of(host, "header-search");
                host.runtime().pointer_move(x, y);
                host.runtime().pointer_down(x, y);
                host.runtime().pointer_up(x, y);
                idle(host);
            };
            click(&mut host);
            assert!(host.app().palette.state.is_open(), "the button opened it");
            assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));

            click(&mut host);
            let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
            assert!(closed, "a click on the button closed it");
            assert_eq!(focused(&mut host).as_deref(), Some("header-search"));
        },
    );
}

#[test]
fn alt_return_reveals_the_highlighted_result_in_its_folder() {
    hosted_in(
        MODULE,
        "columns",
        "alt_return_reveals_the_highlighted_result_in_its_folder",
        |mut host| {
            let _folder = ready(&mut host);
            searched(&mut host, "nav-");
            let target = highlighted(&host).expect("a highlighted result");
            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            press(&mut host, Key::Enter, alt);
            let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
            assert!(closed, "Alt+Return closed the palette");
            let home = strata_core::model::Location::local(crate::launch::home_directory());
            let shown = host.run_until(PATIENCE, |host| {
                let browser = host.app().browser();
                browser
                    .active_depth()
                    .and_then(|depth| browser.location_at(depth))
                    == Some(home.clone())
            });
            assert!(shown, "Home is the folder shown");
            let name = std::path::Path::new(&target)
                .file_name()
                .and_then(|name| name.to_str())
                .expect("a name");
            // The folder is shown before it has listed the entry to select.
            let selected = host.run_until(PATIENCE, |host| view::browser_holds(host).0 == [name]);
            assert!(selected, "the result is selected in its folder");
        },
    );
}

fn ctrl_shift() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Mods::default()
    }
}

/// The ids the palette shows.
fn listed(host: &Offscreen) -> Vec<String> {
    let state = &host.app().palette.state;
    state.items().iter().map(|item| item.id.clone()).collect()
}

#[test]
fn ctrl_shift_k_jumps_to_a_folder_visited_before() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_shift_k_jumps_to_a_folder_visited_before",
        |mut host| {
            let folder = ready(&mut host);
            let documents = folder.path().join("documents");
            let path = |path: &std::path::Path| path.to_string_lossy().into_owned();
            host.app()
                .open(strata_core::model::Location::local(&documents));
            let listed_documents = host.run_until(PATIENCE, |host| {
                host.app().columns.listed(0)
                    && host.app().browser().location_at(0)
                        == Some(strata_core::model::Location::local(&documents))
            });
            assert!(listed_documents, "documents was not listed");
            idle(&mut host);

            press(&mut host, Key::Command('k'), ctrl_shift());
            assert!(host.app().palette.state.is_open(), "Ctrl+Shift+K opened it");
            let mut shown = listed(&host);
            shown.sort();
            assert_eq!(shown, [path(folder.path()), path(&documents)]);
            assert_eq!(holds(&mut host), Some(Holds::Modal { field: true }));
            assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));

            press(&mut host, Key::Text("k".to_owned()), ctrl());
            assert!(
                !host.app().palette.state.is_open(),
                "Ctrl+K closed the jump"
            );

            press(&mut host, Key::Command('k'), ctrl_shift());
            let name = folder
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .expect("the fixture's name");
            for character in name.chars() {
                press(&mut host, Key::Text(character.to_string()), Mods::default());
            }
            assert_eq!(listed(&host).first(), Some(&path(folder.path())));
            press(&mut host, Key::Enter, Mods::default());
            let opened = host.run_until(PATIENCE, |host| {
                !host.app().palette.state.is_open()
                    && host.app().browser().location_at(0)
                        == Some(strata_core::model::Location::local(folder.path()))
            });
            assert!(opened, "Enter opened the folder");
        },
    );
}

#[test]
fn ctrl_l_then_search_or_jump_escape_restores_listing_focus() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_l_then_search_or_jump_escape_restores_listing_focus",
        |mut host| {
            let _folder = ready(&mut host);
            let cases = [
                ("Ctrl+K", Key::Text("k".to_owned()), ctrl()),
                ("Ctrl+Shift+K", Key::Command('k'), ctrl_shift()),
            ];
            for (name, key, mods) in cases {
                press(&mut host, Key::Text("l".to_owned()), ctrl());
                assert!(
                    host.app().location.is_editing(),
                    "Ctrl+L should open the location entry before {name}"
                );

                press(&mut host, key, mods);
                assert!(host.app().palette.state.is_open(), "{name} opened palette");
                assert!(
                    !host.app().location.state().editing(),
                    "{name} should end location editing cleanly"
                );
                assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));

                press(&mut host, Key::Escape, Mods::default());
                let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
                assert!(closed, "Escape closed {name}");
                idle(&mut host);
                assert_eq!(
                    focused(&mut host).as_deref(),
                    Some(crate::columns::VIEW),
                    "Escape after Ctrl+L -> {name} must restore focus to the listing"
                );

                let before = view::browser_holds(&host).0;
                press(&mut host, Key::Down, Mods::default());
                let after = view::browser_holds(&host).0;
                assert_ne!(
                    after, before,
                    "Down should move listing selection immediately after Ctrl+L -> {name} -> Escape"
                );
            }
        },
    );
}

#[test]
fn search_and_jump_from_sidebar_return_focus_to_sidebar_on_escape() {
    hosted_in(
        MODULE,
        "columns",
        "search_and_jump_from_sidebar_return_focus_to_sidebar_on_escape",
        |mut host| {
            let _folder = ready(&mut host);
            let sidebar_key = "sidebar-place-home";
            let has_sidebar = host.run_until(PATIENCE, |host| {
                host.elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some(sidebar_key))
            });
            assert!(has_sidebar, "sidebar home item should be mounted");

            let cases = [
                ("Ctrl+K", Key::Text("k".to_owned()), ctrl()),
                ("Ctrl+Shift+K", Key::Command('k'), ctrl_shift()),
            ];
            for (name, key, mods) in cases {
                host.runtime()
                    .update(|_: &mut App, tx: &mut Tx| tx.focus(sidebar_key, true));
                idle(&mut host);
                assert_eq!(focused(&mut host).as_deref(), Some(sidebar_key));

                press(&mut host, key, mods);
                assert!(host.app().palette.state.is_open(), "{name} opened palette");
                assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));

                press(&mut host, Key::Escape, Mods::default());
                let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
                assert!(closed, "Escape closed {name}");
                idle(&mut host);
                assert_eq!(
                    focused(&mut host).as_deref(),
                    Some(sidebar_key),
                    "Escape after {name} from sidebar must return focus to {sidebar_key}"
                );
            }
        },
    );
}

#[test]
fn palette_escape_after_unmounted_opener_restores_listing_focus() {
    hosted_in(
        MODULE,
        "columns",
        "palette_escape_after_unmounted_opener_restores_listing_focus",
        |mut host| {
            let _folder = ready(&mut host);
            press(&mut host, Key::Text("l".to_owned()), ctrl());
            assert!(host.app().location.is_editing(), "Ctrl+L focused entry");

            // Open the palette directly without ending location editing first so the saved
            // modal opener (`location-entry`) unmounts on blur while the palette is open.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                let polled = app.palette.state.open(super::jump::mode());
                super::route(app, polled, tx);
            });
            idle(&mut host);
            assert!(host.app().palette.state.is_open());
            assert!(
                !host.app().location.state().editing(),
                "blur should unmount location-entry while the palette is open"
            );
            assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));

            press(&mut host, Key::Escape, Mods::default());
            let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
            assert!(closed, "Escape closed palette");
            idle(&mut host);
            assert_eq!(
                focused(&mut host).as_deref(),
                Some(crate::columns::VIEW),
                "closing palette after an unmounted opener must fall back to the active view"
            );
        },
    );
}

fn encode_test_png() -> Vec<u8> {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(32, 24, image::Rgba([210, 120, 40, 255]));
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode png");
    png
}

fn seed_cached_thumbnail(path: &std::path::Path, png: &[u8]) {
    use std::os::unix::fs::MetadataExt;
    let mtime = std::fs::metadata(path).expect("metadata").mtime();
    let path = path.to_path_buf();
    let cached = png.to_vec();
    std::thread::spawn(move || strata_fs::adapters::thumbnail_cache::store(&path, mtime, &cached))
        .join()
        .expect("store cached thumbnail");
}

fn palette_item_index_and_thumb(
    host: &Offscreen,
    name: &str,
) -> (usize, Option<strata_components::contract::ThumbKey>) {
    let items = host.app().palette.state.items();
    let index = items
        .iter()
        .position(|item| item.label == name)
        .unwrap_or_else(|| panic!("palette result {name:?} missing from {items:?}"));
    (index, items[index].thumb)
}

fn palette_row_has_thumb(host: &Offscreen, index: usize) -> bool {
    let needle = format!("/palette-option-{index}/");
    host.elements().iter().any(|el| {
        !el.exiting
            && el.key.as_deref() == Some(strata_components::thumbnails::THUMB)
            && el.path.contains(&needle)
    })
}

#[test]
fn search_palette_renders_thumbnails_honors_preferences_and_cleans_up_viewer() {
    use strata_components::thumbnails::State;

    hosted_in(
        MODULE,
        "columns",
        "search_palette_renders_thumbnails_honors_preferences_and_cleans_up_viewer",
        |mut host| {
            let _folder = ready(&mut host);
            let dir = crate::launch::home_directory().join("thumb-probe");
            std::fs::create_dir_all(&dir).expect("probe directory");
            let png = encode_test_png();
            let sample_png = dir.join("thumb-probe-image.png");
            let model_stl = dir.join("thumb-probe-model.stl");
            let notes_txt = dir.join("thumb-probe-notes.txt");
            let broken_png = dir.join("thumb-probe-broken.png");
            std::fs::write(&sample_png, &png).expect("write png");
            std::fs::write(&model_stl, "solid empty\nendsolid empty\n").expect("write stl");
            std::fs::write(&notes_txt, "hello").expect("write txt");
            std::os::unix::fs::symlink(dir.join("missing.png"), &broken_png)
                .expect("write broken symlink");
            seed_cached_thumbnail(&sample_png, &png);
            seed_cached_thumbnail(&model_stl, &png);

            press(&mut host, Key::Text("k".to_owned()), ctrl());
            assert!(host.app().palette.state.is_open(), "Ctrl+K opened palette");
            for character in "thumb-probe-".chars() {
                press(&mut host, Key::Text(character.to_string()), Mods::default());
            }
            let found = host.run_until(PATIENCE, |host| {
                let state = &host.app().palette.state;
                state.items().len() == 4 && !state.busy()
            });
            assert!(
                found,
                "expected 4 search results, got {:?}",
                host.app().palette.state.items()
            );
            idle(&mut host);

            let (png_idx, png_key) = palette_item_index_and_thumb(&host, "thumb-probe-image.png");
            let png_key = png_key.expect("image search result has a thumbnail key");
            let (stl_idx, stl_key_off) =
                palette_item_index_and_thumb(&host, "thumb-probe-model.stl");
            let (txt_idx, txt_key) = palette_item_index_and_thumb(&host, "thumb-probe-notes.txt");
            let (_, broken_key) = palette_item_index_and_thumb(&host, "thumb-probe-broken.png");
            let broken_key = broken_key.expect("broken image symlink is classified");

            assert!(
                stl_key_off.is_none(),
                "STL stays on icon while stl_thumbnails = false"
            );
            assert!(txt_key.is_none(), "plain text result has no thumbnail key");
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        crate::shell::thumbnails(h.app()).state(png_key),
                        State::Ready { .. }
                    )
                }),
                "image result decodes to State::Ready in Ctrl+K search palette"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        crate::shell::thumbnails(h.app()).state(broken_key),
                        State::Failed { .. }
                    )
                }),
                "broken symlink fails cleanly without crashing"
            );
            assert!(
                host.app().palette.thumbs.has_viewer(),
                "open search palette holds a thumbnail viewer registration"
            );
            assert!(
                palette_row_has_thumb(&host, png_idx),
                "image result mounts a thumbnail element"
            );
            assert_eq!(
                crate::shell::thumbnails(host.app())
                    .thumb(png_key)
                    .icon_alpha()
                    .get(),
                0.0,
                "decoded thumbnail hides placeholder icon"
            );
            assert!(
                !palette_row_has_thumb(&host, stl_idx),
                "STL result has no thumbnail element while stl_thumbnails = false"
            );
            assert!(
                !palette_row_has_thumb(&host, txt_idx),
                "plain text result has no thumbnail element"
            );

            // Turning stl_thumbnails on live enables STL thumbnails in the open search palette.
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.stl_thumbnails = true);
                crate::shell::refresh_worn(app);
            });
            idle(&mut host);
            let (stl_idx, stl_key_on) =
                palette_item_index_and_thumb(&host, "thumb-probe-model.stl");
            let stl_key = stl_key_on.expect("STL gets a thumbnail key when stl_thumbnails = true");
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        crate::shell::thumbnails(h.app()).state(stl_key),
                        State::Ready { .. }
                    )
                }),
                "STL result decodes to State::Ready when stl_thumbnails = true"
            );
            assert!(
                palette_row_has_thumb(&host, stl_idx),
                "STL result mounts a thumbnail element when stl_thumbnails = true"
            );

            // Turning stl_thumbnails back off reverts STL to its file-type icon.
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.stl_thumbnails = false);
                crate::shell::refresh_worn(app);
            });
            idle(&mut host);
            let (stl_idx, stl_key_back_off) =
                palette_item_index_and_thumb(&host, "thumb-probe-model.stl");
            assert!(
                stl_key_back_off.is_none(),
                "STL loses thumbnail key when stl_thumbnails = false"
            );
            assert!(
                !palette_row_has_thumb(&host, stl_idx),
                "STL reverts to icon when stl_thumbnails = false"
            );

            // Turning show_thumbnails off reverts all palette rows to generic file-type icons.
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.show_thumbnails = false);
                let _ = app.window.thumbnails_mut().set_enabled(false);
            });
            idle(&mut host);
            let (png_idx, _) = palette_item_index_and_thumb(&host, "thumb-probe-image.png");
            assert!(
                !palette_row_has_thumb(&host, png_idx),
                "image result reverts to icon when show_thumbnails = false"
            );

            // Re-enabling show_thumbnails restores the image thumbnail while the palette stays open.
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.show_thumbnails = true);
                let _ = app.window.thumbnails_mut().set_enabled(true);
            });
            idle(&mut host);
            let (png_idx, _) = palette_item_index_and_thumb(&host, "thumb-probe-image.png");
            assert!(
                palette_row_has_thumb(&host, png_idx),
                "image result restores its thumbnail when show_thumbnails = true again"
            );

            // Closing the search palette cleans up its viewer registration.
            press(&mut host, Key::Escape, Mods::default());
            let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
            assert!(closed, "Escape closed palette");
            idle(&mut host);
            assert!(
                !host.app().palette.thumbs.has_viewer(),
                "closing search palette drops its thumbnail viewer registration"
            );
        },
    );
}
