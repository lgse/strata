// SPDX-License-Identifier: MIT

mod action;
mod chrome;
pub mod dropdown;
mod footer_button;
pub mod form;
mod keys;
mod limit;
mod shell;
mod text;
mod tool;

#[cfg(test)]
mod tests;

pub use action::{EntryIcon, Focus, RESERVED, StrataDialog, Tone, icon_tile};
pub use chrome::Chrome;
pub use footer_button::{
    ICON_BUTTON_WIDTH, confirm_button, icon_button, outline_button, outline_button_with_icon,
};
pub use keys::{newline_on_enter, text_area};
pub use limit::{Measure, fit, limit_on_change, remaining, trim_insertion, trim_to_fit};
pub use shell::{ClosingShield, DialogShell, poll_standalone_closing_shields};
pub use text::keep_words_whole;
pub use tool::natural_width as tool_action_width;

pub const BACKDROP_KEY: &str = "strata-dialog-backdrop";
pub const CLOSING_SHIELD_KEY: &str = "strata-dialog-closing-shield";

pub const BACKDROP_BLUR: f32 = 1.75;

pub const ENTRANCE_SCALE: f32 = 0.96;

pub const MOTION_SECONDS: f32 = 0.2;

/// GTK's `.action-dialog` `min-width: 480px` inside its 1 px border.
pub const WIDTH: f32 = 482.0;

pub const MESSAGE_WIDTH: f32 = 560.0;

pub const PANEL_RADIUS: f32 = 9.0;

/// The header icon box's side and corner radius before roundness (`.action-dialog-symbol`).
pub const ICON_BOX: f32 = 40.0;
pub const ICON_BOX_RADIUS: f32 = 6.0;

pub const FOCUS_RING_WIDTH: f32 = 3.0;

pub const KOREAN_WORD_MAX: usize = 12;
