// SPDX-License-Identifier: MIT

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Relative width multipliers for Miller columns in Columns view.
///
/// A single value scales every column (default `1`). Multiple comma-separated
/// values apply right-aligned to the trailing panes (e.g. `1, 2, 3` makes the
/// last pane 3× base width, the second-to-last 2×, the third-to-last 1×, and
/// any panes further up the stack 1× default width).
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnWidthRatios(Vec<f32>);

impl ColumnWidthRatios {
    pub const MIN_RATIO: f32 = 0.25;
    pub const MAX_RATIO: f32 = 10.0;
    pub const MAX_COUNT: usize = 16;

    /// Parses a comma-separated list of positive multipliers (e.g. `"1, 2, 3"` or `"0.5, 1, 2"`).
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut values = Vec::new();
        for part in trimmed.split(',') {
            let value = part.trim().parse::<f32>().ok()?;
            values.push(validate_ratio(value)?);
        }
        Self::from_values(values)
    }

    /// Constructs from numeric multipliers, returning `None` if empty, too long, or out of range.
    pub fn from_values(values: Vec<f32>) -> Option<Self> {
        if values.is_empty() || values.len() > Self::MAX_COUNT {
            return None;
        }
        let mut valid = Vec::with_capacity(values.len());
        for value in values {
            valid.push(validate_ratio(value)?);
        }
        Some(Self(valid))
    }

    pub fn as_slice(&self) -> &[f32] {
        &self.0
    }

    pub fn is_default(&self) -> bool {
        self.0.len() == 1 && (self.0[0] - 1.0).abs() <= f32::EPSILON
    }

    pub fn format(&self) -> String {
        self.0
            .iter()
            .map(|&v| format_ratio(v))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Default for ColumnWidthRatios {
    fn default() -> Self {
        Self(vec![1.0])
    }
}

impl fmt::Display for ColumnWidthRatios {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

impl Serialize for ColumnWidthRatios {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.format())
    }
}

impl<'de> Deserialize<'de> for ColumnWidthRatios {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RatioVisitor)
    }
}

struct RatioVisitor;

impl<'de> de::Visitor<'de> for RatioVisitor {
    type Value = ColumnWidthRatios;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a ratio string like \"1, 2, 3\", a positive number, or an array of numbers")
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
        ColumnWidthRatios::parse(v).ok_or_else(|| E::custom("invalid column width ratio"))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
        #[expect(clippy::cast_precision_loss, reason = "small positive ratio value")]
        let value = v as f32;
        ColumnWidthRatios::from_values(vec![value])
            .ok_or_else(|| E::custom("column width ratio out of range"))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
        #[expect(clippy::cast_precision_loss, reason = "small positive ratio value")]
        let value = v as f32;
        ColumnWidthRatios::from_values(vec![value])
            .ok_or_else(|| E::custom("column width ratio out of range"))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
        #[expect(clippy::cast_possible_truncation, reason = "ratio stored as f32")]
        let value = v as f32;
        ColumnWidthRatios::from_values(vec![value])
            .ok_or_else(|| E::custom("column width ratio out of range"))
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::new();
        while let Some(v) = seq.next_element::<f64>()? {
            if values.len() >= ColumnWidthRatios::MAX_COUNT {
                return Err(de::Error::custom("too many column width ratios"));
            }
            #[expect(clippy::cast_possible_truncation, reason = "ratio stored as f32")]
            values.push(v as f32);
        }
        ColumnWidthRatios::from_values(values)
            .ok_or_else(|| de::Error::custom("invalid column width ratio list"))
    }
}

fn validate_ratio(value: f32) -> Option<f32> {
    if !value.is_finite()
        || !(ColumnWidthRatios::MIN_RATIO..=ColumnWidthRatios::MAX_RATIO).contains(&value)
    {
        return None;
    }
    Some(value)
}

fn format_ratio(value: f32) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded.fract()).abs() < 1e-4 {
        format!("{}", rounded as i32)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

#[cfg(test)]
mod tests;
