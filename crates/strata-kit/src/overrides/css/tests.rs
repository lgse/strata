// SPDX-License-Identifier: MIT

use super::*;
use crate::overrides::Overrides;
use crate::slots;
use crate::theme::bundled_theme;
use crate::tokens::Kind;

const STYLE: &str = "/* tweaks */
.file-list row { margin: 1px 8px; border-radius: 3px; }
.sidebar-row:hover, .sidebar-device:hover { background: #ff000020; }
.sidebar-row.active { background-color: rgba(0, 128, 255, 0.3); color: @strata_text; }
.sidebar-row.active image { color: hsl(30, 100%, 50%); }
.sidebar-shell { border-radius: 14px; }
.sidebar-row.active image { color: lighter(red); }
.sidebar-row.active { background: alpha(@strata_accent, 0.25); }
@define-color strata_accent #ff0000;
@media (min-width: 600px) { .file-list row { margin: 0; } }
";

#[test]
fn css_migration_rules_precedence_errors_and_table_validity() {
    let m = migrate_css(STYLE);
    assert!(
        m.converted == 1
            && m.toml
                .contains("[sidebar.selected]\nfill = \"alpha(@color.bg_accent, 0.25)\"")
    );
    let reasons: Vec<_> = m.unconverted.iter().map(|u| u.reason).collect();
    for want in [
        Reason::Wider,
        Reason::Selector,
        Reason::Property,
        Reason::Superseded,
        Reason::Value,
        Reason::DefineColor,
        Reason::AtRule,
    ] {
        assert!(reasons.contains(&want), "missing {want:?}");
    }

    let o = Overrides::parse(&m.toml);
    let base = bundled_theme("tokyo-night").unwrap().look();
    let look = o.applied(base.clone());
    assert!(
        o.errors().is_empty()
            && slots::sidebar::selected_fill(&look)
                == base
                    .kit
                    .alpha(base.kit.c.bg_accent, base.kit.c.bg_accent.a * 0.25)
    );
    assert_eq!(
        slots::sidebar::selected_icon(&look),
        slots::sidebar::selected_icon(&base)
    );

    let later = migrate_css(
        ".sidebar-row.active { background: red; }\n.sidebar-row.active { background: #00ff00; }\n",
    );
    assert!(
        later.converted == 1 && later.unconverted.is_empty() && later.toml.contains("\"#00ff00\"")
    );
    let sup = migrate_css(
        ".sidebar-row.active { background: red; }\n.sidebar-row.active { background: shade(red, 1.1); }\n",
    );
    assert!(
        sup.toml.is_empty()
            && sup.unconverted.iter().map(|u| u.reason).collect::<Vec<_>>()
                == [Reason::Superseded, Reason::Value]
    );

    for val in [
        "shade(@strata_bg, 0.9)",
        "none",
        "red !important",
        "alpha(@strata_nope, 0.5)",
        "alpha(red, 2)",
    ] {
        let m = migrate_css(&format!(".sidebar-row.active {{ background: {val}; }}"));
        assert!(
            m.converted == 0 && m.unconverted[0].reason == Reason::Value,
            "{val}"
        );
    }

    let broken = migrate_css(
        "}\n.sidebar-row.active { background red; }\n.sidebar-row.active image { color: #123456; }\n.sidebar-row.active { background: red;",
    );
    assert_eq!(broken.converted, 1);
    assert_eq!(
        broken
            .unconverted
            .iter()
            .map(|u| (u.at.line, u.reason))
            .collect::<Vec<_>>(),
        [
            (1, Reason::Syntax),
            (2, Reason::Syntax),
            (4, Reason::Syntax)
        ]
    );

    for &(_, prop, name) in RULES.iter().chain(WIDER) {
        let kind = match prop {
            Prop::Background | Prop::Color => Kind::Color,
            Prop::Radius | Prop::Margin => Kind::Length,
        };
        assert_eq!(tokens::find(name).expect(name).kind(), kind);
    }
    for &(_, name) in STRATA_COLORS {
        assert_eq!(tokens::find(name).expect(name).kind(), Kind::Color);
    }
}
