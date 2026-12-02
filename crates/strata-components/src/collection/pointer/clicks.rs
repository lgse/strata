// SPDX-License-Identifier: MIT

use super::machine::{Button, Press};
use super::settings::PointerSettings;
use crate::contract::{EntryId, Point};

/// The last press, for the next one to count on from.
#[derive(Clone, Copy, Debug)]
struct Last {
    button: Button,
    mods: (bool, bool),
    target: Option<EntryId>,
    window: Point,
    at: f64,
    count: u32,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Clicks {
    last: Option<Last>,
}

impl Clicks {
    /// Counts a press: 1, or one more than the press before when it continues the run.
    pub(super) fn press(
        &mut self,
        press: &Press,
        target: Option<EntryId>,
        settings: &PointerSettings,
    ) -> u32 {
        let mods = (press.mods.ctrl, press.mods.shift);
        let interval = settings.double_click.as_secs_f64();
        let distance = settings.double_click_distance;
        let continues = self.last.filter(|l| {
            l.button == press.button
                && l.mods == mods
                && l.target == target
                && press.now - l.at < interval
                && (press.window.x - l.window.x).abs() <= distance
                && (press.window.y - l.window.y).abs() <= distance
        });
        let count = continues.map_or(1, |l| l.count.saturating_add(1));
        self.last = Some(Last {
            button: press.button,
            mods,
            target,
            window: press.window,
            at: press.now,
            count,
        });
        count
    }

    /// The last press dragged or was cancelled: only clicks count, so it ends the run.
    pub(super) fn break_run(&mut self) {
        self.last = None;
    }
}
