// SPDX-License-Identifier: MIT

use super::*;

const LUCIDE_ROOT: &str = r##" fill="none" stroke="#8bc9eb" stroke-width="2""##;

fn svg(root: &str, body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"{root}>{body}</svg>"#
    )
}

fn refused(name: &str, src: &str, kind: Kind) -> String {
    icon(name, src, kind).err().expect("expected error")
}

#[test]
fn generation_ordering_and_unsafe_markup_rejection() {
    let p = r#"<path d="M1 1h2"/>"#;
    let out = catalog(vec![
        icon("strata-x", &svg(LUCIDE_ROOT, p), Kind::Lucide).unwrap(),
    ])
    .unwrap();
    assert!(out.contains(r#"<g fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\"><path d=\"M1 1h2\"/></g>"#) && !out.contains("8bc9eb"));

    let white = svg(r##" stroke="#ffffff""##, p);
    assert!(
        catalog(vec![
            icon("strata-check-on-primary", &white, Kind::Lucide).unwrap()
        ])
        .unwrap()
        .contains(r#"stroke=\"currentColor\""#)
    );
    assert!(refused("strata-check", &white, Kind::Lucide).contains("#ffffff"));

    let ctp = catalog(vec![
        icon(
            "strata-ctp-rust",
            &svg(
                "",
                r#"<path fill="none" stroke="var(--vscode-ctp-peach)" d="M1 1h2"/>"#,
            ),
            Kind::Catppuccin,
        )
        .unwrap(),
    ])
    .unwrap();
    for want in [
        r##"stroke=\"#fab387\""##,
        r##"stroke=\"#fe640b\""##,
        r#"fill=\"currentColor\" fill-opacity=\"0.15\" stroke=\"currentColor\""#,
    ] {
        assert!(ctp.contains(want), "{want}");
    }
    assert!(icon("strata-ctp-humans", &svg("", r##"<defs><clipPath id="a"><path fill="#fff" d="M0 0h16v16H0z"/></clipPath></defs><path clip-path="url(#a)" stroke-dasharray="1 1.5" stroke-miterlimit="4" stroke="var(--vscode-ctp-sky)" d="M1 1"/>"##), Kind::Catppuccin).is_ok());
    assert!(
        icon(
            "strata-x",
            &format!(
                "<!-- note -->\n{}\n",
                svg(LUCIDE_ROOT, &format!(" {p}\n {p} "))
            ),
            Kind::Lucide
        )
        .is_ok()
    );

    let src = svg("", p);
    let build =
        |ns: [&str; 3]| catalog(ns.map(|n| icon(n, &src, Kind::Lucide).unwrap()).into()).unwrap();
    assert_eq!(
        build(["strata-b", "strata-a", "strata-c"]),
        build(["strata-c", "strata-b", "strata-a"])
    );
    let one = || icon("strata-a-b", &src, Kind::Lucide).unwrap();
    assert!(
        catalog(vec![one(), one()])
            .unwrap_err()
            .contains("two folders")
    );
    assert!(
        catalog(vec![one(), icon("strata-a_b", &src, Kind::Lucide).unwrap()])
            .unwrap_err()
            .contains("identifier")
    );

    for (body, kind, says) in [
        (
            r#"<path style="fill:red" d="M1 1"/>"#,
            Kind::Lucide,
            "`style`",
        ),
        ("<style>path{fill:red}</style>", Kind::Lucide, "<style>"),
        (r##"<use href="#a"/>"##, Kind::Lucide, "<use>"),
        ("<script>alert(1)</script>", Kind::Lucide, "<script>"),
        (r#"<svg viewBox="0 0 1 1"/>"#, Kind::Lucide, "<svg>"),
        (r#"<path class="a" d="M1 1"/>"#, Kind::Lucide, "`class`"),
        (r#"<path stroke="red" d="M1 1"/>"#, Kind::Lucide, "`red`"),
        (
            r#"<path fill="url(https://x/y.svg#a)" d="M1 1"/>"#,
            Kind::Lucide,
            "outside",
        ),
        (
            r##"<path stroke="#fab387" d="M1 1"/>"##,
            Kind::Catppuccin,
            "#fab387",
        ),
        (
            r#"<path stroke="var(--vscode-ctp-crust)" d="M1 1"/>"#,
            Kind::Catppuccin,
            "crust",
        ),
        (
            r#"<path stroke="var(--other)" d="M1 1"/>"#,
            Kind::Catppuccin,
            "Catppuccin's",
        ),
        (r#"<path d="M1 1h2"/>hello"#, Kind::Lucide, "stray text"),
        (r#"<path d="M1&#x20;1h2"/>"#, Kind::Lucide, "`&`"),
    ] {
        let s = svg(
            if matches!(kind, Kind::Lucide) {
                LUCIDE_ROOT
            } else {
                ""
            },
            body,
        );
        assert!(refused("strata-ctp-x", &s, kind).contains(says), "{says}");
    }
    for (name, s, says) in [
        (
            "strata-x",
            format!(r#"<!DOCTYPE svg [<!ENTITY a "b">]>{}"#, svg(LUCIDE_ROOT, p)),
            "outside the <svg>",
        ),
        (
            "strata-a",
            svg("", p).replace("0 0 24 24", "2 2 24 24"),
            "viewBox",
        ),
        (
            "strata-a",
            svg("", p).replace("0 0 24 24", "0 0 24 16"),
            "viewBox",
        ),
        ("strata-a", svg(r#" class="icon""#, p), "root attribute"),
        ("3d", svg("", p), "starts with a lowercase letter"),
        ("strata-Folder", svg("", p), "lowercase"),
    ] {
        assert!(refused(name, &s, Kind::Lucide).contains(says), "{name}");
    }
}
