// SPDX-License-Identifier: MIT

//! Token classes: Rune's syntax kinds, by index, and their colours under a theme.

use rune::Color;
use rune_kit::syntax::{Syntax, SyntaxTheme};

/// A token's class: its kind's index in [`KINDS`].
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

pub(crate) fn class_of(kind: Syntax) -> Option<Class> {
    KINDS.iter().position(|&k| k == kind).map(|i| i as Class)
}

/// Every class's colour under `theme`.
pub(crate) fn palette(theme: &SyntaxTheme) -> Vec<Option<Color>> {
    KINDS.iter().map(|&k| Some(theme.color(k))).collect()
}
