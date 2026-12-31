// SPDX-License-Identifier: MIT

use std::fmt;

use rune::Color;
use rune_kit::syntax::Syntax;
use rune_kit::{Kit, Palette, Radius, StateColors, Type};

use crate::look::{Content, Fills, Frame, IconSizes, Look, Ramp, RowHeights, Space, SyntaxExtra};
use crate::slots;

#[cfg(test)]
mod tests;

/// What a token holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    Color,
    /// Points: finite and not negative.
    Length,
    /// A length for every side, or one each for the top, right, bottom and left.
    Insets,
    /// A unitless number in the token's range ([`Token::range`]).
    Number,
    /// On or off.
    Flag,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Color => "a colour",
            Kind::Length => "a length",
            Kind::Insets => "a length or `[top, right, bottom, left]`",
            Kind::Number => "a number",
            Kind::Flag => "true or false",
        })
    }
}

/// A token's value.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Value {
    Color(Color),
    Length(f32),
    Insets([f32; 4]),
    Number(f32),
    Flag(bool),
}

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Value::Color(_) => Kind::Color,
            Value::Length(_) => Kind::Length,
            Value::Insets(_) => Kind::Insets,
            Value::Number(_) => Kind::Number,
            Value::Flag(_) => Kind::Flag,
        }
    }
}

/// Why a token couldn't be read or set. A failed `set` leaves the look unchanged.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TokenError {
    /// No token has this name.
    Unknown(String),
    /// The value is of another kind than the token's.
    Kind {
        name: &'static str,
        expected: Kind,
        got: Kind,
    },
    /// The number is outside the token's range, or not finite.
    Range {
        name: &'static str,
        min: f32,
        max: f32,
    },
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenError::Unknown(name) => write!(f, "unknown token `{name}`"),
            TokenError::Kind {
                name,
                expected,
                got,
            } => write!(f, "`{name}` takes {expected}, not {got}"),
            TokenError::Range { name, min, max } => {
                if max.is_infinite() {
                    write!(f, "`{name}` takes a finite number of at least {min}")
                } else {
                    write!(f, "`{name}` takes a number from {min} to {max}")
                }
            }
        }
    }
}

impl std::error::Error for TokenError {}

#[derive(Clone, Copy)]
enum Access {
    Color(fn(&Look) -> Color, fn(&mut Look, Color)),
    Number(fn(&Look) -> f32, fn(&mut Look, f32)),
    Insets(fn(&Look) -> [f32; 4], fn(&mut Look, [f32; 4])),
    Flag(fn(&Look) -> bool, fn(&mut Look, bool)),
}

#[derive(Clone, Copy)]
pub struct Token {
    name: &'static str,
    kind: Kind,
    min: f32,
    max: f32,
    access: Access,
}

impl Token {
    const fn new(name: &'static str, kind: Kind, range: (f32, f32), access: Access) -> Token {
        Token {
            name,
            kind,
            min: range.0,
            max: range.1,
            access,
        }
    }

    pub const fn color(
        name: &'static str,
        get: fn(&Look) -> Color,
        set: fn(&mut Look, Color),
    ) -> Token {
        Token::new(name, Kind::Color, (0.0, 0.0), Access::Color(get, set))
    }

    /// A length in points: finite and not negative.
    pub const fn length(
        name: &'static str,
        get: fn(&Look) -> f32,
        set: fn(&mut Look, f32),
    ) -> Token {
        let range = (0.0, f32::INFINITY);
        Token::new(name, Kind::Length, range, Access::Number(get, set))
    }

    /// Four lengths in points: top, right, bottom and left.
    pub const fn insets(
        name: &'static str,
        get: fn(&Look) -> [f32; 4],
        set: fn(&mut Look, [f32; 4]),
    ) -> Token {
        let range = (0.0, f32::INFINITY);
        Token::new(name, Kind::Insets, range, Access::Insets(get, set))
    }

    /// A unitless number from `min` to `max`, both included.
    pub const fn number(
        name: &'static str,
        min: f32,
        max: f32,
        get: fn(&Look) -> f32,
        set: fn(&mut Look, f32),
    ) -> Token {
        Token::new(name, Kind::Number, (min, max), Access::Number(get, set))
    }

    pub const fn flag(
        name: &'static str,
        get: fn(&Look) -> bool,
        set: fn(&mut Look, bool),
    ) -> Token {
        Token::new(name, Kind::Flag, (0.0, 0.0), Access::Flag(get, set))
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The values a length, side or number takes, both ends included. `None` for colours and flags.
    pub fn range(&self) -> Option<(f32, f32)> {
        matches!(self.kind, Kind::Length | Kind::Insets | Kind::Number)
            .then_some((self.min, self.max))
    }

    fn checked(&self, x: f32) -> Result<(), TokenError> {
        if x.is_finite() && self.min <= x && x <= self.max {
            return Ok(());
        }
        Err(TokenError::Range {
            name: self.name,
            min: self.min,
            max: self.max,
        })
    }

    pub fn get(&self, look: &Look) -> Value {
        match (self.access, self.kind) {
            (Access::Color(get, _), _) => Value::Color(get(look)),
            (Access::Number(get, _), Kind::Length) => Value::Length(get(look)),
            (Access::Number(get, _), _) => Value::Number(get(look)),
            (Access::Insets(get, _), _) => Value::Insets(get(look)),
            (Access::Flag(get, _), _) => Value::Flag(get(look)),
        }
    }

    /// Sets the token, or leaves `look` unchanged and says why not.
    pub fn set(&self, look: &mut Look, value: Value) -> Result<(), TokenError> {
        let wrong_kind = || TokenError::Kind {
            name: self.name,
            expected: self.kind,
            got: value.kind(),
        };
        if value.kind() != self.kind {
            return Err(wrong_kind());
        }
        match (self.access, value) {
            (Access::Color(_, set), Value::Color(c)) => set(look, c),
            (Access::Number(_, set), Value::Length(x) | Value::Number(x)) => {
                self.checked(x)?;
                set(look, x);
            }
            (Access::Insets(_, set), Value::Insets(sides)) => {
                sides.iter().try_for_each(|&side| self.checked(side))?;
                set(look, sides);
            }
            (Access::Flag(_, set), Value::Flag(b)) => set(look, b),
            _ => return Err(wrong_kind()),
        }
        Ok(())
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Token")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Every registered token: the core tokens, then each slot's.
pub fn all() -> impl Iterator<Item = &'static Token> {
    CORE.iter()
        .flat_map(|group| group.iter())
        .chain(slots::TOKENS.iter().flat_map(|(_, tokens)| tokens.iter()))
}

/// The token named `name`.
pub fn find(name: &str) -> Option<&'static Token> {
    all().find(|t| t.name == name)
}

/// The value of the token named `name`.
pub fn get(look: &Look, name: &str) -> Result<Value, TokenError> {
    find(name)
        .map(|t| t.get(look))
        .ok_or_else(|| TokenError::Unknown(name.to_owned()))
}

/// Sets the token named `name`, or leaves `look` unchanged and says why not.
pub fn set(look: &mut Look, name: &str, value: Value) -> Result<(), TokenError> {
    find(name)
        .ok_or_else(|| TokenError::Unknown(name.to_owned()))?
        .set(look, value)
}

/// Every core token, by group. A slot's tokens are in `slots::TOKENS`.
pub(crate) const CORE: &[&[Token]] = &[
    COLORS, STATES, RADII, TYPE, SPACE, FRAME, CONTENT, ROW, ICON_SIZE, GLOW, FILL, SYNTAX,
];

const _: fn(Kit) = |Kit {
                        dark: _,
                        c: _,
                        elevation: _,
                        glyph: _,
                        ty: _,
                        radius: _,
                        motion: _,
                        blend_over: _,
                        ring: _,
                        invalid_text: _,
                        segments_fit_labels: _,
                        popover_escape: _,
                        forced: _,
                        metrics: _,
                        roles: _,
                        extensions: _,
                    }| {};

macro_rules! colors {
    ($($field:ident),* $(,)?) => {{
        const _: fn(Palette) = |Palette { $($field: _,)* success: _, warning: _, danger: _, info: _ }| {};
        &[$(Token::color(
            concat!("color.", stringify!($field)),
            |l| l.kit.c.$field,
            |l, v| l.kit.c.$field = v,
        ),)*]
    }};
}

const COLORS: &[Token] = colors!(
    page,
    bg_base,
    bg_deep,
    layer_01,
    layer_02,
    layer_03,
    layer_04,
    bg_inverse,
    bg_contrast,
    bg_button_neutral,
    bg_icon_button_contrast,
    bg_accent,
    submit_highlight,
    submit_hover,
    submit_fg,
    submit_icon,
    text_base,
    text_muted,
    text_faint,
    text_inverse,
    text_contrast,
    text_accent,
    icon_base,
    icon_muted,
    icon_faint,
    icon_inverse,
    icon_contrast,
    icon_accent,
    border_muted,
    border_base,
    border_strong,
    border_focus,
    hover,
    pressed,
    contrast_hover,
    contrast_pressed,
    scrim,
    depth_top,
    depth_bottom,
    white,
    black,
    knob,
    knob_on,
    surface_base,
    surface_weak,
    surface_hover,
    surface_raised,
    surface_raised_base,
    surface_raised_hover,
    surface_float,
    surface_disabled,
    border_weak,
    border_hover,
    border_active,
    border_disabled,
    text_strong,
    text_weak,
    text_invert_strong,
    icon_weaker,
    std_border,
    std_icon,
    std_icon_invert,
    std_icon_strong,
    std_text,
);

/// `color.<role>.<part>` for each status role.
macro_rules! states {
    ($($role:ident),* $(,)?) => {{
        const _: fn(StateColors) = |StateColors { bg: _, fg: _, border: _, icon: _ }| {};
        &[$(
            Token::color(concat!("color.", stringify!($role), ".bg"), |l| l.kit.c.$role.bg, |l, v| l.kit.c.$role.bg = v),
            Token::color(concat!("color.", stringify!($role), ".fg"), |l| l.kit.c.$role.fg, |l, v| l.kit.c.$role.fg = v),
            Token::color(concat!("color.", stringify!($role), ".border"), |l| l.kit.c.$role.border, |l, v| l.kit.c.$role.border = v),
            Token::color(concat!("color.", stringify!($role), ".icon"), |l| l.kit.c.$role.icon, |l, v| l.kit.c.$role.icon = v),
        )*]
    }};
}

const STATES: &[Token] = states!(success, warning, danger, info);

macro_rules! lengths {
    ($ty:ident, $prefix:literal, $a:ident . $b:ident => $($field:ident),* $(,)?) => {{
        const _: fn($ty) = |$ty { $($field: _,)* }| {};
        &[$(Token::length(
            concat!($prefix, ".", stringify!($field)),
            |l| l.$a.$b.$field,
            |l, v| l.$a.$b.$field = v,
        ),)*]
    }};
    ($ty:ident, $prefix:literal, $a:ident => $($field:ident),* $(,)?) => {{
        const _: fn($ty) = |$ty { $($field: _,)* }| {};
        &[$(Token::length(
            concat!($prefix, ".", stringify!($field)),
            |l| l.$a.$field,
            |l, v| l.$a.$field = v,
        ),)*]
    }};
}

const RADII: &[Token] = {
    const _: fn(Radius) = |Radius {
                               xs: _,
                               sm: _,
                               md: _,
                               lg: _,
                               xl: _,
                           }| {};
    &[
        Token::number(
            "radius.scale",
            0.0,
            2.0,
            |l| l.roundness,
            Look::set_roundness,
        ),
        Token::length("radius.xs", |l| l.kit.radius.xs, |l, v| l.kit.radius.xs = v),
        Token::length(
            "radius.sm",
            |l| l.kit.radius.sm,
            |l, v| {
                l.kit.radius.sm = v;
                crate::shape::sync_metric_radii(l);
            },
        ),
        Token::length(
            "radius.md",
            |l| l.kit.radius.md,
            |l, v| {
                l.kit.radius.md = v;
                crate::shape::sync_metric_radii(l);
            },
        ),
        Token::length(
            "radius.lg",
            |l| l.kit.radius.lg,
            |l, v| {
                l.kit.radius.lg = v;
                crate::shape::sync_metric_radii(l);
            },
        ),
        Token::length(
            "radius.xl",
            |l| l.kit.radius.xl,
            |l, v| {
                l.kit.radius.xl = v;
                crate::shape::sync_metric_radii(l);
            },
        ),
    ]
};

macro_rules! type_styles {
    (kit.ty: [$($kit:ident),* $(,)?], ty: [$($ramp:ident),* $(,)?] $(,)?) => {{
        const _: fn(Type) = |Type { $($kit: _,)* }| {};
        const _: fn(Ramp) = |Ramp { $($ramp: _,)* }| {};
        &[
            $(type_styles!(@style kit.ty, $kit),)*
            $(type_styles!(@style ty, $ramp),)*
        ]
    }};
    (@style $($path:ident).+, $style:ident) => {
        [
            Token::length(concat!("type.", stringify!($style), ".size"), |l| l.$($path).+.$style.size, |l, v| l.$($path).+.$style.size = v),
            Token::length(concat!("type.", stringify!($style), ".line_height"), |l| l.$($path).+.$style.line_height, |l, v| l.$($path).+.$style.line_height = v),
            Token::number(concat!("type.", stringify!($style), ".weight"), 1.0, 1000.0, |l| l.$($path).+.$style.weight, |l, v| l.$($path).+.$style.weight = v),
            Token::number(concat!("type.", stringify!($style), ".tracking"), -10.0, 10.0, |l| l.$($path).+.$style.tracking, |l, v| l.$($path).+.$style.tracking = v),
        ]
    };
}

const TYPE_STYLES: &[[Token; 4]] = type_styles!(
    kit.ty: [
        ui,
        ui_medium,
        ui_compact,
        small,
        small_medium,
        body,
        body_medium,
        text_small,
        text_small_medium,
        text_xsmall,
        text_xsmall_medium,
        mono,
    ],
    ty: [title, heading],
);
const TYPE: &[Token] = TYPE_STYLES.as_flattened();

const SPACE: &[Token] = lengths!(Space, "space", space => xxs, xs, sm, md, lg, xl, xxl);
const FRAME: &[Token] = lengths!(Frame, "frame", frame => inset, bar, control);
const CONTENT: &[Token] = lengths!(Content, "content", content => pad);
const ROW: &[Token] = lengths!(RowHeights, "row", row => list, columns, sidebar, palette);
const ICON_SIZE: &[Token] = lengths!(IconSizes, "icon_size", icon_size => sm, md, lg);

const GLOW: &[Token] = &[
    Token::flag("glow.on", |l| l.glow.on, |l, v| l.glow.on = v),
    Token::color("glow.color", |l| l.glow.color, |l, v| l.glow.color = v),
    Token::length("glow.radius", |l| l.glow.radius, |l, v| l.glow.radius = v),
    Token::number(
        "glow.opacity",
        0.0,
        1.0,
        |l| l.glow.opacity,
        |l, v| l.glow.opacity = v,
    ),
];

const FILL: &[Token] = {
    const _: fn(Fills) = |Fills {
                              muted: _,
                              highlight: _,
                          }| {};
    &[
        Token::color("fill.muted", |l| l.fill.muted, |l, v| l.fill.muted = v),
        Token::color(
            "fill.highlight",
            |l| l.fill.highlight,
            |l, v| l.fill.highlight = v,
        ),
    ]
};

/// `syntax.<kind>` for each kind rune-kit colours, then for each of `look.syntax_extra`.
macro_rules! syntax {
    ($($kind:ident => $name:literal),* $(,)?; extra: $($extra:ident),* $(,)?) => {{
        const _: fn(SyntaxExtra) = |SyntaxExtra { $($extra: _,)* }| {};
        &[$(Token::color(
            concat!("syntax.", $name),
            |l| l.syntax.color(Syntax::$kind),
            |l, v| l.syntax = l.syntax.with(Syntax::$kind, v),
        ),)* $(Token::color(
            concat!("syntax.", stringify!($extra)),
            |l| l.syntax_extra.$extra,
            |l, v| l.syntax_extra.$extra = v,
        ),)*]
    }};
}

const SYNTAX: &[Token] = syntax!(
    Keyword => "keyword",
    String => "string",
    Number => "number",
    Comment => "comment",
    Type => "type",
    Function => "function",
    Property => "property",
    Punctuation => "punctuation",
    Inserted => "inserted",
    Deleted => "deleted",
    Parameter => "parameter",
    Heading => "heading",
    Link => "link",
    Operator => "operator",
    Regex => "regex",
    Attribute => "attribute",
    Variable => "variable";
    extra: preprocessor,
);
