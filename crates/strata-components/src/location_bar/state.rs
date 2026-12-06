// SPDX-License-Identifier: MIT

//! [`LocationBarState`]: the bar's state, held by the host and reached by accessor.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rune::{ScrollPos, ScrollSource, TextEdit, Tx};

use super::completion::{Command, Completion, Out};
use super::data::{Candidate, Completions};
use super::intent::{LocationIntent, Via};
use crate::contract::dnd::DropHover;
use crate::scroll::{Bar, ScrollFeed};

/// How long the Copy path button says "Path copied" (Strata's 2 s).
pub const COPIED_FOR: f64 = 2.0;

pub const SPRING_DELAY: f64 = 0.75;

/// Within this many points of `max[0]`, the crumb strip counts as pinned to its end edge.
const END_EPS: f32 = 1.0;

/// Tracks whether the breadcrumb strip is pinned to its end edge so narrowing the viewport
/// (or growing the content) keeps the active crumb visible without disturbing manual scrolls.
#[derive(Clone, Debug)]
pub(crate) struct EndPin(Rc<Cell<bool>>);

impl Default for EndPin {
    fn default() -> Self {
        Self(Rc::new(Cell::new(true)))
    }
}

impl EndPin {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_pinned(&self) -> bool {
        self.0.get()
    }

    pub fn pin(&self) {
        self.0.set(true);
    }

    /// Updates pinned state from a scroll-offset report.
    ///
    /// Layout and resize reports carry `ScrollSource::None` (where `max` grows before the
    /// layout handler can follow it), so they never unpin an already-pinned strip; they still
    /// re-pin once the whole trail fits or rests at its end edge.
    pub fn observe(&self, pos: ScrollPos) {
        if pos.max[0] <= 0.5 || pos.offset[0] >= pos.max[0] - END_EPS {
            self.0.set(true);
        } else if pos.source != ScrollSource::None {
            self.0.set(false);
        }
    }
}

#[must_use = "route the intents as the bar's own"]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Polled {
    /// The bar's look changed: the host's poll returns true.
    pub changed: bool,
    pub intents: Vec<LocationIntent>,
}

impl Polled {
    fn changed() -> Self {
        Self {
            changed: true,
            intents: Vec::new(),
        }
    }

    fn push(&mut self, intent: LocationIntent) {
        self.changed = true;
        self.intents.push(intent);
    }

    fn merge(&mut self, other: Polled) {
        self.changed |= other.changed;
        self.intents.extend(other.intents);
    }
}

/// A drag resting on an ancestor crumb, waiting to spring it open.
#[derive(Clone, Debug, PartialEq)]
struct Spring {
    index: usize,
    id: String,
    delay: f64,
    since: Option<f64>,
}

#[derive(Debug)]
pub struct LocationBarState {
    editing: bool,
    pub edit: TextEdit,
    completion: Completion,
    window_focused: bool,
    /// The entry has held focus since the edit began: only then does losing it end the edit.
    seen_focus: bool,
    /// A context menu for the entry has the keyboard: losing it to the menu cancels nothing.
    held: bool,
    menu: Option<(f32, f32)>,
    /// The ancestor crumb under the pointer.
    hovered: Option<usize>,
    drop: Option<(usize, DropHover)>,
    spring: Option<Spring>,
    /// When "Path copied" showed, on `Tx::clock`.
    copied: Option<f64>,
    /// Where a press on the crumbs' empty space began, in window points.
    space_press: Option<(f32, f32)>,
    /// Whether the current press is inside the completion popup.
    popup_press: bool,
    reveal: bool,
    /// Navigations so far: the crumb row's key, so each new trail mounts afresh.
    trail_generation: u64,
    /// Last laid-out width of the breadcrumb viewport, used to bound the current crumb.
    strip_width: f32,
    pub(crate) feed: ScrollFeed,
    pub(crate) pin: EndPin,
    pub(crate) bar: Bar,
    pub(crate) quiet_scroll: Rc<Cell<bool>>,
    pub(crate) handler: HandlerSlot,
}

#[derive(Clone, Default)]
pub(crate) struct HandlerSlot(Rc<RefCell<Option<Rc<dyn Any>>>>);

impl HandlerSlot {
    pub fn set<T: 'static>(&self, handler: T) {
        *self.0.borrow_mut() = Some(Rc::new(handler));
    }

    pub fn get<T: Clone + 'static>(&self) -> Option<T> {
        self.0.borrow().as_ref()?.downcast_ref::<T>().cloned()
    }
}

impl std::fmt::Debug for HandlerSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HandlerSlot")
    }
}

impl Default for LocationBarState {
    fn default() -> Self {
        Self {
            editing: false,
            edit: TextEdit::new(""),
            completion: Completion::default(),
            window_focused: true,
            seen_focus: false,
            held: false,
            menu: None,
            hovered: None,
            drop: None,
            spring: None,
            copied: None,
            space_press: None,
            popup_press: false,
            reveal: true,
            trail_generation: 0,
            strip_width: 0.0,
            feed: ScrollFeed::new(),
            pin: EndPin::new(),
            bar: Bar::new(),
            quiet_scroll: Rc::new(Cell::new(false)),
            handler: HandlerSlot::default(),
        }
    }
}

impl LocationBarState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the entry shows instead of the crumbs.
    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn entry_focused(&self) -> bool {
        self.editing && self.edit.focused
    }

    /// The suggestions the list holds, shown or not.
    pub fn suggestions(&self) -> &[Candidate] {
        self.completion.shown()
    }

    pub(crate) fn suggestions_generation(&self) -> u64 {
        self.completion.shown_generation()
    }

    /// Whether the suggestion list shows.
    pub fn suggestions_open(&self) -> bool {
        self.editing && self.window_focused && self.completion.is_open()
    }

    /// The highlighted suggestion.
    pub fn highlighted(&self) -> Option<usize> {
        self.completion.highlighted()
    }

    /// Highlights suggestion `i` (a scene, or a host restoring a tab).
    pub fn set_highlighted(&mut self, i: Option<usize>) {
        self.completion.set_highlighted(i);
    }

    /// Whether the Copy path button says "Path copied".
    pub fn copied(&self) -> bool {
        self.copied.is_some()
    }

    /// Where the hierarchy menu is open, in window points.
    pub fn menu(&self) -> Option<(f32, f32)> {
        self.menu
    }

    /// Opens the hierarchy menu at window point (`x`, `y`): its top-left corner.
    pub fn open_menu(&mut self, x: f32, y: f32) {
        self.menu = Some((x, y));
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    /// The ancestor crumb a drag is over, by its index, and how.
    pub fn drop_hover(&self) -> Option<(usize, DropHover)> {
        self.drop
    }

    /// Sets the drag's hover over crumb `index` (a scene, or a binder of the host's own).
    pub fn set_drop_hover(&mut self, index: usize, hover: DropHover) {
        self.drop = match hover {
            DropHover::Left if self.drop.is_some_and(|(i, _)| i != index) => self.drop,
            DropHover::Left => None,
            _ => Some((index, hover)),
        };
    }

    pub fn begin_edit(&mut self, text: &str) -> Polled {
        let mut out = Polled::changed();
        self.menu = None;
        self.space_press = None;
        if self.editing {
            self.edit.set_selection(0, self.edit.text.len());
            self.edit.break_history_group();
            self.edit.focused = true;
            out.merge(self.edited());
            return out;
        }
        if self.completion.clear() {
            out.push(LocationIntent::CancelCompletion);
        }
        self.editing = true;
        self.seen_focus = false;
        self.edit = TextEdit::new(text);
        self.edit.set_selection(0, text.len());
        self.edit.focused = true;
        out.merge(self.edited());
        out
    }

    pub fn end_edit(&mut self) -> Polled {
        let mut out = Polled::default();
        if self.editing {
            out.changed = true;
            if self.close() {
                out.push(LocationIntent::CancelCompletion);
            }
        }
        out
    }

    pub fn resume_edit(&mut self, text: &str) {
        self.editing = true;
        self.seen_focus = false;
        self.edit = TextEdit::new(text);
        self.edit.set_caret(text.len());
        self.edit.focused = true;
    }

    pub fn navigated(&mut self) -> Polled {
        self.reveal = true;
        self.pin.pin();
        self.trail_generation = self.trail_generation.wrapping_add(1);
        self.spring = None;
        self.drop = None;
        self.hovered = None;
        self.menu = None;
        if self.entry_focused() {
            return Polled::changed();
        }
        let mut out = self.end_edit();
        out.changed = true;
        out
    }

    pub fn deliver(&mut self, answer: Completions) -> Polled {
        if !self.editing || !self.window_focused {
            return Polled::default();
        }
        let text = self.edit.text.clone();
        match self
            .completion
            .arrive(answer.generation, answer.candidates, &text)
        {
            Some(out) => {
                let mut polled = Polled::changed();
                polled.merge(self.apply(out));
                polled
            }
            None => Polled::default(),
        }
    }

    pub fn set_window_focused(&mut self, focused: bool) -> Polled {
        if self.window_focused == focused {
            return Polled::default();
        }
        self.window_focused = focused;
        let mut out = Polled::changed();
        if !focused && self.completion.dismiss() {
            out.push(LocationIntent::CancelCompletion);
        }
        out
    }

    pub fn dismiss_completion(&mut self) -> Polled {
        let mut out = Polled::changed();
        if self.completion.dismiss() {
            out.push(LocationIntent::CancelCompletion);
        }
        out
    }

    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    pub fn tick(&mut self, now: f64, tx: &mut Tx) -> Polled {
        let mut out = Polled::default();
        if self.editing {
            if self.edit.focused {
                self.seen_focus = true;
            } else if self.seen_focus && !self.held {
                out.changed = true;
                if self.close() {
                    out.push(LocationIntent::CancelCompletion);
                }
                out.push(LocationIntent::Cancelled);
            }
        }
        if let Some(spring) = self.spring.as_mut() {
            let since = *spring.since.get_or_insert(now);
            let left = spring.delay - (now - since);
            if left <= 1e-6 {
                let id = spring.id.clone();
                self.spring = None;
                out.push(LocationIntent::Open {
                    id,
                    via: Via::Spring,
                });
            } else {
                tx.wake_after(std::time::Duration::from_secs_f64(left));
            }
        }
        match self.copied {
            None => {}
            Some(t) if now - t >= COPIED_FOR - 1e-6 => {
                self.copied = None;
                out.changed = true;
            }
            Some(t) => tx.wake_at(t + COPIED_FOR),
        }
        out
    }

    // The bar's own handlers.

    /// The user changed the entry's text.
    pub(crate) fn edited(&mut self) -> Polled {
        let mut out = Polled::changed();
        if self.window_focused {
            let query = self.completion.request(&self.edit.text.clone());
            out.push(LocationIntent::Complete(query));
        } else if self.completion.clear() {
            out.push(LocationIntent::CancelCompletion);
        }
        out
    }

    /// A completion key. The second value is whether the key goes on.
    pub(crate) fn command(&mut self, command: Command) -> (Polled, bool) {
        let text = self.edit.text.clone();
        let (out, proceeds) = self.completion.press(command, true, &text);
        (self.apply(out), proceeds)
    }

    /// Escape, Cancel, or the pointer elsewhere: back to the crumbs, telling the host.
    pub(crate) fn cancel(&mut self) -> Polled {
        let mut out = self.end_edit();
        out.push(LocationIntent::Cancelled);
        out
    }

    /// Enter or Navigate with `text`: back to the crumbs, then the host opens it.
    pub(crate) fn submit(&mut self, text: String) -> Polled {
        let mut out = self.end_edit();
        out.push(LocationIntent::Submit { text });
        out
    }

    pub(crate) fn choose(&mut self, i: usize) -> Polled {
        match self.completion.choose(i) {
            Some(out) => self.apply(out),
            None => Polled::default(),
        }
    }

    pub fn show_copied(&mut self, now: f64) {
        self.copied = Some(now);
    }

    /// A primary press on the crumbs' empty space opens the entry, while the header's
    /// deferred window drag still owns a drag past Rune's threshold.
    pub(crate) fn begin_space_edit(&mut self, text: &str, x: f32, y: f32) -> Polled {
        let out = self.begin_edit(text);
        self.space_press = Some((x, y));
        out
    }

    /// Cancels an entry opened by the empty space once that press becomes a window drag.
    pub(crate) fn space_moved(&mut self, x: f32, y: f32, pressing: bool) -> Polled {
        if !pressing {
            self.space_press = None;
            return Polled::default();
        }
        let dragging = self.space_press.is_some_and(|(px, py)| {
            (x - px).abs() >= rune::drag_out::DRAG_THRESHOLD
                || (y - py).abs() >= rune::drag_out::DRAG_THRESHOLD
        });
        if self.editing && dragging {
            return self.cancel();
        }
        Polled::default()
    }

    /// Notes whether the current press is inside the completion popup.
    pub(crate) fn set_popup_press(&mut self, inside: bool) {
        self.popup_press = inside;
    }

    /// A press anywhere while editing: outside the entry and its popup cancels it.
    pub(crate) fn outside_press(&mut self, inside_entry: bool) -> Polled {
        self.space_press = None;
        let inside_popup = std::mem::take(&mut self.popup_press);
        if !self.editing || inside_entry || inside_popup {
            return Polled::default();
        }
        self.cancel()
    }

    pub(crate) fn drag_over(
        &mut self,
        index: usize,
        id: &str,
        hover: DropHover,
        delay: Option<f64>,
        now: f64,
    ) {
        self.set_drop_hover(index, hover);
        match (hover, delay) {
            (DropHover::Accepting, Some(_))
                if self
                    .spring
                    .as_ref()
                    .is_some_and(|s| s.index == index && s.id == id) => {}
            (DropHover::Accepting, Some(delay)) => {
                self.spring = Some(Spring {
                    index,
                    id: id.to_owned(),
                    delay,
                    since: (now > 0.0).then_some(now),
                });
            }
            _ if self.spring.as_ref().is_some_and(|s| s.index == index) => self.spring = None,
            _ => {}
        }
    }

    /// The drag dropped or was refused: nothing springs, nothing is hovered.
    pub(crate) fn drag_ended(&mut self) {
        self.spring = None;
        self.drop = None;
    }

    pub(crate) fn hovered_crumb(&self) -> Option<usize> {
        self.hovered
    }

    pub(crate) fn hover_crumb(&mut self, index: usize, over: bool) {
        if over {
            self.hovered = Some(index);
        } else if self.hovered == Some(index) {
            self.hovered = None;
        }
    }

    pub(crate) fn trail_generation(&self) -> u64 {
        self.trail_generation
    }

    pub(crate) fn strip_width(&self) -> f32 {
        self.strip_width
    }

    pub(crate) fn set_strip_width(&mut self, width: f32) -> bool {
        if !width.is_finite() || width <= 0.0 || (self.strip_width - width).abs() <= 0.5 {
            return false;
        }
        self.strip_width = width;
        true
    }

    /// Whether the crumbs should scroll to their end the next time they lay out, and forgets it.
    pub(crate) fn take_reveal(&mut self) -> bool {
        std::mem::take(&mut self.reveal)
    }

    /// Whether the strip is pinned to its end edge and currently lags behind `max[0]`.
    pub(crate) fn should_follow_end(&self) -> bool {
        if !self.pin.is_pinned() {
            return false;
        }
        let pos = self.feed.get();
        pos.max[0] > 0.5 && pos.offset[0] < pos.max[0] - END_EPS
    }

    fn apply(&mut self, out: Out) -> Polled {
        let mut polled = Polled::default();
        if let Some(text) = out.text {
            self.edit.replace_text(text.clone());
            self.edit.set_caret(text.len());
            polled.changed = true;
        }
        if out.cancelled {
            polled.push(LocationIntent::CancelCompletion);
        }
        for q in out.queries {
            polled.push(LocationIntent::Complete(q));
        }
        if let Some(text) = out.submit {
            // The listing was already dropped above, if any was in flight.
            self.close();
            polled.push(LocationIntent::Submit { text });
        }
        polled.changed |= self.completion.is_pending() || self.completion.is_open();
        polled
    }

    /// Back to the crumbs. True when a listing in flight was dropped.
    fn close(&mut self) -> bool {
        self.editing = false;
        self.seen_focus = false;
        self.held = false;
        self.edit.focused = false;
        self.edit.cancel_composition();
        self.reveal = true;
        self.pin.pin();
        self.menu = None;
        self.space_press = None;
        self.popup_press = false;
        self.completion.clear()
    }
}
