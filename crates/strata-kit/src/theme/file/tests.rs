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
    assert_eq!(lib.themes().len(), 97);
    let found = lib.get("dracula").unwrap();
    assert_eq!(
        (found.source, found.name.as_str()),
        (Source::Custom, "Ocean Blue")
    );
    let tail: Vec<_> = lib.themes()[95..].iter().map(|t| t.name.as_str()).collect();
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
