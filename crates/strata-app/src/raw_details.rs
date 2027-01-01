// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_core::{i18n::tr, model::FileEntry};
use strata_preview::sandbox::raw_metadata::{RawMetadata, is_raw};

use crate::file_details::Rows;

pub(crate) fn supports(entry: &FileEntry) -> bool {
    !entry.is_directory()
        && (is_raw(Path::new(&entry.native_name)) || is_raw(Path::new(&entry.display_name)))
}

pub(crate) fn rows(metadata: &RawMetadata) -> Rows {
    vec![
        (
            "DIMENSIONS",
            available(dimensions_text(metadata.dimensions)),
        ),
        ("CAMERA", available(metadata.camera.clone())),
        ("LENS", available(metadata.lens.clone())),
        (
            "FOCAL LENGTH",
            available(
                metadata
                    .focal_length
                    .map(|mm| rust_i18n::t!("%{length} mm", length = decimal(mm)).into_owned()),
            ),
        ),
        (
            "SHUTTER SPEED",
            available(metadata.shutter_speed.map(shutter_speed_text)),
        ),
        ("ISO", available(metadata.iso.map(decimal))),
        ("GPS COORDINATES", available(metadata.gps.map(gps_text))),
    ]
}

fn available(value: Option<String>) -> String {
    value.unwrap_or_else(|| tr("N/A"))
}

fn dimensions_text(dimensions: Option<(u32, u32)>) -> Option<String> {
    dimensions.map(|(width, height)| {
        rust_i18n::t!(
            "%{width} × %{height} pixels",
            width = width,
            height = height
        )
        .into_owned()
    })
}

fn decimal(value: f64) -> String {
    format!("{value:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn shutter_speed_text(value: f64) -> String {
    let reciprocal = value.recip();
    let seconds = if value < 1.0 && (reciprocal - reciprocal.round()).abs() < 1e-6 {
        format!("1/{reciprocal:.0}")
    } else {
        let formatted = format!("{value:.9}");
        formatted
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    rust_i18n::t!("%{seconds} s", seconds = seconds).into_owned()
}

fn gps_text((latitude, longitude): (f64, f64)) -> String {
    format!("{latitude:.6}, {longitude:.6}")
}

#[cfg(test)]
mod tests;
