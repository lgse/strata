// SPDX-License-Identifier: MIT

//! The snow canvas: falling flakes and the drift they gather into, in the theme's text colour.

use std::f32::consts::TAU;

use rune::{Color, Shape};
use strata_kit::look::Look;

/// Window area, in square points, for each falling flake.
const AREA_PER_FLAKE: f32 = 7_000.0;
const MIN_FLAKES: f32 = 24.0;
const MAX_FLAKES: f32 = 220.0;
/// Flakes enter and leave this far outside the window, so none pops in or out.
const MARGIN: f32 = 8.0;
/// Seconds for the drift to settle to its full depth.
const SETTLE_SECS: f32 = 180.0;
/// The drift's average depth once settled, in points; its mounds rise and dip around it.
/// With [`BACK_DRIFT_RISE`], the highest mound stays just below the footer's text.
const DRIFT_DEPTH: f32 = 4.0;
/// How much deeper the paler bank behind is than the one in front.
const BACK_DRIFT_RISE: f32 = 1.2;
/// Spacing of the points along the drift's surface.
const DRIFT_STEP: f32 = 6.0;

#[derive(Clone, Copy)]
pub(super) struct Colors {
    snow: Color,
}

impl Colors {
    pub(super) fn from_look(look: &Look) -> Self {
        Self {
            snow: look.kit.c.text_base,
        }
    }
}

/// How far the snow has fallen: the time flakes are drawn at and how settled the drift is.
#[derive(Clone, Copy)]
pub(super) struct Moment {
    t: f32,
    settled: f32,
}

impl Moment {
    /// Still snow hangs in place over a drift that has already settled.
    pub(super) fn new(elapsed: f32, still: bool) -> Self {
        if still {
            return Self {
                t: 0.0,
                settled: 1.0,
            };
        }
        Self {
            t: elapsed,
            settled: (elapsed / SETTLE_SECS).clamp(0.0, 1.0),
        }
    }
}

pub(super) fn paint(mut shape: Shape, size: [f32; 2], moment: Moment, colors: Colors) -> Shape {
    let [width, height] = size;
    if !(width > 0.0 && height > 0.0) {
        return shape;
    }
    for i in 0..flake_count(width, height) {
        shape = Flake::new(i).paint(shape, size, moment.t, colors.snow);
    }
    if moment.settled > 0.0 {
        shape = drift(
            shape,
            size,
            moment.settled * BACK_DRIFT_RISE,
            0,
            colors.snow.alpha(0.45),
        );
        shape = drift(shape, size, moment.settled, 1, colors.snow.alpha(0.92));
    }
    shape
}

fn flake_count(width: f32, height: f32) -> u32 {
    let count = (width * height / AREA_PER_FLAKE).clamp(MIN_FLAKES, MAX_FLAKES);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to a small positive count"
    )]
    let count = count as u32;
    count
}

/// One flake's path: where it starts, how fast it falls and how widely it sways.
struct Flake {
    x: f32,
    y: f32,
    speed: f32,
    size: f32,
    sway: f32,
    sway_rate: f32,
    phase: f32,
    alpha: f32,
}

impl Flake {
    fn new(i: u32) -> Self {
        let r = |k: u32| unit(i.wrapping_mul(8).wrapping_add(k));
        let size = 1.2 + 2.2 * r(0);
        Self {
            x: r(1),
            y: r(2),
            // Bigger flakes are nearer, so they fall faster.
            speed: 14.0 + 10.0 * size + 10.0 * r(3),
            size,
            sway: 4.0 + 12.0 * r(4),
            sway_rate: 0.25 + 0.5 * r(5),
            phase: TAU * r(6),
            alpha: 0.35 + 0.5 * r(7),
        }
    }

    fn paint(&self, shape: Shape, [width, height]: [f32; 2], t: f32, color: Color) -> Shape {
        let span = height + 2.0 * MARGIN;
        let y = (self.y * span + self.speed * t).rem_euclid(span) - MARGIN;
        let x = self.x * width + self.sway * (TAU * self.sway_rate * t + self.phase).sin();
        let r = self.size / 2.0;
        shape.rounded_rect(
            [x - r, y - r, self.size, self.size],
            r,
            color.alpha(self.alpha),
        )
    }
}

/// A bank of snow along the bottom edge, `depth` times [`DRIFT_DEPTH`] deep on average.
fn drift(shape: Shape, [width, height]: [f32; 2], depth: f32, layer: u32, color: Color) -> Shape {
    let wave = TAU * unit(9_000 + layer * 2);
    let ripple = TAU * unit(9_001 + layer * 2);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a window's width in drift steps is a small positive count"
    )]
    let steps = (width / DRIFT_STEP).ceil() as u32;
    let mut points: Vec<[f32; 2]> = (0..=steps)
        .map(|step| {
            #[expect(clippy::cast_precision_loss, reason = "a small step count")]
            let x = (step as f32 * DRIFT_STEP).min(width);
            let mound = 1.0 + 0.45 * (x / 53.0 + wave).sin() + 0.2 * (x / 17.0 + ripple).sin();
            [x, height - DRIFT_DEPTH * depth * mound]
        })
        .collect();
    points.extend([[width, height], [0.0, height]]);
    shape.fill(points, color)
}

/// A well-mixed value in `0.0..1.0` for `seed`, so every flake keeps its own path.
fn unit(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    f32::from(u16::try_from(x >> 16).unwrap_or(0)) / 65_536.0
}
