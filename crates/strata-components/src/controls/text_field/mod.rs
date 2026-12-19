// SPDX-License-Identifier: MIT

//! Text fields without Rune's built-in text drag-and-drop.
//!
//! A field that drags its selection out or takes dropped text makes Rune bind its own Wayland
//! data device for the window. The `strata-platform` drop shim already owns one, and Rune's
//! rejects every file offer the shim accepted.

use rune::{El, TextEdit, TextStyle};

#[cfg(test)]
mod tests;

pub fn text_input(edit: &TextEdit, style: TextStyle) -> El {
    without_text_drag(rune::text_input(edit, style))
}

/// For a built rune-kit field: its builders do not forward the two switches, so they are set on
/// the editor inside.
pub fn without_text_drag(mut field: El) -> El {
    field.children = std::mem::take(&mut field.children)
        .into_iter()
        .map(without_text_drag)
        .collect();
    field.drag_selection(false).accepts_text_drop(false)
}
