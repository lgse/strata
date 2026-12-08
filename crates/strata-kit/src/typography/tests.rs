// SPDX-License-Identifier: MIT

use super::*;
use crate::shape::LookParams;

#[test]
fn typography_scaling_quoting_and_font_picker() {
    assert_eq!((root_px(10, 1.1818), root_px(13, 1.25)), (12.0, 16.0));
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(root_px(13, bad), 13.0);
    }
    assert_eq!(
        (root_px(4, 1.0), root_px(200, 1.0)),
        (root_px(TEXT_SIZE.min, 1.0), root_px(TEXT_SIZE.max, 1.0))
    );
    assert_eq!(
        (
            step_text_size(TEXT_SIZE.max, 1),
            step_text_size(TEXT_SIZE.min, -1),
            step_text_size(13, 1),
            step_text_size(13, -1)
        ),
        (TEXT_SIZE.max, TEXT_SIZE.min, 14, 12)
    );

    let app = Families::new("Inter, sans-serif", "IBM Plex Mono");
    let chosen = families(Some("DejaVu Serif"), &app).unwrap();
    assert_eq!(
        (chosen.ui.as_str(), chosen.mono.as_str()),
        ("\"DejaVu Serif\", Inter, sans-serif", "IBM Plex Mono")
    );
    assert_eq!(families(None, &app), None);
    let from_look = Look::fallback(false)
        .with_params(&LookParams {
            font: Some("Fira Sans".into()),
            ..LookParams::default()
        })
        .font
        .unwrap();
    assert_eq!(
        (from_look.ui.as_str(), from_look.mono.as_str()),
        ("\"Fira Sans\", JetBrains Mono", "JetBrains Mono")
    );

    assert_eq!(
        quote_family("Other \"Quoted\" Sans").as_deref(),
        Some("'Other \"Quoted\" Sans'")
    );
    assert_eq!(
        quote_family("Bob's Sans").as_deref(),
        Some("\"Bob's Sans\"")
    );
    for bad in ["Both \"and' Sans", "", "  ", "Tab\tSans"] {
        assert_eq!(families(Some(bad), &app), None);
    }

    let choices = font_choices(
        [
            "noto Sans",
            "DejaVu Sans",
            "Inter",
            "inter",
            " Cantarell ",
            "Both \"and' Sans",
            "Noto Sans",
        ]
        .map(String::from),
    );
    assert_eq!(
        choices.iter().map(|c| c.to_lowercase()).collect::<Vec<_>>(),
        ["cantarell", "dejavu sans", "inter", "noto sans"]
    );
    assert_eq!(filter_fonts(&choices, "SANS"), ["DejaVu Sans", "Noto Sans"]);
    assert!(font_label_matches("Default", "FAULT") && !font_label_matches("Default", "sans"));
    assert!(font_label_matches("Varsayılan", "VARSAYILAN") && font_label_matches("İnce", "ince"));
}
