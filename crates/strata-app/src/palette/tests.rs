// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_components::{
    search_palette::{Hint, option_key},
    thumbnails::State,
};
use strata_core::{i18n::tr, model::Location};
use strata_kit::icons::IconName;

use crate::{
    App,
    commands::{Holds, Situation},
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture,
        view::{self, hosted_in, idle, press},
    },
};

const MODULE: &str = "palette::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Default::default()
    }
}
fn ctrl_shift() -> Mods {
    let mut m = ctrl();
    m.cmd = true;
    m.shift = true;
    m
}
fn ready(h: &mut Offscreen) -> tempfile::TempDir {
    let home = crate::launch::home_directory();
    for name in ["nav-alpha", "nav-beta", "nav-gamma"] {
        std::fs::create_dir_all(home.join(name)).unwrap();
    }
    let folder = fixture();
    h.app().open(Location::local(folder.path()));
    assert!(h.run_until(PATIENCE, |h| h.app().columns.listed(0)));
    folder
}
fn open_k(h: &mut Offscreen) {
    press(h, Key::Text("k".into()), ctrl());
    assert!(h.app().palette.state.is_open());
}
fn close_k(h: &mut Offscreen) {
    press(h, Key::Escape, Mods::default());
    assert!(h.run_until(PATIENCE, |h| !h.app().palette.state.is_open()));
    idle(h);
}
fn type_q(h: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        press(h, Key::Text(ch.to_string()), Mods::default());
    }
}
fn settle(h: &mut Offscreen, count: Option<usize>) {
    assert!(h.run_until(PATIENCE, |h| {
        let s = &h.app().palette.state;
        !s.busy() && count.is_none_or(|n| s.items().len() == n)
    }));
    idle(h);
}
fn searched(h: &mut Offscreen, q: &str, n: usize) {
    open_k(h);
    type_q(h, q);
    settle(h, Some(n));
}
fn query(h: &mut Offscreen, q: &str) {
    open_k(h);
    type_q(h, q);
    settle(h, None);
}
fn set_thumbs(h: &mut Offscreen, on: bool) {
    h.runtime().update(move |a, _| {
        shell::saved(a).change(|s| s.show_thumbnails = on);
        let _ = a.window.thumbnails_mut().set_enabled(on);
    });
    idle(h);
}
fn wait_ready(h: &mut Offscreen, k: strata_components::contract::ThumbKey) {
    assert!(h.run_until(PATIENCE, |h| matches!(
        shell::thumbnails(h.app()).state(k),
        State::Ready { .. }
    )));
}
fn focused(h: &mut Offscreen) -> Option<String> {
    let mut out = None;
    h.runtime()
        .update(|_: &mut App, tx: &mut Tx| out = tx.focused().map(str::to_owned));
    idle(h);
    out
}
fn holds(h: &mut Offscreen) -> Option<Holds> {
    let mut out = None;
    h.runtime()
        .update(|a: &mut App, tx: &mut Tx| out = Situation::of(a, tx).holds());
    out
}
fn middle(h: &Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, ht] = h
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    (x + w / 2.0, y + ht / 2.0)
}
fn rclick(h: &mut Offscreen, key: &str) {
    let (x, y) = middle(h, key);
    h.runtime().pointer_move(x, y);
    h.runtime().secondary_down(x, y);
    h.turn();
    h.runtime().secondary_up(x, y);
    idle(h);
}
fn test_png() -> Vec<u8> {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(32, 24, image::Rgba([210, 120, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}
fn seed_thumb(path: &std::path::Path, png: &[u8]) {
    use std::os::unix::fs::MetadataExt;
    let mtime = std::fs::metadata(path).unwrap().mtime();
    let (p, b) = (path.to_path_buf(), png.to_vec());
    std::thread::spawn(move || strata_fs::adapters::thumbnail_cache::store(&p, mtime, &b))
        .join()
        .unwrap();
}
fn has_thumb(h: &Offscreen, idx: usize) -> bool {
    let needle = format!(
        "/{}/",
        option_key("palette", &h.app().palette.state.items()[idx].id)
    );
    h.elements().iter().any(|e| {
        !e.exiting
            && e.key.as_deref() == Some(strata_components::thumbnails::THUMB)
            && e.path.contains(&needle)
    })
}
fn has_label(h: &Offscreen, name: &str) -> bool {
    h.app()
        .palette
        .state
        .items()
        .iter()
        .any(|i| i.label == name)
}

#[test]
fn palette_lifecycle_focus_menus_reveal_and_jump() {
    hosted_in(
        MODULE,
        "columns",
        "palette_lifecycle_focus_menus_reveal_and_jump",
        |mut h| {
            let folder = ready(&mut h);

            // 1. Ctrl+K search, Enter hint, right-click menu guards, Alt+Enter reveal.
            searched(&mut h, "nav-", 3);
            let hints = &h.app().palette.state.mode().unwrap().hints;
            let enter = hints
                .iter()
                .find(|x| x.icon == Some(IconName::Enter))
                .cloned();
            assert_eq!(enter, Some(Hint::icon(IconName::Enter, tr("open"))));
            assert_eq!(holds(&mut h), Some(Holds::Modal { field: true }));
            assert_eq!(focused(&mut h).as_deref(), Some("palette-field"));

            let second = h.app().palette.state.items()[1].id.clone();
            rclick(&mut h, &option_key("palette", &second));
            assert!(h.app().palette.menu.is_open());
            assert_eq!(holds(&mut h), Some(Holds::Modal { field: false }));
            press(&mut h, Key::Text("k".into()), ctrl());
            press(&mut h, Key::Command('k'), ctrl_shift());
            assert!(h.app().palette.menu.is_open());
            press(&mut h, Key::Escape, Mods::default());
            assert!(!h.app().palette.menu.is_open());
            assert_eq!(focused(&mut h).as_deref(), Some("palette-field"));

            let target = std::path::Path::new(&second)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let alt = Mods {
                alt: true,
                ..Default::default()
            };
            press(&mut h, Key::Enter, alt);
            let home = Location::local(crate::launch::home_directory());
            assert!(h.run_until(PATIENCE, |h| {
                !h.app().palette.state.is_open()
                    && h.app()
                        .browser()
                        .active_depth()
                        .and_then(|d| h.app().browser().location_at(d))
                        == Some(home.clone())
                    && view::browser_holds(h).0 == [target.as_str()]
            }));

            // 2. Focus restoration from Ctrl+L location edit and from persistent sidebar.
            press(&mut h, Key::Text("l".into()), ctrl());
            assert!(h.app().location.is_editing());
            open_k(&mut h);
            assert!(!h.app().location.state().editing());
            close_k(&mut h);
            assert_eq!(focused(&mut h).as_deref(), Some(crate::columns::VIEW));

            assert!(h.run_until(PATIENCE, |h| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("sidebar-place-home"))
            }));
            h.runtime()
                .update(|_, tx| tx.focus("sidebar-place-home", true));
            idle(&mut h);
            open_k(&mut h);
            close_k(&mut h);
            assert_eq!(focused(&mut h).as_deref(), Some("sidebar-place-home"));

            // 3. Context menu blocks Ctrl+Shift+K; closing restores it.
            h.app().open(Location::local(folder.path()));
            assert!(h.run_until(PATIENCE, |h| h.app().columns.listed(0)
                && h.app().browser().location_at(0) == Some(Location::local(folder.path()))));
            let readme = shell::id_of(h.app(), &Location::local(folder.path().join("readme.md")));
            rclick(
                &mut h,
                &strata_components::collection::element::row_key(readme),
            );
            assert_eq!(holds(&mut h), Some(Holds::Menu));
            press(&mut h, Key::Command('k'), ctrl_shift());
            assert!(!h.app().palette.state.is_open());
            press(&mut h, Key::Escape, Mods::default());

            // 4. Ctrl+Shift+K lists visited folders, toggles via Ctrl+K, and jumps on Enter.
            let docs = folder.path().join("documents");
            h.app().open(Location::local(&docs));
            assert!(h.run_until(PATIENCE, |h| h.app().columns.listed(0)
                && h.app().browser().location_at(0) == Some(Location::local(&docs))));
            idle(&mut h);
            press(&mut h, Key::Command('k'), ctrl_shift());
            assert!(super::jump::is_open(h.app()));
            let ids: Vec<_> = h
                .app()
                .palette
                .state
                .items()
                .iter()
                .map(|i| i.id.clone())
                .collect();
            assert!(ids.contains(&folder.path().to_string_lossy().into_owned()));
            assert!(ids.contains(&docs.to_string_lossy().into_owned()));
            press(&mut h, Key::Text("k".into()), ctrl());
            assert!(!h.app().palette.state.is_open());

            press(&mut h, Key::Command('k'), ctrl_shift());
            type_q(
                &mut h,
                &folder.path().file_name().unwrap().to_string_lossy(),
            );
            press(&mut h, Key::Enter, Mods::default());
            assert!(h.run_until(PATIENCE, |h| !h.app().palette.state.is_open()
                && h.app().browser().location_at(0) == Some(Location::local(folder.path()))));
        },
    );
}

#[test]
fn ctrl_k_snapshots_settings_and_customizations_refresh_live() {
    use strata_components::contract::OwnedGlyph;
    use strata_core::model::{FolderColor, FolderColorValue};

    hosted_in(
        MODULE,
        "columns",
        "ctrl_k_snapshots_settings_and_customizations_refresh_live",
        |mut h| {
            let _folder = ready(&mut h);
            let home = crate::launch::home_directory();
            let (excl, lim, probe) = (
                home.join("snap-excl"),
                home.join("snap-lim"),
                home.join("probe"),
            );
            let custom_dir = probe.join("cust-folder");
            for d in [&excl, &lim, &custom_dir] {
                std::fs::create_dir_all(d).unwrap();
            }
            for p in [
                excl.join("snap-excl-a.txt"),
                excl.join("snap-excl-ab.txt"),
                home.join("snap-excl-ab-keep.txt"),
                home.join(".snap-hid-a.txt"),
                home.join(".snap-hid-ab.txt"),
            ] {
                std::fs::write(p, "x").unwrap();
            }
            for i in 0..8 {
                std::fs::write(lim.join(format!("snap-lim-ab-{i:02}.txt")), "x").unwrap();
            }
            let img = probe.join("cust-photo.png");
            let png = test_png();
            std::fs::write(&img, &png).unwrap();
            seed_thumb(&img, &png);

            // 1. Exclusions, entry limits, and show_hidden snapshot on open.
            query(&mut h, "snap-excl-a");
            assert!(has_label(&h, "snap-excl-a.txt"));
            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.search_exclusions.push("snap-excl".into()))
            });
            type_q(&mut h, "b");
            settle(&mut h, None);
            assert!(has_label(&h, "snap-excl-ab.txt"));
            close_k(&mut h);

            query(&mut h, "snap-excl-ab");
            assert!(has_label(&h, "snap-excl-ab-keep.txt") && !has_label(&h, "snap-excl-ab.txt"));
            close_k(&mut h);

            h.runtime()
                .update(|a, _| shell::saved(a).change(|s| s.search_entry_limit = 3));
            query(&mut h, "snap-lim-ab");
            assert!(
                h.app().palette.state.items().len() <= 3
                    && h.app().palette.state.partial().is_some()
            );
            h.runtime()
                .update(|a, _| shell::saved(a).change(|s| s.search_entry_limit = 0));
            press(&mut h, Key::Backspace, Mods::default());
            settle(&mut h, None);
            assert!(h.app().palette.state.items().len() <= 3);
            close_k(&mut h);

            query(&mut h, "snap-hid-a");
            assert!(!has_label(&h, ".snap-hid-a.txt"));
            h.runtime().update(|a, _| a.browser.toggle_hidden());
            type_q(&mut h, "b");
            settle(&mut h, None);
            assert!(!has_label(&h, ".snap-hid-ab.txt"));
            close_k(&mut h);
            query(&mut h, "snap-hid-ab");
            assert!(has_label(&h, ".snap-hid-ab.txt"));
            close_k(&mut h);

            // 2. Search & Jump palettes reflect saved & live customizations and icon/thumb toggle.
            let (red, blue) = (
                FolderColorValue::Preset(FolderColor::Red),
                FolderColorValue::Preset(FolderColor::Blue),
            );
            let (c_red, c_blue) = (crate::slots::color_of(&red), crate::slots::color_of(&blue));
            h.runtime().update(|a, _| {
                shell::change_customization(a, |s| {
                    s.set_item_colors(std::slice::from_ref(&custom_dir), Some(&red));
                    s.set_item_icon(&custom_dir, Some("strata-terminal"));
                    s.set_item_colors(std::slice::from_ref(&img), Some(&blue));
                    s.set_item_icon(&img, Some("strata-file-code"));
                });
            });
            idle(&mut h);
            searched(&mut h, "cust-", 2);
            let find = |h: &Offscreen, name: &str| {
                h.app()
                    .palette
                    .state
                    .items()
                    .iter()
                    .enumerate()
                    .find(|(_, i)| i.label == name)
                    .map(|(i, x)| (i, x.clone()))
                    .unwrap()
            };
            let (_, cf) = find(&h, "cust-folder");
            assert_eq!(cf.color, c_red);
            assert_eq!(cf.glyph, Some(OwnedGlyph::Icon("strata-terminal".into())));
            let (ii, im) = find(&h, "cust-photo.png");
            assert!(im.thumb.is_none() && !has_thumb(&h, ii));

            h.runtime().update(|a, _| {
                shell::change_customization(a, |s| {
                    s.set_item_colors(std::slice::from_ref(&custom_dir), Some(&blue));
                    s.set_item_icon(&custom_dir, Some("emoji:🔥"));
                    s.clear_item_customization(&img);
                });
            });
            idle(&mut h);
            let (_, cf) = find(&h, "cust-folder");
            assert_eq!(cf.color, c_blue);
            assert_eq!(cf.glyph, Some(OwnedGlyph::Emoji("🔥".into())));
            let (ii, ci) = find(&h, "cust-photo.png");
            let restored = ci.thumb.unwrap();
            assert!(h.run_until(PATIENCE, |h| matches!(
                shell::thumbnails(h.app()).state(restored),
                State::Ready { .. }
            )));
            assert!(has_thumb(&h, ii));
            close_k(&mut h);

            h.app().palette.history.record(&custom_dir);
            press(&mut h, Key::Command('k'), ctrl_shift());
            idle(&mut h);
            assert_eq!(
                find(&h, "cust-folder").1.glyph,
                Some(OwnedGlyph::Emoji("🔥".into()))
            );
            h.runtime().update(|a, _| {
                shell::change_customization(a, |s| s.clear_item_customization(&custom_dir))
            });
            idle(&mut h);
            assert_eq!(find(&h, "cust-folder").1.glyph, None);
        },
    );
}

#[test]
fn search_palette_thumbnails_preferences_scroll_cancellation_and_worn_race() {
    use strata_fs::services::SearchItem;

    hosted_in(
        MODULE,
        "columns",
        "search_palette_thumbnails_preferences_scroll_cancellation_and_worn_race",
        |mut h| {
            let _folder = ready(&mut h);
            let home = crate::launch::home_directory();
            let (dir, rep, sdir) = (home.join("zprobe"), home.join("qrep"), home.join("wscroll"));
            for d in [&dir, &rep, &sdir] {
                std::fs::create_dir_all(d).unwrap();
            }
            let png = test_png();
            let (sample, model, broken, alpha, beta) = (
                dir.join("zprobe-img.png"),
                dir.join("zprobe-mod.stl"),
                dir.join("zprobe-bad.png"),
                rep.join("qrep-a.png"),
                rep.join("qrep-b.png"),
            );
            for p in [&sample, &alpha, &beta] {
                std::fs::write(p, &png).unwrap();
                seed_thumb(p, &png);
            }
            std::fs::write(&model, "solid x\nendsolid x\n").unwrap();
            seed_thumb(&model, &png);
            std::os::unix::fs::symlink(dir.join("missing.png"), &broken).unwrap();
            for i in 0..24 {
                let p = sdir.join(format!("wscroll-{i:02}.png"));
                std::fs::write(&p, &png).unwrap();
                seed_thumb(&p, &png);
            }
            let item_thumb = |h: &Offscreen, name: &str| {
                let items = h.app().palette.state.items();
                let i = items.iter().position(|x| x.label == name).unwrap();
                (i, items[i].thumb)
            };

            // 1. show_thumbnails false->true, broken symlink fails, STL live toggle, worn race, close cleanup.
            set_thumbs(&mut h, false);
            searched(&mut h, "zprobe-", 3);
            let (pi, pk) = item_thumb(&h, "zprobe-img.png");
            let pk = pk.unwrap();
            assert!(!has_thumb(&h, pi) && shell::thumbnails(h.app()).state(pk) == State::Empty);

            set_thumbs(&mut h, true);
            let links: Vec<_> = (h.app().palette.state.items().iter())
                .filter(|item| item.symlink)
                .map(|item| item.label.as_str())
                .collect();
            assert_eq!(links, ["zprobe-bad.png"]);
            let bk = item_thumb(&h, "zprobe-bad.png").1.unwrap();
            assert!(item_thumb(&h, "zprobe-mod.stl").1.is_none());
            wait_ready(&mut h, pk);
            assert!(h.run_until(PATIENCE, |h| matches!(
                shell::thumbnails(h.app()).state(bk),
                State::Failed { .. }
            )));
            assert!(h.app().palette.thumbs.has_viewer() && has_thumb(&h, pi));

            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.stl_thumbnails = true);
                shell::refresh_worn(a);
            });
            idle(&mut h);
            let (si, sk) = item_thumb(&h, "zprobe-mod.stl");
            wait_ready(&mut h, sk.unwrap());
            assert!(has_thumb(&h, si));
            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.stl_thumbnails = false);
                shell::refresh_worn(a);
            });
            idle(&mut h);
            assert!(item_thumb(&h, "zprobe-mod.stl").1.is_none());

            h.runtime().update(|a, tx| {
                let _ = a.palette.state.set_query("zprobe-other");
                a.palette.asked = a.palette.state.generation();
                shell::saved(a).change(|s| s.stl_thumbnails = true);
                shell::refresh_worn(a);
                let _ = <super::Palette as crate::slots::Part>::poll(a, tx.clock(), tx);
            });
            assert!(h.app().palette.state.busy() && item_thumb(&h, "zprobe-mod.stl").1.is_none());
            close_k(&mut h);
            assert!(!h.app().palette.thumbs.has_viewer());

            // 2. Replacing queued results cancels old thumb; scrolling decodes offscreen thumbs.
            h.runtime().update(|a, _| {
                let _ = a.window.thumbnails_mut().set_enabled(false);
            });
            searched(&mut h, "qrep-a", 1);
            let ak = item_thumb(&h, "qrep-a.png").1.unwrap();
            let b_item = SearchItem::for_test(beta, false);
            h.runtime().update(move |a, _| {
                let _ = a.window.thumbnails_mut().set_enabled(true);
                let g = a.palette.asked;
                super::thumbs::replace(a, &[b_item], g);
            });
            let bk2 = h.app().palette.thumbs.thumbnail_at(0).unwrap();
            wait_ready(&mut h, bk2);
            assert_eq!(shell::thumbnails(h.app()).state(ak), State::Empty);
            close_k(&mut h);

            searched(&mut h, "wscroll-", 24);
            let last_i = h.app().palette.state.items().len() - 1;
            let last_k = h.app().palette.state.items()[last_i].thumb.unwrap();
            assert_eq!(shell::thumbnails(h.app()).state(last_k), State::Empty);
            let (x, y) = middle(&h, "palette-results");
            h.runtime().wheel(x, y, -2000.0);
            h.runtime().frame(0.0);
            assert!(h.app().has_queued_changes());
            let deadline = std::time::Instant::now() + PATIENCE;
            while std::time::Instant::now() < deadline
                && !matches!(
                    shell::thumbnails(h.app()).state(last_k),
                    State::Ready { .. }
                )
            {
                if !h.turn_virtual_zero() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            assert!(matches!(
                shell::thumbnails(h.app()).state(last_k),
                State::Ready { .. }
            ));
            assert!(has_thumb(&h, last_i));
        },
    );
}

/// Installs the key backend behind `mode`'s hints.
fn install_key_backend() {
    let _ = strata_desktop::keys::install(
        &strata_desktop::keys::Xkb,
        strata_desktop::keys::conflicts::never_fires,
    );
}

#[test]
fn mode_redacts_remote_credentials_and_names_the_remote_scope() {
    install_key_backend();
    let roots = [std::path::PathBuf::from("smb://alice:secret@nas/Shared")];
    let mode = super::search::mode(&roots, false);
    let description = mode.description.expect("description");
    assert!(description.contains("smb://nas/Shared"), "{description}");
    assert!(!description.contains("secret"), "{description}");
    assert!(!description.contains("GVfs remote shares"), "{description}");
    let idle = mode.idle.expect("idle");
    assert_eq!(idle.first, tr("Type to search this remote location"));
    assert_eq!(idle.cleared, idle.first);
}

#[test]
fn mode_lists_local_roots_with_the_gvfs_note() {
    install_key_backend();
    let roots = [std::path::PathBuf::from("/home/alice")];
    let mode = super::search::mode(&roots, false);
    let description = mode.description.expect("description");
    assert!(description.contains("/home/alice"), "{description}");
    assert!(
        description.contains("GVfs remote shares are not included."),
        "{description}"
    );
    let idle = mode.idle.expect("idle");
    assert_eq!(idle.first, tr("Type to search Home and mounted drives"));
}

#[test]
fn remote_result_row_shows_the_path_as_the_location_bar_does_and_keeps_its_uri_as_id() {
    let uri = "smb://alice:secret@nas/Shared/caf%C3%A9/men%C3%BC.txt";
    let found = strata_fs::services::SearchItem::for_test(uri.into(), false);
    let row = super::search::item(&found, &strata_desktop::settings::Preferences::default());
    assert_eq!(row.detail, "smb://nas/Shared/café/menü.txt");
    assert_eq!(
        row.id, uri,
        "activation looks the hit up by its encoded URI"
    );
}
