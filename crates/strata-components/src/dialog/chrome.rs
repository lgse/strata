// SPDX-License-Identifier: MIT

//! The padding and rules around a dialog's header and footer.

/// GTK's `.action-dialog-header` and `.action-dialog-actions`, or a dialog class's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    pub pad_x: f32,
    pub header_top: f32,
    pub header_bottom: f32,
    pub header_rule: bool,
    pub footer_top: f32,
    pub footer_bottom: f32,
}

impl Chrome {
    pub const ACTION: Self = Self {
        pad_x: 20.0,
        header_top: 14.0,
        header_bottom: 14.0,
        header_rule: true,
        footer_top: 10.0,
        footer_bottom: 12.0,
    };

    /// `.settings-action-dialog`: no header rule, with the tabs right below it.
    pub const ACTION_EDITOR: Self = Self {
        pad_x: 22.0,
        header_top: 18.0,
        header_bottom: 8.0,
        header_rule: false,
        footer_top: 14.0,
        footer_bottom: 14.0,
    };
}
