// SPDX-License-Identifier: MIT

use rune_kit::syntax::Syntax;
use syntect::highlighting::Highlighter;
use syntect::parsing::Scope;

use crate::theme::color::{Rgba8, contrast, luminance};
use crate::theme::syntax::{Role, SCOPES, code_fill_surface, resolve, syntect_theme, to_syntect};
use crate::theme::{bundled, bundled_theme, parse_custom};
use crate::tokens::{self, Value};

const NO_SYNTAX: &str = "name = \"Plain\"\nbackground = \"#0c1a2b\"\nsurface = \"#122438\"\ntext = \"#c9deed\"\naccent = \"#4fd6ff\"\nmuted = \"#1e3a52\"\nhighlight = \"#244d68\"\nborder = \"#315b75\"\ndim_text = \"#6f8da3\"\n";

fn kinds(look: &crate::look::Look) -> [rune::Color; 5] {
    [
        look.syntax.color(Syntax::Keyword),
        look.syntax.color(Syntax::String),
        look.syntax.color(Syntax::Number),
        look.syntax.color(Syntax::Type),
        look.syntax_extra.preprocessor,
    ]
}

#[test]
fn syntax_resolution_wcag_aa_syntect_and_token_overrides() {
    let plain = parse_custom("plain", NO_SYNTAX).unwrap();
    assert_eq!(
        plain.look().syntax.color(Syntax::Keyword),
        plain.colors.accent.color()
    );
    let mut other = plain.clone();
    other.colors.accent = Rgba8::rgb(0xff, 0x7b, 0x72);
    assert!(
        kinds(&plain.look())
            .iter()
            .zip(kinds(&other.look()))
            .all(|(a, b)| *a != b)
    );

    let one = parse_custom("one", &format!("{NO_SYNTAX}syntax_string = \"#7ee787\"\n")).unwrap();
    let (base, set) = (kinds(&plain.look()), kinds(&one.look()));
    assert!(
        set[1] == Rgba8::rgb(0x7e, 0xe7, 0x87).color()
            && [0, 2, 3, 4].iter().all(|&i| base[i] == set[i])
    );

    let gruv = bundled_theme("gruvbox-dark-hard").unwrap();
    let gl = gruv.look();
    assert_eq!(
        (
            gl.syntax.color(Syntax::Comment),
            gl.syntax.color(Syntax::Function)
        ),
        (gruv.colors.dim_text.color(), gruv.colors.text.color())
    );
    // Deleted code keeps the danger red, never less legible on the code background than it.
    let (danger, deleted, bg) = (
        gruv.colors.danger.opaque(),
        Rgba8::from_color(gl.syntax.color(Syntax::Deleted)),
        gruv.colors.background.opaque(),
    );
    assert!(contrast(deleted, bg) >= contrast(danger, bg).max(4.5));
    assert!(deleted.r > deleted.g && deleted.r > deleted.b);

    // WCAG AA (>= 4.5) across every bundled theme + light/dark contrast lift direction.
    let roles = [
        Role::Keyword,
        Role::String,
        Role::Constant,
        Role::Type,
        Role::Preprocessor,
        Role::Comment,
    ];
    let (mut kept, mut lifted) = (0usize, 0usize);
    for theme in bundled() {
        let look = theme.look();
        let (bg, fill, raw) = (
            theme.colors.background.opaque(),
            code_fill_surface(&theme.colors),
            resolve(&theme.colors),
        );
        let authored = [
            raw.statement,
            raw.string,
            raw.constant,
            raw.type_,
            raw.preprocessor,
            theme.colors.dim_text,
        ];
        for (role, raw_c) in roles.into_iter().zip(authored) {
            let fg = Rgba8::from_color(role.color(&look));
            assert!(
                fg.a == 255 && contrast(fg, bg) >= 4.5 && contrast(fg, fill) >= 4.5,
                "{} {role:?}",
                theme.id
            );
            if fg == raw_c.opaque() {
                kept += 1;
            } else {
                lifted += 1;
            }
        }
    }
    assert!(kept > 0 && lifted > 0);

    let pale = parse_custom("pale", "name=\"P\"\nbackground=\"#ffffff\"\nsurface=\"#f3f4f6\"\ntext=\"#1f2937\"\naccent=\"#1d4ed8\"\nmuted=\"#cbd5e1\"\nhighlight=\"#dbeafe\"\nborder=\"#94a3b8\"\ndim_text=\"#a1a1aa\"\nsyntax_type=\"#f4bf75\"\n").unwrap();
    let lt = Rgba8::from_color(Role::Type.color(&pale.look()));
    assert!(
        contrast(lt, pale.colors.background) >= 4.5
            && luminance(lt) < luminance(Rgba8::rgb(0xf4, 0xbf, 0x75))
    );

    // Syntect specificity, token overrides, and unique complete SCOPES table.
    let look = bundled_theme("catppuccin-mocha").unwrap().look();
    let theme = syntect_theme(&look);
    assert_eq!(theme.scopes.len(), SCOPES.len());
    let hl = Highlighter::new(&theme);
    for (stack, want) in [
        (&["source.rust", "storage.type.rust"][..], Role::Type),
        (
            &["source.rust", "storage.type.function.rust"],
            Role::Keyword,
        ),
        (&["source.luau", "storage.type.luau"], Role::Keyword),
        (
            &[
                "source.luau",
                "meta.annotation.luau",
                "variable.annotation.luau",
            ],
            Role::Preprocessor,
        ),
        (
            &[
                "source.python",
                "string.quoted.single.python",
                "storage.type.string.python",
            ],
            Role::String,
        ),
        (
            &[
                "source.c",
                "string.quoted.double.c",
                "constant.character.escape.c",
            ],
            Role::Constant,
        ),
        (
            &[
                "source.c",
                "meta.preprocessor.include.c",
                "keyword.control.import.include.c",
            ],
            Role::Preprocessor,
        ),
        (&["source.diff", "markup.inserted.diff"], Role::Inserted),
        (
            &[
                "source.css",
                "meta.selector.css",
                "entity.other.attribute-name.id.css",
            ],
            Role::Keyword,
        ),
    ] {
        let scopes: Vec<_> = stack.iter().map(|s| Scope::new(s).unwrap()).collect();
        assert_eq!(
            hl.style_for_stack(&scopes).foreground,
            to_syntect(want.color(&look)),
            "{stack:?}"
        );
    }

    let mut nord = bundled_theme("nord").unwrap().look();
    let pink = Rgba8::rgb(0xff, 0x00, 0x80).color();
    for (name, role) in [
        ("syntax.keyword", Role::Keyword),
        ("syntax.comment", Role::Comment),
        ("syntax.preprocessor", Role::Preprocessor),
        ("color.text_accent", Role::Heading),
        ("color.danger.fg", Role::Error),
    ] {
        tokens::set(&mut nord, name, Value::Color(pink)).unwrap();
        assert_eq!(role.color(&nord), pink);
    }
    let rust_kw = [
        Scope::new("source.rust").unwrap(),
        Scope::new("keyword.control.rust").unwrap(),
    ];
    assert_eq!(
        Highlighter::new(&syntect_theme(&nord))
            .style_for_stack(&rust_kw)
            .foreground,
        to_syntect(pink)
    );
    assert!(
        Role::ALL
            .into_iter()
            .filter(|&r| r != Role::Text)
            .all(|r| SCOPES.iter().any(|&(_, sr)| sr == r))
    );
    let mut sels: Vec<_> = SCOPES.iter().map(|&(s, _)| s).collect();
    sels.sort_unstable();
    sels.dedup();
    assert_eq!(sels.len(), SCOPES.len());
}
