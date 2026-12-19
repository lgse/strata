// SPDX-License-Identifier: MIT

//! A pin dragged out of its own section lands among another section's pins.

use std::rc::Rc;

use super::data::ItemId;
use super::heading::HeadingId;
use super::intent::{Gap, Section};
use super::state::SidebarState;

/// One heading's pins, as drawn.
pub(crate) struct PinSpan {
    pub section: Section,
    pub ids: Rc<[String]>,
    /// The rows drawn under the heading: every pin, or a folded section's open pin alone.
    pub rows: Vec<ItemId>,
    pub folded: bool,
}

impl PinSpan {
    fn rows_bottom(&self, state: &SidebarState) -> f32 {
        let last = self.rows.last().and_then(|item| state.row_box(item));
        last.or_else(|| state.heading_box(self.section))
            .map_or(0.0, |[_, top, _, height]| top + height)
    }

    fn index_at(&self, state: &SidebarState, y: f32) -> usize {
        // A folded section hides where its pins are: a drop goes to their end.
        if self.folded {
            return self.ids.len();
        }
        let above = |item: &&ItemId| {
            state
                .row_box(item)
                .is_some_and(|[_, top, _, height]| top + height / 2.0 < y)
        };
        self.rows.iter().filter(above).count()
    }

    fn gap(&self, index: usize) -> Gap {
        Gap {
            section: self.section,
            index,
            before: index
                .checked_sub(1)
                .and_then(|before| self.ids.get(before))
                .cloned(),
            after: self.ids.get(index).cloned(),
        }
    }
}

/// The pin headings drawn, top to bottom.
#[derive(Default)]
pub(crate) struct PinSpans {
    pub spans: Vec<PinSpan>,
    /// The heading drawn under the last of them.
    pub below: Option<HeadingId>,
    /// A row and the gap under it, in points.
    pub pitch: f32,
}

impl PinSpans {
    /// The gap a pin of `from`, held at window point `at`, is over among another section's
    /// pins. A section reaches from its heading down to the next one.
    pub(crate) fn gap_under(
        &self,
        state: &SidebarState,
        from: Section,
        [x, y]: [f32; 2],
    ) -> Option<Gap> {
        let holds = |(at, span): &(usize, &PinSpan)| {
            state
                .heading_box(span.section)
                .is_some_and(|[left, top, width, _]| {
                    (left..=left + width).contains(&x)
                        && (top..self.bottom(state, *at)).contains(&y)
                })
        };
        let (_, span) = self.spans.iter().enumerate().find(holds)?;
        (span.section != from).then(|| span.gap(span.index_at(state, y)))
    }

    fn bottom(&self, state: &SidebarState, at: usize) -> f32 {
        let next = match self.spans.get(at + 1) {
            Some(span) => state.heading_box(span.section),
            None => self
                .below
                .as_ref()
                .and_then(|heading| heading.bounds(state)),
        };
        match next {
            Some([_, top, ..]) => top,
            None => self.spans[at].rows_bottom(state) + self.pitch,
        }
    }

    /// How far `section` is pushed down: a section above it opened a slot for the dragged pin.
    pub(crate) fn section_shift(&self, state: &SidebarState, section: Section) -> f32 {
        let place = |wanted: Section| self.spans.iter().position(|span| span.section == wanted);
        let Some(target) = state.pin_move.as_ref().and_then(|gap| place(gap.section)) else {
            return 0.0;
        };
        match place(section) {
            Some(at) if at <= target => 0.0,
            _ => self.pitch,
        }
    }

    /// How far pin `index` of `section` is pushed down, to open the slot above it.
    pub(crate) fn row_shift(&self, state: &SidebarState, section: Section, index: usize) -> f32 {
        match &state.pin_move {
            Some(gap) if gap.section == section && index >= gap.index => self.pitch,
            _ => 0.0,
        }
    }
}
