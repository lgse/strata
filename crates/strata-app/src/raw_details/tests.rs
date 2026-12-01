// SPDX-License-Identifier: MIT

use rune::{Env, Runtime};
use strata_kit::{
    look::{Look, LookParams},
    typography,
};
use strata_preview::sandbox::raw_metadata::RawMetadata;

use super::{default_rows, rows, section_el};
use crate::test_support::hosted_after;

const MODULE: &str = "raw_details::tests";

fn sample_metadata() -> RawMetadata {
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

fn collect_names(node: &serde_json::Value, out: &mut Vec<String>) {
    if let Some(name) = node["name"].as_str()
        && !name.is_empty()
    {
        out.push(name.to_owned());
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            collect_names(child, out);
        }
    }
}

#[test]
fn raw_details_localizes_headings_units_and_fallback_in_french() {
    hosted_after(
        MODULE,
        "raw_details_localizes_headings_units_and_fallback_in_french",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().expect("settings dir")).expect("create dir");
            std::fs::write(file, "language = \"fr\"\n").expect("write settings");
        },
        |_host| {
            let empty = default_rows();
            let fr_na = rust_i18n::t!("N/A", locale = "fr");
            assert_ne!(fr_na, "N/A");
            assert!(
                empty.iter().all(|(_, value)| value == fr_na.as_ref()),
                "missing metadata must use localized N/A: {empty:?}"
            );

            let populated = rows(&sample_metadata());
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

            let mut rt = Runtime::new(
                populated,
                |rows, _| section_el(&Look::fallback(true), "raw-section", rows, 120.0),
                (400.0, 300.0),
                Env::new(false, 1.0),
            );
            rt.frame(1.0 / 60.0);
            let mut names = Vec::new();
            collect_names(&rt.accessibility_json(), &mut names);
            for key in [
                "DIMENSIONS",
                "CAMERA",
                "LENS",
                "FOCAL LENGTH",
                "SHUTTER SPEED",
                "ISO",
                "GPS COORDINATES",
            ] {
                let expected = rust_i18n::t!(key, locale = "fr").into_owned();
                assert!(
                    names.contains(&expected),
                    "expected localized heading {expected:?} for {key:?} in {names:?}"
                );
            }
        },
    );
}

#[test]
fn raw_details_top_aligns_heading_with_first_line_of_wrapped_value() {
    let mut meta = sample_metadata();
    meta.lens = Some(
        "Super Wide Angle Telephoto Macro Prime Cinema Lens 24-70mm f/2.8 Optical Stabilized Pro II"
            .into(),
    );
    let values = rows(&meta);

    for text_size in [13u16, 24u16] {
        let look = Look::fallback(true).with_params(&LookParams {
            text_size,
            animations: false,
            ..LookParams::default()
        });
        let value_line = typography::line_of(look.kit.ty.ui);
        let heading_line = typography::line_of(look.ty.heading);
        let expected_offset = ((value_line - heading_line) * 0.5).max(0.0);

        let mut rt = Runtime::new(
            (look, values.clone()),
            |(look, rows), _| section_el(look, "raw-section", rows, 128.0),
            (320.0, 400.0),
            Env::new(false, 1.0),
        );
        rt.frame(1.0 / 60.0);

        let elements = rt.elements();
        let label = elements
            .iter()
            .find(|el| !el.exiting && el.label.as_deref() == Some("LENS"))
            .expect("LENS heading");
        let row_parent = label.parent.expect("LENS sits in a row");
        let value = elements
            .iter()
            .find(|el| {
                !el.exiting
                    && el.parent == Some(row_parent)
                    && el.label.as_deref() != Some("LENS")
                    && el.text.is_some()
            })
            .expect("LENS value");

        assert!(
            value.rect[3] >= value_line * 1.8,
            "text_size={text_size}: expected wrapped multi-line lens value, got height {:.1}",
            value.rect[3]
        );
        let top_delta = label.rect[1] - value.rect[1];
        assert!(
            (top_delta - expected_offset).abs() <= 1.5,
            "text_size={text_size}: LENS top offset {top_delta:.1} must match optical line-1 offset {expected_offset:.1}"
        );
        let label_mid = label.rect[1] + label.rect[3] * 0.5;
        let value_mid = value.rect[1] + value.rect[3] * 0.5;
        assert!(
            label_mid < value_mid - 2.0,
            "text_size={text_size}: LENS label midpoint {label_mid:.1} must stay near line 1 above value midpoint {value_mid:.1}"
        );
    }
}

#[test]
fn raw_details_values_can_be_selected_and_copied() {
    let values = rows(&sample_metadata());
    let clipboard = rune::clipboard::memory();
    let mut rt = Runtime::new(
        values,
        |rows, _| section_el(&Look::fallback(true), "raw-section", rows, 128.0),
        (420.0, 320.0),
        Env::new(false, 1.0),
    );
    rt.use_clipboard(&clipboard);
    rt.frame(1.0 / 60.0);

    let elements = rt.elements();
    let heading = elements
        .iter()
        .find(|el| !el.exiting && el.label.as_deref() == Some("GPS COORDINATES"))
        .expect("GPS COORDINATES heading");
    let row_parent = heading.parent.expect("GPS row");
    let value = elements
        .iter()
        .find(|el| {
            !el.exiting
                && el.parent == Some(row_parent)
                && el.label.as_deref() != Some("GPS COORDINATES")
                && el.text.is_some()
        })
        .expect("GPS COORDINATES value")
        .clone();

    let [x, y, w, h] = value.visible;
    let mid_y = y + h * 0.5;
    rt.pointer_move(x + 1.0, mid_y);
    rt.pointer_down(x + 1.0, mid_y);
    rt.pointer_move(x + w - 1.0, mid_y);
    rt.pointer_up(x + w - 1.0, mid_y);
    rt.frame(1.0 / 60.0);

    assert_eq!(rt.selected_text().as_deref(), Some("47.497913, 19.040236"));
    rt.key(rune::KeyEvent {
        key: rune::Key::Command('c'),
        mods: rune::Mods {
            cmd: true,
            ..rune::Mods::default()
        },
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some("47.497913, 19.040236")
    );
}
