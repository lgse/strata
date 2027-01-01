// SPDX-License-Identifier: MIT

use std::collections::BTreeSet;

use crate::look::Look;
use crate::shape::LookParams;
use crate::theme::color::{Rgba8, blend, contrast};
use crate::theme::colors::Key;
use crate::theme::{bundled, bundled_theme};
use crate::tokens::{self, Kind, Value};

fn colour_tokens(look: &Look) -> Vec<(&'static str, Value)> {
    tokens::all()
        .filter(|t| {
            t.kind() == Kind::Color
                && !crate::slots::TOKENS
                    .iter()
                    .any(|(id, _)| t.name().starts_with(&format!("{id}.")))
        })
        .map(|t| (t.name(), t.get(look)))
        .collect()
}

fn reach(key: Key) -> BTreeSet<&'static str> {
    let base = bundled_theme("tokyo-night").unwrap().clone();
    let mut moved = base.clone();
    let was = base.colors.get(key).unwrap();
    let dir = if was.r > 128 {
        Rgba8::BLACK
    } else {
        Rgba8::WHITE
    };
    moved.colors.set(key, Some(blend(was, dir, 0.5)));
    colour_tokens(&base.look())
        .into_iter()
        .zip(colour_tokens(&moved.look()))
        .filter(|(a, b)| a.1 != b.1)
        .map(|(a, _)| a.0)
        .collect()
}

#[test]
fn theme_roles_non_color_invariance_and_bundled_contrast() {
    let cases: &[(Key, &[&str])] = &[
        (
            Key::Surface,
            &["color.bg_deep", "color.layer_01", "color.surface_raised"],
        ),
        (
            Key::Danger,
            &["color.danger.bg", "color.danger.fg", "syntax.deleted"],
        ),
        (Key::Highlight, &["fill.highlight"]),
        (
            Key::Border,
            &["color.border_base", "color.border_weak", "color.std_border"],
        ),
        (
            Key::DimText,
            &["color.text_muted", "color.icon_muted", "syntax.comment"],
        ),
        (
            Key::Muted,
            &[
                "color.bg_button_neutral",
                "color.surface_base",
                "fill.muted",
            ],
        ),
        (
            Key::Background,
            &[
                "color.page",
                "color.bg_base",
                "color.text_inverse",
                "color.submit_fg",
            ],
        ),
        (
            Key::Text,
            &["color.text_base", "color.icon_base", "syntax.function"],
        ),
        (
            Key::Accent,
            &[
                "color.bg_accent",
                "color.border_focus",
                "color.info.fg",
                "glow.color",
                "syntax.heading",
            ],
        ),
        (Key::SyntaxKeyword, &["syntax.keyword", "syntax.operator"]),
        (
            Key::SyntaxString,
            &["syntax.string", "syntax.link", "syntax.regex"],
        ),
        (Key::SyntaxConstant, &["syntax.number"]),
        (Key::SyntaxType, &["syntax.type", "syntax.attribute"]),
        (Key::SyntaxPreprocessor, &["syntax.preprocessor"]),
    ];
    for &(key, expected) in cases {
        let moved = reach(key);
        assert!(expected.iter().all(|t| moved.contains(t)), "{}", key.name());
    }
    assert!(
        !reach(Key::Accent).contains("color.text_muted")
            && !reach(Key::Text).contains("fill.highlight")
    );

    let glass = crate::theme::parse_custom("glass", "name=\"G\"\nbackground=\"#0c1a2b\"\nsurface=\"#122438\"\ntext=\"#c9deed\"\naccent=\"#4fd6ff\"\nmuted=\"#1e3a52\"\nhighlight=\"#244d68\"\nborder=\"rgba(49, 91, 117, 0.5)\"\ndim_text=\"#6f8da3\"\n").unwrap();
    let (kit, b) = (&glass.look().kit, glass.colors.border.color());
    assert!(kit.c.border_base == kit.alpha(b, b.a * 0.60) && kit.c.std_border == b);

    let params = LookParams {
        text_size: 16,
        frame_density: 4,
        element_glow: false,
        ..LookParams::default()
    };
    let (mut kept, mut lifted) = (0usize, 0usize);
    for theme in bundled() {
        let look = theme.look();
        assert!(
            look.kit.dark == theme.dark_background()
                && look.kit.c.bg_base == theme.colors.background.color()
        );
        if theme.tokens.is_empty() {
            let (themed, plain) = (
                theme.look_with_params(&params),
                Look::fallback(look.kit.dark).with_params(&params),
            );
            assert!(
                tokens::all()
                    .filter(|t| t.kind() != Kind::Color)
                    .all(|t| t.get(&themed) == t.get(&plain))
            );
        }
        for (_, v) in colour_tokens(&look) {
            let Value::Color(c) = v else { unreachable!() };
            assert!([c.r, c.g, c.b, c.a].iter().all(|x| x.is_finite()));
        }
        let (border, layer, bg) = (
            Rgba8::from_color(look.kit.c.border_weak),
            Rgba8::from_color(look.kit.c.layer_01),
            Rgba8::from_color(look.kit.c.bg_base),
        );
        assert!(
            border.a == 255 && contrast(border, layer) >= 3.0 && contrast(border, bg) >= 3.0,
            "{}",
            theme.id
        );
        if border == theme.colors.border.opaque() {
            kept += 1;
        } else {
            lifted += 1;
        }
    }
    assert!(kept > 0 && lifted > 0);
}

#[test]
fn every_palette_supports_all_layouts_and_retains_its_own_surface() {
    use crate::overrides::Overrides;
    use crate::slots::{footer, header, pane, sidebar, tabs};
    use crate::transparency::TransparencyParams;

    let floating = Overrides::parse(r#"layout = "floating""#);
    let framed = Overrides::parse(r#"layout = "framed""#);
    let plain = Overrides::parse(r#"layout = "default""#);
    for params in [
        LookParams::default(),
        LookParams {
            text_size: 22,
            roundness: 0,
            transparency: TransparencyParams {
                enabled: true,
                raised_percent: 35,
                ..TransparencyParams::default()
            },
            ..LookParams::default()
        },
    ] {
        for theme in bundled() {
            let base = theme.resolve_look(&params, &plain);
            assert!(!base.slots.pane.card.floats(), "{}", theme.id);
            for (preset, bars_float) in [(&floating, true), (&framed, false)] {
                let look = theme.resolve_look(&params, preset);
                assert!(look.slots.pane.card.floats(), "{}", theme.id);
                assert_eq!(look.slots.tabs.card.floats(), bars_float, "{}", theme.id);
                assert_eq!(look.slots.sidebar.card.floats(), bars_float, "{}", theme.id);
                assert_eq!(sidebar::row_height(&look), sidebar::row_height(&base));
                assert_eq!(sidebar::selected_text(&look), base.kit.c.text_base);
                assert_eq!(pane::card_fill(&look), base.kit.c.bg_deep, "{}", theme.id);
                let bar = if bars_float {
                    base.kit.c.bg_deep
                } else {
                    base.kit.c.bg_base
                };
                let sidebar_fill = if !bars_float && look.transparency.enabled {
                    assert_eq!(pane::backdrop(&look), Some(bar), "{}", theme.id);
                    rune::Color::TRANSPARENT
                } else {
                    bar
                };
                assert_eq!(sidebar::card_fill(&look), sidebar_fill, "{}", theme.id);
                assert_eq!(tabs::card_fill(&look), bar, "{}", theme.id);
                assert_eq!(header::card_fill(&look), bar, "{}", theme.id);
                assert_eq!(footer::card_fill(&look), bar, "{}", theme.id);
                assert_eq!(pane::view_fill(&look), rune::Color::TRANSPARENT);
                assert_eq!(
                    look.slots.tabs.card.radius() == 0.0,
                    !bars_float || params.roundness == 0
                );
            }
        }
    }
}
