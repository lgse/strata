// SPDX-License-Identifier: MIT

use rune::{Env, Key, KeyEvent, Mods, Runtime};
use strata_kit::look::Look;
use strata_preview::sandbox::raw_metadata::RawMetadata;

use super::rows;
use crate::{
    file_details::{Rows, section_el},
    test_support::{
        hosted_after,
        view::{all, text},
    },
};

fn sample() -> RawMetadata {
    RawMetadata {
        dimensions: Some((6000, 4000)),
        camera: Some("Strata Camera".into()),
        lens: Some("50mm f/1.8".into()),
        focal_length: Some(50.0),
        shutter_speed: Some(0.004),
        iso: Some(400.0),
        gps: Some((47.497913, 19.040236)),
    }
}

fn make_rt(populated: Rows) -> Runtime<Rows> {
    Runtime::new(
        populated,
        |r, _| section_el(&Look::fallback(true), "raw-section", r, 128.0),
        (420.0, 320.0),
        Env::new(false, 1.0),
    )
}

fn check_french(_: crate::host::offscreen::Offscreen) {
    let fr_na = rust_i18n::t!("N/A", locale = "fr");
    assert!(
        fr_na != "N/A"
            && rows(&RawMetadata::default())
                .iter()
                .all(|(_, v)| v == fr_na.as_ref())
    );

    let populated = rows(&sample());
    assert_eq!(
        populated[0].1,
        rust_i18n::t!(
            "%{width} × %{height} pixels",
            locale = "fr",
            width = 6000,
            height = 4000
        )
    );
    assert_eq!(
        populated[3].1,
        rust_i18n::t!("%{length} mm", locale = "fr", length = "50")
    );
    assert_eq!(
        populated[4].1,
        rust_i18n::t!("%{seconds} s", locale = "fr", seconds = "1/250")
    );

    let mut rt = make_rt(populated);
    rt.frame(1.0 / 60.0);
    let tree = crate::host::offscreen::snapshot_json(rt.accessibility_json());
    let names: Vec<_> = all(&tree, &|n| !text(n, "name").is_empty())
        .into_iter()
        .map(|n| text(n, "name"))
        .collect();
    for key in [
        "DIMENSIONS",
        "CAMERA",
        "LENS",
        "FOCAL LENGTH",
        "SHUTTER SPEED",
        "ISO",
        "GPS COORDINATES",
    ] {
        assert!(
            names.contains(&rust_i18n::t!(key, locale = "fr").into_owned()),
            "missing {key}"
        );
    }
}

#[test]
fn raw_details_localizes_headings_units_and_fallback_in_french() {
    hosted_after(
        "raw_details::tests",
        "raw_details_localizes_headings_units_and_fallback_in_french",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "language = \"fr\"\n").unwrap();
        },
        check_french,
    );
}

#[test]
fn raw_details_values_can_be_selected_and_copied() {
    let clipboard = rune::clipboard::memory();
    let mut rt = make_rt(rows(&sample()));
    rt.use_clipboard(&clipboard);
    rt.frame(1.0 / 60.0);

    let els = rt.elements();
    let parent = els
        .iter()
        .find(|e| !e.exiting && e.label.as_deref() == Some("GPS COORDINATES"))
        .unwrap()
        .parent;
    let [x, y, w, h] = els
        .iter()
        .find(|e| {
            !e.exiting
                && e.parent == parent
                && e.label.as_deref() != Some("GPS COORDINATES")
                && e.text.is_some()
        })
        .unwrap()
        .visible;
    let mid_y = y + h * 0.5;
    rt.pointer_move(x + 1.0, mid_y);
    rt.pointer_down(x + 1.0, mid_y);
    rt.pointer_move(x + w - 1.0, mid_y);
    rt.pointer_up(x + w - 1.0, mid_y);
    rt.frame(1.0 / 60.0);

    assert_eq!(rt.selected_text().as_deref(), Some("47.497913, 19.040236"));
    rt.key(KeyEvent {
        key: Key::Command('c'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some("47.497913, 19.040236")
    );
}
