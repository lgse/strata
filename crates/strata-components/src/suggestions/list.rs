// SPDX-License-Identifier: MIT

use std::any::Any;
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use rune::{
    Color, El, GrowthSpec, PointerButton, PointerEvent, ScrollSpec, Tx, col, icon, memo, row, text,
};
use rune_kit::{Placement, popover};
use strata_kit::look::Look;

use super::data::Candidate;
use super::model::Completion;
use crate::contract::MatchedText;

/// The most rows the list shows before it scrolls (Strata's 280 px over 32 px rows).
const ROWS_SHOWN: f32 = 8.0;

/// What a press on suggestion `i` does.
type Choose<S> = Rc<dyn Fn(&mut S, usize, &mut Tx)>;

/// Hears a press anywhere in the window, with whether it landed on the list.
type AnyPress<S> = Rc<dyn Fn(&mut S, bool)>;

/// The key of suggestion `i` in the list keyed `key`.
pub fn option_key(key: &str, i: usize) -> String {
    format!("{key}-option-{i}")
}

/// Whether a press an `on_any_press` observer saw landed on the observing element.
pub(crate) fn pressed_inside(p: &PointerEvent) -> bool {
    (0.0..=p.w).contains(&p.x) && (0.0..=p.h).contains(&p.y)
}

/// The rows' current press handler: a memoized row outlives the build that made it.
#[derive(Clone, Default)]
pub(crate) struct HandlerSlot(Rc<RefCell<Option<Rc<dyn Any>>>>);

impl HandlerSlot {
    fn set<T: 'static>(&self, handler: T) {
        *self.0.borrow_mut() = Some(Rc::new(handler));
    }

    fn get<T: Clone + 'static>(&self) -> Option<T> {
        self.0.borrow().as_ref()?.downcast_ref::<T>().cloned()
    }
}

impl std::fmt::Debug for HandlerSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HandlerSlot")
    }
}

/// The suggestions a [`Completion`] shows, hung from the field they complete.
///
/// The field keeps the keyboard: a press on a row calls `on_choose` and takes no focus.
pub struct SuggestionList<'a, S> {
    key: &'a str,
    anchor: &'a str,
    completion: &'a Completion,
    label: String,
    placement: Placement,
    width: f32,
    choose: Choose<S>,
    pressed: Option<AnyPress<S>>,
}

impl<'a, S: 'static> SuggestionList<'a, S> {
    /// The list keyed `key` (its rows are [`option_key`]), hung from the element keyed `anchor`.
    pub fn new(
        key: &'a str,
        anchor: &'a str,
        completion: &'a Completion,
        on_choose: impl Fn(&mut S, usize, &mut Tx) + 'static,
    ) -> Self {
        Self {
            key,
            anchor,
            completion,
            label: String::new(),
            placement: Placement::BottomStart,
            width: 0.0,
            choose: Rc::new(on_choose),
            pressed: None,
        }
    }

    /// What assistive technology calls the list.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Where the list hangs from its anchor (below its start edge otherwise).
    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Hears every press in the window, with whether it was a primary press on the list.
    pub fn on_any_press(mut self, f: impl Fn(&mut S, bool) + 'static) -> Self {
        self.pressed = Some(Rc::new(f));
        self
    }

    pub fn build(self, look: &Look, layer: &mut Vec<El>) {
        let k = &look.kit;
        let row_h = look.row.list;
        let n = self.completion.shown().len();
        let mut content = col()
            .key(format!("{}-suggestions-panel", self.key))
            .role("none")
            .w(self.width)
            .padding(look.space.xxs)
            // The field keeps the keyboard while the pointer picks a row.
            .preserve_focus_on_press(true)
            .on_press(|_: &mut S| {})
            .instant_changes()
            .child(
                col()
                    .key(format!("{}-suggestions", self.key))
                    .role("listbox")
                    .label(self.label.clone())
                    .w_full()
                    .h((n as f32 * row_h).min(ROWS_SHOWN * row_h))
                    .min_h(row_h.min(n as f32 * row_h))
                    .shrink()
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .scroll_edge_fade(look.space.lg)
                    .scroll_margin(look.space.lg)
                    .clip_soft(0.0)
                    .child(self.rows(look)),
            );
        if let Some(pressed) = self.pressed {
            content = content.on_any_press(move |s: &mut S, button, p, _| {
                pressed(s, button == PointerButton::Primary && pressed_inside(&p));
            });
        }
        layer.push(popover::anchored(
            k,
            strata_kit::transparency::raised_popover(look, content, k.radius.md),
            self.anchor,
            self.placement,
            look.space.xs,
        ));
    }

    fn rows(&self, look: &Look) -> El {
        let shown = self.completion.shown();
        let n = shown.len();
        let active = self.completion.highlighted();
        let list = self.completion.shown_generation();
        let handler = &self.completion.handler;
        handler.set(self.choose.clone());
        let look_key = look_key(look);
        let mut rows = col()
            .key("rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtualize(look.row.list)
            .reveal_selected(true);
        for (i, c) in shown.iter().enumerate() {
            let at = Slot {
                i,
                n,
                active: active == Some(i),
            };
            rows = rows.child(memo(option_key(self.key, i), (list, at, look_key), || {
                suggestion::<S>(look, c, at, handler)
            }));
        }
        rows
    }
}

/// Where a suggestion stands in its list, and whether it is the highlighted one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Slot {
    i: usize,
    n: usize,
    active: bool,
}

/// One suggestion: its icon, its label with the matched ranges in the accent, its hint.
fn suggestion<S: 'static>(look: &Look, c: &Candidate, at: Slot, handler: &HandlerSlot) -> El {
    let Slot { i, n, active } = at;
    let k = &look.kit;
    let handler = handler.clone();
    let label = MatchedText::new(c.label.clone(), c.matched.iter().cloned())
        .font(k.ty.ui_compact)
        .truncate(true)
        .build(k);
    row()
        .role("option")
        .label(c.label.clone())
        .description(c.hint.clone())
        .position_in_set(i + 1, n)
        .focus_selected(active)
        .w_full()
        .h(look.row.list)
        .px(look.space.sm)
        .gap(look.space.sm)
        .items_center()
        .radius(k.radius.sm)
        .fill(if active {
            k.c.hover
        } else {
            Color::TRANSPARENT
        })
        .hover(k.c.hover)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            if let Some(choose) = handler.get::<Choose<S>>() {
                choose(s, i, tx);
            }
        })
        .child(
            icon(look.icon(c.icon), look.icon_size.md)
                .color(k.c.icon_accent)
                .a11y_hidden(),
        )
        .child(row().grow(1.0).min_w(0.0).a11y_hidden().child(label))
        .child(
            text(c.hint.clone())
                .font(k.ty.small)
                .color(k.c.text_weak)
                .truncate()
                .shrink()
                .a11y_hidden(),
        )
}

/// Everything in the look a suggestion row reads, as a memo version.
fn look_key(look: &Look) -> u64 {
    let mut h = DefaultHasher::new();
    look.kit.c.hash(&mut h);
    look.kit.ty.hash(&mut h);
    look.kit.radius.hash(&mut h);
    look.space.hash(&mut h);
    look.icon_size.hash(&mut h);
    look.row.hash(&mut h);
    look.icons.name.hash(&mut h);
    (look.icons.icon as usize).hash(&mut h);
    strata_kit::slots::category::version(look).hash(&mut h);
    h.finish()
}
