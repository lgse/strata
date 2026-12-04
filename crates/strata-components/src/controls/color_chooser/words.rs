// SPDX-License-Identifier: MIT

//! The chooser's text and accessible names. Strata translates them.

use std::borrow::Cow;

#[derive(Clone, Debug)]
pub struct ChooserWords {
    /// The heading over the custom colours.
    pub custom: Cow<'static, str>,
    /// The name of the button that opens the editor on a new colour.
    pub add: Cow<'static, str>,
    pub plane: Cow<'static, str>,
    pub hue: Cow<'static, str>,
    pub hex: Cow<'static, str>,
    /// The plane's value text from whole percents of saturation and value.
    pub plane_value: fn(u32, u32) -> String,
    /// The hue scale's value text from whole degrees.
    pub hue_value: fn(u32) -> String,
}

impl Default for ChooserWords {
    fn default() -> ChooserWords {
        ChooserWords {
            custom: Cow::Borrowed(""),
            add: Cow::Borrowed(""),
            plane: Cow::Borrowed(""),
            hue: Cow::Borrowed(""),
            hex: Cow::Borrowed(""),
            plane_value: |s, v| format!("{s}%, {v}%"),
            hue_value: |h| format!("{h}\u{b0}"),
        }
    }
}
