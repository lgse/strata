// SPDX-License-Identifier: MIT

use rune::Color;
use rune_kit::Kit;
use rune_kit::syntax::{Syntax, SyntaxTheme};

use super::color::{Rgba8, blend, contrast, readable};
use super::colors::Colors;
use crate::look::{Look, SyntaxExtra};

#[cfg(test)]
mod tests;

/// Opacity applied to `fill.muted` over `bg_base` for Markdown fenced code blocks.
pub const CODE_FILL_ALPHA: f32 = 0.54;

/// WCAG AA normal-text contrast floor enforced for syntax tokens over code surfaces.
const MIN_SYNTAX_CONTRAST: f64 = 4.5;

/// The five colours code previews draw from, every one resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Palette {
    /// Keywords and operators (`def:statement`).
    pub statement: Rgba8,
    pub string: Rgba8,
    /// Numbers, booleans, special constants and escapes.
    pub constant: Rgba8,
    pub type_: Rgba8,
    pub preprocessor: Rgba8,
}

/// The theme's syntax colours, each left-out one blended from the accent toward the text.
pub fn resolve(colors: &Colors) -> Palette {
    resolve_over(colors, None)
}

pub(crate) fn resolve_over(colors: &Colors, fallback: Option<Palette>) -> Palette {
    let (accent, text) = (colors.accent, colors.text);
    let f = fallback.unwrap_or(Palette {
        statement: accent,
        string: blend(accent, text, 0.48),
        constant: blend(accent, text, 0.18),
        type_: blend(accent, text, 0.24),
        preprocessor: blend(accent, text, 0.32),
    });
    let s = &colors.syntax;
    Palette {
        statement: s.keyword.unwrap_or(f.statement),
        string: s.string.unwrap_or(f.string),
        constant: s.constant.unwrap_or(f.constant),
        type_: s.type_.unwrap_or(f.type_),
        preprocessor: s.preprocessor.unwrap_or(f.preprocessor),
    }
}

/// Effective opaque background behind Markdown fenced code blocks (`fill.muted` at
/// [`CODE_FILL_ALPHA`] composited over `bg_base`).
pub fn code_fill_surface(colors: &Colors) -> Rgba8 {
    let bg = colors.background.opaque();
    let muted = colors.muted;
    let alpha = (f64::from(muted.a) / 255.0) * f64::from(CODE_FILL_ALPHA);
    blend(bg, muted.opaque(), alpha)
}

fn code_contrast_pole(surfaces: &[Rgba8; 2]) -> Rgba8 {
    let min_contrast = |pole| contrast(pole, surfaces[0]).min(contrast(pole, surfaces[1]));
    if min_contrast(Rgba8::WHITE) >= min_contrast(Rgba8::BLACK) {
        Rgba8::WHITE
    } else {
        Rgba8::BLACK
    }
}

/// The rune-kit syntax theme and Strata's extra kinds for `colors`, on the theme's `kit`.
///
/// Authored syntax colours that already achieve WCAG AA (>= 4.5:1) over both `bg_base` and
/// [`code_fill_surface`] are kept unchanged; lower-contrast ones shift minimally toward black
/// (light surfaces) or white (dark surfaces) to preserve hue while staying legible.
pub(crate) fn themes(kit: &Kit, colors: &Colors) -> (SyntaxTheme, SyntaxExtra) {
    let p = resolve(colors);
    let surfaces = [colors.background.opaque(), code_fill_surface(colors)];
    let pole = code_contrast_pole(&surfaces);
    let lift = |c: Rgba8| readable(c.opaque(), &surfaces, pole, MIN_SYNTAX_CONTRAST).color();
    let statement = lift(p.statement);
    let string = lift(p.string);
    let constant = lift(p.constant);
    let type_ = lift(p.type_);
    let preprocessor = lift(p.preprocessor);
    let comment = lift(colors.dim_text);
    let text: Color = colors.text.color();
    let theme = SyntaxTheme::from_kit(kit)
        .with(Syntax::Keyword, statement)
        .with(Syntax::String, string)
        .with(Syntax::Number, constant)
        .with(Syntax::Type, type_)
        .with(Syntax::Comment, comment)
        .with(Syntax::Function, text)
        .with(Syntax::Property, text)
        .with(Syntax::Parameter, text)
        .with(Syntax::Punctuation, text)
        .with(Syntax::Heading, kit.c.text_accent)
        .with(Syntax::Link, string)
        .with(Syntax::Regex, string)
        .with(Syntax::Operator, statement)
        .with(Syntax::Attribute, type_)
        .with(Syntax::Variable, text);
    let extra = SyntaxExtra { preprocessor };
    (theme, extra)
}

/// What colours a scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Text,
    Comment,
    String,
    /// Numbers, booleans, special constants and escapes.
    Constant,
    /// Keywords, storage modifiers and operators (`def:statement`).
    Keyword,
    Type,
    /// Directives, imports and attributes.
    Preprocessor,
    /// Markup headings, in the accent, as Strata's Markdown headings are.
    Heading,
    /// Invalid code, in the danger colour (Strata's danger fill is dropped: see the module).
    Error,
    /// Added diff lines, in the kit's success colour.
    Inserted,
    /// Removed diff lines, in the kit's danger colour.
    Deleted,
}

impl Role {
    pub const ALL: [Role; 11] = [
        Role::Text,
        Role::Comment,
        Role::String,
        Role::Constant,
        Role::Keyword,
        Role::Type,
        Role::Preprocessor,
        Role::Heading,
        Role::Error,
        Role::Inserted,
        Role::Deleted,
    ];

    /// The role's colour in `look`, after the user's overrides.
    pub fn color(self, look: &Look) -> Color {
        let s = &look.syntax;
        match self {
            Role::Text => look.kit.c.text_base,
            Role::Comment => s.color(Syntax::Comment),
            Role::String => s.color(Syntax::String),
            Role::Constant => s.color(Syntax::Number),
            Role::Keyword => s.color(Syntax::Keyword),
            Role::Type => s.color(Syntax::Type),
            Role::Preprocessor => look.syntax_extra.preprocessor,
            Role::Heading => look.kit.c.text_accent,
            Role::Error => look.kit.c.danger.fg,
            Role::Inserted => s.color(Syntax::Inserted),
            Role::Deleted => s.color(Syntax::Deleted),
        }
    }
}

/// The colours around code, as Strata's source scheme sets them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Editor {
    pub foreground: Color,
    /// Code sits on the surface.
    pub background: Color,
    pub caret: Color,
    pub selection: Color,
    /// Selected text, on the selection.
    pub selection_foreground: Color,
    pub gutter: Color,
    pub gutter_background: Color,
    pub line_highlight: Color,
}

pub fn editor(look: &Look) -> Editor {
    let c = &look.kit.c;
    Editor {
        foreground: c.text_base,
        background: c.layer_01,
        caret: c.text_accent,
        selection: c.bg_accent,
        selection_foreground: c.text_inverse,
        gutter: c.text_muted,
        gutter_background: c.bg_base,
        line_highlight: c.bg_base,
    }
}
