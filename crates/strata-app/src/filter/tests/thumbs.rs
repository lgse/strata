// SPDX-License-Identifier: MIT

use std::{path::Path, time::UNIX_EPOCH};

use strata_components::{
    contract::{EntrySource, ThumbKey},
    thumbnails::State,
};
use strata_core::model::Location;
use strata_fs::adapters::thumbnail_cache;

use super::super::{Where, commit_listing_filter, commit_listing_search, flush_search, open};
use crate::{
    App,
    commands::{self, On},
    host::offscreen::Offscreen,
    shell,
    startup::{UiThread, load_settings},
    test_support::{PATIENCE, in_own_process},
};

const MODULE: &str = "filter::tests::thumbs";
const FILLER_COUNT: usize = 200;

fn write_cached_png(path: &Path, rgb: [u8; 3]) {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, &png).unwrap();
    let mtime = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let owned = path.to_path_buf();
    std::thread::spawn(move || thumbnail_cache::store(&owned, mtime, &png))
        .join()
        .unwrap();
}

fn image_fixture() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    write_cached_png(&folder.path().join("a_onscreen.png"), [30, 140, 220]);
    for i in 0..FILLER_COUNT {
        std::fs::write(folder.path().join(format!("b_{i:03}.txt")), "").unwrap();
    }
    write_cached_png(&folder.path().join("z_offscreen.png"), [220, 90, 40]);
    let sub = folder.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    write_cached_png(&sub.join("nested_pic.png"), [50, 190, 110]);
    folder
}

fn key_in(source: &dyn EntrySource, name: &str) -> Option<ThumbKey> {
    (0..source.len()).find_map(|i| {
        let e = source.entry(i);
        (e.name == name).then_some(e.thumbnail).flatten()
    })
}
fn hit_key(a: &App, place: Where, name: &str) -> Option<ThumbKey> {
    place
        .shows_hits(a, 0)
        .then(|| key_in(place.shown_with_selection(a, 0)?.0, name))?
}
fn is_ready(a: &App, key: ThumbKey) -> bool {
    matches!(shell::thumbnails(a).state(key), State::Ready { .. })
}
fn wait_ready(h: &mut Offscreen, key: ThumbKey, ctx: &str) {
    assert!(h.run_until(PATIENCE, |h| is_ready(h.app(), key)), "{ctx}");
}
fn wait_hit(h: &mut Offscreen, place: Where, name: &str) -> ThumbKey {
    assert!(h.run_until(PATIENCE, |h| hit_key(h.app(), place, name).is_some()));
    hit_key(h.app(), place, name).unwrap()
}

fn open_host(ui: UiThread, mode: &str, extra: &str, place: Where, dir: &Path) -> Offscreen {
    let cfg = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(&cfg, format!("browser_mode = \"{mode}\"\n{extra}")).unwrap();
    let mut h = Offscreen::new(ui, load_settings());
    h.app().open(Location::local(dir));
    assert!(h.run_until(PATIENCE, |h| {
        place.listed(h.app(), 0)
            && place
                .listing(h.app(), 0)
                .is_some_and(|l| l.len() >= FILLER_COUNT + 2)
    }));
    h
}

fn filter_for(h: &mut Offscreen, place: Where, query: &str, expected: &str) -> ThumbKey {
    h.runtime().update(|a, tx| {
        assert!(open(a, Some(query), tx));
        flush_search(a, query, tx);
    });
    wait_hit(h, place, expected)
}

#[test]
fn filtered_tenxer_toggle_and_view_switch_thumbnails_load_across_views() {
    in_own_process(
        &format!("{MODULE}::filtered_tenxer_toggle_and_view_switch_thumbnails_load_across_views"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = image_fixture();

            for (mode, place) in [
                ("columns", Where::Columns),
                ("list", Where::List),
                ("icons", Where::Icons),
            ] {
                // 1. Ctrl+F onscreen reuse, offscreen hit, subfolder hit, and 10xer `f`/`s` hits.
                let mut h = open_host(
                    ui,
                    mode,
                    "show_thumbnails = true\nfilter_include_subfolders = true\n",
                    place,
                    folder.path(),
                );
                let onscreen =
                    key_in(place.listing(h.app(), 0).unwrap(), "a_onscreen.png").unwrap();
                wait_ready(&mut h, onscreen, mode);
                let offscreen =
                    key_in(place.listing(h.app(), 0).unwrap(), "z_offscreen.png").unwrap();
                assert_eq!(shell::thumbnails(h.app()).state(offscreen), State::Empty);

                let hit_on = filter_for(&mut h, place, "a_onscreen", "a_onscreen.png");
                assert_eq!(hit_on, onscreen);
                assert!(is_ready(h.app(), hit_on));
                let hit_off = filter_for(&mut h, place, "z_offscreen", "z_offscreen.png");
                wait_ready(&mut h, hit_off, mode);
                let hit_sub = filter_for(&mut h, place, "nested_pic", "nested_pic.png");
                wait_ready(&mut h, hit_sub, mode);

                h.runtime().update(|a, tx| {
                    shell::saved(a).change(|s| s.tenxer_mode = true);
                    commit_listing_filter(a, "z_offscreen", tx);
                });
                let k = wait_hit(&mut h, place, "z_offscreen.png");
                wait_ready(&mut h, k, mode);
                h.runtime()
                    .update(|a, tx| commit_listing_search(a, "nested_pic", tx));
                let k = wait_hit(&mut h, place, "nested_pic.png");
                wait_ready(&mut h, k, mode);
                drop(h);

                // 2. Toggling show_thumbnails while filtered + Columns->Icons view switch.
                let mut h = open_host(
                    ui,
                    mode,
                    "show_thumbnails = false\nfilter_include_subfolders = true\n",
                    place,
                    folder.path(),
                );
                let hit = filter_for(&mut h, place, "nested_pic", "nested_pic.png");
                h.runtime().frame(0.1);
                assert!(
                    !shell::thumbnails(h.app()).enabled()
                        && shell::thumbnails(h.app()).state(hit) == State::Empty
                );

                if place == Where::Columns {
                    h.runtime().update(|a, tx| {
                        commands::run(a, "view-icons", On::Focus, tx);
                    });
                    assert!(
                        h.run_until(PATIENCE, |h| Where::shown(h.app()) == Some(Where::Icons)
                            && hit_key(h.app(), Where::Icons, "nested_pic.png").is_some())
                    );
                    h.runtime().update(|a, _| {
                        let _ = a.window.thumbnails_mut().set_enabled(true);
                    });
                    let icons_hit = hit_key(h.app(), Where::Icons, "nested_pic.png").unwrap();
                    wait_ready(&mut h, icons_hit, "columns->icons");
                } else {
                    h.runtime().update(|a, _| {
                        let _ = a.window.thumbnails_mut().set_enabled(true);
                    });
                    wait_ready(&mut h, hit, mode);
                    h.runtime().update(|a, _| {
                        let _ = a.window.thumbnails_mut().set_enabled(false);
                    });
                    h.runtime().frame(0.2);
                    assert!(!shell::thumbnails(h.app()).enabled());
                }
            }
        },
    );
}
