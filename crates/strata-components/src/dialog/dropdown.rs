// SPDX-License-Identifier: MIT

//! GTK's `dropdown.form-control`: an entry-tall face showing the chosen option over a chevron,
//! and a popover list of the options with a check beside the chosen one.

use std::rc::Rc;

use rune::{Color, Cursor, El, HasPopup, Tx, col, icon, row, text};
use rune_kit::{Placement, popover, scrim};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::form::{self, ENTRY_HEIGHT, ENTRY_PAD_X};

const RADIUS: f32 = 5.0;
const ARROW: f32 = 16.0;
/// `dropdown > button > box`'s spacing.
const FACE_GAP: f32 = 6.0;
/// `dropdown popover`'s top margin.
const POPUP_GAP: f32 = 6.0;
const POPUP_RADIUS: f32 = 9.0;
/// The listview's 8 px margin and its 8 px padding.
const POPUP_PAD: f32 = 16.0;
const POPUP_MIN_W: f32 = 170.0;
const GLOW_BLUR: f32 = 14.0;
const ROW_MIN_H: f32 = 30.0;
const ROW_PAD_X: f32 = 7.0;
const ROW_PAD_Y: f32 = 3.0;
const ROW_FONT_EM: f32 = 0.88;
const CHECK: f32 = 16.0;
const PRESS_SCALE: f32 = 0.97;

type Toggle<S> = Rc<dyn Fn(&mut S, &mut Tx)>;
type Close<S> = Rc<dyn Fn(&mut S)>;
type Choose<S> = Rc<dyn Fn(&mut S, usize, &mut Tx)>;

pub struct Dropdown<S> {
    key: String,
    label: String,
    options: Vec<String>,
    selected: usize,
    open: bool,
    popup_width: f32,
    on_toggle: Toggle<S>,
    on_close: Close<S>,
    on_choose: Choose<S>,
}

impl<S: 'static> Dropdown<S> {
    /// A dropdown named `label` showing `options[selected]`; its face takes `key`.
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        options: Vec<String>,
        selected: usize,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            options,
            selected,
            open: false,
            popup_width: POPUP_MIN_W,
            on_toggle: Rc::new(|_, _| {}),
            on_close: Rc::new(|_| {}),
            on_choose: Rc::new(|_, _, _| {}),
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The popover's width: GTK sized it to the dropdown.
    pub fn popup_width(mut self, width: f32) -> Self {
        self.popup_width = width.max(POPUP_MIN_W);
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_toggle = Rc::new(f);
        self
    }

    pub fn on_close(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_close = Rc::new(f);
        self
    }

    pub fn on_choose(mut self, f: impl Fn(&mut S, usize, &mut Tx) + 'static) -> Self {
        self.on_choose = Rc::new(f);
        self
    }

    fn option_key(&self, i: usize) -> String {
        format!("{}-option-{i}", self.key)
    }

    /// The face; the open popover goes onto `layer`.
    pub fn build(self, look: &Look, layer: &mut Vec<El>) -> El {
        let face = self.face(look);
        if self.open {
            self.popup(look, layer);
        }
        face
    }

    fn face(&self, look: &Look) -> El {
        let kit = &look.kit;
        let c = &kit.c;
        let current = self.options.get(self.selected).cloned().unwrap_or_default();
        let toggle = self.on_toggle.clone();
        let opening = !self.open;
        let chosen = self.option_key(self.selected);
        row()
            .key(self.key.clone())
            .role("button")
            .label(self.label.clone())
            .description(current.clone())
            .has_popup(HasPopup::Listbox)
            .controls(format!("{}-list", self.key))
            .checked(self.open)
            .w_full()
            .h(ENTRY_HEIGHT)
            .px(ENTRY_PAD_X)
            .gap(FACE_GAP)
            .items_center()
            .radius(look.round(RADIUS))
            .fill(kit.alpha(c.bg_base, c.bg_base.a * 0.72))
            .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.54))
            .border_layout()
            .hover_fill(kit.alpha(c.bg_accent, 0.15))
            .hover_border(kit.alpha(c.bg_accent, 0.68))
            .press_fill(kit.alpha(c.bg_accent, 0.22))
            .press_scale(PRESS_SCALE)
            .focus_ring(2.0, -2.0, c.bg_accent)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .child(
                text(current)
                    .font(form::entry_font(look))
                    .color(c.text_base)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden(),
            )
            .child(
                icon(look.icon(IconName::ChevronDown), ARROW)
                    .color(c.text_base)
                    .a11y_hidden(),
            )
            .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                toggle(s, tx);
                if opening {
                    let ring = tx.focus_visible() || tx.by_keys();
                    tx.focus_when_shown(chosen.clone(), ring);
                }
            })
    }

    fn popup(&self, look: &Look, layer: &mut Vec<El>) {
        let kit = &look.kit;
        let c = &kit.c;
        let rows = self
            .options
            .iter()
            .enumerate()
            .map(|(i, label)| self.option(look, i, label));
        let close = self.on_close.clone();
        let mut list = crate::key_preview::attach_modal_key_preview(
            col()
                .key(format!("{}-list", self.key))
                .role("listbox")
                .label(self.label.clone())
                .focus_group()
                .focus_return(&self.key)
                .w(self.popup_width)
                .padding(POPUP_PAD)
                .radius(POPUP_RADIUS)
                .fill(c.bg_deep)
                .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.6))
                .children(rows)
                .modal(true, move |s: &mut S| close(s))
                .modal_wheel_outside(true),
        );
        if look.glow.on {
            list = list.shadow(0.0, GLOW_BLUR, look.glow.color.alpha(0.24));
        }
        let close = self.on_close.clone();
        layer.push(scrim(format!("{}-scrim", self.key), move |s: &mut S| {
            close(s)
        }));
        layer.push(popover::anchored(
            kit,
            list,
            &self.key,
            Placement::BottomStart,
            POPUP_GAP,
        ));
    }

    fn option(&self, look: &Look, i: usize, label: &str) -> El {
        let count = self.options.len();
        let kit = &look.kit;
        let c = &kit.c;
        let chosen = i == self.selected;
        let check = if chosen {
            c.text_accent
        } else {
            Color::TRANSPARENT
        };
        let choose = self.on_choose.clone();
        let close = self.on_close.clone();
        let face = self.key.clone();
        let mut option = row()
            .key(self.option_key(i))
            .role("option")
            .label(label.to_owned())
            .checked(chosen)
            .focus_selected(chosen)
            .position_in_set(i + 1, count)
            .focusable(true)
            .min_h(ROW_MIN_H)
            .px(ROW_PAD_X)
            .py(ROW_PAD_Y)
            .gap(FACE_GAP)
            .items_center()
            .radius(look.round(RADIUS))
            .hover_fill(kit.alpha(c.bg_accent, 0.15))
            .press_fill(kit.alpha(c.bg_accent, 0.22))
            .press_scale(PRESS_SCALE)
            .focus_ring(2.0, -2.0, c.bg_accent)
            .cursor(Cursor::Pointer)
            .child(
                text(label.to_owned())
                    .font(form::font(look, ROW_FONT_EM))
                    .color(c.text_base)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden(),
            )
            .child(
                icon(look.icon(IconName::Check), CHECK)
                    .color(check)
                    .a11y_hidden(),
            )
            .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                choose(s, i, tx);
                close(s);
                tx.focus(face.clone(), tx.focus_visible() || tx.by_keys());
            });
        if chosen {
            option = option.fill(kit.alpha(c.bg_accent, 0.15));
        }
        option
    }
}
