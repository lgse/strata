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

#[test]
fn scrolling_search_palette_decodes_thumbnails_below_initial_viewport() {
    use strata_components::thumbnails::State;

    hosted_in(
        MODULE,
        "columns",
        "scrolling_search_palette_decodes_thumbnails_below_initial_viewport",
        |mut host| {
            let _folder = ready(&mut host);
            let dir = crate::launch::home_directory().join("scroll-thumbs");
            std::fs::create_dir_all(&dir).expect("scroll directory");
            let png = encode_test_png();
            for i in 0..24 {
                let path = dir.join(format!("scroll-thumb-{i:02}.png"));
                std::fs::write(&path, &png).expect("write png");
                seed_cached_thumbnail(&path, &png);
            }

            press(&mut host, Key::Text("k".to_owned()), ctrl());
            for character in "scroll-thumb-".chars() {
                press(&mut host, Key::Text(character.to_string()), Mods::default());
            }
            let found = host.run_until(PATIENCE, |host| {
                let state = &host.app().palette.state;
                state.items().len() == 24 && !state.busy()
            });
            assert!(found, "all 24 scroll results arrived");
            idle(&mut host);

            let last_index = host.app().palette.state.items().len() - 1;
            let last_key = host.app().palette.state.items()[last_index]
                .thumb
                .expect("bottom result has a thumbnail key");
            assert_eq!(
                crate::shell::thumbnails(host.app()).state(last_key),
                State::Empty,
                "row far below initial viewport is not decoded before scrolling"
            );

            // Scroll the palette viewport to the bottom and drive only via queued/GLib work
            // (turn_virtual_zero) so on_visible must wake poll on its own without artificial ticks.
            let (x, y) = middle_of(&host, "palette-results");
            host.runtime().wheel(x, y, -2000.0);
            host.runtime().frame(0.0);
            assert!(
                host.app().has_queued_changes(),
                "scrolling newly visible palette rows must queue a poll wake"
            );

            let deadline = std::time::Instant::now() + PATIENCE;
            while std::time::Instant::now() < deadline {
                if matches!(
                    crate::shell::thumbnails(host.app()).state(last_key),
                    State::Ready { .. }
                ) {
                    break;
                }
                if !host.turn_virtual_zero() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            assert!(
                matches!(
                    crate::shell::thumbnails(host.app()).state(last_key),
                    State::Ready { .. }
                ),
                "scrolled-in bottom row decoded to State::Ready without artificial wakes"
            );
            assert!(
                palette_row_has_thumb(&host, last_index),
                "scrolled-in bottom row mounts a thumbnail element"
            );
        },
    );
}

#[test]
fn replacing_palette_results_cancels_queued_thumbnails_without_marking_failed() {
    use strata_components::thumbnails::State;
    use strata_fs::services::SearchItem;

    hosted_in(
        MODULE,
        "columns",
        "replacing_palette_results_cancels_queued_thumbnails_without_marking_failed",
        |mut host| {
            let _folder = ready(&mut host);
            let dir = crate::launch::home_directory().join("replace-thumbs");
            std::fs::create_dir_all(&dir).expect("replace directory");
            let png = encode_test_png();
            let alpha = dir.join("replace-alpha.png");
            let beta = dir.join("replace-beta.png");
            std::fs::write(&alpha, &png).expect("write alpha");
            std::fs::write(&beta, &png).expect("write beta");
            seed_cached_thumbnail(&alpha, &png);
            seed_cached_thumbnail(&beta, &png);

            // Disable thumbnails briefly so alpha syncs into palette's viewer without popping.
            host.runtime().update(|app: &mut App, _| {
                let _ = app.window.thumbnails_mut().set_enabled(false);
            });
            press(&mut host, Key::Text("k".to_owned()), ctrl());
            for character in "replace-alpha".chars() {
                press(&mut host, Key::Text(character.to_string()), Mods::default());
            }
            let found = host.run_until(PATIENCE, |host| {
                let state = &host.app().palette.state;
                state.items().len() == 1 && !state.busy()
            });
            assert!(found, "replace-alpha result arrived");
            idle(&mut host);

            let (_, alpha_key) = palette_item_index_and_thumb(&host, "replace-alpha.png");
            let alpha_key = alpha_key.expect("alpha has a thumbnail key");
            assert!(host.app().palette.thumbs.has_viewer());
            assert_eq!(
                crate::shell::thumbnails(host.app()).state(alpha_key),
                State::Empty
            );

            // Re-enable thumbnails (queuing alpha in the shared store) and immediately replace
            // palette rows with beta BEFORE Columns::poll runs.
            let beta_item = SearchItem::for_test(beta, false);
            host.runtime().update(move |app: &mut App, _| {
                let _ = app.window.thumbnails_mut().set_enabled(true);
                let generation = app.palette.asked;
                super::thumbs::replace(app, &[beta_item], generation);
            });
            let beta_key = host
                .app()
                .palette
                .thumbs
                .thumbnail_at(0)
                .expect("beta has a thumbnail key");

            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        crate::shell::thumbnails(h.app()).state(beta_key),
                        State::Ready { .. }
                    )
                }),
                "replacement result decodes cleanly"
            );
            assert_eq!(
                crate::shell::thumbnails(host.app()).state(alpha_key),
                State::Empty,
                "replaced queued thumbnail must be cancelled, never poisoned as State::Failed"
            );
        },
    );
}

#[test]
fn worn_change_during_in_flight_query_does_not_stamp_stale_results_with_new_generation() {
    hosted_in(
        MODULE,
        "columns",
        "worn_change_during_in_flight_query_does_not_stamp_stale_results_with_new_generation",
        |mut host| {
            let _folder = ready(&mut host);
            let dir = crate::launch::home_directory().join("worn-flight");
            std::fs::create_dir_all(&dir).expect("worn-flight dir");
            std::fs::write(dir.join("worn-flight-part.stl"), "solid x\nendsolid x\n")
                .expect("write stl");

            press(&mut host, Key::Text("k".to_owned()), ctrl());
            for character in "worn-flight-part".chars() {
                press(&mut host, Key::Text(character.to_string()), Mods::default());
            }
            let found = host.run_until(PATIENCE, |host| {
                let state = &host.app().palette.state;
                state.items().len() == 1 && !state.busy()
            });
            assert!(found, "initial STL result arrived");
            idle(&mut host);

            // Simulate a newer query in flight (asked advances ahead of thumbs.generation) while
            // old items remain displayed, then toggle stl_thumbnails and run Palette::poll.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                let polled = app.palette.state.set_query("worn-flight-other");
                assert!(app.palette.state.busy(), "new query is in flight");
                app.palette.asked = app.palette.state.generation();
                assert!(polled.intents.iter().any(|i| matches!(
                    i,
                    strata_components::search_palette::PaletteIntent::Query(_)
                )));
                crate::shell::saved(app).change(|saved| saved.stl_thumbnails = true);
                crate::shell::refresh_worn(app);
                let _ = <super::Palette as crate::slots::Part>::poll(app, tx.clock(), tx);
            });

            assert!(
                host.app().palette.state.busy(),
                "mid-flight worn change must not stamp previous query's items with the new generation"
            );
            assert!(
                host.app().palette.state.items()[0].thumb.is_none(),
                "stale previous-query item was not re-delivered under the in-flight generation"
            );
        },
    );
}

fn open_search(host: &mut Offscreen) {
    press(host, Key::Text("k".to_owned()), ctrl());
    assert!(
        host.app().palette.state.is_open(),
        "Ctrl+K opened the search palette"
    );
}

fn close_search(host: &mut Offscreen) {
    press(host, Key::Escape, Mods::default());
    let closed = host.run_until(PATIENCE, |host| !host.app().palette.state.is_open());
    assert!(closed, "Escape closed the search palette");
    idle(host);
}

fn type_query(host: &mut Offscreen, text: &str) {
    for character in text.chars() {
        press(host, Key::Text(character.to_string()), Mods::default());
    }
}

fn wait_settled(host: &mut Offscreen, context: &str) {
    let done = host.run_until(PATIENCE, |host| !host.app().palette.state.busy());
    assert!(
        done,
        "search did not settle ({context}): {:?}",
        host.app().palette.state.items()
    );
    idle(host);
}

fn result_labels(host: &Offscreen) -> Vec<String> {
    host.app()
        .palette
        .state
        .items()
        .iter()
        .map(|item| item.label.clone())
        .collect()
}

#[test]
fn opening_ctrl_k_with_thumbnails_disabled_omits_thumbnail_elements() {
    use strata_components::thumbnails::State;

    hosted_in(
        MODULE,
        "columns",
        "opening_ctrl_k_with_thumbnails_disabled_omits_thumbnail_elements",
        |mut host| {
            let _folder = ready(&mut host);
            let dir = crate::launch::home_directory().join("disabled-thumb-probe");
            std::fs::create_dir_all(&dir).expect("probe directory");
            let png = encode_test_png();
            let photo = dir.join("disabled-thumb-photo.png");
            std::fs::write(&photo, &png).expect("write png");
            seed_cached_thumbnail(&photo, &png);

            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.show_thumbnails = false);
                let _ = app.window.thumbnails_mut().set_enabled(false);
            });
            idle(&mut host);

            open_search(&mut host);
            type_query(&mut host, "disabled-thumb-photo");
            wait_settled(&mut host, "disabled thumbnails search");

            let (idx, key) = palette_item_index_and_thumb(&host, "disabled-thumb-photo.png");
            let key = key.expect("image row retains ThumbKey for live re-enabling");
            assert!(
                !palette_row_has_thumb(&host, idx),
                "opening Ctrl+K with show_thumbnails = false must not mount a thumbnail element"
            );
            assert_eq!(
                crate::shell::thumbnails(host.app()).state(key),
                State::Empty,
                "opening Ctrl+K with show_thumbnails = false must not decode thumbnails"
            );
        },
    );
}

#[test]
fn ctrl_k_snapshots_search_exclusions_on_open() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_k_snapshots_search_exclusions_on_open",
        |mut host| {
            let _folder = ready(&mut host);
            let home = crate::launch::home_directory();
            let excluded = home.join("snap-excl-dir");
            std::fs::create_dir_all(&excluded).expect("excluded dir");
            for path in [
                excluded.join("snap-excl-alpha.txt"),
                excluded.join("snap-excl-alphab.txt"),
                home.join("snap-excl-alpha-keep.txt"),
                home.join("snap-excl-alphab-keep.txt"),
            ] {
                std::fs::write(path, "x").expect("write search fixture");
            }

            // 1. Open with no exclusions; mutating exclusions mid-session keeps open snapshot.
            open_search(&mut host);
            type_query(&mut host, "snap-excl-alpha");
            wait_settled(&mut host, "initial exclusion search");
            let initial = result_labels(&host);
            assert!(initial.iter().any(|l| l == "snap-excl-alpha.txt"));
            assert!(initial.iter().any(|l| l == "snap-excl-alpha-keep.txt"));
            let session_gen = host.app().palette.session.generation();

            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app)
                    .change(|saved| saved.search_exclusions.push("snap-excl-dir".to_owned()));
            });
            type_query(&mut host, "b");
            wait_settled(&mut host, "typing after live exclusion add");
            assert_eq!(
                host.app().palette.session.generation(),
                session_gen,
                "mutating search_exclusions while open must not restart the search worker"
            );
            let mid = result_labels(&host);
            assert!(
                mid.iter().any(|l| l == "snap-excl-alphab.txt"),
                "open session keeps pre-open exclusions while typing: {mid:?}"
            );

            // 2. Closing and reopening picks up the new exclusion; clearing it mid-session stays excluded.
            close_search(&mut host);
            open_search(&mut host);
            type_query(&mut host, "snap-excl-alphab");
            wait_settled(&mut host, "reopened with exclusion");
            let reopened = result_labels(&host);
            assert!(reopened.iter().any(|l| l == "snap-excl-alphab-keep.txt"));
            assert!(
                !reopened.iter().any(|l| l == "snap-excl-alphab.txt"),
                "reopening Ctrl+K applies the added exclusion: {reopened:?}"
            );

            let reopened_gen = host.app().palette.session.generation();
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.search_exclusions.clear());
            });
            press(&mut host, Key::Backspace, Mods::default());
            wait_settled(&mut host, "backspace after live exclusion clear");
            assert_eq!(host.app().palette.session.generation(), reopened_gen);
            assert!(
                !result_labels(&host)
                    .iter()
                    .any(|l| l == "snap-excl-alpha.txt"),
                "clearing exclusions mid-session must not take effect until Ctrl+K reopens"
            );

            // 3. Reopening again restores the previously excluded files.
            close_search(&mut host);
            open_search(&mut host);
            type_query(&mut host, "snap-excl-alpha");
            wait_settled(&mut host, "reopened after clearing exclusion");
            assert!(
                result_labels(&host)
                    .iter()
                    .any(|l| l == "snap-excl-alpha.txt"),
                "reopening Ctrl+K after clearing exclusions finds files in that folder again"
            );
        },
    );
}

#[test]
fn ctrl_k_snapshots_search_limits_on_open() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_k_snapshots_search_limits_on_open",
        |mut host| {
            let _folder = ready(&mut host);
            let dir = crate::launch::home_directory().join("snap-limit-dir");
            std::fs::create_dir_all(&dir).expect("limit dir");
            for i in 0..12 {
                std::fs::write(dir.join(format!("snap-limit-ab-{i:02}.txt")), "x")
                    .expect("write limit fixture");
            }

            // 1. Open with default limits; lowering entry/time limits mid-session keeps open snapshot.
            open_search(&mut host);
            type_query(&mut host, "snap-limit-a");
            wait_settled(&mut host, "initial unlimited search");
            assert_eq!(host.app().palette.state.items().len(), 12);
            assert!(host.app().palette.state.partial().is_none());
            let session_gen = host.app().palette.session.generation();

            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| {
                    saved.search_entry_limit = 3;
                    saved.search_time_limit = 5;
                });
            });
            type_query(&mut host, "b");
            wait_settled(&mut host, "typing after live limit change");
            assert_eq!(
                host.app().palette.session.generation(),
                session_gen,
                "mutating search limits while open must not restart the search worker"
            );
            assert_eq!(
                host.app().palette.state.items().len(),
                12,
                "open session keeps all 12 matches from its open-time limit snapshot"
            );
            assert!(host.app().palette.state.partial().is_none());

            // 2. Closing and reopening applies the lower entry limit; lifting it mid-session stays capped.
            close_search(&mut host);
            open_search(&mut host);
            type_query(&mut host, "snap-limit-ab");
            wait_settled(&mut host, "reopened with low entry limit");
            assert!(
                host.app().palette.state.items().len() <= 3,
                "reopening Ctrl+K applies search_entry_limit = 3, got {}",
                host.app().palette.state.items().len()
            );
            assert!(
                host.app().palette.state.partial().is_some(),
                "low entry limit marks reopened results as partial"
            );

            let capped_gen = host.app().palette.session.generation();
            host.runtime().update(|app: &mut App, _| {
                crate::shell::saved(app).change(|saved| saved.search_entry_limit = 0);
            });
            press(&mut host, Key::Backspace, Mods::default());
            wait_settled(&mut host, "backspace after lifting limit mid-session");
            assert_eq!(host.app().palette.session.generation(), capped_gen);
            assert!(host.app().palette.state.items().len() <= 3);
            assert!(host.app().palette.state.partial().is_some());

            // 3. Reopening again lifts the cap.
            close_search(&mut host);
            open_search(&mut host);
            type_query(&mut host, "snap-limit-a");
            wait_settled(&mut host, "reopened with no entry limit");
            assert_eq!(host.app().palette.state.items().len(), 12);
            assert!(host.app().palette.state.partial().is_none());
        },
    );
}

#[test]
fn ctrl_k_snapshots_show_hidden_on_open() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_k_snapshots_show_hidden_on_open",
        |mut host| {
            let _folder = ready(&mut host);
            let home = crate::launch::home_directory();
            for name in [
                ".snap-hidden-alpha.txt",
                ".snap-hidden-alphab.txt",
                "snap-hidden-alpha-visible.txt",
                "snap-hidden-alphab-visible.txt",
            ] {
                std::fs::write(home.join(name), "x").expect("write hidden fixture");
            }

            open_search(&mut host);
            type_query(&mut host, "snap-hidden-alpha");
            wait_settled(&mut host, "initial hidden-off search");
            assert!(
                !result_labels(&host)
                    .iter()
                    .any(|l| l == ".snap-hidden-alpha.txt")
            );
            let session_gen = host.app().palette.session.generation();

            host.runtime().update(|app: &mut App, _| {
                app.browser.toggle_hidden();
            });
            type_query(&mut host, "b");
            wait_settled(&mut host, "typing after live show_hidden toggle");
            assert_eq!(host.app().palette.session.generation(), session_gen);
            assert!(
                !result_labels(&host)
                    .iter()
                    .any(|l| l == ".snap-hidden-alphab.txt"),
                "open session keeps show_hidden = false snapshot until reopened"
            );

            close_search(&mut host);
            open_search(&mut host);
            type_query(&mut host, "snap-hidden-alphab");
            wait_settled(&mut host, "reopened with show_hidden = true");
            assert!(
                result_labels(&host)
                    .iter()
                    .any(|l| l == ".snap-hidden-alphab.txt"),
                "reopening Ctrl+K picks up show_hidden = true"
            );
        },
    );
}

#[test]
fn search_and_jump_palettes_show_item_customizations_and_refresh_live() {
    use strata_components::{contract::OwnedGlyph, thumbnails::State};
    use strata_core::model::{FolderColor, FolderColorValue};

    hosted_in(
        MODULE,
        "columns",
        "search_and_jump_palettes_show_item_customizations_and_refresh_live",
        |mut host| {
            let _folder = ready(&mut host);
            let home = crate::launch::home_directory();
            let dir = home.join("probe-dir");
            let custom_folder = dir.join("cust-pal-folder");
            let emoji_folder = dir.join("cust-pal-emoji");
            let rust_file = dir.join("cust-pal-main.rs");
            let image_file = dir.join("cust-pal-photo.png");
            std::fs::create_dir_all(&custom_folder).expect("custom folder");
            std::fs::create_dir_all(&emoji_folder).expect("emoji folder");
            std::fs::write(&rust_file, "fn main() {}\n").expect("rust file");
            let png = encode_test_png();
            std::fs::write(&image_file, &png).expect("png file");
            seed_cached_thumbnail(&image_file, &png);

            let red = FolderColorValue::Preset(FolderColor::Red);
            let green = FolderColorValue::Preset(FolderColor::Green);
            let blue = FolderColorValue::Preset(FolderColor::Blue);
            let expected_red = crate::slots::color_of(&red);
            let expected_green = crate::slots::color_of(&green);
            let expected_blue = crate::slots::color_of(&blue);

            host.runtime().update(|app: &mut App, _| {
                crate::shell::change_customization(app, |settings| {
                    settings.set_item_colors(std::slice::from_ref(&custom_folder), Some(&red));
                    settings.set_item_icon(&custom_folder, Some("strata-terminal"));
                    settings.set_item_colors(std::slice::from_ref(&emoji_folder), Some(&green));
                    settings.set_item_icon(&emoji_folder, Some("emoji:🚀"));
                    settings.set_item_colors(std::slice::from_ref(&image_file), Some(&blue));
                    settings.set_item_icon(&image_file, Some("strata-file-code"));
                });
            });
            idle(&mut host);

            open_search(&mut host);
            type_query(&mut host, "cust-pal-");
            let settled = host.run_until(PATIENCE, |h| {
                let state = &h.app().palette.state;
                state.items().len() == 4 && !state.busy()
            });
            assert!(
                settled,
                "expected 4 search results, got {:?}",
                host.app().palette.state.items()
            );
            idle(&mut host);

            let find_item = |host: &Offscreen, name: &str| {
                host.app()
                    .palette
                    .state
                    .items()
                    .iter()
                    .enumerate()
                    .find(|(_, item)| item.label == name)
                    .map(|(i, item)| (i, item.clone()))
                    .unwrap_or_else(|| panic!("missing result {name:?}"))
            };

            let (_, folder_item) = find_item(&host, "cust-pal-folder");
            assert_eq!(folder_item.color, expected_red);
            assert_eq!(
                folder_item.glyph,
                Some(OwnedGlyph::Icon("strata-terminal".into()))
            );

            let (emoji_idx, emoji_item) = find_item(&host, "cust-pal-emoji");
            assert_eq!(emoji_item.color, expected_green);
            assert_eq!(emoji_item.glyph, Some(OwnedGlyph::Emoji("🚀".into())));
            let emoji_needle = format!("/palette-option-{emoji_idx}/");
            assert!(
                host.elements().iter().any(|el| !el.exiting
                    && el.path.contains(&emoji_needle)
                    && el.text.as_deref() == Some("🚀")),
                "customized emoji renders inside the Ctrl+K search result row"
            );

            // Uncustomized Rust file keeps its Catppuccin icon key with no custom override.
            let (_, rust_item) = find_item(&host, "cust-pal-main.rs");
            assert_eq!(
                rust_item.icon_key.as_deref(),
                Some(crate::entry_icon::catppuccin::RUST)
            );
            assert_eq!(rust_item.color, None);
            assert_eq!(rust_item.glyph, None);

            // Customized image file suppresses thumbnail while a custom icon is worn.
            let (image_idx, image_item) = find_item(&host, "cust-pal-photo.png");
            assert_eq!(image_item.color, expected_blue);
            assert_eq!(
                image_item.glyph,
                Some(OwnedGlyph::Icon("strata-file-code".into()))
            );
            assert!(image_item.thumb.is_none());
            assert!(!palette_row_has_thumb(&host, image_idx));

            // Live customization updates refresh the open Ctrl+K results via Part::customized.
            host.runtime().update(|app: &mut App, _| {
                crate::shell::change_customization(app, |settings| {
                    settings.set_item_colors(std::slice::from_ref(&custom_folder), Some(&blue));
                    settings.set_item_icon(&custom_folder, Some("emoji:🔥"));
                    settings.clear_item_customization(&image_file);
                });
            });
            idle(&mut host);

            let (folder_idx, updated_folder) = find_item(&host, "cust-pal-folder");
            assert_eq!(updated_folder.color, expected_blue);
            assert_eq!(updated_folder.glyph, Some(OwnedGlyph::Emoji("🔥".into())));
            let folder_needle = format!("/palette-option-{folder_idx}/");
            assert!(
                host.elements().iter().any(|el| !el.exiting
                    && el.path.contains(&folder_needle)
                    && el.text.as_deref() == Some("🔥")),
                "live customization update renders new emoji in open Ctrl+K palette"
            );

            // Clearing the custom icon on the image file restores its thumbnail live.
            let (image_idx, cleared_image) = find_item(&host, "cust-pal-photo.png");
            assert_eq!(cleared_image.color, None);
            assert_eq!(cleared_image.glyph, None);
            let restored_key = cleared_image
                .thumb
                .expect("clearing custom icon restores image thumbnail key live");
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        crate::shell::thumbnails(h.app()).state(restored_key),
                        State::Ready { .. }
                    )
                }),
                "restored image thumbnail decodes to State::Ready"
            );
            assert!(palette_row_has_thumb(&host, image_idx));

            close_search(&mut host);

            // Ctrl+Shift+K folder jump also reflects saved and live customizations.
            host.app().palette.history.record(&custom_folder);
            press(&mut host, Key::Command('k'), ctrl_shift());
            assert!(host.app().palette.state.is_open());
            idle(&mut host);
            let (_, jump_item) = find_item(&host, "cust-pal-folder");
            assert_eq!(jump_item.color, expected_blue);
            assert_eq!(jump_item.glyph, Some(OwnedGlyph::Emoji("🔥".into())));

            host.runtime().update(|app: &mut App, _| {
                crate::shell::change_customization(app, |settings| {
                    settings.clear_item_customization(&custom_folder);
                });
            });
            idle(&mut host);
            let (_, cleared_jump) = find_item(&host, "cust-pal-folder");
            assert_eq!(cleared_jump.color, None);
            assert_eq!(cleared_jump.glyph, None);
        },
    );
}

fn right_click_key(host: &mut Offscreen, key: &str) {
    let (x, y) = middle_of(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().secondary_down(x, y);
    host.turn();
    host.runtime().secondary_up(x, y);
    idle(host);
}

fn assert_jump_blocked_over_menu(
    host: &mut Offscreen,
    label: &str,
    is_open: fn(&Offscreen) -> bool,
) {
    assert!(is_open(host), "{label} context menu opened");
    assert_eq!(holds(host), Some(Holds::Menu));

    press(host, Key::Command('k'), ctrl_shift());
    assert!(
        !host.app().palette.state.is_open(),
        "Ctrl+Shift+K must not open Jump to a folder over a {label} context menu"
    );
    assert!(
        is_open(host),
        "{label} context menu must stay open after Ctrl+Shift+K"
    );
    assert_eq!(holds(host), Some(Holds::Menu));

    press(host, Key::Escape, Mods::default());
    assert!(!is_open(host), "Escape closed {label} context menu");
}

#[test]
fn ctrl_shift_k_is_blocked_over_open_context_menus_and_opens_after_close() {
    hosted_in(
        MODULE,
        "columns",
        "ctrl_shift_k_is_blocked_over_open_context_menus_and_opens_after_close",
        |mut host| {
            let folder = ready(&mut host);
            let readme = crate::shell::id_of(
                host.app(),
                &strata_core::model::Location::local(folder.path().join("readme.md")),
            );
            let readme_row = strata_components::collection::element::row_key(readme);

            right_click_key(&mut host, &readme_row);
            assert_jump_blocked_over_menu(&mut host, "file", |h| h.app().menu.state.is_open());

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                crate::menus::open(
                    app,
                    crate::menus::Request {
                        depth: 0,
                        entry: None,
                        anchor: strata_components::contract::Rect::new(40.0, 80.0, 0.0, 0.0),
                    },
                    tx,
                );
            });
            idle(&mut host);
            assert_jump_blocked_over_menu(&mut host, "folder", |h| h.app().menu.state.is_open());

            let has_sidebar = host.run_until(PATIENCE, |host| {
                host.elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some("sidebar-place-home"))
            });
            assert!(has_sidebar, "sidebar home item mounted");
            right_click_key(&mut host, "sidebar-place-home");
            assert_jump_blocked_over_menu(&mut host, "sidebar", |h| {
                h.elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some("sidebar-menu-menu"))
            });

            assert_eq!(holds(&mut host), None);

            press(&mut host, Key::Command('k'), ctrl_shift());
            assert!(
                host.app().palette.state.is_open() && super::jump::is_open(host.app()),
                "Ctrl+Shift+K opens Jump to a folder once menus close"
            );
            assert_eq!(focused(&mut host).as_deref(), Some("palette-field"));

            press(&mut host, Key::Command('k'), ctrl_shift());
            assert!(
                !host.app().palette.state.is_open(),
                "Ctrl+Shift+K toggles Jump to a folder closed"
            );
        },
    );
}

#[test]
fn chooser_ctrl_k_footer_enter_hint_says_select_while_browser_says_open() {
    crate::test_support::in_own_process(
        &format!("{MODULE}::chooser_ctrl_k_footer_enter_hint_says_select_while_browser_says_open"),
        &[],
        || {
            use crate::portal::{ChooserKind, ChooserRequest};
            use crate::startup::{UiThread, load_settings};
            use strata_components::search_palette::Hint;
            use strata_core::i18n::tr;
            use strata_kit::icons::IconName;

            let enter_hint = |host: &Offscreen| -> Hint {
                host.app()
                    .palette
                    .state
                    .mode()
                    .expect("palette mode")
                    .hints
                    .iter()
                    .find(|hint| hint.icon == Some(IconName::Enter))
                    .expect("Enter footer hint")
                    .clone()
            };

            let folder = fixture();
            let mut browser =
                Offscreen::new(UiThread::claim().expect("UI thread"), load_settings());
            browser
                .app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(browser.run_until(PATIENCE, |h| h.app().columns.listed(0)));
            press(&mut browser, Key::Command('k'), ctrl());
            assert!(browser.app().palette.state.is_open());
            assert_eq!(
                enter_hint(&browser),
                Hint::icon(IconName::Enter, tr("open"))
            );
            drop(browser);

            let ui = UiThread::claim().expect("UI thread");
            let request = ChooserRequest {
                token: "palette-chooser-hint-test".into(),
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
                load_settings(),
                (
                    request,
                    crate::chooser::source::ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let mut chooser = Offscreen::from_app(ui, app, (960.0, 640.0));
            chooser
                .app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(chooser.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut chooser);
            assert!(chooser.app().browser().is_chooser_mode());
            press(&mut chooser, Key::Command('k'), ctrl());
            assert!(chooser.app().palette.state.is_open());
            assert_eq!(
                enter_hint(&chooser),
                Hint::icon(IconName::Enter, tr("select"))
            );
        },
    );
}
