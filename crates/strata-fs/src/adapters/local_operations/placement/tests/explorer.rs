// SPDX-License-Identifier: MIT

//! Exhaustive stateless model checker for deterministic replay trees.
//!
//! Instead of random sampling, [`Explorer`] walks every reachable branch of a
//! finite nondeterministic execution tree by recording each choice point
//! `(chosen, total)` and backtracking after each run until the tree is exhausted.

use std::cell::RefCell;

#[derive(Clone, Copy, Debug)]
struct Frame {
    chosen: usize,
    total: usize,
}

/// Drives repeated deterministic runs through every combination of choices.
pub(super) struct Explorer {
    frames: Vec<Frame>,
    done: bool,
    runs: usize,
}

impl Explorer {
    pub(super) fn new() -> Self {
        Self {
            frames: Vec::new(),
            done: false,
            runs: 0,
        }
    }

    pub(super) fn runs(&self) -> usize {
        self.runs
    }

    /// Runs `body` once per distinct path in the nondeterministic decision tree.
    pub(super) fn run_all(&mut self, mut body: impl FnMut(&Decisions)) {
        while !self.done {
            let decisions = Decisions::new(self.frames.clone());
            body(&decisions);
            self.runs += 1;
            self.advance(decisions.into_frames());
        }
    }

    fn advance(&mut self, mut next: Vec<Frame>) {
        while let Some(top) = next.pop() {
            if top.chosen + 1 < top.total {
                next.push(Frame {
                    chosen: top.chosen + 1,
                    total: top.total,
                });
                self.frames = next;
                return;
            }
        }
        self.frames.clear();
        self.done = true;
    }
}

/// Choice oracle passed into a single model-checking execution.
pub(super) struct Decisions {
    state: RefCell<DecisionState>,
}

struct DecisionState {
    frames: Vec<Frame>,
    cursor: usize,
}

impl Decisions {
    fn new(frames: Vec<Frame>) -> Self {
        Self {
            state: RefCell::new(DecisionState { frames, cursor: 0 }),
        }
    }

    /// Returns the active branch index in `0..total` for this decision point.
    pub(super) fn choose(&self, total: usize) -> usize {
        debug_assert!(total > 0, "choice point must have at least one option");
        if total == 1 {
            return 0;
        }
        let mut state = self.state.borrow_mut();
        let cursor = state.cursor;
        state.cursor += 1;
        if let Some(frame) = state.frames.get(cursor) {
            debug_assert_eq!(frame.total, total, "nondeterministic choice count changed");
            return frame.chosen;
        }
        state.frames.push(Frame { chosen: 0, total });
        0
    }

    fn into_frames(self) -> Vec<Frame> {
        self.state.into_inner().frames
    }
}
