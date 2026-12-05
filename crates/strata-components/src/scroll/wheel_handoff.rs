// SPDX-License-Identifier: MIT

//! Outside-wheel dismiss and viewport handoff for non-modal overlay scrims.

use rune::{El, Tx, WheelEvent, el};

/// Target scroll viewports that a dismiss scrim hands outside wheel ticks to.
///
/// When attached to a full-window scrim, a non-zero, non-momentum wheel outside the
/// overlay dismisses the overlay. If the pointer lies over one of [`Self::viewports`]
/// (and inside [`Self::bounds`] when given), the wheel tick is forwarded to that
/// viewport via [`El::wheel_scrolls`]; otherwise the wheel tick is consumed so other
/// scroll regions (such as the sidebar) do not scroll.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WheelHandoff {
    /// Optional outer window-point rect `[x, y, w, h]` constraining which outside wheels forward.
    pub bounds: Option<[f32; 4]>,
    /// Target scroll viewport `(element_path, window_rect)` pairs overlaid on the scrim.
    pub viewports: Vec<(String, [f32; 4])>,
}

impl WheelHandoff {
    /// Creates a handoff forwarding outside wheels inside `bounds` (if given) to `viewports`.
    pub fn new(bounds: Option<[f32; 4]>, viewports: Vec<(String, [f32; 4])>) -> Self {
        Self { bounds, viewports }
    }

    /// Attaches outside-wheel dismissal and viewport handoff children to `scrim`.
    pub fn attach<S: 'static>(
        self,
        scrim: El,
        on_dismiss: impl Fn(&mut S, &mut Tx) + 'static,
    ) -> El {
        let bounds = self.bounds;
        let rects: Vec<[f32; 4]> = self.viewports.iter().map(|(_, rect)| *rect).collect();
        scrim
            .on_wheel(move |s: &mut S, wheel: WheelEvent, tx: &mut Tx| {
                if wheel.dx == 0.0 && wheel.dy == 0.0 {
                    return false;
                }
                if wheel.momentum {
                    return true;
                }
                on_dismiss(s, tx);
                let allowed = bounds.is_none_or(|rect| inside(rect, wheel.x, wheel.y))
                    && rects.iter().any(|rect| inside(*rect, wheel.x, wheel.y));
                !allowed
            })
            .children(
                self.viewports
                    .into_iter()
                    .map(|(path, rect)| hand_off::<S>(path, rect)),
            )
    }
}

fn hand_off<S: 'static>(path: String, [x, y, w, h]: [f32; 4]) -> El {
    el().absolute(x, y)
        .w(w)
        .h(h)
        .wheel_scrolls(path)
        .on_wheel(|_: &mut S, _: WheelEvent, _: &mut Tx| false)
}

fn inside([x, y, w, h]: [f32; 4], px: f32, py: f32) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}
