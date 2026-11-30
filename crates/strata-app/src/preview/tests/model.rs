// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_components::viewers::model::{CameraView, ModelState};
use strata_core::model::Location;
use strata_fs::services::{
    ModelEncoding, ModelMesh, ModelPreviewStage, ModelView as Camera, PreviewContent,
};
use strata_kit::theme::{Library, Rgba8};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, press,
    provider::{Recorded, install, listed_with, png, png_rgba, set_drawer_suspended, switch_theme},
    select, space,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, hosted},
};

const STL: &str = "solid sample\nendsolid\n";

fn state(host: &Offscreen) -> Option<&ModelState> {
    match &host.app().preview.viewer {
        Viewer::Model(model) => Some(&model.state),
        _ => None,
    }
}

fn shows(host: &mut Offscreen, done: impl Fn(&ModelState) -> bool, what: &str) {
    let shown = host.run_until(PATIENCE, |host| state(host).is_some_and(&done));
    assert!(shown, "the model view: {what}; it shows {:?}", state(host));
}

fn mesh(view: Camera) -> PreviewContent {
    mesh_rgba(view, [255, 255, 255, 255])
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

fn pixel_signature(host: &Offscreen) -> Option<(u64, u64)> {
    match &host.app().preview.viewer {
        Viewer::Model(model) => Some(model.pixels().signature()),
        _ => None,
    }
}

/// Opens the preview on `name` in a folder holding `files`, with `provider` answering.
fn preview(
    host: &mut Offscreen,
    provider: &Recorded,
    files: &[(&str, &str)],
    name: &str,
) -> tempfile::TempDir {
    install(host, provider);
    let folder = listed_with(host, files);
    disable_auto_preview(host);
    select(host, &Location::local(folder.path().join(name)));
    focus_view(host);
    space(host);
    provider.wait_for(host, 0);
    folder
}

/// Turns the camera one step, as the Next button does.
fn next(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = match &mut app.preview.viewer {
            Viewer::Model(model) => model.state.step(1),
            _ => None,
        };
        if let Some(view) = view {
            super::super::model::render_view(app, view, tx);
        }
    });
    while host.turn() {}
}

#[test]
fn a_model_renders_each_camera_view_and_drops_a_render_for_a_viewer_that_has_gone() {
    hosted(
        MODULE,
        "model::a_model_renders_each_camera_view_and_drops_a_render_for_a_viewer_that_has_gone",
        |mut host| {
            let provider = Recorded::default();
            let files = [("sample.stl", STL), ("other.stl", STL)];
            let _folder = preview(&mut host, &provider, &files, "sample.stl");
            shows(
                &mut host,
                |s| s.busy().is_some() && !s.has_image(),
                "its frame, loading",
            );
            let place = state(&host).and_then(|s| s.file().position);
            assert_eq!(
                place.map(|p| (p.index, p.count)),
                Some((2, 2)),
                "2 of 2 models"
            );

            let rendering = ModelPreviewStage::Rendering { triangles: 1 };
            provider.progress(0, rendering);
            shows(
                &mut host,
                |s| s.busy() == Some("Rendering 1 triangle…"),
                "the stage",
            );
            provider.answer(0, mesh(Camera::FrontLeft));
            shows(&mut host, ModelState::has_image, "the picture");
            let badges = state(&host).map(|s| (s.format_badge(), s.triangle_badge()));
            let shown = Some(("ASCII STL".to_owned(), Some("1 triangle".to_owned())));
            assert_eq!(badges, shown, "the badges");

            next(&mut host);
            provider.wait_for(&mut host, 1);
            assert_eq!(provider.request(1).model_view, Camera::BackLeft, "Next");
            provider.answer(1, mesh(Camera::BackLeft));
            shows(
                &mut host,
                |s| s.camera() == CameraView::BackLeft && !s.rendering(),
                "Back left",
            );

            next(&mut host);
            provider.wait_for(&mut host, 2);
            provider.fail(2, "The model renderer failed");
            shows(
                &mut host,
                |s| s.error().is_some() && s.has_image(),
                "the error over the picture",
            );

            next(&mut host);
            provider.wait_for(&mut host, 3);
            host.runtime().update(|app: &mut App, _: &mut Tx| {
                let entry = app.preview.current.clone().expect("a previewed file");
                app.preview.viewer = super::super::model::opening(app, &entry).expect("a model");
            });
            provider.answer(3, mesh(Camera::BackRight));
            for _ in 0..20 {
                host.turn();
            }
            assert!(
                state(&host).is_some_and(|s| !s.has_image()),
                "a render for the old viewer"
            );
        },
    );
}

#[test]
fn a_picture_saved_in_a_model_file_shows_alone() {
    hosted(
        MODULE,
        "model::a_picture_saved_in_a_model_file_shows_alone",
        |mut host| {
            let provider = Recorded::default();
            let _folder = preview(&mut host, &provider, &[("sample.3mf", "")], "sample.3mf");
            let embedded = PreviewContent::Model {
                png: png(32, 32),
                mesh: None,
            };
            provider.answer(0, embedded);
            shows(&mut host, ModelState::plain, "the picture alone");
            assert!(
                state(&host).is_some_and(|s| s.mesh().is_none()),
                "no mesh, no badges"
            );
        },
    );
}

#[test]
fn a_load_that_fails_at_once_leaves_no_report_for_the_frame() {
    hosted(
        MODULE,
        "model::a_load_that_fails_at_once_leaves_no_report_for_the_frame",
        |mut host| {
            let provider = Recorded::default();
            install(&mut host, &provider);
            let folder = listed_with(&mut host, &[("oversized.stl", STL)]);
            disable_auto_preview(&mut host);
            select(
                &mut host,
                &Location::local(folder.path().join("oversized.stl")),
            );
            focus_view(&mut host);
            crate::test_support::send_key(
                &mut host,
                rune::KeyEvent {
                    key: rune::Key::Text(" ".to_owned()),
                    mods: rune::Mods::default(),
                },
            );
            while provider.count() == 0 {
                host.turn();
            }
            assert!(state(&host).is_some(), "the frame");
            provider.fail(0, "This model exceeds the 128 MiB preview limit.");
            while host.turn() {}
            assert!(matches!(host.app().preview.viewer, Viewer::Message { .. }));
        },
    );
}

#[test]
fn theme_change_rerenders_open_model_preserving_camera_and_ignores_unrelated_updates() {
    hosted(
        MODULE,
        "model::theme_change_rerenders_open_model_preserving_camera_and_ignores_unrelated_updates",
        |mut host| {
            switch_theme(&mut host, "catppuccin-mocha");
            let dark_palette = super::super::model::palette(&host.app().look);
            let provider = Recorded::default();
            let _folder = preview(&mut host, &provider, &[("sample.stl", STL)], "sample.stl");
            assert_eq!(provider.request(0).model_palette, dark_palette);
            provider.answer(0, mesh_rgba(Camera::FrontLeft, [20, 24, 36, 255]));
            shows(&mut host, ModelState::has_image, "initial dark render");

            next(&mut host);
            provider.wait_for(&mut host, 1);
            assert_eq!(provider.request(1).model_view, Camera::BackLeft);
            provider.answer(1, mesh_rgba(Camera::BackLeft, [24, 28, 40, 255]));
            shows(
                &mut host,
                |s| s.camera() == CameraView::BackLeft && !s.rendering(),
                "turned to BackLeft",
            );
            let dark_sig = pixel_signature(&host).expect("model pixels");

            // Unrelated preference/look update that leaves ModelPalette unchanged must not re-render.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app)
                    .change(|prefs| prefs.preview_text_wrap = !prefs.preview_text_wrap);
                shell::follow_look_tx(app, tx);
            });
            while host.turn() {}
            assert_eq!(
                provider.count(),
                2,
                "same model palette must not trigger a spurious re-render"
            );

            // Dark -> light switches ModelPalette and re-renders while preserving BackLeft camera.
            switch_theme(&mut host, "catppuccin-latte");
            let light_palette = super::super::model::palette(&host.app().look);
            assert_ne!(light_palette, dark_palette);
            provider.wait_for(&mut host, 2);
            assert_eq!(provider.request(2).model_palette, light_palette);
            assert_eq!(
                provider.request(2).model_view,
                Camera::BackLeft,
                "camera angle preserved across theme change"
            );
            assert!(
                state(&host).is_some_and(ModelState::rendering),
                "model shows rendering state while light palette renders"
            );
            provider.answer(2, mesh_rgba(Camera::BackLeft, [240, 242, 248, 255]));
            shows(
                &mut host,
                |s| s.camera() == CameraView::BackLeft && !s.rendering(),
                "light render landed at BackLeft",
            );
            let light_sig = pixel_signature(&host).expect("updated model pixels");
            assert_eq!(light_sig.0, dark_sig.0);
            assert!(light_sig.1 > dark_sig.1, "light pixels uploaded in place");

            // Live custom theme preview changing accent also re-renders preserving camera.
            let mut custom = Library::new(Vec::new())
                .resolve(Some("catppuccin-latte"))
                .clone();
            custom.colors.accent = Rgba8::rgb(0xff, 0x00, 0x00);
            host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                shell::saved(app).set_theme_preview(custom);
                shell::follow_look_tx(app, tx);
            });
            while host.turn() {}
            let custom_palette = super::super::model::palette(&host.app().look);
            assert_ne!(custom_palette, light_palette);
            provider.wait_for(&mut host, 3);
            assert_eq!(provider.request(3).model_palette, custom_palette);
            assert_eq!(provider.request(3).model_view, Camera::BackLeft);
            provider.answer(3, mesh_rgba(Camera::BackLeft, [255, 220, 220, 255]));
            shows(
                &mut host,
                |s| !s.rendering(),
                "custom preview render landed",
            );

            // Closed drawer must not reload on subsequent theme changes.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().preview.enabled);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app).clear_theme_preview();
                shell::follow_look_tx(app, tx);
            });
            while host.turn() {}
            switch_theme(&mut host, "catppuccin-mocha");
            assert_eq!(provider.count(), 4, "closed drawer must not reload");
        },
    );
}

#[test]
fn theme_change_while_narrow_suspended_defers_model_rerender_until_widened() {
    hosted(
        MODULE,
        "model::theme_change_while_narrow_suspended_defers_model_rerender_until_widened",
        |mut host| {
            switch_theme(&mut host, "catppuccin-mocha");
            let dark_palette = super::super::model::palette(&host.app().look);
            let provider = Recorded::default();
            let _folder = preview(&mut host, &provider, &[("sample.stl", STL)], "sample.stl");
            provider.answer(0, mesh(Camera::FrontLeft));
            shows(&mut host, ModelState::has_image, "initial dark render");

            next(&mut host);
            provider.wait_for(&mut host, 1);
            provider.answer(1, mesh(Camera::BackLeft));
            shows(
                &mut host,
                |s| s.camera() == CameraView::BackLeft && !s.rendering(),
                "turned to BackLeft",
            );
            let dark_sig = pixel_signature(&host).expect("dark model pixels");

            set_drawer_suspended(&mut host, true);
            switch_theme(&mut host, "catppuccin-latte");
            let light_palette = super::super::model::palette(&host.app().look);
            assert_ne!(light_palette, dark_palette);
            assert_eq!(
                provider.count(),
                2,
                "narrow-suspended model must defer re-render until drawer space returns"
            );

            set_drawer_suspended(&mut host, false);
            provider.wait_for(&mut host, 2);
            assert_eq!(provider.request(2).model_palette, light_palette);
            assert_eq!(
                provider.request(2).model_view,
                Camera::BackLeft,
                "deferred resume re-render keeps BackLeft camera"
            );
            provider.answer(2, mesh_rgba(Camera::BackLeft, [235, 240, 245, 255]));
            shows(
                &mut host,
                |s| s.camera() == CameraView::BackLeft && !s.rendering(),
                "resumed light render landed at BackLeft",
            );
            let light_sig = pixel_signature(&host).expect("resumed light pixels");
            assert!(light_sig.1 > dark_sig.1);
        },
    );
}

#[test]
fn theme_change_mid_load_cancels_stale_model_render_and_uses_new_palette() {
    hosted(
        MODULE,
        "model::theme_change_mid_load_cancels_stale_model_render_and_uses_new_palette",
        |mut host| {
            switch_theme(&mut host, "catppuccin-mocha");
            let dark_palette = super::super::model::palette(&host.app().look);
            let provider = Recorded::default();
            let _folder = preview(&mut host, &provider, &[("sample.stl", STL)], "sample.stl");
            assert_eq!(provider.request(0).model_palette, dark_palette);

            // Theme changes before the initial model load answers.
            switch_theme(&mut host, "catppuccin-latte");
            let light_palette = super::super::model::palette(&host.app().look);
            provider.wait_for(&mut host, 1);
            assert!(
                provider.dropped_unanswered(0),
                "stale initial dark load is cancelled"
            );
            assert_eq!(provider.request(1).model_palette, light_palette);
            assert_eq!(provider.request(1).model_view, Camera::FrontLeft);
            provider.answer(1, mesh(Camera::FrontLeft));
            shows(&mut host, ModelState::has_image, "light initial render");

            // Theme changes while a camera-turn render is in flight.
            next(&mut host);
            provider.wait_for(&mut host, 2);
            assert_eq!(provider.request(2).model_view, Camera::BackLeft);
            assert_eq!(provider.request(2).model_palette, light_palette);

            switch_theme(&mut host, "catppuccin-mocha");
            provider.wait_for(&mut host, 3);
            assert!(
                provider.dropped_unanswered(2),
                "stale in-flight camera render is cancelled"
            );
            assert_eq!(provider.request(3).model_palette, dark_palette);
            assert_eq!(provider.request(3).model_view, Camera::BackLeft);
            provider.answer(3, mesh(Camera::BackLeft));
            shows(
                &mut host,
                |s| s.camera() == CameraView::BackLeft && !s.rendering(),
                "dark BackLeft render landed",
            );
        },
    );
}
