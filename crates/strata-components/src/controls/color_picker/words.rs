// SPDX-License-Identifier: MIT

//! The words assistive technology hears for the picker's parts. Strata translates them.

use std::borrow::Cow;

#[derive(Clone, Debug)]
pub struct PickerWords {
    pub plane: Cow<'static, str>,
    pub hue: Cow<'static, str>,
    pub alpha: Cow<'static, str>,
    pub hex: Cow<'static, str>,
    /// Label for the popover's confirm button ("Done"). Empty omits the button.
    pub done: Cow<'static, str>,
    pub plane_value: fn(u32, u32) -> String,
    /// The hue strip's value text from whole degrees: "200°".
    pub hue_value: fn(u32) -> String,
    /// The alpha strip's value text from a whole percent: "50%".
    pub alpha_value: fn(u32) -> String,
}

impl Default for PickerWords {
    fn default() -> PickerWords {
        PickerWords {
            plane: Cow::Borrowed(""),
            hue: Cow::Borrowed(""),
            alpha: Cow::Borrowed(""),
            hex: Cow::Borrowed(""),
            done: Cow::Borrowed(""),
            plane_value: |s, v| format!("{s}%, {v}%"),
            hue_value: |h| format!("{h}\u{b0}"),
            alpha_value: |a| format!("{a}%"),
        }
    }
}
