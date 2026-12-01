// SPDX-License-Identifier: MIT

use strata_components::viewers::model::{CameraView, ModelState};
use strata_core::model::Location;
use strata_fs::services::{
    ModelEncoding, ModelMesh, ModelPreviewStage, ModelView as Camera, PreviewContent,
};
use strata_kit::theme::{Library, Rgba8};

use super::*;
use crate::{host::offscreen::Offscreen, shell, test_support::PATIENCE};

const STL: &str = "solid sample\nendsolid\n";

fn state(h: &Offscreen) -> Option<&ModelState> {
    match &h.app().preview.viewer {
        Viewer::Model(m) => Some(&m.state),
        _ => None,
    }
}
fn shows(h: &mut Offscreen, done: impl Fn(&ModelState) -> bool) {
    assert!(h.run_until(PATIENCE, |h| state(h).is_some_and(&done)));
}
fn mesh_rgba(view: Camera, rgba: [u8; 4]) -> PreviewContent {
    PreviewContent::Model {
        png: png_rgba(64, 64, rgba),
        mesh: Some(ModelMesh {
            view,
            encoding: ModelEncoding::AsciiStl,
            triangles: 1,
        }),
    }
}
fn pixel_sig(h: &Offscreen) -> Option<(u64, u64)> {
    match &h.app().preview.viewer {
        Viewer::Model(m) => Some(m.pixels().signature()),
        _ => None,
    }
}
fn open_model(
    h: &mut Offscreen,
    p: &Recorded,
    files: &[(&str, &str)],
    name: &str,
) -> tempfile::TempDir {
    install(h, p);
    let dir = listed_with(h, files);
    disable_auto_preview(h);
    select(h, &Location::local(dir.path().join(name)));
    focus_view(h);
    space(h);
    p.wait_for(h, 0);
    dir
}
fn next_cam(h: &mut Offscreen) {
    h.runtime().update(|a, tx| {
        if let Viewer::Model(m) = &mut a.preview.viewer
            && let Some(v) = m.state.step(1)
        {
            super::super::model::render_view(a, v, tx);
        }
    });
    while h.turn() {}
}

hosted_test!(
    model_cameras_badges_errors_embedded_and_stale_render_handling,
    |h| {
        let p = Recorded::default();
        let dir = open_model(
            &mut h,
            &p,
            &[
                ("sample.stl", STL),
                ("other.stl", STL),
                ("embedded.3mf", ""),
                ("oversized.stl", STL),
            ],
            "sample.stl",
        );
        shows(&mut h, |s| s.busy().is_some() && !s.has_image());
        let hover_picture = |h: &mut Offscreen| {
            let r = h
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("preview-model-picture"))
                .expect("model picture element")
                .rect;
            let rt = h.runtime();
            rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
            rt.frame(1.0 / 60.0);
            rt.cursor()
        };
        assert_eq!(hover_picture(&mut h), rune::Cursor::Wait);
        assert_eq!(
            state(&h)
                .and_then(|s| s.file().position)
                .map(|p| (p.index, p.count)),
            Some((4, 4))
        );

        p.progress(0, ModelPreviewStage::Rendering { triangles: 1 });
        shows(&mut h, |s| s.busy() == Some("Rendering 1 triangle…"));
        p.answer(0, mesh_rgba(Camera::FrontLeft, [255; 4]));
        shows(&mut h, ModelState::has_image);
        assert_eq!(hover_picture(&mut h), rune::Cursor::Grab);
        assert_eq!(
            state(&h).map(|s| (s.format_badge(), s.triangle_badge())),
            Some(("ASCII STL".into(), Some("1 triangle".into())))
        );

        next_cam(&mut h);
        p.wait_for(&mut h, 1);
        assert_eq!(p.request(1).model_view, Camera::BackLeft);
        assert_eq!(hover_picture(&mut h), rune::Cursor::Wait);
        p.answer(1, mesh_rgba(Camera::BackLeft, [255; 4]));
        shows(&mut h, |s| {
            s.camera() == CameraView::BackLeft && !s.rendering()
        });
        assert_eq!(hover_picture(&mut h), rune::Cursor::Grab);

        next_cam(&mut h);
        p.wait_for(&mut h, 2);
        p.fail(2, "The model renderer failed");
        shows(&mut h, |s| s.error().is_some() && s.has_image());

        next_cam(&mut h);
        p.wait_for(&mut h, 3);
        h.runtime().update(|a, _| {
            let e = a.preview.current.clone().unwrap();
            a.preview.viewer = super::super::model::opening(a, &e).unwrap();
        });
        p.answer(3, mesh_rgba(Camera::BackRight, [255; 4]));
        for _ in 0..20 {
            h.turn();
        }
        assert!(state(&h).is_some_and(|s| !s.has_image()));

        select(&mut h, &Location::local(dir.path().join("embedded.3mf")));
        p.wait_for(&mut h, 4);
        p.answer(
            4,
            PreviewContent::Model {
                png: png(32, 32),
                mesh: None,
            },
        );
        shows(&mut h, |s| s.plain() && s.mesh().is_none());

        select(&mut h, &Location::local(dir.path().join("oversized.stl")));
        p.wait_for(&mut h, 5);
        p.fail(5, "This model exceeds the 128 MiB preview limit.");
        wait_until(&mut h, |h| {
            matches!(h.app().preview.viewer, Viewer::Message { .. })
        });
    }
);

hosted_test!(
    model_theme_rerender_custom_preview_suspend_defer_and_mid_load_cancel,
    |h| {
        switch_theme(&mut h, "catppuccin-mocha");
        let dark = super::super::model::palette(&h.app().look);
        let p = Recorded::default();
        let _dir = open_model(&mut h, &p, &[("sample.stl", STL)], "sample.stl");
        assert_eq!(p.request(0).model_palette, dark);

        // Mid-load theme switch cancels initial render and switches palette.
        switch_theme(&mut h, "catppuccin-latte");
        let light = super::super::model::palette(&h.app().look);
        p.wait_for(&mut h, 1);
        assert!(light != dark && p.dropped_unanswered(0) && p.request(1).model_palette == light);
        p.answer(1, mesh_rgba(Camera::FrontLeft, [240, 242, 248, 255]));
        shows(&mut h, ModelState::has_image);

        next_cam(&mut h);
        p.wait_for(&mut h, 2);
        p.answer(2, mesh_rgba(Camera::BackLeft, [24, 28, 40, 255]));
        shows(&mut h, |s| {
            s.camera() == CameraView::BackLeft && !s.rendering()
        });
        let sig0 = pixel_sig(&h).unwrap();

        // Unrelated pref skips re-render; live custom preview re-renders preserving camera.
        h.runtime().update(|a, tx| {
            shell::saved(a).change(|p| p.preview_text_wrap = !p.preview_text_wrap);
            shell::follow_look_tx(a, tx);
        });
        while h.turn() {}
        assert_eq!(p.count(), 3);

        let mut custom = Library::new(Vec::new())
            .resolve(Some("catppuccin-latte"))
            .clone();
        custom.colors.accent = Rgba8::rgb(0xff, 0x00, 0x00);
        h.runtime().update(move |a, tx| {
            shell::saved(a).set_theme_preview(custom);
            shell::follow_look_tx(a, tx);
        });
        while h.turn() {}
        p.wait_for(&mut h, 3);
        assert_eq!(p.request(3).model_view, Camera::BackLeft);
        p.answer(3, mesh_rgba(Camera::BackLeft, [255, 220, 220, 255]));
        shows(&mut h, |s| !s.rendering());
        let custom_sig = pixel_sig(&h).unwrap();
        assert!(custom_sig.0 == sig0.0 && custom_sig.1 > sig0.1);

        // Suspend defers theme re-render until widened; closed drawer skips.
        set_drawer_suspended(&mut h, true);
        h.runtime().update(|a, tx| {
            shell::saved(a).clear_theme_preview();
            shell::follow_look_tx(a, tx);
        });
        switch_theme(&mut h, "catppuccin-mocha");
        assert_eq!(p.count(), 4);
        set_drawer_suspended(&mut h, false);
        p.wait_for(&mut h, 4);
        assert_eq!(
            (p.request(4).model_palette, p.request(4).model_view),
            (dark, Camera::BackLeft)
        );
        p.answer(4, mesh_rgba(Camera::BackLeft, [20, 24, 36, 255]));
        shows(&mut h, |s| {
            s.camera() == CameraView::BackLeft && !s.rendering()
        });

        esc(&mut h);
        switch_theme(&mut h, "catppuccin-latte");
        assert_eq!(p.count(), 5);
    }
);
