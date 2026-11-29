// SPDX-License-Identifier: MIT

use std::path::Path;

use serde_json::json;
use strata_qa::Remembered;

use super::{launched, passes, staged, staged_after};
use crate::shell;

fn png_dimensions(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path).expect("PNG file should exist");
    assert!(
        bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n",
        "invalid PNG signature in {}",
        path.display()
    );
    assert_eq!(&bytes[12..16], b"IHDR", "missing IHDR chunk");
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (width, height)
}

#[test]
fn query_elements_reports_runtime_metadata_and_drawn_elements() {
    staged(
        "snap_env_elements::query_elements_reports_runtime_metadata_and_drawn_elements",
        None,
        |backend| {
            let _folder = launched(&backend);
            let kept = Remembered::default();

            let initial = passes(&backend, &kept, &json!({ "query": "elements" }));
            assert_eq!(initial["viewport"], json!([1200.0, 760.0]));
            assert_eq!(initial["scale"], json!(1.0));
            assert_eq!(initial["dark_system"], json!(true));
            let elements = initial["elements"].as_array().expect("elements array");
            assert!(!elements.is_empty(), "drawn tree should have elements");
            assert!(
                elements
                    .iter()
                    .any(|el| el["text"].as_str() == Some("readme.md")),
                "fixture entry should appear in elements"
            );
            assert!(
                elements.iter().all(|el| el.get("path").is_some()
                    && el.get("role").is_some()
                    && el.get("rect").is_some()),
                "every element should report path, role, and rect"
            );

            passes(
                &backend,
                &kept,
                &json!({ "move": { "entry": "readme.md" } }),
            );
            let after_move = passes(&backend, &kept, &json!({ "query": "elements" }));
            assert!(
                after_move["pointer"]["at"].is_array()
                    && after_move["pointer"]["cursor"].is_string(),
                "pointer position and cursor should be reported after move: {after_move}"
            );
        },
    );
}

#[test]
fn env_updates_theme_scale_motion_and_step_ms_advances_virtual_clock() {
    staged(
        "snap_env_elements::env_updates_theme_scale_motion_and_step_ms_advances_virtual_clock",
        None,
        |backend| {
            let _folder = launched(&backend);
            let kept = Remembered::default();

            let dark_bg = backend.host_look_bg();
            let light = passes(&backend, &kept, &json!({ "env": { "theme": "light" } }));
            assert_eq!(light["dark_system"], json!(false));
            let light_bg = backend.host_look_bg();
            assert_ne!(
                light_bg, dark_bg,
                "light theme must change window background"
            );
            assert!(
                !backend.host_theme_is_dark(),
                "resolved theme must be light under theme=light"
            );

            let dark = passes(&backend, &kept, &json!({ "env": { "theme": "dark" } }));
            assert_eq!(dark["dark_system"], json!(true));
            assert_eq!(
                backend.host_look_bg(),
                dark_bg,
                "switching back to dark restores original dark background"
            );

            let scaled = passes(&backend, &kept, &json!({ "env": { "scale": 2.0 } }));
            assert_eq!(scaled["scale"], json!(2.0));
            passes(&backend, &kept, &json!({ "resize": { "width": 1100 } }));
            let after_resize = passes(&backend, &kept, &json!({ "query": "elements" }));
            assert_eq!(after_resize["scale"], json!(2.0));
            assert_eq!(after_resize["viewport"][0], json!(1100.0));

            let reduced = passes(
                &backend,
                &kept,
                &json!({ "env": { "reduced_motion": true } }),
            );
            assert_eq!(reduced["reduced_motion"], json!(true));

            let animated = passes(
                &backend,
                &kept,
                &json!({ "env": { "reduced_motion": false, "animations": true } }),
            );
            assert_eq!(animated["reduced_motion"], json!(false));
            assert_eq!(animated["animations"], json!(true));

            let before_t = passes(&backend, &kept, &json!({ "query": "elements" }))["t"]
                .as_f64()
                .expect("clock t");
            let stepped = passes(
                &backend,
                &kept,
                &json!({ "step_ms": { "ms": 120, "frames": 6 } }),
            );
            let after_t = stepped["t"].as_f64().expect("stepped t");
            assert!(
                (after_t - before_t - 0.12).abs() < 0.005,
                "expected ~0.12s virtual step, before={before_t} after={after_t}"
            );
            assert!(stepped["animating"].is_boolean());
        },
    );
}

#[test]
fn snap_writes_valid_png_and_restores_scale_override() {
    staged(
        "snap_env_elements::snap_writes_valid_png_and_restores_scale_override",
        None,
        |backend| {
            let _folder = launched(&backend);
            let kept = Remembered::default();
            let dir = tempfile::tempdir().expect("tempdir");

            let one_x = dir.path().join("nested").join("shot-1x.png");
            let reply = passes(&backend, &kept, &json!({ "snap": one_x }));
            assert_eq!(reply["width"], json!(1200));
            assert_eq!(reply["height"], json!(760));
            assert_eq!(reply["scale"], json!(1.0));
            assert_eq!(png_dimensions(&one_x), (1200, 760));

            let two_x = dir.path().join("shot-2x.png");
            let reply_2x = passes(
                &backend,
                &kept,
                &json!({ "snap": { "path": two_x, "scale": 2.0 } }),
            );
            assert_eq!(reply_2x["width"], json!(2400));
            assert_eq!(reply_2x["height"], json!(1520));
            assert_eq!(reply_2x["scale"], json!(2.0));
            assert_eq!(png_dimensions(&two_x), (2400, 1520));

            let after = passes(&backend, &kept, &json!({ "query": "elements" }));
            assert_eq!(
                after["scale"],
                json!(1.0),
                "temporary snap scale override must restore the runtime's original scale"
            );
        },
    );
}

#[test]
fn env_animations_overrides_saved_reduce_motion_and_keeps_async_glib_work_flowing() {
    staged_after(
        "snap_env_elements::env_animations_overrides_saved_reduce_motion_and_keeps_async_glib_work_flowing",
        None,
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("settings dir")).expect("dir");
            std::fs::write(
                file,
                "mode = \"theme\"\ntheme = \"azure-glow\"\nreduce_motion = true\n",
            )
            .expect("settings");
        },
        |backend| {
            let _folder = launched(&backend);
            let kept = Remembered::default();

            let enabled = passes(&backend, &kept, &json!({ "env": { "animations": true } }));
            assert_eq!(
                enabled["animations"],
                json!(true),
                "env animations=true must override saved reduce_motion=true"
            );
            assert_eq!(
                enabled["reduced_motion"],
                json!(false),
                "runtime reduced_motion must clear after animations=true rebuilds view"
            );

            // While auto_settle is off, async GIO directory listing and sleep must still complete
            // without stalling or advancing the virtual clock on wall time.
            let before_t = passes(&backend, &kept, &json!({ "query": "elements" }))["t"]
                .as_f64()
                .expect("clock t");
            passes(
                &backend,
                &kept,
                &json!({ "select": { "entry": "documents" } }),
            );
            passes(
                &backend,
                &kept,
                &json!({ "wait": { "entry": "notes.txt", "dir": "documents" } }),
            );
            passes(&backend, &kept, &json!({ "sleep": 20 }));
            let after_t = passes(&backend, &kept, &json!({ "query": "elements" }))["t"]
                .as_f64()
                .expect("clock t after async load + sleep");
            assert!(
                (after_t - before_t).abs() < 0.001,
                "async GLib pumping and sleep must not advance virtual clock: before={before_t} after={after_t}"
            );
        },
    );
}

impl super::Rune {
    fn host_look_bg(&self) -> rune::Color {
        self.app_read(|app| app.look.kit.c.bg_base)
    }

    fn host_theme_is_dark(&self) -> bool {
        self.app_read(|app| {
            shell::themes(app)
                .resolved_theme(shell::preferences(app))
                .dark_background()
        })
    }
}
