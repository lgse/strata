// SPDX-License-Identifier: MIT

//! Zoom in the preview's pictures and PDF pages: the key map's reset and sharper renders.

use std::time::Duration;

use rune::{Key, WheelEvent};
use strata_components::viewers::viewport::Mode;
use strata_core::model::Location;
use strata_desktop::settings::{KeymapOverrides, TextSize};
use strata_fs::services::PreviewContent;
use strata_preview::sandbox::ImageRenderEdge;

use super::{
    pdf::{PAGES, pdf_state, show_pdf},
    *,
};
use crate::{host::offscreen::Offscreen, preview::pdf, test_support::hosted_after};

/// Longer than a zoom takes to settle before a sharper render is asked for.
const QUIET: Duration = Duration::from_millis(400);
const PICTURE: &str = "preview-image-picture";
const ROTATE_LEFT: &str = "preview-image-rotate-left";
const ROTATE_RIGHT: &str = "preview-image-rotate-right";
const RESET_ORIENTATION: &str = "preview-image-reset-orientation";

struct Zoomable {
    test: &'static str,
    show: fn(&mut Offscreen) -> tempfile::TempDir,
    zoom_in: fn(&mut Offscreen),
    zoomed: fn(&Offscreen) -> bool,
}

const PDF: Zoomable = Zoomable {
    test: "zoom::the_pdf_zoom_reset_follows_the_key_map_ahead_of_the_text_size",
    show: |h| show_pdf(h, &Recorded::default(), PAGES, None),
    zoom_in: |h| {
        h.runtime().update(|a, tx| {
            if let Viewer::Pdf(p) = &mut a.preview.viewer {
                p.state.set_level(2.0);
            }
            tx.focus(pdf::PDF_KEY, true);
        });
        wait_until(h, |h| pdf_state(h).level() > 1.5);
    },
    zoomed: |h| pdf_state(h).level() > 1.5,
};

const IMAGE: Zoomable = Zoomable {
    test: "zoom::the_image_zoom_reset_follows_the_key_map_ahead_of_the_text_size",
    show: |h| show_image(h, None),
    zoom_in: |h| {
        upd(h, |a, tx| {
            if let Viewer::Image(img) = &mut a.preview.viewer {
                img.viewport.zoom_step(2);
            }
            tx.focus(PICTURE, true);
        });
        assert_eq!(focused_key(h).as_deref(), Some(PICTURE));
    },
    zoomed: |h| image(h).viewport.mode() == Mode::Free,
};

fn image(h: &Offscreen) -> &crate::preview::image::ImageViewer {
    match &h.app().preview.viewer {
        Viewer::Image(img) => img,
        _ => panic!("an image preview"),
    }
}

/// Shows `photo.png` decoded at 800 × 600, from a source `source` pixels in size.
fn show_image(h: &mut Offscreen, source: Option<(u32, u32)>) -> tempfile::TempDir {
    let dir = listed_with(h, &[("photo.png", "not read: the preview is handed in")]);
    disable_auto_preview(h);
    select(h, &Location::local(dir.path().join("photo.png")));
    show_rasterized(h, "image/png", png(800, 600), source);
    wait_until(
        h,
        |h| matches!(&h.app().preview.viewer, Viewer::Image(img) if img.viewport.level().is_some()),
    );
    dir
}

fn zoom_reset_follows_the_key_map(z: Zoomable) {
    hosted_after(
        MODULE,
        z.test,
        || {
            let f = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(
                f,
                "text_size = 21\n[keymap.default]\npdf_zoom_reset = [\"<Control>e\"]\n",
            )
            .unwrap();
        },
        |mut h| {
            let _dir = (z.show)(&mut h);
            (z.zoom_in)(&mut h);
            press(&mut h, Key::Command('e'), CTRL_CMD);
            assert!(!(z.zoomed)(&h) && shell::preferences(h.app()).text_size == TextSize::new(21));

            (z.zoom_in)(&mut h);
            press(&mut h, Key::Command('0'), CTRL_CMD);
            assert!((z.zoomed)(&h) && shell::preferences(h.app()).text_size == TextSize::default());

            set_prefs(&mut h, |s| {
                s.keymap = KeymapOverrides::default();
                s.text_size = TextSize::new(21);
            });
            (z.zoom_in)(&mut h);
            press(&mut h, Key::Command('0'), CTRL_CMD);
            assert!(!(z.zoomed)(&h) && shell::preferences(h.app()).text_size == TextSize::new(21));
        },
    );
}

#[test]
fn the_pdf_zoom_reset_follows_the_key_map_ahead_of_the_text_size() {
    zoom_reset_follows_the_key_map(PDF);
}

#[test]
fn the_image_zoom_reset_follows_the_key_map_ahead_of_the_text_size() {
    zoom_reset_follows_the_key_map(IMAGE);
}

fn ctrl_wheel_in(h: &mut Offscreen, turns: usize) {
    let (x, y) = element_center(h, PICTURE);
    for _ in 0..turns {
        h.runtime()
            .wheel_event(WheelEvent::new(0.0, 120.0).at(x, y).mods(CTRL));
        while h.turn() {}
    }
}

fn texture(h: &Offscreen) -> (u32, u32) {
    image(h).pixels.size()
}

fn level_label(h: &Offscreen) -> Option<String> {
    h.runtime_ref()
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(PICTURE))
        .and_then(|(_, n)| n.value().map(str::to_owned))
}

fn orientation_reset_enabled(h: &Offscreen) -> bool {
    let tree = h.runtime_ref().accessibility_tree().nodes;
    let (_, button) = tree
        .iter()
        .find(|(_, n)| n.author_id() == Some(RESET_ORIENTATION))
        .expect("Reset orientation button in the accessibility tree");
    !button.is_disabled()
}

hosted_test!(reset_orientation_refits_from_any_turn, |h| {
    let _dir = show_image(&mut h, None);
    let initial = image(&h).viewport.content();
    assert!(!orientation_reset_enabled(&h));

    for (turns, button) in [(1, ROTATE_LEFT), (2, ROTATE_RIGHT), (3, ROTATE_LEFT)] {
        for _ in 0..turns {
            click_key(&mut h, button);
        }
        assert!(orientation_reset_enabled(&h));
        ctrl_wheel_in(&mut h, 3);
        assert_eq!(image(&h).viewport.mode(), Mode::Free);

        focus_key(&mut h, ROTATE_RIGHT);
        key(&mut h, Key::Tab);
        assert_eq!(focused_key(&h).as_deref(), Some(RESET_ORIENTATION));
        key(&mut h, Key::Enter);
        assert_eq!(image(&h).viewport.content(), initial);
        assert_eq!(image(&h).viewport.mode(), image(&h).viewport.default_mode());
        assert!(!orientation_reset_enabled(&h));
    }
});

hosted_test!(picture_rotation_refits_and_wraps_without_writing, |h| {
    let dir = show_image(&mut h, None);
    let path = dir.path().join("photo.png");
    let original = std::fs::read(&path).unwrap();
    let initial = image(&h).viewport.content();
    let turned = Some([600.0, 800.0]);
    ctrl_wheel_in(&mut h, 3);
    assert_eq!(image(&h).viewport.mode(), Mode::Free);

    focus_key(&mut h, PICTURE);
    key(&mut h, Key::Tab);
    assert_eq!(focused_key(&h).as_deref(), Some(ROTATE_LEFT));
    key(&mut h, Key::Enter);
    assert_eq!(image(&h).viewport.content(), turned);
    assert_eq!(image(&h).viewport.mode(), image(&h).viewport.default_mode());

    key(&mut h, Key::Tab);
    assert_eq!(focused_key(&h).as_deref(), Some(ROTATE_RIGHT));
    key(&mut h, Key::Enter);
    assert_eq!(image(&h).viewport.content(), initial);
    for expected in [turned, initial, turned, initial] {
        click_key(&mut h, ROTATE_RIGHT);
        assert_eq!(image(&h).viewport.content(), expected);
    }
    assert!(!orientation_reset_enabled(&h));
    assert_eq!(std::fs::read(path).unwrap(), original);
});

hosted_test!(only_picture_previews_offer_rotation, |h| {
    let _dir = listed_with(&mut h, &[("book.cbz", "not read")]);
    disable_auto_preview(&mut h);
    show_rasterized(&mut h, "application/vnd.comicbook+zip", png(800, 600), None);
    assert!(
        h.runtime_ref()
            .accessibility_tree()
            .nodes
            .iter()
            .all(|(_, n)| !matches!(
                n.author_id(),
                Some(ROTATE_LEFT | ROTATE_RIGHT | RESET_ORIENTATION)
            ))
    );
});

hosted_test!(
    turning_a_zoomed_picture_drops_its_pending_sharper_render,
    |h| {
        let p = Recorded::default();
        install(&mut h, &p);
        let _dir = show_image(&mut h, Some((6000, 4500)));
        let asked = p.count();
        focus_key(&mut h, ROTATE_RIGHT);
        let (x, y) = element_center(&mut h, PICTURE);
        // The clock stands still between the zoom and the turn, so the render cannot settle first.
        for _ in 0..4 {
            h.runtime()
                .wheel_event(WheelEvent::new(0.0, 120.0).at(x, y).mods(CTRL));
            h.step_virtual(0.0);
        }
        assert_eq!(image(&h).viewport.mode(), Mode::Free);
        key(&mut h, Key::Enter);
        assert_eq!(image(&h).viewport.content(), Some([600.0, 800.0]));
        assert!(!h.run_until(QUIET, |_| p.count() > asked));
    }
);

hosted_test!(
    zoomed_images_ask_once_for_a_sharper_render_within_the_cap,
    |h| {
        let p = Recorded::default();
        install(&mut h, &p);

        // A source no larger than its preview has nothing sharper to show.
        let _small = show_image(&mut h, None);
        let asked = p.count();
        ctrl_wheel_in(&mut h, 3);
        assert!(image(&h).viewport.mode() == Mode::Free);
        assert!(!h.run_until(QUIET, |_| p.count() > asked));

        // A large source: one render once the wheel rests, sized to the zoom and capped.
        let _large = show_image(&mut h, Some((6000, 4500)));
        let asked = p.count();
        click_key(&mut h, ROTATE_RIGHT);
        ctrl_wheel_in(&mut h, 4);
        p.wait_for(&mut h, asked);
        assert!(!h.run_until(QUIET, |_| p.count() > asked + 1));
        let edge = p.request(asked).image_edge.map(ImageRenderEdge::get);
        assert!(
            edge.is_some_and(|e| e > ImageRenderEdge::DEFAULT && e <= ImageRenderEdge::MAX),
            "{edge:?}"
        );
        assert!(level_label(&h).is_some_and(|v| v.ends_with('%') && v != "100%"));

        p.answer(
            asked,
            PreviewContent::Rasterized {
                png: png(2048, 1536),
                source_size: Some((6000, 4500)),
            },
        );
        wait_until(&mut h, |h| texture(h) == (2048, 1536));
        assert_eq!(image(&h).viewport.content(), Some([600.0, 800.0]));

        // A render that fails, or comes back no sharper, is not asked for again, however far
        // the zoom goes.
        for no_sharper in [None, Some(png(800, 600))] {
            let _unhelped = show_image(&mut h, Some((1600, 1200)));
            let asked = p.count();
            ctrl_wheel_in(&mut h, 4);
            p.wait_for(&mut h, asked);
            match no_sharper {
                Some(png) => p.answer(
                    asked,
                    PreviewContent::Rasterized {
                        png,
                        source_size: Some((1600, 1200)),
                    },
                ),
                None => p.fail(asked, "Preview unavailable"),
            }
            h.run_until(QUIET, |_| false);
            ctrl_wheel_in(&mut h, 6);
            assert!(!h.run_until(QUIET, |_| p.count() > asked + 1));
            assert_eq!(texture(&h), (800, 600));
        }
    }
);
