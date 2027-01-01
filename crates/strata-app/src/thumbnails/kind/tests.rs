// SPDX-License-Identifier: MIT

use std::path::Path;

#[cfg(feature = "previews")]
use strata_preview::services::ModelFormat;

use super::{Kind, of};

#[test]
fn extensions_map_to_kinds() {
    for (name, kind) in [
        ("photo.PNG", Some(Kind::Image)),
        ("scan.jxl", Some(Kind::Image)),
        ("layered.PSD", Some(Kind::Image)),
        ("large.psb", Some(Kind::Image)),
        ("tool.AppImage", Some(Kind::AppImage)),
        ("Setup.EXE", Some(Kind::Executable)),
        ("clip.webm", Some(Kind::Video)),
        ("song.flac", Some(Kind::Video)),
        ("notes.txt", None),
        ("no-extension", None),
    ] {
        assert_eq!(of(Path::new(name)), kind, "{name}");
    }

    #[cfg(feature = "previews")]
    for (name, kind) in [
        ("paper.pdf", Some(Kind::Pdf)),
        ("part.stl", Some(Kind::RenderedModel)),
        ("print.3mf", Some(Kind::EmbeddedModel(ModelFormat::ThreeMf))),
        (
            "design.FCStd",
            Some(Kind::EmbeddedModel(ModelFormat::FreeCad)),
        ),
        ("job.bgcode", Some(Kind::EmbeddedModel(ModelFormat::Gcode))),
    ] {
        assert_eq!(of(Path::new(name)), kind, "{name}");
    }

    #[cfg(not(feature = "previews"))]
    for name in [
        "paper.pdf",
        "part.stl",
        "print.3mf",
        "design.FCStd",
        "job.bgcode",
    ] {
        assert_eq!(of(Path::new(name)), None, "{name}");
    }
}
