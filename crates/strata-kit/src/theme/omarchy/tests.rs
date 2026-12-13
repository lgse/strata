// SPDX-License-Identifier: MIT

use super::*;

const QUATTRO: &str = "background = \"#0a0f1a\"\ndark_background = \"#070b13\"\nlighter_background = \"#142033\"\nforeground = \"#a8dfff\"\naccent = \"#3ee0e8\"\nselection = \"#14404a\"\nmuted = \"#46676d\"\ncolor1 = \"#f2552c\"\nmagenta = \"#e07a95\"\ngreen = \"#5fd4a8\"\norange = \"#f5913a\"\ncyan = \"#3ee0e8\"\nyellow = \"#e9c27f\"\ncolor8 = \"#ff00ff\"\n";

fn hex(s: &str) -> Rgba8 {
    Rgba8::parse(s).unwrap()
}

fn quattro(edits: &[(&str, Option<&str>)]) -> String {
    let mut out: Vec<String> = QUATTRO
        .lines()
        .filter(|l| !edits.iter().any(|(k, _)| l.starts_with(&format!("{k} ="))))
        .map(str::to_owned)
        .collect();
    for &(k, v) in edits {
        if let Some(v) = v {
            out.push(format!("{k} = \"{v}\""));
        }
    }
    out.join("\n")
}

fn map(src: &str, v: Variant) -> Colors {
    theme("azure-glow", src, v).unwrap().colors
}

#[test]
fn omarchy_variants_fallbacks_syntax_and_contrast_floors() {
    let t = theme(" tokyo-night\n", QUATTRO, Variant::Lighter).unwrap();
    assert_eq!(
        (t.id.as_str(), t.name.as_str(), t.source),
        ("tokyo-night", "Tokyo Night", Source::Omarchy)
    );
    let c = t.colors;
    assert_eq!(
        [
            c.background,
            c.surface,
            c.muted,
            c.highlight,
            c.border,
            c.text,
            c.danger
        ],
        [
            "#0a0f1a", "#070b13", "#142033", "#14404a", "#46676d", "#a8dfff", "#f2552c"
        ]
        .map(hex)
    );
    assert_eq!(c.dim_text, blend(c.background, c.text, 0.62));

    let darker = map(QUATTRO, Variant::Darker);
    assert_eq!(
        Colors {
            background: c.surface,
            ..c
        },
        darker
    );
    assert_eq!(
        darker,
        map(&quattro(&[("color8", Some("#00ff00"))]), Variant::Darker)
    );
    assert_eq!(
        map(
            &quattro(&[("accent", Some("#7a7a2af7f"))]),
            Variant::Lighter
        )
        .accent
        .hex(),
        "#7aa2f7"
    );

    // A theme whose `dark_background` is the lighter of the pair stays on `background`.
    let inverted = quattro(&[
        ("background", Some("#000000")),
        ("dark_background", Some("#090909")),
    ]);
    let authored = map(&inverted, Variant::Lighter);
    assert_eq!(
        [authored.background, authored.surface],
        ["#000000", "#090909"].map(hex)
    );
    for variant in [Variant::Darker, Variant::Contrast] {
        let c = map(&inverted, variant);
        assert_eq!(
            [c.background, c.surface],
            [hex("#000000"); 2],
            "{variant:?}"
        );
    }

    let (bg, fg, acc) = (hex("#0a0f1a"), hex("#a8dfff"), hex("#3ee0e8"));
    let fb = map(
        &quattro(&[
            ("dark_background", None),
            ("lighter_background", None),
            ("selection", Some("bad")),
            ("muted", Some("nope")),
            ("color1", None),
        ]),
        Variant::Lighter,
    );
    assert_eq!(
        [fb.surface, fb.muted, fb.highlight, fb.border, fb.danger],
        [
            bg,
            blend(bg, fg, 0.10),
            blend(bg, acc, 0.25),
            blend(bg, fg, 0.36),
            DEFAULT_DANGER
        ]
    );
    assert_eq!(
        map(
            &quattro(&[("lighter_background", Some("#0a0f1a"))]),
            Variant::Lighter
        )
        .muted,
        blend(bg, fg, 0.10)
    );

    for key in ["background", "foreground", "accent"] {
        assert!(theme("x", &quattro(&[(key, None)]), Variant::Darker).is_none());
        assert!(theme("x", &quattro(&[(key, Some("bad"))]), Variant::Darker).is_none());
    }
    assert!(theme("x", "background = ", Variant::Darker).is_none());

    let legacy = quattro(&[
        ("magenta", None),
        ("green", Some("bad")),
        ("orange", None),
        ("cyan", None),
        ("color5", Some("#111111")),
        ("color2", Some("#222222")),
        ("color9", Some("#333333")),
        ("color3", Some("#444444")),
    ]);
    let s = map(&legacy, Variant::Lighter).syntax;
    assert_eq!(
        [s.keyword, s.string, s.constant, s.type_, s.preprocessor],
        ["#111111", "#222222", "#333333", "#444444", "#e9c27f"].map(|h| Some(hex(h)))
    );
    assert!(
        is_light(hex("#c0c0c0"), None)
            && !is_light(hex("#a0a0a0"), None)
            && !is_light(hex("#ffffff"), Some("dark"))
            && is_light(hex("#000000"), Some("light"))
    );

    // Contrast variant enforces WCAG floors across dark, light, mid, and extreme palettes.
    let mid = "background = \"#8a8a8a\"\ndark_background = \"#101010\"\nforeground = \"#dddddd\"\naccent = \"#3ee0e8\"\nmode = \"dark\"\n";
    let (base_mid, raised_mid) = (map(mid, Variant::Lighter), map(mid, Variant::Contrast));
    assert!(
        raised_mid.surface == base_mid.surface
            && raised_mid.muted.r < base_mid.muted.r
            && contrast(raised_mid.muted, Rgba8::WHITE) >= 7.0
    );
    let light_mid = map(&mid.replace("dark", "light"), Variant::Contrast);
    assert!(
        contrast(light_mid.text, light_mid.background) >= 7.0
            && luminance(light_mid.text) < luminance(light_mid.background)
    );

    for (name, cols) in [
        (
            "washed",
            ["#191123", "#7199cb", "#917baa", "#a8b1ff", "#b18a9b"],
        ),
        (
            "light",
            ["#fff9ec", "#372c2d", "#873f94", "#87abcf", "#f2ecdf"],
        ),
        ("mono", ["#777777"; 5]),
        ("black", ["black"; 5]),
        ("white", ["white"; 5]),
    ] {
        let [bg, fg, acc, sel, dbg] = cols.map(hex);
        let src = format!(
            "background='{}'\nforeground='{}'\naccent='{}'\nselection='{}'\ndark_background='{}'\ngreen='{}'\n",
            bg.hex(),
            fg.hex(),
            acc.hex(),
            sel.hex(),
            dbg.hex(),
            acc.hex()
        );
        let c = theme(name, &src, Variant::Contrast).unwrap().colors;
        for s in [c.background, c.surface, c.muted, c.highlight] {
            for (f, floor) in [
                (c.text, 7.0),
                (c.dim_text, 4.5),
                (c.accent, 4.5),
                (c.danger, 4.5),
                (c.border, 3.0),
            ] {
                assert!(contrast(f, s) >= floor, "{name}");
            }
        }
        for f in [
            c.syntax.keyword,
            c.syntax.string,
            c.syntax.constant,
            c.syntax.type_,
            c.syntax.preprocessor,
        ] {
            assert!(contrast(f.unwrap(), c.surface) >= 4.5, "{name}");
        }
        assert_eq!(
            luminance(c.background) > 0.45,
            luminance(bg) > 0.45,
            "{name}"
        );
    }
}
