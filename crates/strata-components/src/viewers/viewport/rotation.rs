// SPDX-License-Identifier: MIT

use rune::Live;

use crate::viewers::ROTATION_EASING;

const TURN_SECONDS: f64 = 0.16;

/// A short transform on the existing pixels, without re-laying out the preview each frame.
pub(super) struct PictureMotion {
    started: f64,
    from: f32,
    pub to: f32,
    pub angle: Live<f32>,
    pub scale: Live<f32>,
}

impl PictureMotion {
    pub fn new(from: f32, to: f32, scale: f32, now: f64) -> Self {
        Self {
            started: now,
            from,
            to,
            angle: Live::new(from),
            scale: Live::new(scale),
        }
    }

    pub fn angle_at(&self, now: f64) -> Option<f32> {
        let progress = ((now - self.started) / TURN_SECONDS).max(0.0);
        (progress < 1.0).then(|| {
            let eased = ROTATION_EASING.eval(progress as f32);
            self.from + (self.to - self.from) * eased
        })
    }
}

pub(super) fn turned_extent([w, h]: [f32; 2], angle: f32) -> [f32; 2] {
    let (sin, cos) = angle.sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    [w * cos + h * sin, w * sin + h * cos]
}
