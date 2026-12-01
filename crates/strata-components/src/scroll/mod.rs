// SPDX-License-Identifier: MIT

pub mod autoscroll;
pub mod bar;
mod feed;
pub(crate) mod position;
mod wheel_handoff;

pub use autoscroll::{
    Autoscroll, AutoscrollPointer, AutoscrollSettings, Shield, Start, Stop, Target,
};
pub use bar::{Bar, BarLook, BarMode, anchor, overlay};
pub use feed::ScrollFeed;
pub use wheel_handoff::WheelHandoff;
