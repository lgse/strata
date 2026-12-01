// SPDX-License-Identifier: MIT

use std::{os::unix::fs::MetadataExt, path::Path, time::Duration};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{contract::EntrySource, thumbnails::State};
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

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}
fn letter(host: &mut Offscreen, s: &str) {
    press(host, Key::Text(s.to_owned()), Mods::default());
}
fn act(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    host.runtime().update(f);
    while host.turn() {}
}
fn peek_shown(host: &Offscreen) -> bool {
    !all(&host.tree(), &|n| text(n, "name") == "Folder peek").is_empty()
}
fn open(host: &Offscreen) -> bool {
    host.app().peek.state.target().is_some()
}
fn peeked(host: &Offscreen) -> Vec<String> {
    host.app()
        .peek
        .entries
        .iter()
        .map(|e| e.display_name.clone())
        .collect()
}
fn switch_view(host: &mut Offscreen, mode: &'static str) {
    act(host, move |a, tx| {
        let _ = shell::show_view(a, mode, tx);
        if let Some(v) = shell::view_focus(a).map(str::to_owned) {
            tx.focus(v, true);
        }
    });
}
fn select(host: &mut Offscreen, root: &Path, name: &str) {
    let loc = Location::local(root.join(name));
    act(host, move |a, tx| {
        let id = shell::id_of(a, &loc);
        (shell::shown_view(a).expect("v").rows.select_only)(a, (0, id), tx);
    });
}
fn open_dir(host: &mut Offscreen, path: &Path, select_name: &str) {
    host.app().open(Location::local(path));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while host.turn() {}
    act(host, |a, tx| {
        tx.focus(shell::view_focus(a).expect("v").to_owned(), true)
    });
    select(host, path, select_name);
}
fn live_el(host: &Offscreen, key: &str) -> rune::ElementInfo {
    host.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
}
fn centre_of(host: &Offscreen, label: &str) -> (f32, f32) {
    let [x, y, w, h] = host
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.text.as_deref() == Some(label))
        .expect(label)
        .visible;
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}
fn resize(host: &mut Offscreen, w: f32, h: f32) {
    host.runtime().set_viewport((w, h), 1.0);
    while host.turn() || host.runtime().has_pending_input() {}
}
fn hover_entry(host: &mut Offscreen, name: &str) {
    host.runtime().pointer_move(4.0, 4.0);
    let _ = host.run_until(Duration::from_millis(150), |_| false);
    let (x, y) = centre_of(host, name);
    host.runtime().pointer_move(x + 1.0, y);
    host.turn();
    host.runtime().pointer_move(x, y);
    host.turn();
}
fn assert_inside(host: &Offscreen, card: &str, b: [f32; 4]) {
    let c = live_el(host, card).rect;
    assert!(
        c[2] > 0.0 && c[0] >= b[0] - 0.5 && c[0] + c[2] <= b[0] + b[2] + 0.5,
        "{c:?} vs {b:?}"
    );
}
fn commit_tenxer(host: &mut Offscreen, trig: &str, query: &str, exp: &str) {
    letter(host, trig);
    for ch in query.chars() {
        letter(host, &ch.to_string());
    }
    press(host, Key::Enter, Mods::default());
    let e = exp.to_owned();
    assert!(host.run_until(PATIENCE, |h| {
        h.app().filter.pane.shows()
            && crate::filter::targets::under_cursor(h.app())
                .is_some_and(|(_, en)| en.display_name == e)
    }));
    while host.turn() {}
}

#[test]
fn peek_keyboard_pointer_reload_drag_bounds_reduced_motion_and_thumbnails() {
    hosted_after(
        MODULE,
        "peek_keyboard_pointer_reload_drag_bounds_reduced_motion_and_thumbnails",
        || {
            let f = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(f.parent().expect("dir")).expect("mkdir");
            std::fs::write(
                f,
                "browser_mode = \"list\"\ntenxer_mode = true\nfolder_peeking = false\n",
            )
            .expect("settings");
        },
        |mut host| {
            let ctrl_shift = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };
            let root = tempfile::tempdir().expect("folder");
            std::fs::create_dir_all(root.path().join("pictures/nested_dir")).expect("nested");
            std::fs::create_dir(root.path().join("documents")).expect("docs");
            for (p, c) in [
                ("documents/a.txt", "a"),
                ("documents/b.txt", "b"),
                ("pictures/nested_dir/c.txt", "c"),
                ("readme.md", "r"),
            ] {
                std::fs::write(root.path().join(p), c).expect("w");
            }
            open_dir(&mut host, root.path(), "documents");

            // 1) `f` filter & `s` search hits peek; Escape closes peek before filter/search.
            commit_tenxer(&mut host, "f", "s", "documents");
            letter(&mut host, "i");
            assert!(open(&host) && host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 2));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!open(&host) && host.app().filter.pane.shows());
            press(&mut host, Key::Escape, Mods::default());

            commit_tenxer(&mut host, "s", "nested_dir", "nested_dir");
            letter(&mut host, "i");
            assert!(host.run_until(PATIENCE, |h| peeked(h) == vec!["c.txt"]));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!open(&host) && crate::filter::search_active(host.app()));
            press(&mut host, Key::Escape, Mods::default());

            // 2) Escape keeps selection; click & 10xer exit close; Ctrl+R keeps peek.
            select(&mut host, root.path(), "documents");
            letter(&mut host, "i");
            assert!(open(&host) && peek_shown(&host));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!open(&host) && host.app().browser().selected_positions(0) == vec![0]);

            letter(&mut host, "i");
            let pic = centre_of(&host, "pictures");
            host.runtime().pointer_move(pic.0, pic.1);
            host.runtime().pointer_down(pic.0, pic.1);
            host.turn();
            host.runtime().pointer_up(pic.0, pic.1);
            while host.turn() {}
            assert!(!open(&host));

            select(&mut host, root.path(), "documents");
            letter(&mut host, "i");
            assert!(host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 2));
            let before = peeked(&host);
            press(&mut host, Key::Function(5), Mods::default());
            let _ = host.run_until(Duration::from_millis(250), |_| false);
            assert!(open(&host) && peeked(&host) == before);

            press(&mut host, Key::Command('m'), ctrl_shift);
            assert!(!shell::preferences(host.app()).tenxer_mode && !open(&host));
            press(&mut host, Key::Command('m'), ctrl_shift);

            // 3) Pointer peek: live pref toggle, F5 reload survival, leave, drag cancel, reduced motion, viewport bounds, hscroll.
            act(&mut host, |a, tx| {
                shell::saved(a).change(|s| s.folder_peeking = true);
                shell::settle(a, tx);
            });
            hover_entry(&mut host, "documents");
            assert!(host.run_until(PATIENCE, |h| open(h) && h.app().peek.entries.len() == 2));
            let (serial, before) = (
                host.app().peek.state.target().unwrap().serial,
                peeked(&host),
            );
            std::fs::write(root.path().join("documents/fresh.txt"), "f").expect("f");
            press(&mut host, Key::Function(5), Mods::default());
            let _ = host.run_until(Duration::from_millis(250), |_| false);
            assert!(
                open(&host)
                    && host.app().peek.state.target().map(|t| t.serial) == Some(serial)
                    && peeked(&host) == before
            );
            host.runtime().pointer_move(4.0, 4.0);
            assert!(host.run_until(PATIENCE, |h| !open(h) && !peek_shown(h)));

            hover_entry(&mut host, "documents");
            assert!(host.run_until(PATIENCE, |h| open(h) && !h.app().peek.entries.is_empty()));
            let (from, to) = (centre_of(&host, "documents"), centre_of(&host, "pictures"));
            host.runtime().pointer_down(from.0, from.1);
            host.turn();
            for s in 1..=6 {
                let t = s as f32 / 6.0;
                host.runtime()
                    .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                host.turn();
            }
            assert!(crate::dnd::is_dragging(host.app()) && !open(&host));
            host.runtime().pointer_move(4.0, 4.0);
            host.turn();
            host.runtime().pointer_up(4.0, 4.0);
            while host.turn() {}

            select(&mut host, root.path(), "documents");
            host.runtime().set_system_reduced_motion(true);
            host.step_virtual(0.0);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("i".into()),
                    mods: Mods::default(),
                },
            );
            host.step_virtual(0.0);
            let snap = live_el(&host, "list-peek-card");
            assert!(
                (snap.rect[0] - snap.target[0]).abs() < 0.1 && (snap.opacity - 1.0).abs() < 1e-3
            );
            letter(&mut host, "i");

            resize(&mut host, 280.0, 400.0);
            letter(&mut host, "i");
            assert!(!open(&host));
            resize(&mut host, 500.0, 400.0);
            let bounds = live_el(&host, "list-scroll").rect;
            letter(&mut host, "i");
            assert_inside(&host, "list-peek-card", bounds);
            act(&mut host, |_, tx| {
                tx.scroll_to_instant("list-scroll", 120.0, 0.0)
            });
            assert!(!open(&host));

            // 4) Peek thumbnails: PNG ready, broken symlink failed, STL & show_thumbnails toggles, cancel on target switch.
            resize(&mut host, 1200.0, 800.0);
            let troot = tempfile::tempdir().expect("troot");
            let (media, alpha_dir, beta_dir) = (
                troot.path().join("media"),
                troot.path().join("alpha-dir"),
                troot.path().join("beta-dir"),
            );
            for d in [&media, &alpha_dir, &beta_dir] {
                std::fs::create_dir(d).expect("mkdir");
            }
            let mut png = Vec::new();
            image::RgbaImage::from_pixel(32, 24, image::Rgba([40, 160, 210, 255]))
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .expect("png");
            let (sample, stl, alpha_png) = (
                media.join("sample.png"),
                media.join("part.stl"),
                alpha_dir.join("alpha.png"),
            );
            std::fs::write(&sample, &png).expect("png");
            std::fs::write(&stl, "solid empty\nendsolid empty\n").expect("stl");
            std::os::unix::fs::symlink(media.join("missing.png"), media.join("broken.png"))
                .expect("sym");
            std::fs::write(&alpha_png, &png).expect("alpha");
            for p in [&sample, &stl, &alpha_png] {
                let (m, pb, b) = (
                    std::fs::metadata(p).unwrap().mtime(),
                    p.clone(),
                    png.clone(),
                );
                std::thread::spawn(move || strata_fs::adapters::thumbnail_cache::store(&pb, m, &b))
                    .join()
                    .expect("store");
            }
            let row_thumb = |h: &Offscreen, name: &str| {
                let r = &h.app().peek.rows;
                let e = (0..r.len())
                    .find_map(|i| (r.entry(i).name == name).then(|| r.entry(i)))
                    .expect("row");
                (e.id, e.thumbnail)
            };
            let has_thumb = |h: &Offscreen, id: strata_components::contract::EntryId| {
                let needle = format!("/peek-row-{}/", id.get());
                h.elements().iter().any(|e| {
                    !e.exiting
                        && e.key.as_deref() == Some(strata_components::thumbnails::THUMB)
                        && e.path.contains(&needle)
                })
            };
            open_dir(&mut host, troot.path(), "media");
            letter(&mut host, "i");
            assert!(host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 3));
            let (png_id, png_key) = row_thumb(&host, "sample.png");
            let png_key = png_key.expect("png");
            let (stl_id, stl_off) = row_thumb(&host, "part.stl");
            let broken_key = row_thumb(&host, "broken.png").1.expect("broken");
            assert!(stl_off.is_none());
            assert!(host.run_until(PATIENCE, |h| matches!(
                shell::thumbnails(h.app()).state(png_key),
                State::Ready { .. }
            )));
            assert!(host.run_until(PATIENCE, |h| matches!(
                shell::thumbnails(h.app()).state(broken_key),
                State::Failed { .. }
            )));
            assert!(has_thumb(&host, png_id) && !has_thumb(&host, stl_id));

            act(&mut host, |a, _| {
                shell::saved(a).change(|s| s.stl_thumbnails = true);
                shell::refresh_worn(a);
            });
            let stl_key = row_thumb(&host, "part.stl").1.expect("stl");
            assert!(
                host.run_until(PATIENCE, |h| matches!(
                    shell::thumbnails(h.app()).state(stl_key),
                    State::Ready { .. }
                )) && has_thumb(&host, stl_id)
            );
            for en in [false, true] {
                act(&mut host, move |a, _| {
                    shell::saved(a).change(|s| s.show_thumbnails = en);
                    let _ = a.window.thumbnails_mut().set_enabled(en);
                });
                assert_eq!(has_thumb(&host, png_id), en);
            }
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().peek.thumbs.id().is_none());

            act(&mut host, |a, _| {
                let _ = a.window.thumbnails_mut().set_enabled(false);
            });
            select(&mut host, troot.path(), "alpha-dir");
            letter(&mut host, "i");
            assert!(host.run_until(PATIENCE, |h| h.app().peek.entries.len() == 1));
            let alpha_key = row_thumb(&host, "alpha.png").1.expect("alpha");
            let beta = (0..host.app().browser().column_entry_counts(0).unwrap().total)
                .filter_map(|p| host.app().browser().entry_at(0, p))
                .find(|e| e.display_name == "beta-dir")
                .unwrap();
            act(&mut host, move |a, tx| {
                let _ = a.window.thumbnails_mut().set_enabled(true);
                super::listen_to(a, 0, beta);
                let _ = <crate::list::List as crate::slots::Part>::poll(a, tx.clock(), tx);
            });
            assert_eq!(shell::thumbnails(host.app()).state(alpha_key), State::Empty);
            host.app().browser().close_peek();
            while host.turn() {}
            select(&mut host, troot.path(), "alpha-dir");
            letter(&mut host, "i");
            assert!(host.run_until(PATIENCE, |h| matches!(
                shell::thumbnails(h.app()).state(alpha_key),
                State::Ready { .. }
            )));
            press(&mut host, Key::Escape, Mods::default());

            // 5) Icons supports peek; files & Columns never peek.
            switch_view(&mut host, "icons");
            open_dir(&mut host, root.path(), "documents");
            resize(&mut host, 400.0, 400.0);
            letter(&mut host, "i");
            assert!(open(&host) && host.run_until(PATIENCE, |h| !h.app().peek.entries.is_empty()));
            let vp = host.app().icons.single.pane.collection().viewport();
            assert_inside(&host, "icons-peek-card", [vp.x, vp.y, vp.w, vp.h]);
            letter(&mut host, "l");
            assert!(!open(&host));
            select(&mut host, root.path(), "readme.md");
            letter(&mut host, "i");
            assert!(!open(&host));
            switch_view(&mut host, "columns");
            select(&mut host, root.path(), "documents");
            letter(&mut host, "i");
            assert!(!open(&host));
        },
    );
}
