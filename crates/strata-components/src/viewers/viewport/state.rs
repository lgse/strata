// SPDX-License-Identifier: MIT

//! [`ViewportState`]: the mode, the level, the pan and what they're measured against.

use std::{
    f32::consts::{FRAC_PI_2, TAU},
    time::Duration,
};

use rune::{Drag, Live, Phase, Tx};
use strata_kit::look::Ladder;

use super::{
    rotation::{PictureMotion, turned_extent},
    zoom::{
        self, Mode, ZoomLimits, ZoomReport, clamp_pan, default_steps, drawn_size, mode_level,
        overflows,
    },
};

/// A change to the picture's displayed orientation.
#[derive(Clone, Copy, Debug)]
pub enum Turn {
    Left,
    Right,
    Reset,
}

pub struct ViewportState {
    default_mode: Mode,
    mode: Mode,
    /// The level in [`Mode::Free`].
    free: f32,
    pan: [f32; 2],
    pub(super) live_pan: Live<[f32; 2]>,
    frame: Option<[f32; 2]>,
    scale: f32,
    content: Option<[f32; 2]>,
    quarter_turns: u8,
    picture_motion: Option<Box<PictureMotion>>,
    steps: Ladder,
    limits: ZoomLimits,
    /// The pan when the current drag pressed.
    drag_from: Option<[f32; 2]>,
    /// The last level reported, so a report goes out only when the level changes.
    reported: Option<f32>,
}

impl std::fmt::Debug for ViewportState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The live pan is the same value as `pan`.
        f.debug_struct("ViewportState")
            .field("mode", &self.mode)
            .field("default_mode", &self.default_mode)
            .field("free", &self.free)
            .field("pan", &self.pan)
            .field("frame", &self.frame)
            .field("scale", &self.scale)
            .field("content", &self.content)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Default for ViewportState {
    fn default() -> ViewportState {
        ViewportState::new(Mode::Fit)
    }
}

fn normalize_mode(mode: Mode) -> Mode {
    match mode {
        Mode::FitMax(max) if !max.is_finite() || max <= 0.0 => Mode::Fit,
        m => m,
    }
}

fn normalize_default(mode: Mode) -> Mode {
    match normalize_mode(mode) {
        Mode::Free => Mode::Fit,
        m => m,
    }
}

impl ViewportState {
    pub fn new(default_mode: Mode) -> ViewportState {
        let default_mode = normalize_default(default_mode);
        let steps = default_steps();
        ViewportState {
            default_mode,
            mode: default_mode,
            free: 1.0,
            pan: [0.0, 0.0],
            live_pan: Live::new([0.0, 0.0]),
            frame: None,
            scale: 1.0,
            content: None,
            quarter_turns: 0,
            picture_motion: None,
            limits: ZoomLimits::of(&steps),
            steps,
            drag_from: None,
            reported: None,
        }
    }

    pub fn with_steps(mut self, steps: Ladder) -> ViewportState {
        self.limits = ZoomLimits::of(&steps);
        self.steps = steps;
        self
    }

    pub fn with_limits(mut self, limits: ZoomLimits) -> ViewportState {
        self.limits = limits;
        self
    }

    pub fn set_content(&mut self, size: Option<[f32; 2]>) -> Option<ZoomReport> {
        let size =
            size.filter(|s| s[0] > 0.0 && s[1] > 0.0 && s[0].is_finite() && s[1].is_finite());
        if size == self.content {
            return None;
        }
        self.content = size;
        self.mode = self.default_mode;
        self.set_pan([0.0, 0.0]);
        self.reported = None;
        self.changed()
    }

    pub fn content(&self) -> Option<[f32; 2]> {
        self.content
    }

    /// Whether the picture differs from its original displayed orientation.
    pub fn picture_is_rotated(&self) -> bool {
        self.quarter_turns != 0
    }

    /// Re-fits at the new orientation, optionally sweeping the displayed pixels there.
    pub fn turn_picture(&mut self, turn: Turn, animate: bool, tx: &mut Tx) {
        let turns = match turn {
            Turn::Left => (self.quarter_turns + 3) % 4,
            Turn::Right => (self.quarter_turns + 1) % 4,
            Turn::Reset => 0,
        };
        if turns == self.quarter_turns {
            return;
        }
        let Some(size) = self.content else { return };
        let now = tx.clock();
        let current = self.rotation();
        let (from, target) = self
            .picture_motion()
            .and_then(|motion| motion.angle_at(now).map(|angle| (angle, motion.to)))
            .unwrap_or((current, current));
        let to = match turn {
            Turn::Left => target - FRAC_PI_2,
            Turn::Right => target + FRAC_PI_2,
            Turn::Reset => (from / TAU).round() * TAU,
        };
        self.set_picture_turns(turns, size);
        self.picture_motion = if animate && (from - to).abs() > f32::EPSILON {
            self.turn_fit_scale(from)
                .map(|scale| Box::new(PictureMotion::new(from, to, scale, now)))
        } else {
            None
        };
        if self.picture_motion.is_some() {
            tx.wake_after(Duration::ZERO);
        }
    }

    fn set_picture_turns(&mut self, turns: u8, size: [f32; 2]) {
        let upright = self.orient(size);
        self.quarter_turns = turns;
        let oriented = self.orient(upright);
        if size == oriented {
            self.reset();
        } else {
            self.set_content(Some(oriented));
        }
    }

    pub(super) fn orient<T>(&self, [w, h]: [T; 2]) -> [T; 2] {
        if self.quarter_turns.is_multiple_of(2) {
            [w, h]
        } else {
            [h, w]
        }
    }

    pub(super) fn rotation(&self) -> f32 {
        f32::from(self.quarter_turns) * FRAC_PI_2
    }

    pub(super) fn picture_motion(&self) -> Option<&PictureMotion> {
        self.mode.is_fit().then_some(())?;
        self.picture_motion.as_deref()
    }

    /// Steps the picture transform without committing the view. Returns true when it settles.
    pub fn tick_picture_rotation(&mut self, animations: bool, tx: &mut Tx) -> bool {
        let Some(motion) = self.picture_motion.as_ref() else {
            return false;
        };
        if animations
            && self.mode.is_fit()
            && let Some(angle) = motion.angle_at(tx.clock())
            && let Some(scale) = self.turn_fit_scale(angle)
        {
            motion.angle.set(angle);
            motion.scale.set(scale);
            tx.wake_after(Duration::ZERO);
            return false;
        }
        self.picture_motion = None;
        true
    }

    fn turn_fit_scale(&self, angle: f32) -> Option<f32> {
        let upright = self.orient(self.content?);
        let extent = turned_extent(upright, angle);
        let level = self.level()?.max(f32::EPSILON);
        Some(mode_level(self.mode, self.frame?, extent, self.scale, self.free) / level)
    }

    /// The frame's size in points, once the viewport has been laid out.
    pub fn frame(&self) -> Option<[f32; 2]> {
        self.frame
    }

    /// The display scale the viewport last drew at (device pixels per point).
    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn default_mode(&self) -> Mode {
        self.default_mode
    }

    pub fn steps(&self) -> &Ladder {
        &self.steps
    }

    pub fn limits(&self) -> ZoomLimits {
        self.limits
    }

    pub fn level(&self) -> Option<f32> {
        let (frame, content) = (self.frame?, self.content?);
        Some(mode_level(self.mode, frame, content, self.scale, self.free))
    }

    pub(super) fn level_at(&self, scale: f32) -> Option<f32> {
        let (frame, content) = (self.frame?, self.content?);
        Some(mode_level(self.mode, frame, content, scale, self.free))
    }

    /// The content's drawn size in points.
    pub fn drawn(&self) -> Option<[f32; 2]> {
        Some(drawn_size(self.content?, self.level()?, self.scale))
    }

    /// The pan: the content's offset from centred, in points.
    pub fn pan(&self) -> [f32; 2] {
        self.pan
    }

    /// Whether the content overflows the frame, per axis: where it can be panned.
    pub fn overflow(&self) -> [bool; 2] {
        match (self.drawn(), self.frame) {
            (Some(d), Some(f)) => overflows(d, f),
            _ => [false, false],
        }
    }

    pub fn content_at(&self, point: [f32; 2]) -> Option<[f32; 2]> {
        let (frame, content, drawn) = (self.frame?, self.content?, self.drawn()?);
        let left = (frame[0] - drawn[0]) / 2.0 + self.pan[0];
        let top = (frame[1] - drawn[1]) / 2.0 + self.pan[1];
        Some([
            (point[0] - left) / drawn[0] * content[0],
            (point[1] - top) / drawn[1] * content[1],
        ])
    }

    /// The current level as a report, whether or not it changed.
    pub fn report(&self) -> Option<ZoomReport> {
        Some(ZoomReport::new(self.level()?, self.mode, self.content?))
    }

    /// Changes the mode, centred. Reports when the level changes.
    pub fn set_mode(&mut self, mode: Mode) -> Option<ZoomReport> {
        let mode = normalize_mode(mode);
        if mode == Mode::Free {
            self.free = self.level().unwrap_or(self.free);
        }
        self.mode = mode;
        self.set_pan([0.0, 0.0]);
        self.changed()
    }

    /// Back to the default mode, centred.
    pub fn reset(&mut self) -> Option<ZoomReport> {
        self.set_mode(self.default_mode)
    }

    pub fn set_default_mode(&mut self, default_mode: Mode) -> Option<ZoomReport> {
        self.default_mode = normalize_default(default_mode);
        self.reset()
    }

    pub fn range(&self) -> Option<ZoomLimits> {
        let fit = mode_level(Mode::Fit, self.frame?, self.content?, self.scale, 1.0);
        Some(self.limits.widened_to(fit))
    }

    pub fn zoom_step(&mut self, delta: i32) -> Option<ZoomReport> {
        let now = self.level()?;
        let next = self.steps.step(now, delta);
        let next = if delta > 0 {
            next.max(now)
        } else {
            next.min(now)
        };
        self.zoom_to(next, None)
    }

    pub fn zoom_by(&mut self, factor: f32, about: Option<[f32; 2]>) -> Option<ZoomReport> {
        if !factor.is_finite() || factor <= 0.0 {
            return None;
        }
        let now = self.level()?;
        self.zoom_to(now * factor, about)
    }

    /// Zooms to `level` (held in [`ViewportState::range`]), as [`ViewportState::zoom_by`].
    pub fn zoom_to(&mut self, level: f32, about: Option<[f32; 2]>) -> Option<ZoomReport> {
        let (now, frame, range) = (self.level()?, self.frame?, self.range()?);
        let next = range.clamp(level);
        if (next - now).abs() <= now * 1e-4 {
            return None;
        }
        let centre = [frame[0] / 2.0, frame[1] / 2.0];
        let q = about.map_or([0.0, 0.0], |p| [p[0] - centre[0], p[1] - centre[1]]);
        let pan = zoom::zoom_about(self.pan, q, next / now);
        self.mode = Mode::Free;
        self.free = next;
        self.set_pan(pan);
        self.changed()
    }

    /// Pans by `d` points, held at the content's edges. True when the content moved.
    pub fn pan_by(&mut self, d: [f32; 2]) -> bool {
        let before = self.pan;
        self.set_pan([self.pan[0] + d[0], self.pan[1] + d[1]]);
        self.pan != before
    }

    pub(super) fn set_frame(&mut self, frame: [f32; 2], scale: f32) -> Option<ZoomReport> {
        self.frame = Some(frame);
        self.set_scale(scale);
        self.set_pan(self.pan);
        self.changed()
    }

    pub(super) fn sync_scale(&mut self, scale: f32) -> Option<ZoomReport> {
        match self.frame {
            Some(frame) if scale != self.scale => self.set_frame(frame, scale),
            _ => {
                self.set_scale(scale);
                None
            }
        }
    }

    fn set_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.scale = scale;
        }
    }

    pub(super) fn drag(&mut self, d: &Drag) {
        if d.phase == Phase::Down {
            self.drag_from = Some(self.pan);
        }
        let Some(from) = self.drag_from else { return };
        if d.cancelled() {
            self.set_pan(from);
        } else {
            self.set_pan([from[0] + d.dx, from[1] + d.dy]);
        }
        if d.phase == Phase::Up || d.cancelled() {
            self.drag_from = None;
        }
    }

    /// Sets the pan, clamped, and the live value the content draws with.
    fn set_pan(&mut self, pan: [f32; 2]) {
        let pan = match (self.drawn(), self.frame) {
            (Some(d), Some(f)) => clamp_pan(pan, d, f),
            _ => [0.0, 0.0],
        };
        if pan != self.pan {
            self.pan = pan;
        }
        self.live_pan.set(self.pan);
    }

    /// A report when the level differs from the last one reported.
    fn changed(&mut self) -> Option<ZoomReport> {
        let report = self.report()?;
        let same = self
            .reported
            .is_some_and(|r| (r - report.level).abs() <= r * 1e-4);
        if same {
            return None;
        }
        self.reported = Some(report.level);
        Some(report)
    }
}
