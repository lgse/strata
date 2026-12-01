// SPDX-License-Identifier: MIT

//! 10xer's keyboard folder peek in Icons and List, on the offscreen host.

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, hosted_after, send_key,
        view::{all, text},
    },
};

const MODULE: &str = "peek::tests";

fn press(host: &mut Offscreen, key: Key) {
    press_with(host, key, Mods::default());
}

fn press_with(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn letter(host: &mut Offscreen, letter: &str) {
    press(host, Key::Text(letter.to_owned()));
}

fn peek_shown(host: &Offscreen) -> bool {
    let tree = host.tree();
    !all(&tree, &|node| text(node, "name") == "Folder peek").is_empty()
}

fn open(host: &Offscreen) -> bool {
    host.app().peek.state.target().is_some()
}

/// Selects the entry named `name` in `root` alone, the cursor on it, as a click does.
fn select(host: &mut Offscreen, root: &std::path::Path, name: &str) {
    let location = Location::local(root.join(name));
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        let id = shell::id_of(app, &location);
        let view = shell::shown_view(app).expect("a view");
        (view.rows.select_only)(app, (0, id), tx);
    });
    while host.turn() {}
}

fn on_folder(host: &mut Offscreen, name: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("folder");
    std::fs::create_dir(root.path().join("documents")).expect("folder");
    std::fs::create_dir(root.path().join("pictures")).expect("folder");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(root.path().join("documents").join(name), name).expect("file");
    }
    std::fs::write(root.path().join("readme.md"), "readme").expect("file");
    host.app().open(Location::local(root.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("a view").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
    select(host, root.path(), name);
    root
}

fn in_mode(mode: &'static str, name: &str, run: impl FnOnce(Offscreen)) {
    hosted_after(
        MODULE,
        name,
        move || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = format!("browser_mode = \"{mode}\"\ntenxer_mode = true\n");
            std::fs::write(file, saved).expect("settings");
        },
        run,
    );
}

fn i_toggles_the_peek_and_escape_closes_it_first(mode: &'static str, name: &str) {
    in_mode(mode, name, |mut host| {
        let _root = on_folder(&mut host, "documents");
        press(&mut host, Key::Text("i".to_owned()));
        assert!(
            open(&host) && peek_shown(&host),
            "i opens the folder's peek"
        );
        let listed = host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 2);
        assert!(listed, "the browser lists the peeked folder");
        press(&mut host, Key::Text("i".to_owned()));
        assert!(!open(&host) && !peek_shown(&host), "i again closes it");

        press(&mut host, Key::Text("i".to_owned()));
        assert!(open(&host));
        press(&mut host, Key::Escape);
        assert!(!open(&host), "Escape closes the peek first");
        assert_eq!(host.app().browser().selected_positions(0), vec![0]);

        press(&mut host, Key::Text("i".to_owned()));
        assert!(open(&host));
        host.app().browser().close_peek();
        while host.turn() {}
        assert!(!open(&host), "a close from the browser closes the card");
    });
}

#[test]
fn list_i_toggles_the_peek_and_escape_closes_it_first() {
    i_toggles_the_peek_and_escape_closes_it_first(
        "list",
        "list_i_toggles_the_peek_and_escape_closes_it_first",
    );
}

#[test]
fn icons_i_toggles_the_peek_and_escape_closes_it_first() {
    i_toggles_the_peek_and_escape_closes_it_first(
        "icons",
        "icons_i_toggles_the_peek_and_escape_closes_it_first",
    );
}

/// On a file `i` is the preview's, and in Columns a folder's column opens: neither peeks.
#[test]
fn i_peeks_only_folders_in_icons_and_list() {
    in_mode(
        "list",
        "i_peeks_only_folders_in_icons_and_list",
        |mut host| {
            let _root = on_folder(&mut host, "readme.md");
            press(&mut host, Key::Text("i".to_owned()));
            assert!(!open(&host), "a file has no peek");
        },
    );
    in_mode(
        "columns",
        "i_peeks_only_folders_in_icons_and_list",
        |mut host| {
            let _root = on_folder(&mut host, "documents");
            press(&mut host, Key::Text("i".to_owned()));
            assert!(!open(&host), "Columns never peeks");
        },
    );
}

/// The keys that move the cursor one entry on in `mode`: `j` down a List, `l` along the grid.
fn step(mode: &str) -> &'static str {
    if mode == "icons" { "l" } else { "j" }
}

fn moves_close_the_peek(mode: &'static str, name: &str) {
    in_mode(mode, name, |mut host| {
        let root = on_folder(&mut host, "documents");
        letter(&mut host, "i");
        assert!(open(&host));
        letter(&mut host, step(mode));
        assert!(
            !open(&host) && !peek_shown(&host),
            "a cursor move closes it"
        );

        letter(&mut host, "i");
        assert!(open(&host), "i peeks the second folder");
        let ctrl = Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        };
        press_with(&mut host, Key::Command('r'), ctrl);
        assert!(!open(&host), "a selection change closes it too");

        letter(&mut host, "i");
        assert!(open(&host));
        select(&mut host, root.path(), "documents");
        assert!(!open(&host), "a click's selection closes it");
        letter(&mut host, "i");
        assert!(open(&host), "i peeks the folder selected");
        letter(&mut host, "i");
        assert!(!open(&host), "i while a peek is open closes it");

        letter(&mut host, "i");
        assert!(open(&host));
        letter(&mut host, "/");
        for typed in ["r", "e", "a", "d"] {
            letter(&mut host, typed);
        }
        press(&mut host, Key::Enter);
        assert!(!open(&host), "a find that moves the cursor closes it");
    });
}

#[test]
fn list_moves_close_the_peek() {
    moves_close_the_peek("list", "list_moves_close_the_peek");
}

#[test]
fn icons_moves_close_the_peek() {
    moves_close_the_peek("icons", "icons_moves_close_the_peek");
}

fn peeked_names(host: &Offscreen) -> Vec<String> {
    let entries = &host.app().peek.entries;
    entries
        .iter()
        .map(|entry| entry.display_name.clone())
        .collect()
}

fn the_peek_keeps_its_listing_through_a_reload(mode: &'static str, name: &str) {
    in_mode(mode, name, |mut host| {
        let root = on_folder(&mut host, "documents");
        letter(&mut host, "i");
        let listed = |h: &Offscreen| peeked_names(h).len() == 2;
        assert!(
            host.run_until(PATIENCE, listed),
            "the card lists the folder"
        );
        let before = peeked_names(&host);

        std::fs::write(root.path().join("documents").join("fresh.txt"), "fresh").expect("file");
        let grew = host.run_until(std::time::Duration::from_secs(2), |h| {
            peeked_names(h) != before
        });
        assert!(!grew, "a file made after the peek opened is not added");

        press(&mut host, Key::Function(5));
        let _ = host.run_until(std::time::Duration::from_secs(1), |_| false);
        assert!(
            open(&host) && peek_shown(&host),
            "Reload keeps the peek open"
        );
        assert_eq!(peeked_names(&host), before, "on the listing it opened with");
    });
}

#[test]
fn list_the_peek_keeps_its_listing_through_a_reload() {
    the_peek_keeps_its_listing_through_a_reload(
        "list",
        "list_the_peek_keeps_its_listing_through_a_reload",
    );
}

#[test]
fn icons_the_peek_keeps_its_listing_through_a_reload() {
    the_peek_keeps_its_listing_through_a_reload(
        "icons",
        "icons_the_peek_keeps_its_listing_through_a_reload",
    );
}

/// A window in `mode`, 10xer or not as `tenxer` says, with "Folder peeking" on.
fn peeking(mode: &'static str, tenxer: bool, name: &str, run: impl FnOnce(Offscreen)) {
    hosted_after(
        MODULE,
        name,
        move || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
            let saved = format!(
                "browser_mode = \"{mode}\"\ntenxer_mode = {tenxer}\nfolder_peeking = true\n"
            );
            std::fs::write(file, saved).expect("settings");
        },
        run,
    );
}

/// The middle of the first live element showing `text`.
fn centre_of(host: &Offscreen, text: &str) -> (f32, f32) {
    let element = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.text.as_deref() == Some(text))
        .unwrap_or_else(|| panic!("no element shows {text:?}"));
    let [x, y, w, h] = element.visible;
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}

fn a_resting_pointer_peeks_and_a_drag_closes_it(mode: &'static str, name: &str) {
    peeking(mode, false, name, |mut host| {
        let _root = on_folder(&mut host, "documents");
        let folder = centre_of(&host, "documents");
        host.runtime().pointer_move(folder.0 + 1.0, folder.1);
        host.turn();
        host.runtime().pointer_move(folder.0, folder.1);
        let listed = host.run_until(PATIENCE, |h| open(h) && h.app().peek.entries.len() == 2);
        assert!(listed, "the resting pointer opens the folder's peek");
        let to = centre_of(&host, "pictures");
        host.runtime().pointer_down(folder.0, folder.1);
        host.turn();
        assert!(open(&host), "pressing the selected folder keeps its peek");
        for step in 1..=6 {
            let t = step as f32 / 6.0;
            host.runtime().pointer_move(
                folder.0 + (to.0 - folder.0) * t,
                folder.1 + (to.1 - folder.1) * t,
            );
            host.turn();
        }
        assert!(crate::dnd::is_dragging(host.app()), "the drag started");
        assert!(!open(&host), "the drag closes the peek");
        host.runtime().pointer_up(to.0, to.1);
        while host.turn() {}
    });
}

#[test]
fn list_a_resting_pointer_peeks_and_a_drag_closes_it() {
    a_resting_pointer_peeks_and_a_drag_closes_it(
        "list",
        "list_a_resting_pointer_peeks_and_a_drag_closes_it",
    );
}

#[test]
fn icons_a_resting_pointer_peeks_and_a_drag_closes_it() {
    a_resting_pointer_peeks_and_a_drag_closes_it(
        "icons",
        "icons_a_resting_pointer_peeks_and_a_drag_closes_it",
    );
}

fn set_folder_peeking(host: &mut Offscreen, on: bool) {
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        shell::saved(app).change(|saved| saved.folder_peeking = on);
        shell::settle(app, tx);
    });
    while host.turn() {}
}

#[test]
fn pointer_peeking_follows_the_preference_and_a_keyboard_peek_holds_it_on() {
    let name = "pointer_peeking_follows_the_preference_and_a_keyboard_peek_holds_it_on";
    peeking("list", true, name, |mut host| {
        let _root = on_folder(&mut host, "documents");
        let enabled = |host: &Offscreen| host.app().peek.state.enabled();
        assert!(enabled(&host), "on with the preference");
        set_folder_peeking(&mut host, false);
        assert!(!enabled(&host), "off as the preference turns off");
        press(&mut host, Key::Text("i".to_owned()));
        assert!(open(&host) && enabled(&host), "a keyboard peek turns it on");
        press(&mut host, Key::Text("i".to_owned()));
        assert!(
            !open(&host) && !enabled(&host),
            "and its close gives it back"
        );
        set_folder_peeking(&mut host, true);
        assert!(enabled(&host), "on again with the preference");
    });
}

#[test]
fn a_pointer_peek_survives_a_reload() {
    peeking(
        "list",
        false,
        "a_pointer_peek_survives_a_reload",
        |mut host| {
            let root = on_folder(&mut host, "documents");
            let folder = centre_of(&host, "documents");
            host.runtime().pointer_move(folder.0 + 1.0, folder.1);
            host.turn();
            host.runtime().pointer_move(folder.0, folder.1);
            let listed = host.run_until(PATIENCE, |h| open(h) && h.app().peek.entries.len() == 2);
            assert!(listed, "the resting pointer opens the folder's peek");
            let serial = host.app().peek.state.target().expect("open target").serial;
            let before = peeked_names(&host);
            std::fs::write(root.path().join("documents").join("fresh.txt"), "fresh").expect("file");

            press(&mut host, Key::Function(5));
            let _ = host.run_until(std::time::Duration::from_secs(1), |_| false);
            assert!(
                open(&host) && peek_shown(&host),
                "Reload keeps the peek open"
            );
            assert_eq!(
                host.app().peek.state.target().map(|t| t.serial),
                Some(serial),
                "Reload preserves the open pointer peek rather than closing and re-opening it"
            );
            assert_eq!(
                peeked_names(&host),
                before,
                "Reload keeps the pointer peek on the listing it opened with"
            );

            // Moving the pointer off the folder after reload still dismisses the pointer peek.
            host.runtime().pointer_move(4.0, 4.0);
            assert!(
                host.run_until(PATIENCE, |h| !open(h) && !peek_shown(h)),
                "moving away from the folder after reload closes the pointer peek"
            );
        },
    );
}

fn leaving_tenxer_mode_closes_an_open_keyboard_peek(mode: &'static str, name: &str) {
    in_mode(mode, name, |mut host| {
        let _root = on_folder(&mut host, "documents");
        letter(&mut host, "i");
        assert!(open(&host) && peek_shown(&host), "i opens the folder peek");
        assert!(
            host.app().peek.state.enabled(),
            "keyboard peek enables peek state while open"
        );

        let toggle_mods = Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Mods::default()
        };
        press_with(&mut host, Key::Command('m'), toggle_mods);
        assert!(!shell::preferences(host.app()).tenxer_mode);
        assert!(
            !open(&host) && !peek_shown(&host),
            "Ctrl+Shift+M closes the open folder peek in {mode}"
        );
        assert!(
            !host.app().peek.state.enabled(),
            "closing the keyboard peek restores disabled pointer-peeking state"
        );

        // Re-enable 10xer mode, open a peek again, and disable via preference (as from Settings).
        press_with(&mut host, Key::Command('m'), toggle_mods);
        assert!(shell::preferences(host.app()).tenxer_mode);
        letter(&mut host, "i");
        assert!(open(&host) && peek_shown(&host));

        host.runtime().update(|app: &mut App, tx: &mut Tx| {
            shell::saved(app).change(|saved| saved.tenxer_mode = false);
            shell::settle(app, tx);
        });
        while host.turn() {}
        assert!(
            !open(&host) && !peek_shown(&host),
            "disabling 10xer mode via preference closes the open folder peek in {mode}"
        );
        assert!(!host.app().peek.state.enabled());
    });
}

#[test]
fn list_leaving_tenxer_mode_closes_an_open_keyboard_peek() {
    leaving_tenxer_mode_closes_an_open_keyboard_peek(
        "list",
        "list_leaving_tenxer_mode_closes_an_open_keyboard_peek",
    );
}

#[test]
fn icons_leaving_tenxer_mode_closes_an_open_keyboard_peek() {
    leaving_tenxer_mode_closes_an_open_keyboard_peek(
        "icons",
        "icons_leaving_tenxer_mode_closes_an_open_keyboard_peek",
    );
}

fn encode_test_png() -> Vec<u8> {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(32, 24, image::Rgba([40, 160, 210, 255]));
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

fn peek_row_has_thumb(host: &Offscreen, id: strata_components::contract::EntryId) -> bool {
    let needle = format!("/peek-row-{}/", id.get());
    host.elements().iter().any(|el| {
        !el.exiting
            && el.key.as_deref() == Some(strata_components::thumbnails::THUMB)
            && el.path.contains(&needle)
    })
}

fn peek_row_thumb_key(
    host: &Offscreen,
    name: &str,
) -> (
    strata_components::contract::EntryId,
    Option<strata_components::contract::ThumbKey>,
) {
    use strata_components::contract::EntrySource;
    let rows = &host.app().peek.rows;
    let index = (0..rows.len())
        .find(|i| rows.entry(*i).name == name)
        .unwrap_or_else(|| panic!("peek row {name:?} missing"));
    let entry = rows.entry(index);
    (entry.id, entry.thumbnail)
}

#[test]
fn folder_peek_renders_thumbnails_honors_preferences_and_cleans_up_viewer() {
    use strata_components::thumbnails::State;

    in_mode(
        "list",
        "folder_peek_renders_thumbnails_honors_preferences_and_cleans_up_viewer",
        |mut host| {
            let root = tempfile::tempdir().expect("folder");
            let media = root.path().join("media");
            std::fs::create_dir(&media).expect("media folder");
            let png = encode_test_png();
            let sample_png = media.join("sample.png");
            let model_stl = media.join("part.stl");
            let notes_txt = media.join("notes.txt");
            let broken_png = media.join("broken.png");
            std::fs::write(&sample_png, &png).expect("write png");
            std::fs::write(&model_stl, "solid empty\nendsolid empty\n").expect("write stl");
            std::fs::write(&notes_txt, "hello").expect("write txt");
            std::os::unix::fs::symlink(media.join("missing.png"), &broken_png)
                .expect("write broken symlink");
            seed_cached_thumbnail(&sample_png, &png);
            seed_cached_thumbnail(&model_stl, &png);

            host.app().open(Location::local(root.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                let view = shell::view_focus(app).expect("a view").to_owned();
                tx.focus(view, true);
            });
            while host.turn() {}
            select(&mut host, root.path(), "media");

            letter(&mut host, "i");
            assert!(open(&host) && peek_shown(&host), "i opens the folder peek");
            assert!(
                host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 4),
                "all four entries arrive in peek"
            );

            let (png_id, png_key) = peek_row_thumb_key(&host, "sample.png");
            let png_key = png_key.expect("image row has a thumbnail key");
            let (stl_id, stl_key_off) = peek_row_thumb_key(&host, "part.stl");
            let (txt_id, txt_key) = peek_row_thumb_key(&host, "notes.txt");
            let (_, broken_key) = peek_row_thumb_key(&host, "broken.png");
            let broken_key = broken_key.expect("broken image symlink is classified");

            assert!(
                stl_key_off.is_none(),
                "STL stays on icon while stl_thumbnails = false"
            );
            assert!(txt_key.is_none(), "plain text file never gets a thumbnail");
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        shell::thumbnails(h.app()).state(png_key),
                        State::Ready { .. }
                    )
                }),
                "sample.png thumbnail decodes to State::Ready in folder peek"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        shell::thumbnails(h.app()).state(broken_key),
                        State::Failed { .. }
                    )
                }),
                "broken symlink fails cleanly without crashing"
            );
            assert!(
                host.app().peek.thumbs.id().is_some(),
                "open peek holds a thumbnail viewer registration"
            );
            assert!(
                peek_row_has_thumb(&host, png_id),
                "sample.png mounts a thumbnail element in folder peek"
            );
            assert_eq!(
                shell::thumbnails(host.app())
                    .thumb(png_key)
                    .icon_alpha()
                    .get(),
                0.0,
                "decoded thumbnail hides placeholder icon"
            );
            assert!(
                !peek_row_has_thumb(&host, stl_id),
                "part.stl has no thumbnail element while stl_thumbnails = false"
            );
            assert!(
                !peek_row_has_thumb(&host, txt_id),
                "notes.txt has no thumbnail element"
            );

            // Turning stl_thumbnails on live enables STL thumbnails inside the open peek.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|saved| saved.stl_thumbnails = true);
                shell::refresh_worn(app);
            });
            while host.turn() {}
            let (_, stl_key_on) = peek_row_thumb_key(&host, "part.stl");
            let stl_key = stl_key_on.expect("STL gets a thumbnail key when stl_thumbnails = true");
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        shell::thumbnails(h.app()).state(stl_key),
                        State::Ready { .. }
                    )
                }),
                "part.stl decodes to State::Ready when stl_thumbnails = true"
            );
            assert!(
                peek_row_has_thumb(&host, stl_id),
                "part.stl mounts a thumbnail element when stl_thumbnails = true"
            );

            // Turning stl_thumbnails back off reverts STL to its file-type icon.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|saved| saved.stl_thumbnails = false);
                shell::refresh_worn(app);
            });
            while host.turn() {}
            assert!(
                peek_row_thumb_key(&host, "part.stl").1.is_none(),
                "STL loses thumbnail key when stl_thumbnails = false"
            );
            assert!(
                !peek_row_has_thumb(&host, stl_id),
                "part.stl reverts to icon when stl_thumbnails = false"
            );
            assert!(
                peek_row_has_thumb(&host, png_id),
                "sample.png keeps its thumbnail while show_thumbnails = true"
            );

            // Turning show_thumbnails off reverts all peek rows to generic file-type icons.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|saved| saved.show_thumbnails = false);
                let _ = app.window.thumbnails_mut().set_enabled(false);
            });
            while host.turn() {}
            assert!(
                !peek_row_has_thumb(&host, png_id),
                "sample.png reverts to file-type icon when show_thumbnails = false"
            );

            // Re-enabling show_thumbnails restores the image thumbnail while the peek stays open.
            host.runtime().update(|app: &mut App, _| {
                shell::saved(app).change(|saved| saved.show_thumbnails = true);
                let _ = app.window.thumbnails_mut().set_enabled(true);
            });
            while host.turn() {}
            assert!(
                peek_row_has_thumb(&host, png_id),
                "sample.png restores its thumbnail when show_thumbnails = true again"
            );

            // Closing the peek cleans up its viewer registration.
            press(&mut host, Key::Escape);
            assert!(!open(&host), "Escape closes the folder peek");
            assert!(
                host.app().peek.thumbs.id().is_none(),
                "closing folder peek drops its thumbnail viewer registration"
            );
        },
    );
}

#[test]
fn switching_peek_target_cancels_queued_thumbnails_without_marking_failed() {
    use strata_components::thumbnails::State;

    in_mode(
        "list",
        "switching_peek_target_cancels_queued_thumbnails_without_marking_failed",
        |mut host| {
            let root = tempfile::tempdir().expect("folder");
            let folder_a = root.path().join("alpha-dir");
            let folder_b = root.path().join("beta-dir");
            std::fs::create_dir(&folder_a).expect("alpha-dir");
            std::fs::create_dir(&folder_b).expect("beta-dir");
            let png = encode_test_png();
            let alpha_png = folder_a.join("alpha.png");
            let beta_png = folder_b.join("beta.png");
            std::fs::write(&alpha_png, &png).expect("write alpha");
            std::fs::write(&beta_png, &png).expect("write beta");
            seed_cached_thumbnail(&alpha_png, &png);
            seed_cached_thumbnail(&beta_png, &png);

            // Disable thumbnails briefly so alpha.png syncs into peek's viewer without popping.
            host.runtime().update(|app: &mut App, _| {
                let _ = app.window.thumbnails_mut().set_enabled(false);
            });
            host.app().open(Location::local(root.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            while host.turn() {}
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                let view = shell::view_focus(app).expect("a view").to_owned();
                tx.focus(view, true);
            });
            while host.turn() {}
            select(&mut host, root.path(), "alpha-dir");

            letter(&mut host, "i");
            assert!(
                host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 1),
                "alpha-dir listed in peek"
            );
            let (_, alpha_key) = peek_row_thumb_key(&host, "alpha.png");
            let alpha_key = alpha_key.expect("alpha.png has a thumbnail key");
            assert!(host.app().peek.thumbs.id().is_some());
            assert_eq!(shell::thumbnails(host.app()).state(alpha_key), State::Empty);

            // Re-enable thumbnails (queuing alpha.png), immediately switch peek target to
            // beta-dir via listen_to, and run List::poll BEFORE Peek::poll or PeekClosed runs.
            let beta_entry = {
                let total = host
                    .app()
                    .browser()
                    .column_entry_counts(0)
                    .expect("column counts")
                    .total;
                let pos = (0..total)
                    .find(|&p| {
                        host.app()
                            .browser()
                            .entry_at(0, p)
                            .is_some_and(|e| e.display_name == "beta-dir")
                    })
                    .expect("beta-dir entry");
                host.app().browser().entry_at(0, pos).expect("beta-dir")
            };
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                let _ = app.window.thumbnails_mut().set_enabled(true);
                super::listen_to(app, 0, beta_entry);
                let _ = <crate::list::List as crate::slots::Part>::poll(app, tx.clock(), tx);
            });
            while host.turn() {}

            assert_eq!(
                shell::thumbnails(host.app()).state(alpha_key),
                State::Empty,
                "old peek target's queued thumbnail must be cancelled, never poisoned as State::Failed"
            );

            // Re-opening peek on alpha-dir still decodes alpha.png immediately without 30 s backoff.
            host.app().browser().close_peek();
            while host.turn() {}
            select(&mut host, root.path(), "alpha-dir");
            letter(&mut host, "i");
            assert!(open(&host), "i re-opens folder peek on alpha-dir");
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        shell::thumbnails(h.app()).state(alpha_key),
                        State::Ready { .. }
                    )
                }),
                "alpha.png decodes immediately on re-peek (was not poisoned as State::Failed)"
            );
        },
    );
}

fn commit_tenxer_query(host: &mut Offscreen, trigger: &str, query: &str, expected_cursor: &str) {
    letter(host, trigger);
    for ch in query.chars() {
        letter(host, &ch.to_string());
    }
    press(host, Key::Enter);
    let expected = expected_cursor.to_owned();
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().filter.pane.shows()
                && crate::filter::targets::under_cursor(h.app())
                    .is_some_and(|(_, entry)| entry.display_name == expected)
        }),
        "expected {trigger:?} query {query:?} to place cursor on {expected_cursor:?}"
    );
    while host.turn() {}
}

fn i_peeks_directory_filter_and_search_hits(mode: &'static str, name: &str) {
    in_mode(mode, name, |mut host| {
        let root = on_folder(&mut host, "documents");
        let nested = root.path().join("pictures").join("nested_dir");
        std::fs::create_dir(&nested).expect("nested_dir");
        std::fs::write(nested.join("c.txt"), "c").expect("nested file");

        // `f` filter hit on a directory opens/toggles peek, and Escape closes peek before filter.
        commit_tenxer_query(&mut host, "f", "doc", "documents");
        letter(&mut host, "i");
        assert!(
            open(&host) && peek_shown(&host),
            "{mode}: i opens folder peek on f directory hit"
        );
        assert!(
            host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 2),
            "{mode}: peek lists the filtered directory hit"
        );
        letter(&mut host, "i");
        assert!(
            !open(&host) && !peek_shown(&host),
            "{mode}: second i closes folder peek on f hit"
        );
        assert!(
            host.app().filter.pane.shows(),
            "{mode}: closing peek keeps f results open"
        );

        letter(&mut host, "i");
        assert!(open(&host), "{mode}: i reopens peek on f hit");
        press(&mut host, Key::Escape);
        assert!(!open(&host), "{mode}: Escape closes peek first");
        assert!(
            host.app().filter.pane.shows(),
            "{mode}: first Escape keeps f results open"
        );
        press(&mut host, Key::Escape);
        assert!(
            !host.app().filter.pane.shows(),
            "{mode}: second Escape dismisses f filter"
        );

        // `s` recursive search hit on a nested directory opens peek and lists its contents.
        commit_tenxer_query(&mut host, "s", "nested_dir", "nested_dir");
        letter(&mut host, "i");
        assert!(
            open(&host) && peek_shown(&host),
            "{mode}: i opens folder peek on s recursive directory hit"
        );
        assert!(
            host.run_until(PATIENCE, |h| peeked_names(h) == vec!["c.txt".to_owned()]),
            "{mode}: peek lists the nested s directory hit"
        );
        press(&mut host, Key::Escape);
        assert!(!open(&host), "{mode}: Escape closes s-hit peek");
        assert!(
            crate::filter::search_active(host.app()),
            "{mode}: Escape from peek keeps s search open"
        );
        press(&mut host, Key::Escape);
        assert!(
            !crate::filter::search_active(host.app()),
            "{mode}: second Escape dismisses s search"
        );

        // Moving the cursor across filter hits closes an open folder peek.
        commit_tenxer_query(&mut host, "f", "s", "documents");
        letter(&mut host, "i");
        assert!(open(&host), "{mode}: i opens peek on first matching hit");
        letter(&mut host, step(mode));
        assert!(
            !open(&host) && !peek_shown(&host),
            "{mode}: moving cursor across filter hits closes folder peek"
        );
    });
}

#[test]
fn list_i_peeks_directory_filter_and_search_hits() {
    i_peeks_directory_filter_and_search_hits(
        "list",
        "list_i_peeks_directory_filter_and_search_hits",
    );
}

#[test]
fn icons_i_peeks_directory_filter_and_search_hits() {
    i_peeks_directory_filter_and_search_hits(
        "icons",
        "icons_i_peeks_directory_filter_and_search_hits",
    );
}

fn resize(host: &mut Offscreen, width: f32, height: f32) {
    host.runtime().set_viewport((width, height), 1.0);
    loop {
        let worked = host.turn();
        if !worked && !host.runtime().has_pending_input() {
            break;
        }
    }
}

fn element_rect(host: &Offscreen, key: &str) -> [f32; 4] {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no live element keyed {key:?}"))
        .rect
}

fn hover_entry(host: &mut Offscreen, name: &str) {
    // Move away past the 80 ms row-leave and 100 ms collection-reenter delays so entering the
    // target row starts a fresh rest timer even when hover animations are suppressed.
    host.runtime().pointer_move(4.0, 4.0);
    let _ = host.run_until(std::time::Duration::from_millis(150), |_| false);
    let at = centre_of(host, name);
    host.runtime().pointer_move(at.0 + 1.0, at.1);
    host.turn();
    host.runtime().pointer_move(at.0, at.1);
    host.turn();
}

fn assert_card_inside_bounds(host: &Offscreen, card_key: &str, bounds: [f32; 4], context: &str) {
    let card = element_rect(host, card_key);
    assert!(
        card[2] > 0.0
            && card[0] >= bounds[0] - 0.5
            && card[0] + card[2] <= bounds[0] + bounds[2] + 0.5,
        "{context}: card {card:?} escaped visible viewport {bounds:?}"
    );
}

#[test]
fn list_peek_respects_visible_viewport_bounds_and_resize() {
    peeking(
        "list",
        true,
        "list_peek_respects_visible_viewport_bounds_and_resize",
        |mut host| {
            let _root = on_folder(&mut host, "documents");

            // At 280x400 with sidebar rail, visible List viewport is < 256 px: neither hover nor
            // keyboard `i` may open Folder Peek.
            resize(&mut host, 280.0, 400.0);
            let narrow = element_rect(&host, "list-scroll");
            assert!(
                narrow[2] < strata_components::folder_peek::WIDTH,
                "expected narrow List viewport < 256 px, got {narrow:?}"
            );
            hover_entry(&mut host, "documents");
            let opened_narrow = host.run_until(std::time::Duration::from_millis(750), open);
            assert!(
                !opened_narrow && !open(&host) && !peek_shown(&host),
                "hover must not open Folder Peek in a < 256 px List viewport"
            );
            letter(&mut host, "i");
            assert!(
                !open(&host) && !peek_shown(&host),
                "keyboard `i` must not open Folder Peek in a < 256 px List viewport"
            );

            // Widening to 400x400 (with sidebar collapsed to rail) leaves a >= 256 px visible List
            // viewport narrower than the 698 px table: hovering opens Folder Peek strictly inside
            // `list-scroll`.
            resize(&mut host, 400.0, 400.0);
            let wide = element_rect(&host, "list-scroll");
            assert!(
                wide[2] >= strata_components::folder_peek::WIDTH,
                "expected 400 px window with sidebar rail to leave >= 256 px List viewport, got {wide:?}"
            );
            hover_entry(&mut host, "documents");
            assert!(
                host.run_until(PATIENCE, |h| open(h) && peek_shown(h)),
                "hover opens Folder Peek once visible List viewport widens >= 256 px"
            );
            assert_card_inside_bounds(&host, "list-peek-card", wide, "400x400 List hover peek");

            // Narrowing past the card's right edge while staying >= 256 px dismisses cleanly.
            resize(&mut host, 340.0, 400.0);
            assert!(
                !open(&host) && !peek_shown(&host),
                "narrowing List viewport past the open card dismisses Folder Peek"
            );

            // Re-open at 400x400, then narrow below 256 px: the open peek must dismiss cleanly.
            resize(&mut host, 400.0, 400.0);
            letter(&mut host, "i");
            assert!(
                open(&host) && peek_shown(&host),
                "keyboard peek opens at 400x400"
            );
            let wide = element_rect(&host, "list-scroll");
            assert_card_inside_bounds(&host, "list-peek-card", wide, "400x400 List keyboard peek");

            resize(&mut host, 280.0, 400.0);
            assert!(
                !open(&host) && !peek_shown(&host),
                "narrowing List viewport below 256 px dismisses an open Folder Peek"
            );
        },
    );
}

#[test]
fn list_peek_tracks_and_dismisses_on_horizontal_scroll() {
    peeking(
        "list",
        true,
        "list_peek_tracks_and_dismisses_on_horizontal_scroll",
        |mut host| {
            let _root = on_folder(&mut host, "documents");
            // With expanded sidebar (200 px) at 500x400, List's visible viewport is ~299 px
            // (>= 256 px, narrower than the 698 px table, so horizontal scrolling is active).
            resize(&mut host, 500.0, 400.0);
            let bounds = element_rect(&host, "list-scroll");
            assert!(
                bounds[2] >= strata_components::folder_peek::WIDTH,
                "expected >= 256 px List viewport at 500x400, got {bounds:?}"
            );

            // Open a peek, then horizontally scroll `list-scroll`: the peek must dismiss cleanly.
            letter(&mut host, "i");
            assert!(
                open(&host) && peek_shown(&host),
                "peek opens at scroll_x = 0"
            );
            assert_card_inside_bounds(
                &host,
                "list-peek-card",
                bounds,
                "500x400 List peek at scroll_x = 0",
            );
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.scroll_to_instant("list-scroll", 120.0, 0.0);
            });
            while host.turn() {}
            assert!(
                !open(&host) && !peek_shown(&host),
                "horizontal scroll dismisses an open List Folder Peek"
            );

            // While horizontally scrolled, opening a fresh peek still places it inside `list-scroll`.
            letter(&mut host, "i");
            assert!(
                open(&host) && peek_shown(&host),
                "peek opens while List is horizontally scrolled"
            );
            assert_card_inside_bounds(
                &host,
                "list-peek-card",
                bounds,
                "horizontally scrolled List peek",
            );
        },
    );
}

#[test]
fn filtered_list_peek_respects_narrow_and_resized_viewports() {
    // Pane-filtered List view (`app.filter.pane.shows()`) uses its own collection without ListTable.
    peeking(
        "list",
        true,
        "filtered_list_peek_respects_narrow_and_resized_viewports",
        |mut host| {
            let _root = on_folder(&mut host, "documents");
            commit_tenxer_query(&mut host, "f", "doc", "documents");

            resize(&mut host, 280.0, 400.0);
            letter(&mut host, "i");
            assert!(
                !open(&host) && !peek_shown(&host),
                "filtered List view suppresses Folder Peek below 256 px"
            );

            resize(&mut host, 400.0, 400.0);
            letter(&mut host, "i");
            assert!(
                open(&host) && peek_shown(&host),
                "filtered List view opens Folder Peek at 400x400"
            );
            let vp = host.app().filter.pane.collection().viewport();
            assert_card_inside_bounds(
                &host,
                "list-peek-card",
                [vp.x, vp.y, vp.w, vp.h],
                "400x400 filtered List peek",
            );

            resize(&mut host, 280.0, 400.0);
            assert!(
                !open(&host) && !peek_shown(&host),
                "narrowing filtered List view below 256 px dismisses open peek"
            );
        },
    );
}

#[test]
fn icons_peek_respects_narrow_and_resized_viewports() {
    // Icons view remains unaffected and also dismisses cleanly when narrowed below 256 px.
    peeking(
        "icons",
        true,
        "icons_peek_respects_narrow_and_resized_viewports",
        |mut host| {
            let _root = on_folder(&mut host, "documents");

            resize(&mut host, 280.0, 400.0);
            hover_entry(&mut host, "documents");
            let opened_narrow = host.run_until(std::time::Duration::from_millis(750), open);
            assert!(
                !opened_narrow && !open(&host) && !peek_shown(&host),
                "Icons view suppresses Folder Peek below 256 px"
            );

            resize(&mut host, 400.0, 400.0);
            letter(&mut host, "i");
            assert!(
                open(&host) && peek_shown(&host),
                "Icons view opens Folder Peek at 400x400"
            );
            let vp = host.app().icons.single.pane.collection().viewport();
            assert_card_inside_bounds(
                &host,
                "icons-peek-card",
                [vp.x, vp.y, vp.w, vp.h],
                "400x400 Icons peek",
            );

            resize(&mut host, 280.0, 400.0);
            assert!(
                !open(&host) && !peek_shown(&host),
                "narrowing Icons view below 256 px dismisses open peek"
            );
        },
    );
}

fn live_element(host: &Offscreen, key: &str) -> rune::ElementInfo {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("no live element keyed {key:?}"))
}

#[test]
fn list_peek_slides_over_150_ms_and_snaps_under_reduced_motion() {
    in_mode(
        "list",
        "list_peek_slides_over_150_ms_and_snaps_under_reduced_motion",
        |mut host| {
            let _root = on_folder(&mut host, "documents");

            // Animations on, reduced motion off: keyboard peek slides rightward over 150 ms.
            host.runtime().set_system_reduced_motion(false);
            host.step_virtual(0.0);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("i".to_owned()),
                    mods: Mods::default(),
                },
            );
            assert!(host.step_virtual(0.0), "opening peek starts 150 ms slide");
            let at_0 = live_element(&host, "list-peek-card");
            assert!(
                at_0.rect[0] < at_0.target[0] - 8.0,
                "List peek should slide rightward from left of target: rect={:?} target={:?}",
                at_0.rect,
                at_0.target
            );
            assert!(host.step_virtual(0.05), "still sliding at 50 ms");
            let at_50 = live_element(&host, "list-peek-card");
            assert!(
                at_50.rect[0] > at_0.rect[0] && at_50.rect[0] < at_0.target[0],
                "List peek advances rightward mid-slide: start={} at_50={} target={}",
                at_0.rect[0],
                at_50.rect[0],
                at_0.target[0]
            );
            host.step_virtual(0.11);
            let settled = live_element(&host, "list-peek-card");
            assert!(
                (settled.rect[0] - settled.target[0]).abs() < 0.1
                    && (settled.opacity - 1.0).abs() < 1e-3,
                "List peek settles cleanly after 150 ms: rect={:?} target={:?} op={}",
                settled.rect,
                settled.target,
                settled.opacity
            );

            // Close and re-open with system reduced motion enabled: snaps immediately.
            letter(&mut host, "i");
            assert!(!open(&host));
            host.runtime().set_system_reduced_motion(true);
            host.step_virtual(0.0);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("i".to_owned()),
                    mods: Mods::default(),
                },
            );
            host.step_virtual(0.0);
            let snapped = live_element(&host, "list-peek-card");
            assert!(
                (snapped.rect[0] - snapped.target[0]).abs() < 0.1
                    && (snapped.opacity - 1.0).abs() < 1e-3,
                "reduced motion skips the slide and snaps immediately: rect={:?} target={:?} op={}",
                snapped.rect,
                snapped.target,
                snapped.opacity
            );
        },
    );
}
