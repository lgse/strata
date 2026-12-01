// SPDX-License-Identifier: MIT

use rune::{El, Key, KeyEvent, Mods, Tx, row};
use rune_kit::{Button, ButtonVariant, Popover};
use strata_kit::look::Look;

use super::parts::swatch_paint;
use super::{ColorPicker, Metrics};

const POPOVER_MAX_W: f32 = 320.0;

impl<S: 'static> ColorPicker<S> {
    pub fn button(self, s: &S, look: &Look, layer: &mut Vec<El>) -> El {
        let st = (self.get)(s);
        let k = &look.kit;
        let m = Metrics::of(look);
        let value = st.value();
        let open = st.is_open() && !self.disabled;
        let label = self.label.clone().unwrap_or_else(|| value.hex());
        let swatch = swatch_paint(look, m, value);
        let get = self.get;
        let get_mut = self.get_mut;
        let w = self.wire();
        let dismiss = w.clone();
        let confirm = w.clone();
        let mut button = Button::new(label.clone())
            .variant(ButtonVariant::Neutral)
            .label_with(move |_, _| swatch)
            .disabled(self.disabled)
            .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                if get_mut(s).is_open() {
                    w.close(s, false, tx);
                } else {
                    get_mut(s).open();
                }
            })
            .build(k)
            .key(format!("{}-button", self.key))
            .description(value.hex())
            .press_on_return();
        if !self.disabled {
            button = button.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
                if ev.key != Key::Down || ev.mods != Mods::default() || get(s).is_open() {
                    return false;
                }
                if !tx.key_repeat() {
                    get_mut(s).open();
                }
                true
            });
        }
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
