// SPDX-License-Identifier: MIT

use rune::{Color, El, Key, KeyEvent, Mods, Tx, row};
use rune_kit::{Button, ButtonVariant, Popover};
use strata_kit::look::Look;

use super::super::value::Srgba;
use super::parts::swatch_paint;
use super::{ColorPicker, Metrics};

const POPOVER_MAX_W: f32 = 320.0;
/// GTK's `.theme-color-picker`: a bare swatch in a soft 1 px border.
const TRIGGER_W: f32 = 42.0;
const TRIGGER_H: f32 = 30.0;
const TRIGGER_RADIUS: f32 = 6.0;
const TRIGGER_BORDER_ALPHA: f32 = 0.7;
const TRIGGER_PRESS_SCALE: f32 = 0.97;

impl<S: 'static> ColorPicker<S> {
    /// The swatch that opens the popover, on a press or Down.
    fn trigger(&self, look: &Look, m: Metrics, value: Srgba, label: String) -> El {
        let swatch = swatch_paint(
            look,
            m,
            value,
            [TRIGGER_W - 2.0, TRIGGER_H - 2.0],
            look.round(TRIGGER_RADIUS - 1.0),
        );
        let get = self.get.clone();
        let get_mut_press = self.get_mut.clone();
        let get_mut_key = self.get_mut.clone();
        let w = self.wire();
        let button = Button::new(label)
            .variant(ButtonVariant::Ghost)
            .label_with(move |_, _| swatch)
            .disabled(self.disabled)
            .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                if get_mut_press(s).is_open() {
                    w.close(s, false, tx);
                } else {
                    get_mut_press(s).open();
                }
            })
            .build(&look.kit)
            .key(format!("{}-button", self.key))
            .description(value.hex())
            .press_on_return();
        let button = swatch_frame(look, button);
        if self.disabled {
            return button;
        }
        button.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let opens = ev.key == Key::Down && ev.mods == Mods::default();
            if !opens || get(s).is_open() {
                return false;
            }
            if !tx.key_repeat() {
                get_mut_key(s).open();
            }
            true
        })
    }

    pub fn button(self, s: &S, look: &Look, layer: &mut Vec<El>) -> El {
        let st = (self.get)(s);
        let k = &look.kit;
        let m = Metrics::of(look);
        let value = st.value();
        let open = st.is_open() && !self.disabled;
        let label = self.label.clone().unwrap_or_else(|| value.hex());
        let get_mut = self.get_mut.clone();
        let w = self.wire();
        let dismiss = w.clone();
        let confirm = w;
        let button = self.trigger(look, m, value, label.clone());
        let pad = look.space.lg;
        let mut popover = Popover::new(format!("{}-popover", self.key))
            .trigger(button)
            .label(label)
            .padding(pad)
            .open(open);
        if open {
            // Inside the popover's widest body the picker keeps its padding.
            let width = m.width.min(POPOVER_MAX_W - 2.0 * pad);
            let mut body = crate::key_preview::attach_modal_key_preview(
                self.body(s, look, m, width)
                    .role("none")
                    .modal_tx(true, move |s: &mut S, tx: &mut Tx| {
                        if get_mut(s).is_open() {
                            dismiss.close(s, false, tx);
                        }
                    })
                    .modal_wheel_outside(true),
            );
            if !self.words.done.is_empty() {
                let done = Button::new(self.words.done.as_ref())
                    .variant(ButtonVariant::Submit)
                    .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                        confirm.confirm(s, tx);
                    })
                    .build(k)
                    .key(format!("{}-done", self.key))
                    .press_on_return();
                body = body.child(row().w_full().px(m.margin).justify_end().child(done));
            }
            popover = popover.child(body);
        }
        row().child(popover.build(k, layer))
    }
}

fn swatch_frame(look: &Look, button: El) -> El {
    let k = &look.kit;
    let accent = k.c.bg_accent;
    button
        .size(TRIGGER_W, TRIGGER_H)
        .padding(0.0)
        .radius(look.round(TRIGGER_RADIUS))
        .border_layout()
        .fill(Color::TRANSPARENT)
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .border(
            1.0,
            k.alpha(k.c.std_border, k.c.std_border.a * TRIGGER_BORDER_ALPHA),
        )
        .hover_border(accent)
        .press_border(accent)
        .focus_border(accent)
        .press_scale(TRIGGER_PRESS_SCALE)
}
