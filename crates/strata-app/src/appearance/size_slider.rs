// SPDX-License-Identifier: MIT

use strata_components::controls::slider::{Range, SliderChange, SliderState};

/// The view's size as a drag found it.
#[derive(Clone, Copy)]
struct Before {
    /// `None` follows the text size.
    chosen: Option<i32>,
    knob: i32,
}

/// A slider's range from its minimum, maximum and step.
fn stepping((min, max, step): (i32, i32, i32)) -> Range {
    Range::new(f64::from(min), f64::from(max), f64::from(step))
}

/// A thumbnail size slider, and the size to go back to while a drag tries others.
pub(super) struct SizeSlider {
    pub(super) state: SliderState,
    before: Option<Before>,
}

impl SizeSlider {
    pub(super) fn new(range: (i32, i32, i32), shown: i32) -> Self {
        Self {
            state: SliderState::new(f64::from(shown), stepping(range)),
            before: None,
        }
    }

    /// Slides another size, letting go of a drag over the last one.
    pub(super) fn restart(&mut self, range: (i32, i32, i32), shown: i32) {
        self.before = None;
        self.state.restart(f64::from(shown), stepping(range));
    }

    /// The size to keep after `change` moved the slider to `value`, where the view had `chosen`
    /// and `shown`. A knob back where the drag began gives back the size chosen then, which may
    /// be none: the slider reports no change for a release there.
    pub(super) fn slid(
        &mut self,
        value: f64,
        change: SliderChange,
        (chosen, shown): (Option<i32>, i32),
    ) -> Option<i32> {
        let size = value.round() as i32;
        if change == SliderChange::Live && self.before.is_none() {
            let knob = self.state.range().clamp(f64::from(shown)).round() as i32;
            self.before = Some(Before { chosen, knob });
        }
        let before = match change {
            SliderChange::Live => self.before,
            SliderChange::Commit | SliderChange::Cancel => self.before.take(),
        };
        match before {
            Some(before) if change == SliderChange::Cancel || size == before.knob => before.chosen,
            _ => Some(size),
        }
    }

    /// Moves the slider to the `shown` size, as near as its range goes, unless a pointer drags it.
    pub(super) fn follow(&mut self, shown: i32) -> bool {
        if self.state.dragging() {
            return false;
        }
        self.before = None;
        let target = self.state.range().clamp(f64::from(shown));
        if self.state.value() == target {
            return false;
        }
        self.state.set_value(target);
        true
    }
}

#[cfg(test)]
mod tests;
