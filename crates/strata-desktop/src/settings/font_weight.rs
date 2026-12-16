// SPDX-License-Identifier: MIT

use serde::{Deserialize, Deserializer, Serialize};

/// The weight of interface text, as a CSS weight: 300 (Light) to 700 (Bold) in steps of 100.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct FontWeight(u16);

impl FontWeight {
    pub const LIGHT: Self = Self(300);
    pub const REGULAR: Self = Self(400);
    pub const MEDIUM: Self = Self(500);
    pub const SEMIBOLD: Self = Self(600);
    pub const BOLD: Self = Self(700);

    /// The weights Settings offers, lightest first, with their catalog keys.
    pub const CHOICES: [(&'static str, Self); 5] = [
        ("font_weight.light", Self::LIGHT),
        ("font_weight.regular", Self::REGULAR),
        ("font_weight.medium", Self::MEDIUM),
        ("font_weight.semibold", Self::SEMIBOLD),
        ("font_weight.bold", Self::BOLD),
    ];

    /// The nearest offered weight to a CSS weight.
    pub fn new(weight: i64) -> Self {
        let clamped = weight.clamp(i64::from(Self::LIGHT.0), i64::from(Self::BOLD.0));
        let snapped = (clamped + 50) / 100 * 100;
        Self(u16::try_from(snapped).unwrap_or(Self::REGULAR.0))
    }

    pub fn get(self) -> u16 {
        self.0
    }
}

impl Default for FontWeight {
    fn default() -> Self {
        Self::REGULAR
    }
}

impl<'de> Deserialize<'de> for FontWeight {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        i64::deserialize(deserializer).map(Self::new)
    }
}

#[cfg(test)]
mod tests;
