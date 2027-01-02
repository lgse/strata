// SPDX-License-Identifier: MIT

use std::time::Duration;

use super::Family;

pub(super) const VIDEO_RAMP: Duration = Duration::from_secs(1);
pub(super) const AUDIO_RAMP: Duration = Duration::from_millis(500);
/// Short clips must not lose their opening to the fade.
pub(super) const MIN_DURATION_US: u64 = 10_000_000;
/// Polling cadence while the gain ramp is rising.
pub(super) const STEP: Duration = Duration::from_millis(16);

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Off,
    Armed { ramp_secs: f64 },
    Rising { started_at: f64, ramp_secs: f64 },
}

/// Autoplay audio gain envelope that eases in from silence to target volume.
#[derive(Clone, Copy, Debug)]
pub(super) struct EaseIn {
    state: State,
    fade: f32,
}

impl Default for EaseIn {
    fn default() -> Self {
        Self {
            state: State::Off,
            fade: 1.0,
        }
    }
}

/// Fade duration for a media family, or `None` for previews without ease-in (such as animations).
pub(super) fn ramp_for(family: Option<Family>) -> Option<Duration> {
    match family {
        Some(Family::Video) => Some(VIDEO_RAMP),
        Some(Family::Audio) => Some(AUDIO_RAMP),
        None => None,
    }
}

// Squaring smoothstep softens the perceived onset without a late jump.
pub(super) fn gain(progress: f64) -> f64 {
    let progress = progress.clamp(0.0, 1.0);
    let smooth = progress * progress * (3.0 - 2.0 * progress);
    smooth * smooth
}

impl EaseIn {
    pub(super) fn fade(&self) -> f32 {
        self.fade
    }

    #[cfg(test)]
    pub(super) fn is_active(&self) -> bool {
        self.state != State::Off
    }

    pub(super) fn is_rising(&self) -> bool {
        matches!(self.state, State::Rising { .. })
    }

    #[cfg(all(test, feature = "previews"))]
    pub(super) fn started_at(&self) -> Option<f64> {
        match self.state {
            State::Rising { started_at, .. } => Some(started_at),
            State::Off | State::Armed { .. } => None,
        }
    }

    /// Arms a silent start for autoplay; ignored when the ramp duration is zero.
    pub(super) fn arm(&mut self, ramp: Duration) {
        let ramp_secs = ramp.as_secs_f64();
        if ramp_secs <= 0.0 || !ramp_secs.is_finite() {
            self.cancel();
            return;
        }
        self.state = State::Armed { ramp_secs };
        self.fade = 0.0;
    }

    /// Settles an armed ramp once the stream header reports audio presence and duration.
    /// Returns `true` when the fade factor snapped back to `1.0`.
    pub(super) fn settle(&mut self, has_audio: bool, duration_us: Option<u64>) -> bool {
        if !matches!(self.state, State::Armed { .. }) {
            return false;
        }
        if !has_audio || duration_us.is_some_and(|duration| duration < MIN_DURATION_US) {
            return self.cancel();
        }
        false
    }

    /// Transitions an armed ramp to rising once playback starts.
    pub(super) fn start(&mut self, now: f64) {
        if let State::Armed { ramp_secs } = self.state {
            self.state = State::Rising {
                started_at: now,
                ramp_secs,
            };
        }
    }

    /// Advances a rising ramp to `now`. Returns `true` when the fade factor changed.
    pub(super) fn advance(&mut self, now: f64) -> bool {
        let State::Rising {
            started_at,
            ramp_secs,
        } = self.state
        else {
            return false;
        };
        let progress = ((now - started_at) / ramp_secs).max(0.0);
        if progress >= 1.0 - 1e-6 {
            self.state = State::Off;
            let changed = self.fade != 1.0;
            self.fade = 1.0;
            return changed;
        }
        let next = gain(progress) as f32;
        let changed = next != self.fade;
        self.fade = next;
        changed
    }

    /// Cancels any armed or rising ramp and snaps the fade factor back to `1.0`.
    /// Returns `true` when the fade factor changed.
    pub(super) fn cancel(&mut self) -> bool {
        let changed = self.fade != 1.0;
        self.state = State::Off;
        self.fade = 1.0;
        changed
    }
}

#[cfg(test)]
mod tests;
