// SPDX-License-Identifier: MIT

use serde::{Deserialize, Deserializer, Serialize};

/// How far a touchpad scroll moves the view, in percent of the default distance.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct TouchpadScrollSpeed(u32);

impl TouchpadScrollSpeed {
    pub const MIN: u32 = 50;
    pub const MAX: u32 = 500;
    pub const STEP: u32 = 10;
    pub const DEFAULT: Self = Self(100);

    pub fn new(percent: u32) -> Self {
        Self(percent.clamp(Self::MIN, Self::MAX))
    }

    pub fn percent(self) -> u32 {
        self.0
    }

    pub fn multiplier(self) -> f32 {
        self.0 as f32 / 100.0
    }
}

impl Default for TouchpadScrollSpeed {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl<'de> Deserialize<'de> for TouchpadScrollSpeed {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let percent = i64::deserialize(deserializer)?;
        Ok(Self::new(
            percent.clamp(i64::from(Self::MIN), i64::from(Self::MAX)) as u32,
        ))
    }
}

#[cfg(test)]
mod tests;
