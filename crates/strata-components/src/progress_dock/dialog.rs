// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Align, El, TextStyle, col, row, text};
use strata_kit::look::Look;

use super::model::{Dock, DockIntent, Op, OpId, Placement};
use super::view::{Bar, DIALOG_BAR};
use super::words::Words;
use crate::dialog::{Focus, StrataDialog, form};

/// What Escape does in the progress dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EscapeDoes {
    #[default]
    Cancel,
    /// Leaves the dialog alone: the host decides (docking it, say).
    Nothing,
}

/// `.transfer-progress-dialog .action-dialog`'s 600 px and `.action-dialog.compact`'s 440 px,
/// each inside a 1 px border.
const TRANSFER_WIDTH: f32 = 602.0;
const COMPACT_WIDTH: f32 = 442.0;
/// `.transfer-progress-dialog .action-dialog-body`.
const TRANSFER_PAD_X: f32 = 28.0;
const TRANSFER_PAD_Y: f32 = 24.0;
const BODY_GAP: f32 = 12.0;
const AMOUNT_GAP: f32 = 4.0;
/// The speed line keeps 26 characters, so live updates never resize the dialog.
const RATE_CHARS: usize = 26;
const CAPTION_EM: f32 = 0.76;
const CAPTION_TRACKING_EM: f32 = 0.12;
const BYTES_EM: f32 = 1.12;
const PERCENT_EM: f32 = 1.85;
const FOOTER_EM: f32 = 0.82;

type Intent<S> = Rc<dyn Fn(&mut S, DockIntent)>;

pub struct ProgressDialog<S> {
    key: String,
    get: fn(&S) -> &Dock,
    get_mut: fn(&mut S) -> &mut Dock,
    id: OpId,
    on_intent: Intent<S>,
    escape: EscapeDoes,
    return_focus: Option<String>,
    reduced_motion: bool,
}

impl<S: 'static> ProgressDialog<S> {
    pub fn new(
        key: impl Into<String>,
        get: fn(&S) -> &Dock,
        get_mut: fn(&mut S) -> &mut Dock,
        id: OpId,
    ) -> Self {
        ProgressDialog {
            key: key.into(),
            get,
            get_mut,
            id,
            on_intent: Rc::new(|_, _| {}),
            escape: EscapeDoes::default(),
            return_focus: None,
            reduced_motion: false,
        }
    }

    pub fn on_intent(mut self, f: impl Fn(&mut S, DockIntent) + 'static) -> Self {
        self.on_intent = Rc::new(f);
        self
    }

    pub fn escape(mut self, does: EscapeDoes) -> Self {
        self.escape = does;
        self
    }

    /// Where focus goes when the dialog closes: Strata's file list cursor row.
    pub fn return_focus(mut self, key: impl Into<String>) -> Self {
        self.return_focus = Some(key.into());
        self
    }

    /// See [`StrataDialog::reduced_motion`].
    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    /// Pushes the dialog onto `layer` while its operation shows in it.
    pub fn build(&self, s: &S, look: &Look, layer: &mut Vec<El>) {
        let dock = (self.get)(s);
        let Some(op) = dock.op(self.id) else {
            return;
        };
        let open = op.revealed && op.spec.placement == Placement::Dialog && op.ended().is_none();
        if !open {
            return;
        }
        let words = dock.words();
        let shown = &op.shown;
        let key = &self.key;
        let bar = Bar {
            key: key.clone(),
            height: DIALOG_BAR,
            label: shown.title.clone(),
        }
        .progress_described(look, op, dock.animations(), self.get_mut, &{
            match &shown.bytes {
                Some(b) if !shown.description.is_empty() => format!("{b} · {}", shown.description),
                Some(b) => b.clone(),
                None => shown.description.clone(),
            }
        });
        let mut body = if shown.transfer {
            transfer_body(look, key, op, words, bar)
        } else {
            status_body(look, key, op, bar)
        };
        if let Some(generation) = dock.wants_wake() {
            body = body.child(super::view::wake_beacon::<S>(key, generation));
        }

        let id = self.id;
        let get_mut = self.get_mut;
        let intent = self.on_intent.clone();
        let cancel = move |s: &mut S| {
            if get_mut(s).cancel_untimed(id) {
                intent(s, DockIntent::Cancel(id));
            }
        };
        let escape = self.escape;
        let on_escape = {
            let cancel = cancel.clone();
            move |s: &mut S| {
                if escape == EscapeDoes::Cancel {
                    cancel(s);
                }
            }
        };
        let mut d = StrataDialog::new(key.clone(), shown.title.clone(), on_escape)
            .open(true)
            .width(if shown.transfer {
                TRANSFER_WIDTH
            } else {
                COMPACT_WIDTH
            })
            .flush_body(shown.transfer)
            .closable(false)
            .blocking(true)
            .icon(op.spec.icon)
            .child(body)
            .primary(shown.cancel_words.clone(), cancel)
            .primary_enabled(shown.cancel_enabled)
            .initial_focus(Focus::Primary)
            .reduced_motion(self.reduced_motion);
        if let Some(sub) = &shown.subtitle {
            d = d.subtitle(sub.clone());
        }
        if let Some(r) = &self.return_focus {
            d = d.return_focus(r.clone());
        }
        d.build(look, layer);
    }
}

fn transfer_body(look: &Look, key: &str, op: &Op, words: &Words, bar: El) -> El {
    let c = &look.kit.c;
    let caption = form::font(look, CAPTION_EM);
    let caption = TextStyle {
        weight: 700.0,
        tracking: caption.tracking + caption.size * CAPTION_TRACKING_EM,
        ..caption
    };
    let amount = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(AMOUNT_GAP)
        .child(
            text(words.transferred.to_uppercase())
                .font(caption)
                .color(c.text_muted)
                .a11y_hidden(),
        )
        .child(
            text(" ")
                .key(format!("{key}-bytes"))
                .live_text(&op.live.bytes)
                .font(TextStyle {
                    weight: 600.0,
                    ..form::font(look, BYTES_EM)
                })
                .color(c.text_base)
                .a11y_hidden(),
        );
    let percent_font = TextStyle {
        weight: 700.0,
        ..form::font(look, PERCENT_EM)
    };
    let percent = text(" ")
        .key(format!("{key}-status"))
        .live_text(&op.live.status)
        .align(Align::End)
        .font(percent_font)
        .color(c.text_accent)
        .w(widest_status(words, percent_font))
        .a11y_hidden();
    let header = row()
        .w_full()
        .gap(BODY_GAP)
        .items_center()
        .child(amount)
        .child(percent);
    let mut body = col()
        .w_full()
        .gap(BODY_GAP)
        .px(TRANSFER_PAD_X)
        .py(TRANSFER_PAD_Y)
        .child(header)
        .child(bar);
    if let Some(items) = &op.shown.items_line {
        body = body.child(transfer_footer(look, key, op, items));
    }
    body
}

/// The percentage's box fits every status it can show, so it never clips one.
fn widest_status(words: &Words, font: TextStyle) -> f32 {
    [
        (words.percent)(100),
        words.preparing.clone(),
        words.transferring.clone(),
    ]
    .iter()
    .map(|status| rune::text::measure(status, &[], font, None).0.ceil())
    .fold(0.0, f32::max)
}

fn transfer_footer(look: &Look, key: &str, op: &Op, items: &str) -> El {
    let c = &look.kit.c;
    let font = form::font(look, FOOTER_EM);
    let rate_width = rune::text::measure(&"0".repeat(RATE_CHARS), &[], font, None).0;
    row()
        .w_full()
        .gap(BODY_GAP)
        .child(
            text(items.to_owned())
                .key(format!("{key}-items"))
                .font(font)
                .color(c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate_middle(),
        )
        .child(
            text(" ")
                .key(format!("{key}-meta"))
                .live_text(&op.live.meta)
                .align(Align::End)
                .font(font)
                .color(c.text_muted)
                .w(rate_width)
                .truncate()
                .a11y_hidden(),
        )
}

/// GTK's status row over the bar, for operations that count items rather than bytes.
fn status_body(look: &Look, key: &str, op: &Op, bar: El) -> El {
    col()
        .w_full()
        .gap(BODY_GAP)
        .child(
            text(" ")
                .key(format!("{key}-status"))
                .live_text(&op.live.status)
                .font(form::font(look, 1.0))
                .color(look.kit.c.text_muted)
                .a11y_hidden(),
        )
        .child(bar)
}
