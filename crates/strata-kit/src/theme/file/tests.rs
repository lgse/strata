// SPDX-License-Identifier: MIT

use super::*;
use crate::theme::color::Rgba8;
use crate::theme::colors::{DEFAULT_DANGER, ErrorKind, Location};

const OCEAN: &str = "name = \"Ocean Blue\"\nbackground = \"#0c1a2b\"\nsurface = \"#122438\"\ntext = \"#c9deed\"\naccent = \"#4fd6ff\"\ndanger = \"#ff6b7a\"\nmuted = \"#1e3a52\"\nhighlight = \"#244d68\"\nborder = \"#315b75\"\ndim_text = \"#6f8da3\"\n";

fn with_line(src: &str, key: &str, val: &str) -> String {
    src.lines()
        .map(|l| {
            if l.starts_with(&format!("{key} =")) {
                format!("{key} = {val}")
            } else {
                l.into()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn custom_theme_parsing_diagnostics_and_library_resolution() {
    let t = parse_custom("ocean-blue", OCEAN).unwrap();
    assert_eq!(
        (t.id.as_str(), t.name.as_str(), t.source),
        ("ocean-blue", "Ocean Blue", Source::Custom)
    );
    assert_eq!(
        parse_custom("gtk", &with_line(OCEAN, "accent", "\"#7a7a2af7f\""))
            .unwrap()
            .colors
            .accent
            .hex(),
        "#7aa2f7"
    );

    let opt: String = OCEAN
        .lines()
        .filter(|l| !l.starts_with("danger"))
        .chain(["syntax_keyword = \"#ff7b72\"", "unknown = \"#fff\""])
        .collect::<Vec<_>>()
        .join("\n");
    let t_opt = parse_custom("x", &opt).unwrap();
    assert_eq!(
        (
            t_opt.colors.danger,
            t_opt.colors.syntax.keyword,
            t_opt.colors.syntax.string
        ),
        (DEFAULT_DANGER, Rgba8::parse("#ff7b72"), None)
    );

    let e = parse_custom("bad", &with_line(OCEAN, "accent", "\"#zz\"")).unwrap_err();
    assert_eq!(
        (e.at, e.kind),
        (
            Some(Location {
                line: 5,
                column: 10
            }),
            ErrorKind::BadColor {
                key: "accent",
                value: "#zz".into()
            }
        )
    );
    assert_eq!(
        parse_custom("bad", &with_line(OCEAN, "border", "3"))
            .unwrap_err()
            .kind,
        ErrorKind::NotAString("border")
    );
    let snowy = |line: &str| parse_custom("x", &format!("{OCEAN}{line}\n"));
    assert_eq!(
        [snowy(""), snowy("snow = true"), snowy("snow = false")].map(|t| t.unwrap().snow),
        [false, true, false]
    );
    let e = snowy("snow = \"yes\"").unwrap_err();
    assert_eq!(
        (e.at.map(|at| at.line), e.kind),
        (Some(11), ErrorKind::NotABool("snow"))
    );
    assert!(
        snowy("snow = true").unwrap().look().snow && !t.look().snow,
        "the look carries the theme's snow"
    );
    assert!(matches!(
        parse_custom("bad", &with_line(OCEAN, "surface", "\"#122438"))
            .unwrap_err()
            .kind,
        ErrorKind::Syntax(_)
    ));
    let no_muted: String = OCEAN
        .lines()
        .filter(|l| !l.starts_with("muted"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        parse_custom("bad", &no_muted).unwrap_err().kind,
        ErrorKind::Missing("muted")
    );
    assert_eq!(
        parse_custom("bad", &with_line(OCEAN, "name", "\"  \""))
            .unwrap_err()
            .kind,
        ErrorKind::EmptyName
    );

    let lib = Library::new(vec![
        parse_custom("dracula", OCEAN).unwrap(),
        parse_custom("ocean", &with_line(OCEAN, "name", "\"Abyss\"")).unwrap(),
    ]);
    assert_eq!(lib.themes().len(), bundled().len() + 1);
    let found = lib.get("dracula").unwrap();
    assert_eq!(
        (found.source, found.name.as_str()),
        (Source::Custom, "Ocean Blue")
    );
    let tail: Vec<_> = lib
        .themes()
        .iter()
        .filter(|t| t.source == Source::Custom)
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(tail, ["Abyss", "Ocean Blue"]);
    let def = Library::default();
    assert_eq!(
        (
            def.resolve(None).id.as_str(),
            def.resolve(Some("no-such")).id.as_str(),
            def.resolve(Some("nord")).id.as_str()
        ),
        ("tokyo-night", "azure-glow", "nord")
    );
}

#[test]
fn custom_theme_tokens_apply_and_survive_look_params() {
    use crate::shape::LookParams;
    use crate::transparency::TransparencyParams;

    let src = format!(
        "{OCEAN}\
[tokens.radius]\n\
scale = 1.5\n\
md = 12\n\
[tokens.tabs.card]\n\
margin = [6, 6, 0, 6]\n\
radius = 10\n\
fill = \"@color.bg_deep\"\n\
[tokens.dark.glow]\n\
opacity = 0.35\n\
[tokens.light.glow]\n\
opacity = 0.1\n"
    );
    let dark = parse_custom("t", &src).unwrap();
    assert!(
        dark.tokens.errors().is_empty(),
        "{:?}",
        dark.tokens.errors()
    );
    let params = LookParams {
        roundness: 50,
        transparency: TransparencyParams {
            enabled: true,
            frosted_glass: true,
            ..TransparencyParams::default()
        },
        ..LookParams::default()
    };
    let look = dark.look_with_params(&params);
    assert!(look.transparency.enabled && look.transparency.frosted_glass);
    assert_eq!(look.roundness, 1.5);
    assert_eq!(look.kit.radius.md, 12.0);
    assert_eq!(look.slots.tabs.card.margin(), [6.0, 6.0, 0.0, 6.0]);
    assert_eq!(look.slots.tabs.card.radius(), 10.0);
    assert_eq!(look.slots.tabs.card.fill, Some(look.kit.c.bg_deep));
    assert_eq!(look.glow.opacity, 0.35);

    let light_src = with_line(&src, "background", "\"#f0f0f5\"");
    let light = parse_custom("tl", &light_src).unwrap();
    assert_eq!(light.look().glow.opacity, 0.1);

    let err = parse_custom("bad", &format!("{OCEAN}tokens = 1\n")).unwrap_err();
    assert_eq!(err.kind, ErrorKind::NotATable("tokens"));
}

#[test]
fn theme_references_follow_user_colors_and_user_rules_win_across_scopes() {
    use crate::{overrides::Overrides, shape::LookParams, slots};
    let src = format!(
        "{OCEAN}{}",
        r##"
[tokens]
layout = "floating"
sidebar.selected.text = "@color.text_base"
dark.pane.card.fill = "#123456"
"##
    );
    let theme = parse_custom("layered", &src).unwrap();
    let user = Overrides::parse(
        r##"
layout = "future"
color.text_base = "#abcdef"
pane.card.fill = "@color.text_base"
radius.md = 7
radius.scale = 0
"##,
    );
    assert_eq!(user.errors().len(), 1);
    let look = theme.resolve_look(&LookParams::default(), &user);
    let expected = Rgba8::rgb(0xab, 0xcd, 0xef).color();
    assert_eq!(slots::sidebar::selected_text(&look), expected);
    assert_eq!(slots::pane::card_fill(&look), expected);
    assert!(look.slots.pane.card.floats());
    assert_eq!(look.kit.radius.md, 7.0);
    assert_eq!(look.kit.radius.lg, 0.0);
    assert_eq!(theme.kit().radius.md, theme.look().kit.radius.md);
}
