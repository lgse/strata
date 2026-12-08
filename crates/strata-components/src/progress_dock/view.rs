// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Align, El, LoopSpec, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonMetrics, IconButtonVariant, Kit,
};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use crate::dialog::form;

use super::model::{Dock, DockIntent, DockNotice, EndKind, Op, OpId, Placement};

pub const CARD_RADIUS: f32 = 12.0;

/// `.file-operation-card`'s 280 px content inside its 16 px padding and 1 px border.
pub const CARD_MIN_WIDTH: f32 = 314.0;

pub const CARD_MAX_WIDTH: f32 = 340.0;

pub const DOCK_MAX_HEIGHT: f32 = 320.0;

pub const DOCK_BOTTOM: f32 = 48.0;

/// `.file-operation-card .modal-progress trough`: 4 px inside a 1 px border.
pub const CARD_BAR: f32 = 6.0;
/// `.modal-progress trough`: 8 px inside a 1 px border.
pub const DIALOG_BAR: f32 = 10.0;

/// `.file-operation-card button.column-header-action`: a 14 px icon in a 1 px pad.
const CARD_ACTION: f32 = 16.0;
const CARD_ICON: f32 = 14.0;
const CARD_ACTION_RADIUS: f32 = 8.0;
/// `.job-meta` and `.job-status`.
const META_EM: f32 = 0.85;

/// The trough's radius before roundness (`.modal-progress trough`: 5 px).
pub const BAR_RADIUS: f32 = 5.0;

const GLOW_RADIUS: f32 = 10.0 / 14.0;
const GLOW_OPACITY: f32 = 0.18 / 0.24;

/// The trough's fill and border alphas (`.modal-progress trough`).
const TROUGH_FILL: f32 = 0.72;
const TROUGH_BORDER: f32 = 0.42;

type Intent<S> = Rc<dyn Fn(&mut S, DockIntent, &mut Tx)>;

pub struct DockView<S> {
    key: String,
    get: fn(&S) -> &Dock,
    get_mut: fn(&mut S) -> &mut Dock,
    on_intent: Intent<S>,
    bottom: Option<f32>,
    return_focus: Option<String>,
}

impl<S: 'static> DockView<S> {
    pub fn new(
        key: impl Into<String>,
        get: fn(&S) -> &Dock,
        get_mut: fn(&mut S) -> &mut Dock,
    ) -> Self {
        DockView {
            key: key.into(),
            get,
            get_mut,
            on_intent: Rc::new(|_, _, _| {}),
            bottom: None,
            return_focus: None,
        }
    }

    /// Hears Cancel and dismissals ([`DockIntent`]).
    pub fn on_intent(mut self, f: impl Fn(&mut S, DockIntent, &mut Tx) + 'static) -> Self {
        self.on_intent = Rc::new(f);
        self
    }

    /// The dock's distance from the window's bottom, [`DOCK_BOTTOM`] by default.
    pub fn bottom(mut self, points: f32) -> Self {
        self.bottom = Some(points);
        self
    }

    /// Where focus returns if a focused dock card unmounts without another focus target.
    pub fn return_focus(mut self, key: impl Into<String>) -> Self {
        self.return_focus = Some(key.into());
        self
    }

    pub fn build(&self, s: &S, look: &Look, layer: &mut Vec<El>) {
        let dock = (self.get)(s);
        if dock.is_empty() {
            return;
        }
        enum Row<'a> {
            Card(&'a Op),
            Notice(&'a DockNotice),
        }
        let mut rows: Vec<(u64, Row)> = dock
            .ops
            .iter()
            .filter(|o| o.revealed && o.spec.placement == Placement::Dock)
            .map(|o| (o.order, Row::Card(o)))
            .chain(dock.notices.iter().map(|n| (n.order, Row::Notice(n))))
            .collect();
        rows.sort_by_key(|(order, _)| *order);
        let children: Vec<El> = rows
            .into_iter()
            .map(|(_, row)| match row {
                Row::Card(op) => self.card(op, dock, look),
                Row::Notice(n) => notice(look, &format!("{}-notice-{}", self.key, n.id), n),
            })
            .collect();
        let space = look.space;
        layer.push(
            col()
                .key(self.key.clone())
                .role("region")
                .label(dock.words().region.clone())
                .pin(
                    None,
                    None,
                    Some(space.lg),
                    Some(self.bottom.unwrap_or(DOCK_BOTTOM)),
                )
                .max_h(DOCK_MAX_HEIGHT)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    col()
                        .items_end()
                        .gap(space.md)
                        // Room for the cards' glow inside the scroll's clip.
                        .padding(space.xl)
                        .children(children),
                ),
        );
    }

    fn card(&self, op: &Op, dock: &Dock, look: &Look) -> El {
        let k = &look.kit;
        let c = &k.c;
        let space = look.space;
        let words = dock.words();
        let shown = &op.shown;
        let id = op.id;
        let key = format!("{}-card-{id}", self.key);
        let get_mut = self.get_mut;
        let intent = self.on_intent.clone();
        let ended = shown.ended.as_ref();
        let small = form::font(look, META_EM);
        let title_font = TextStyle {
            weight: 700.0,
            ..form::font(look, 1.0)
        };

        let mut header = row()
            .w_full()
            .gap(space.sm)
            .items_center()
            .child(
                el().size(CARD_ICON, title_font.line_height_or_default())
                    .center()
                    .a11y_hidden()
                    .child(
                        icon(look.icon(shown.icon.unwrap_or(IconName::Info)), CARD_ICON)
                            .color(c.icon_accent),
                    ),
            )
            .child(
                text(shown.title.clone())
                    .key(format!("{key}-title"))
                    .font(title_font)
                    .color(c.text_base)
                    .wrap_anywhere()
                    .grow(1.0)
                    .min_w(0.0)
                    // The card carries the title as its name.
                    .a11y_hidden(),
            );
        let action_kit = card_action_kit(look);
        if let Some(end) = ended {
            // Help alone names the icon button and provides its tooltip without duplicating description.
            let pin = IconButton::new(look.icon(IconName::Pin))
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .help(words.keep.clone())
                .on_press_tx(move |s: &mut S, tx: &mut Tx| get_mut(s).toggle_pin(id, tx))
                .build(&action_kit)
                .key(format!("{key}-pin"))
                .press_on_return()
                .checked(end.pinned);
            header = header.child(pin);
        }
        if ended.is_some() || op.spec.cancellable {
            header = header.child(
                self.card_close_button(op, dock, look)
                    .build(&action_kit)
                    .key(format!("{key}-cancel"))
                    .press_on_return(),
            );
        }

        let wrap_info = op.spec.action.is_some()
            || ended.is_some_and(|e| e.kind == EndKind::Notice)
            || (op.cancelling() && op.spec.transfer)
            || !op.spec.cancellable;
        let info = text(shown.info.clone())
            .key(format!("{key}-info"))
            .font(small)
            .color(c.text_base)
            .grow(1.0)
            .min_w(0.0);
        let info = if wrap_info {
            info.wrap_anywhere()
        } else {
            info.truncate_middle()
        };
        let mut details = row().w_full().gap(space.md).items_start().child(info);
        if let Some(count) = &shown.count {
            details = details.child(
                // The count's box is its committed words, the widest it reads at that total.
                text(count.clone())
                    .key(format!("{key}-count"))
                    .live_text(&op.live.count)
                    .align(Align::End)
                    .font(small)
                    .color(c.text_muted)
                    .a11y_hidden(),
            );
        }

        let mut card = col()
            .key(key.clone())
            .role("group")
            .label(shown.title.clone())
            .busy(ended.is_none())
            .min_w(CARD_MIN_WIDTH)
            .max_w(CARD_MAX_WIDTH)
            .padding(space.xl)
            .gap(space.xs)
            .radius(look.round(CARD_RADIUS))
            .border_layout()
            .clip_soft(0.0)
            .fill(c.layer_01)
            .border(1.0, look.transparency.frosted_border(c.border_base))
            .focus_within_ring(1.0, -1.0, c.text_accent)
            .child(header)
            .child(details);
        if look.transparency.frosted_glass {
            card = card.backdrop_blur(look.transparency.backdrop_blur);
        }
        card = glow(look, card);
        if let Some(d) = &op.spec.destination_description {
            card = card.description(d.clone());
        }
        if let Some(dest) = &op.spec.destination {
            card = card.child(
                text(dest.clone())
                    .key(format!("{key}-destination"))
                    .font(small)
                    .color(c.text_muted)
                    .w_full()
                    .min_w(0.0)
                    .truncate_middle()
                    .mb(space.xs)
                    .a11y_hidden(),
            );
        }
        let bar = Bar {
            key: key.clone(),
            height: CARD_BAR,
            label: shown.title.clone(),
        };
        card = card.child(match ended {
            Some(end) => bar.countdown(look, op, end.left, &words.countdown_description, get_mut),
            None => bar.progress(look, op, dock.animations(), get_mut),
        });

        let mut footer = row().w_full().gap(space.sm).items_start();
        if let Some(end) = ended {
            let intent = intent.clone();
            let has_action = op.spec.action.is_some();
            let (button_text, label) = match &op.spec.action {
                Some(action) => (action.clone(), action.clone()),
                None => (
                    words.complete.clone(),
                    match end.kind {
                        EndKind::Complete => words.complete_label.clone(),
                        EndKind::Notice => words.dismiss.clone(),
                    },
                ),
            };
            footer = footer
                .child(
                    Button::new(button_text)
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Mini)
                        .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                            if get_mut(s).dismiss(id) {
                                let sent = if has_action {
                                    DockIntent::Action(id)
                                } else {
                                    DockIntent::Dismissed(id)
                                };
                                intent(s, sent, tx);
                            }
                        })
                        .build(k)
                        .key(format!("{key}-complete"))
                        .press_on_return()
                        .label(label),
                )
                .child(
                    text(format!("· {}", end.words))
                        .key(format!("{key}-meta"))
                        .font(small)
                        .color(c.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                );
        } else {
            footer = footer.child(
                text(" ")
                    .key(format!("{key}-meta"))
                    .live_text(&op.live.meta)
                    .font(small)
                    .color(c.text_muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate_fade()
                    .a11y_hidden(),
            );
        }
        if ended.is_none_or(|e| e.kind == EndKind::Complete) {
            footer = footer.child(
                text((words.percent)(100))
                    .key(format!("{key}-percent"))
                    .live_text(&op.live.percent)
                    .align(Align::End)
                    .font(small)
                    .color(c.text_accent)
                    .ml(space.md)
                    .a11y_hidden(),
            );
        }
        card = card.child(footer).child(
            el().key(format!("{key}-phase"))
                .role("status")
                .label(shown.title.clone())
                .absolute(0.0, 0.0)
                .size(0.0, 0.0),
        );
        let hover = self.get_mut;
        let focus = self.get_mut;
        card = card
            .on_hover_change(move |s: &mut S, h, tx: &mut Tx| {
                hover(s).hover(id, h, tx);
                tx.live_only();
            })
            .on_focus_within_change(move |s: &mut S, focused, tx: &mut Tx| {
                if !focus(s).focus(id, focused, tx) {
                    tx.live_only();
                }
            });
        if let Some(target) = &self.return_focus {
            card = card.focus_return(target.clone());
        }
        if let Some(fade) = &op.fade {
            card = card.live_opacity(fade);
        }
        card
    }

    fn card_close_button(&self, op: &Op, dock: &Dock, look: &Look) -> IconButton {
        let words = dock.words();
        let id = op.id;
        let get_mut = self.get_mut;
        let intent = self.on_intent.clone();
        if op.shown.ended.is_some() {
            IconButton::new(look.icon(IconName::Close))
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .help(words.dismiss.clone())
                .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                    if get_mut(s).dismiss(id) {
                        intent(s, DockIntent::Dismissed(id), tx);
                    }
                })
        } else {
            let mut button = IconButton::new(look.icon(IconName::Close))
                .variant(IconButtonVariant::Ghost)
                .control_size(ControlSize::Mini)
                .help(words.cancel_operation.clone())
                .disabled(!op.shown.cancel_enabled)
                .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                    if get_mut(s).cancel(id, tx) {
                        intent(s, DockIntent::Cancel(id), tx);
                    }
                });
            if !op.spec.cancel_label.trim().is_empty()
                && op.spec.cancel_label.trim() != words.cancel_operation.trim()
            {
                button = button.label(op.spec.cancel_label.clone());
            }
            button
        }
    }
}

/// GTK's card actions: a 14 px glyph in a 16 px square.
fn card_action_kit(look: &Look) -> Kit {
    let mut kit = look.accent_icon_kit();
    let mut metrics = kit
        .metrics
        .icon_button
        .unwrap_or_else(|| IconButtonMetrics::kit(&kit));
    metrics.mini = IconButtonMetrics {
        size: CARD_ACTION,
        radius: look.round(CARD_ACTION_RADIUS),
        icon: CARD_ICON,
    };
    kit.metrics.icon_button = Some(metrics);
    kit
}

pub(crate) struct Bar {
    pub key: String,
    pub height: f32,
    pub label: String,
}

impl Bar {
    fn track(&self, look: &Look) -> El {
        let k = &look.kit;
        row()
            .key(format!("{}-track", self.key))
            .w_full()
            .h(self.height)
            .radius(look.round(BAR_RADIUS))
            .fill(k.alpha(k.c.bg_base, TROUGH_FILL))
            .border(1.0, k.alpha(k.c.std_border, TROUGH_BORDER))
            .border_layout()
            .clip_soft(0.0)
            .a11y_hidden()
    }

    /// The track around `fill`. The fill's live rect is in the box inside the border, which
    /// reports its size.
    fn trough<S: 'static>(
        &self,
        look: &Look,
        fill: El,
        id: OpId,
        get_mut: fn(&mut S) -> &mut Dock,
    ) -> El {
        let inner =
            row()
                .w_full()
                .h_full()
                .child(fill)
                .on_layout_tx(move |s: &mut S, r, tx: &mut Tx| {
                    if !get_mut(s).set_track(id, r[2], r[3]) {
                        tx.live_only();
                    }
                });
        self.track(look).child(inner)
    }

    fn fill(&self, look: &Look) -> El {
        el().key(format!("{}-fill", self.key))
            .h_full()
            .radius(look.round(BAR_RADIUS - 1.0))
            .fill(look.kit.c.border_active)
    }

    fn wrapper(&self, value: Option<(f32, String)>, description: &str) -> El {
        let mut e = col()
            .key(format!("{}-bar", self.key))
            .role("progressbar")
            .label(self.label.clone())
            .w_full();
        if !description.is_empty() {
            e = e.description(description.to_owned());
        }
        if let Some((f, v)) = value {
            e = e
                .range_value((f64::from(f) * 1e4).round() / 1e4, 0.0, 1.0)
                .a11y_value(v);
        }
        e
    }

    pub(crate) fn progress<S: 'static>(
        &self,
        look: &Look,
        op: &Op,
        animations: bool,
        get_mut: fn(&mut S) -> &mut Dock,
    ) -> El {
        self.progress_described(look, op, animations, get_mut, &op.shown.description)
    }

    /// [`Bar::progress`] with its own description.
    pub(crate) fn progress_described<S: 'static>(
        &self,
        look: &Look,
        op: &Op,
        animations: bool,
        get_mut: fn(&mut S) -> &mut Dock,
        description: &str,
    ) -> El {
        let shown = &op.shown;
        let fill = self.fill(look);
        let fill = match (op.shown.fraction, op.track) {
            (Some(_), Some(_)) => fill.w_full().live_rect(&op.live.fill),
            (Some(f), None) => fill.w_frac(f),
            (None, _) if animations => {
                fill.w_frac(0.25)
                    .looping(LoopSpec::slide(1.4, [-1.0, 0.0], [4.0, 0.0]))
            }
            (None, _) => fill.w_frac(0.25),
        };
        let track = self.trough(look, fill, op.id, get_mut);
        let value = shown.fraction.zip(shown.value.clone());
        self.wrapper(value, description).child(track)
    }

    fn countdown<S: 'static>(
        &self,
        look: &Look,
        op: &Op,
        left: f32,
        description: &str,
        get_mut: fn(&mut S) -> &mut Dock,
    ) -> El {
        let fill = self.fill(look);
        let paused = op.shown.ended.as_ref().is_none_or(|e| e.paused);
        let fill = match (&op.countdown_bar, paused) {
            (Some(bar), false) => fill.w_full().live_rect(bar),
            _ => fill.w_frac(left),
        };
        let track = self.trough(look, fill, op.id, get_mut);
        let percent = (left * 100.0).round() as u32;
        self.wrapper(Some((left, format!("{percent}%"))), description)
            .child(track)
    }
}

pub(crate) fn wake_beacon<S: 'static>(key: &str, generation: u64) -> El {
    el().key(format!("{key}-wake-{generation}"))
        .absolute(0.0, 0.0)
        .size(0.0, 0.0)
        .a11y_hidden()
        .on_layout_tx(|_: &mut S, _, tx: &mut Tx| {
            tx.wake_after(std::time::Duration::ZERO);
            tx.live_only();
        })
}

fn glow(look: &Look, e: El) -> El {
    let k = &look.kit;
    if look.glow.on {
        e.shadow(
            0.0,
            look.glow.radius * GLOW_RADIUS,
            look.glow.color.alpha(look.glow.opacity * GLOW_OPACITY),
        )
    } else {
        k.shadow_layers(&k.elevation.overlay)
            .fold(e, |e, s| e.box_shadow(s))
    }
}

fn notice(look: &Look, key: &str, n: &DockNotice) -> El {
    let k = &look.kit;
    let c = &k.c;
    let space = look.space;
    let notice = &n.notice;
    let mut column = col().gap(space.xxs).a11y_hidden();
    if notice.check {
        column = column.grow(1.0).min_w(0.0);
    } else {
        column = column.shrink().min_w(0.0);
    }
    if let Some(h) = &notice.heading {
        column = column.child(
            text(h.clone())
                .key(format!("{key}-heading"))
                .font(TextStyle {
                    weight: 700.0,
                    ..k.ty.ui
                })
                .color(c.text_base)
                .wrap_anywhere(),
        );
    }
    let body = text(notice.text.clone())
        .key(format!("{key}-text"))
        .font(k.ty.ui)
        .color(c.text_base)
        .wrap_anywhere();
    column = column.child(if notice.check && !notice.warning {
        body.max_lines(3)
    } else {
        body
    });
    let mut r = row()
        .key(key.to_owned())
        .role("status")
        .label(
            notice
                .heading
                .clone()
                .unwrap_or_else(|| notice.text.clone()),
        )
        .max_w(CARD_MAX_WIDTH)
        .gap(space.md)
        .py(space.lg)
        .px(space.xl)
        .radius(look.round(CARD_RADIUS))
        .clip_soft(0.0)
        .fill(c.layer_01)
        .border(1.0, look.transparency.frosted_border(c.border_base));
    if look.transparency.frosted_glass {
        r = r.backdrop_blur(look.transparency.backdrop_blur);
    }
    if notice.heading.is_some() {
        r = r.description(notice.text.clone());
    }
    if notice.check {
        let (glyph, tint) = if notice.warning {
            (IconName::Warning, c.warning.icon)
        } else {
            (IconName::Check, c.icon_accent)
        };
        let size = look.icon_size.md;
        r = r.w(CARD_MAX_WIDTH).child(
            el().size(size, k.ty.ui.line_height_or_default())
                .center()
                .a11y_hidden()
                .child(icon(look.icon(glyph), size).color(tint)),
        );
    }
    glow(look, r.child(column))
}

trait LineHeight {
    fn line_height_or_default(&self) -> f32;
}

impl LineHeight for TextStyle {
    /// The style's line height in points: Rune's 1.25 × size when it is 0.
    fn line_height_or_default(&self) -> f32 {
        if self.line_height > 0.0 {
            self.line_height
        } else {
            self.size * 1.25
        }
    }
}
