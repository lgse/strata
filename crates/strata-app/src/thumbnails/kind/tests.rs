// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_preview::services::ModelFormat;

use super::{Kind, of};

#[test]
fn extensions_map_to_kinds_and_heaviness() {
    for (name, kind) in [
        ("photo.PNG", Some(Kind::Image)),
        ("scan.jxl", Some(Kind::Image)),
        ("layered.PSD", Some(Kind::Image)),
        ("large.psb", Some(Kind::Image)),
        ("paper.pdf", Some(Kind::Pdf)),
        ("part.stl", Some(Kind::RenderedModel)),
        ("print.3mf", Some(Kind::EmbeddedModel(ModelFormat::ThreeMf))),
        (
            "design.FCStd",
            Some(Kind::EmbeddedModel(ModelFormat::FreeCad)),
        ),
        ("job.bgcode", Some(Kind::EmbeddedModel(ModelFormat::Gcode))),
        ("tool.AppImage", Some(Kind::AppImage)),
        ("clip.webm", Some(Kind::Video)),
        ("song.flac", Some(Kind::Video)),
        ("notes.txt", None),
        ("no-extension", None),
    ] {
        assert_eq!(of(Path::new(name)), kind, "{name}");
    }
    for (kind, heavy) in [
        (Kind::Camera, false),
        (Kind::Image, false),
        (Kind::AppImage, false),
        (Kind::Pdf, true),
        (Kind::Video, true),
        (Kind::RenderedModel, true),
        (Kind::RawImage, true),
    ] {
        assert_eq!(kind.heavy(), heavy, "{kind:?}");
    }
}
