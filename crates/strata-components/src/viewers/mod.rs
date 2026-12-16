// SPDX-License-Identifier: MIT

use rune::{CubicBezier, Easing};

pub mod archive;
pub mod image;
pub mod layout;
pub mod model;
pub mod plugin_simple;
pub mod route;
pub mod viewport;

const ROTATION_EASING: Easing = Easing::CubicBezier(CubicBezier::new(0.16, 1.0, 0.3, 1.0));
