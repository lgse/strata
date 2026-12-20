// SPDX-License-Identifier: MIT

//! Token classes: Rune's syntax kinds, by index, plus preprocessor tokens, and their colours.

use rune::Color;
use rune_highlights::Token;
use rune_kit::syntax::{Syntax, kind};

use super::Theme;

/// A token's class: its kind's index in [`KINDS`], or [`PREPROCESSOR`].
pub(crate) type Class = u32;

/// Rune's kinds in class order. `Syntax` is non-exhaustive: a kind missing here draws in the
/// text colour.
const KINDS: [Syntax; 17] = [
    Syntax::Keyword,
    Syntax::String,
    Syntax::Number,
    Syntax::Comment,
    Syntax::Type,
    Syntax::Function,
    Syntax::Property,
    Syntax::Punctuation,
    Syntax::Inserted,
    Syntax::Deleted,
    Syntax::Parameter,
    Syntax::Heading,
    Syntax::Link,
    Syntax::Operator,
    Syntax::Regex,
    Syntax::Attribute,
    Syntax::Variable,
];

/// Rune maps preprocessor tokens to [`Syntax::Keyword`]; Strata keeps their own colour.
pub(crate) const PREPROCESSOR: Class = KINDS.len() as Class;

pub(crate) fn class_of(token: Token) -> Option<Class> {
    let name = token.name();
    if name == "preproc" || name.starts_with("preproc.") {
        return Some(PREPROCESSOR);
    }
    let kind = kind(token)?;
    KINDS.iter().position(|&k| k == kind).map(|i| i as Class)
}

/// Every class's colour under `theme`.
pub(crate) fn palette(theme: &Theme) -> Vec<Option<Color>> {
    KINDS
        .iter()
        .map(|&k| Some(theme.syntax.color(k)))
        .chain(std::iter::once(Some(theme.preprocessor)))
        .collect()
}
