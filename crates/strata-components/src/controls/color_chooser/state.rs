// SPDX-License-Identifier: MIT

use rune::TextEdit;

use super::super::color_picker::{Hsv, Srgba};
use super::palette;

/// The custom colours GTK kept beside its add button.
const CUSTOM_MAX: usize = 8;
/// GTK's add button opened the editor on this colour.
const NEW_CUSTOM: Srgba = Srgba::rgb(0xbf, 0x40, 0x40);

/// A chooser's state, held by the host and reached through accessors.
#[derive(Clone, Debug)]
pub struct ColorChooserState {
    selected: Srgba,
    custom: Vec<Srgba>,
    editing: bool,
    hsv: Hsv,
    /// The editor's hex entry. Rune sets `edit.focused` while it has the keyboard.
    pub(super) edit: TextEdit,
}

impl ColorChooserState {
    pub fn new(initial: Srgba) -> ColorChooserState {
        let mut state = ColorChooserState {
            selected: initial.opaque(),
            custom: Vec::new(),
            editing: false,
            hsv: Hsv::of(NEW_CUSTOM),
            edit: TextEdit::new(""),
        };
        state.select(initial);
        state
    }

    /// Selects `color` on the palette page, first in the custom row when the palette lacks it.
    pub fn select(&mut self, color: Srgba) {
        let color = color.opaque();
        self.selected = color;
        if palette::contains(color) {
            return;
        }
        self.custom.retain(|c| *c != color);
        self.custom.insert(0, color);
        self.custom.truncate(CUSTOM_MAX);
    }

    /// The editor's colour while it shows, else the selected swatch.
    pub fn value(&self) -> Srgba {
        if self.editing {
            self.hsv.to_srgba().opaque()
        } else {
            self.selected
        }
    }

    pub fn selected(&self) -> Srgba {
        self.selected
    }

    pub fn custom(&self) -> &[Srgba] {
        &self.custom
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn edit(&self) -> &TextEdit {
        &self.edit
    }

    /// The editor, on GTK's new custom colour, its hex selected.
    pub fn open_editor(&mut self) {
        self.editing = true;
        self.hsv = Hsv::of(NEW_CUSTOM);
        self.show_hex();
        let end = self.edit.text.len();
        self.edit.set_selection(0, end);
    }

    /// Back to the palette, its selection as it was.
    pub fn close_editor(&mut self) {
        self.editing = false;
        self.edit.focused = false;
    }

    pub(super) fn hsv(&self) -> Hsv {
        self.hsv
    }

    fn show_hex(&mut self) {
        let hex = self.hsv.to_srgba().hex_rgb().to_uppercase();
        self.edit.replace_text(hex);
    }

    fn set_hsv(&mut self, hsv: Hsv) -> bool {
        let before = self.value();
        self.hsv = hsv;
        self.show_hex();
        self.value() != before
    }

    /// Takes a complete `#RRGGBB` (or `#RGB`) the entry now holds, leaving the text as typed.
    pub(super) fn edited(&mut self) {
        let text = self.edit.text.trim();
        let digits = text.strip_prefix('#').unwrap_or(text).len();
        if let Some(color) = Srgba::parse_hex(text).filter(|_| matches!(digits, 3 | 6)) {
            self.hsv = Hsv::of_keeping(color, self.hsv);
        }
    }

    /// The plane at `(x, y)` as fractions of its sides: value across, saturation down.
    pub(super) fn plane_at(&mut self, x: f32, y: f32) -> bool {
        let hsv = Hsv {
            v: x.clamp(0.0, 1.0),
            s: 1.0 - y.clamp(0.0, 1.0),
            ..self.hsv
        };
        self.set_hsv(hsv)
    }

    /// The hue scale at `f` of its travel, red at the top.
    pub(super) fn hue_at(&mut self, f: f32) -> bool {
        let hsv = Hsv {
            h: f.clamp(0.0, 1.0) * 360.0,
            ..self.hsv
        };
        self.set_hsv(hsv)
    }

    /// Steps the plane in whole percents: `dv` across, `ds` up.
    pub(super) fn plane_step(&mut self, dv: i32, ds: i32) -> bool {
        let step = |x: f32, d: i32| ((x * 100.0).round() + d as f32).clamp(0.0, 100.0) / 100.0;
        let hsv = Hsv {
            v: step(self.hsv.v, dv),
            s: step(self.hsv.s, ds),
            ..self.hsv
        };
        self.set_hsv(hsv)
    }

    pub(super) fn hue_step(&mut self, steps: i32) -> bool {
        let h = (self.hsv.h.round() + steps as f32).clamp(0.0, 360.0);
        self.set_hsv(Hsv { h, ..self.hsv })
    }
}
