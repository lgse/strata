// SPDX-License-Identifier: MIT

use super::*;
use crate::look::Look;
use crate::shape::LookParams;
use crate::slots;
use crate::theme::syntax::Role;
use crate::theme::{Rgba8, bundled_theme};
use crate::tokens;

fn theme_look(dark: bool) -> Look {
    bundled_theme(if dark { "tokyo-night" } else { "omarchy-light" })
        .unwrap()
        .look()
}

fn color(hex: &str) -> rune::Color {
    Rgba8::parse(hex).unwrap().color()
}

#[test]
fn overrides_scope_inherit_reference_and_win_over_settings() {
    let o = Overrides::parse(
        "dark.color.bg_base = \"#111111\"\ncolor.bg_base = \"#222222\"\nsyntax.keyword = \"#00ff00\"\n\
         row.list = 33\n[light.list.row]\nheight = 44\n[sidebar.selected]\nfill = \"rgba(255, 0, 0, 0.5)\"\n",
    );
    assert!(o.errors().is_empty());
    let (dark, light) = (o.applied(theme_look(true)), o.applied(theme_look(false)));
    assert_eq!(
        (dark.kit.c.bg_base, light.kit.c.bg_base),
        (color("#111111"), color("#222222"))
    );
    assert_eq!(
        (
            slots::list::row_height(&dark),
            slots::list::row_height(&light)
        ),
        (33.0, 44.0)
    );
    assert_eq!(
        slots::sidebar::selected_fill(&dark),
        color("rgba(255, 0, 0, 0.5)")
    );
    assert_eq!(Role::Keyword.color(&dark), color("#00ff00"));

    // Overrides win over LookParams and update inheriting slots.
    let final_o = Overrides::parse("radius.md = 4\nrow.list = 50\nglow.on = false\n");
    let base = theme_look(true).with_params(&LookParams {
        roundness: 200,
        text_size: 48,
        content_density: 16,
        element_glow: true,
        ..LookParams::default()
    });
    let look = final_o.applied(base.clone());
    assert!(look.kit.radius.md == 4.0 && look.row.list == 50.0 && base.glow.on && !look.glow.on);
    assert!(tokens::all().any(|t| t.name() == "list.row.height" && t.get(&look) != t.get(&base)));

    for src in ["", "# comment\n", "[dark]\n[light]\n"] {
        let empty = Overrides::from_bytes(src.as_bytes());
        assert!(empty.is_empty() && empty.errors().is_empty());
    }
    let bad_utf8 = Overrides::from_bytes(b"row.list = 30\nrow.columns = \xff\n");
    assert!(bad_utf8.is_empty() && bad_utf8.errors()[0].problem == Problem::NotUtf8);

    // @ref follows active theme, alpha multiplies existing alpha, no chaining, scoped beats unscoped.
    let refs = Overrides::parse(
        "sidebar.hover.fill = \"alpha(@color.text_base, 0.5)\"\n\
         color.scrim = \"@color.bg_accent\"\nfill.muted = \"alpha(rgba(255, 0, 0, 0.5), 0.5)\"\n",
    );
    let (l0, l1) = (theme_look(false), theme_look(true));
    let (a0, a1) = (refs.applied(l0.clone()), refs.applied(l1.clone()));
    assert_eq!(
        slots::sidebar::hover_fill(&a0),
        l0.kit.alpha(l0.kit.c.text_base, l0.kit.c.text_base.a * 0.5)
    );
    assert!(a0.kit.c.scrim == l0.kit.c.bg_accent && a0.kit.c.scrim != a1.kit.c.scrim);
    let red = color("rgba(255, 0, 0, 0.5)");
    assert_eq!(a0.fill.muted, l0.kit.alpha(red, red.a * 0.5));
    assert!(
        matches!(Overrides::parse("color.scrim = \"alpha(red, -0)\"").rows[0].value, Setting::Derived { alpha: Some(a), .. } if a == 0.0 && a.is_sign_positive())
    );

    let chain = Overrides::parse("color.text_accent = \"@color.bg_accent\"\ncolor.bg_accent = \"@color.border_focus\"\ncolor.border_focus = \"#ff9e64\"\n").applied(l1.clone());
    assert_eq!(
        (chain.kit.c.bg_accent, chain.kit.c.text_accent),
        (color("#ff9e64"), l1.kit.c.bg_accent)
    );

    let scoped =
        Overrides::parse("color.scrim = \"#123456\"\n[dark]\ncolor.scrim = \"@color.bg_accent\"\n");
    assert_eq!(scoped.applied(l0).kit.c.scrim, color("#123456"));
    assert_eq!(scoped.applied(l1.clone()).kit.c.scrim, l1.kit.c.bg_accent);
}

#[test]
fn a_margin_takes_one_length_or_one_for_each_side() {
    let o =
        Overrides::parse("[sidebar.card]\nmargin = [10, 0, 12.5, 8]\n[pane.card]\nmargin = 10\n");
    assert!(o.errors().is_empty());
    let look = o.applied(theme_look(true));
    assert_eq!(look.slots.sidebar.card.margin(), [10.0, 0.0, 12.5, 8.0]);
    assert_eq!(look.slots.pane.card.margin(), [10.0; 4]);
}

#[test]
fn diagnostics_and_syntax_error_isolation() {
    let u = Overrides::parse(
        "row.list = 30\n  list.row.length = 30\n[dark]\ncolor.bg_basee = \"#000\"\n\"list.row.height\" = 30\n",
    );
    assert_eq!(
        (u.errors().len(), u.errors()[0].at),
        (3, Location { line: 2, column: 3 })
    );
    assert!(
        u.errors()[1].to_string().contains("(in [dark])")
            && u.applied(theme_look(true)).row.list == 30.0
    );
    assert_eq!(
        Overrides::parse("list.row = 30").errors()[0].problem,
        Problem::Group("list.row".into())
    );
    let sc = Overrides::parse("dark = 3\n[light.dark]\nrow.list = 30\n");
    assert!(sc.is_empty() && sc.errors().len() == 2 && sc.errors()[1].scope == Scope::Light);

    let base = theme_look(true);
    for (name, val, want_kind) in [
        ("row.columns", "\"28px\"", 0),
        ("glow.on", "1", 1),
        ("color.bg_base", "0xff0000", 2),
        ("collection.cut.opacity", "1.5", 3),
        ("row.list", "-1", 3),
        ("row.list", "nan", 3),
        ("radius.md", "1e40", 3),
        ("color.text_base", "\"nope\"", 4),
        ("pane.card.margin", "\"10 0\"", 5),
        ("pane.card.margin", "[10, 0]", 6),
        ("pane.card.margin", "[10, 0, 10, true]", 6),
        ("pane.card.margin", "[10, 0, 10, -1]", 3),
    ] {
        let o = Overrides::parse(&format!("space.md = 9\n{name} = {val}\n"));
        let ok = matches!(
            (want_kind, &o.errors()[0].problem),
            (
                0,
                Problem::Kind {
                    expected: tokens::Kind::Length,
                    ..
                },
            ) | (
                1,
                Problem::Kind {
                    expected: tokens::Kind::Flag,
                    ..
                },
            ) | (
                2,
                Problem::Kind {
                    expected: tokens::Kind::Color,
                    ..
                },
            ) | (3, Problem::Range { .. })
                | (4, Problem::BadColor { .. })
                | (
                    5,
                    Problem::Kind {
                        expected: tokens::Kind::Insets,
                        ..
                    },
                )
                | (6, Problem::Sides { .. })
        );
        assert!(ok, "{name} = {val}");
        let look = o.applied(base.clone());
        assert!(tokens::get(&look, name) == tokens::get(&base, name) && look.space.md == 9.0);
    }

    for (val, is_ref) in [
        ("@color.bg_basee", true),
        ("@row.list", true),
        ("alpha(@nope, 0.5)", true),
        ("alpha(@color.text_base)", false),
        ("alpha(red, 2)", false),
        ("alpha(alpha(red, 0.5), 0.5)", false),
    ] {
        let o = Overrides::parse(&format!("fill.muted = \"{val}\""));
        assert_eq!(
            matches!(o.errors()[0].problem, Problem::Reference { .. }),
            is_ref,
            "{val}"
        );
    }
    assert!(tokens::all().all(|t| !matches!(t.name().split('.').next(), Some("light" | "dark"))));

    let deep = format!(
        "row.list = 30\nrow.sidebar = {}1\nrow.columns = 28\n[list.row]\nheight = 40\n",
        "[".repeat(5000)
    );
    for (src, line) in [
        (
            "row.list = 30\ncolor.bg_base = #fff\nrow.columns = 28\n[list.row]\nheight = 40\n",
            2,
        ),
        (
            "row.list = 30\nrow.list = 31\nrow.columns = 28\n[list.row]\nheight = 40\n",
            2,
        ),
        (
            "row.list = 30\nrow.columns = 28\n[sidebar.row\nheight = 99\n[list.row]\nheight = 40\n",
            3,
        ),
        (
            "row.list = 30\r\nrow.sidebar = x\r\nrow.columns = 28\r\n[list.row]\r\nheight = 40\r\n",
            2,
        ),
        (&deep, 2),
    ] {
        let o = Overrides::parse(src);
        let lines: Vec<_> = o.errors().iter().map(|e| e.at.line).collect();
        let l = o.applied(theme_look(false));
        assert_eq!(
            (
                lines,
                l.row.list,
                l.row.columns,
                slots::list::row_height(&l)
            ),
            (vec![line], 30.0, 28.0, 40.0)
        );
    }
    let open = Overrides::parse("row.list = 30\nrow.columns = \"\"\"\nrow.palette = 50\n");
    let l = open.applied(base);
    assert_eq!(
        (open.errors()[0].at, l.row.list, l.row.palette),
        (
            Location {
                line: 2,
                column: 15
            },
            30.0,
            50.0
        )
    );
}
