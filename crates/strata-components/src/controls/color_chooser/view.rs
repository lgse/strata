// SPDX-License-Identifier: MIT

//! The palette page: GTK's swatches, the "Custom" heading, the add button and the custom row.

use rune::{Color, Cursor, El, Shadow, Tx, col, el, icon, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::typography::gtk_ui;

use super::super::color_picker::Srgba;
use super::palette::{PALETTE, SHADES, is_light};
use super::state::ColorChooserState;
use super::words::ChooserWords;

pub(super) type Get<S> = fn(&S) -> &ColorChooserState;
pub(super) type GetMut<S> = fn(&mut S) -> &mut ColorChooserState;

/// `colorswatch`: GTK's 48 × 32 minimum, drawn as a pill.
const SWATCH_W: f32 = 48.0;
const SWATCH_H: f32 = 32.0;
const SWATCH_MARGIN: f32 = 3.0;
/// The palette grid's spacing, between the swatches' margins.
const COLUMN_GAP: f32 = 4.0 + 2.0 * SWATCH_MARGIN;
const ROW_GAP: f32 = 2.0 + 2.0 * SWATCH_MARGIN;
const SECTION_GAP: f32 = 12.0;
const MARK: f32 = 16.0;

pub struct ColorChooser<S> {
    pub(super) key: String,
    pub(super) get: Get<S>,
    pub(super) get_mut: GetMut<S>,
    pub(super) words: ChooserWords,
}

impl<S: 'static> ColorChooser<S> {
    pub fn new(key: impl Into<String>, get: Get<S>, get_mut: GetMut<S>) -> Self {
        ColorChooser {
            key: key.into(),
            get,
            get_mut,
            words: ChooserWords::default(),
        }
    }

    pub fn words(mut self, words: ChooserWords) -> Self {
        self.words = words;
        self
    }

    /// The editor's hex entry, which takes the keyboard when the editor opens.
    pub fn hex_key(&self) -> String {
        format!("{}-hex", self.key)
    }

    /// The page the state shows: the palette, or the editor.
    pub fn build(self, s: &S, look: &Look) -> El {
        let st = (self.get)(s);
        if st.editing() {
            return self.editor(st, look);
        }
        self.palette(st, look)
    }

    fn palette(&self, st: &ColorChooserState, look: &Look) -> El {
        let selected = st.selected();
        let grid = col().gap(ROW_GAP).children((0..SHADES).map(|shade| {
            row()
                .gap(COLUMN_GAP)
                .children(PALETTE.iter().enumerate().map(|(hue, shades)| {
                    let color = shades[shade];
                    let key = format!("{}-swatch-{hue}-{shade}", self.key);
                    self.swatch(look, key, color, color == selected)
                }))
        }));
        let custom = row()
            .key(format!("{}-custom", self.key))
            .role("group")
            .label(self.words.custom.as_ref())
            .gap(COLUMN_GAP)
            .padding(SWATCH_MARGIN)
            .child(self.add_button(look))
            .children(st.custom().iter().enumerate().map(|(i, &color)| {
                let key = format!("{}-custom-{i}", self.key);
                self.swatch(look, key, color, color == selected)
            }));
        col()
            .key(self.key.clone())
            .role("radiogroup")
            .focus_group()
            .gap(SECTION_GAP)
            .child(grid.padding(SWATCH_MARGIN))
            .child(
                text(self.words.custom.to_string())
                    .font(gtk_ui(look.kit.ty.ui, 1.0, look.kit.ty.ui.weight))
                    .color(look.kit.c.text_base)
                    .a11y_hidden(),
            )
            .child(custom.mt(1.0))
    }

    fn swatch(&self, look: &Look, key: String, color: Srgba, selected: bool) -> El {
        let get_mut = self.get_mut;
        let light = is_light(color);
        let ink = if light { Color::BLACK } else { Color::WHITE };
        let edge = Color::BLACK.alpha(if light { 0.5 } else { 0.8 });
        let mut swatch = pill(look, [SWATCH_W, SWATCH_H], color.to_color())
            .key(key)
            .role("radio")
            .label(color.hex_rgb())
            .checked(selected)
            .focus_selected(selected)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover_border(edge)
            .focus_ring(4.0, -2.0, look.kit.c.bg_accent.alpha(0.6))
            .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                tx.instant();
                get_mut(s).select(color);
            });
        if selected {
            swatch = swatch.child(
                icon(look.icon(IconName::Check), MARK)
                    .color(ink)
                    .a11y_hidden(),
            );
        }
        swatch
    }

    fn add_button(&self, look: &Look) -> El {
        let kit = &look.kit;
        let c = &kit.c;
        let get_mut = self.get_mut;
        let hex = self.hex_key();
        el().key(format!("{}-add", self.key))
            .role("button")
            .label(self.words.add.as_ref())
            .size(SWATCH_W, SWATCH_H)
            .center()
            .radius(SWATCH_H / 2.0)
            .fill(kit.alpha(c.bg_accent, 0.1))
            .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.54))
            .hover_fill(kit.alpha(c.bg_accent, 0.18))
            .hover_border(c.bg_accent)
            .focus_ring(4.0, -2.0, c.bg_accent.alpha(0.6))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .child(
                icon(look.icon(IconName::Plus), MARK)
                    .color(c.text_base)
                    .a11y_hidden(),
            )
            .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                tx.instant();
                get_mut(s).open_editor();
                tx.focus(hex.clone(), false);
            })
    }
}

/// A swatch's paint: GTK's rounded fill, its faint dark edge and its soft drop shadow.
pub(super) fn pill(look: &Look, [w, h]: [f32; 2], fill: Color) -> El {
    let bg = look.kit.c.bg_base;
    el().size(w, h)
        .center()
        .radius(h / 2.0)
        .fill(fill)
        .border(1.0, Color::BLACK.alpha(0.3))
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: look.kit.alpha(bg, 0.3),
            ..Shadow::default()
        })
}
