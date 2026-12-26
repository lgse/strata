// SPDX-License-Identifier: MIT

//! Snow for a theme that asks for it (`snow = true`): flakes drift down over the window and
//! gather into a drift along its bottom edge.

use std::{cell::Cell, rc::Rc, time::Duration};

use rune::{El, LiveRev, Transition, Tx, canvas_with_live, el};

use crate::{
    App,
    slots::{Frame, Part, Place, Scope, Setup},
};

mod scene;
#[cfg(test)]
mod tests;

/// Element key of the snow overlay.
pub(crate) const OVERLAY_KEY: &str = "snow-overlay";

/// Snow moves slowly, so 30 frames a second looks smooth and spares the GPU.
const FRAME_STEP: Duration = Duration::from_nanos(1_000_000_000 / 30);

pub(crate) struct Snowfall {
    /// The clock when snow began falling in this window; `None` while the theme has none.
    started_at: Option<f64>,
    /// Seconds of snowfall the canvas paints, shared with its paint closure.
    elapsed: Rc<Cell<f32>>,
    /// Bumped to repaint the canvas without building or laying out the view.
    rev: LiveRev,
    system_reduced_motion: Cell<bool>,
}

/// Still snow: animations are off or the desktop asks for reduced motion.
fn is_still(app: &App) -> bool {
    !app.look.animations || app.snow.system_reduced_motion.get()
}

impl Part for Snowfall {
    const SCOPE: Scope = Scope::Window;
    const PLACE: Place<App> = Place::Ambient(build);

    fn new(_: &Setup<'_>) -> Self {
        Self {
            started_at: None,
            elapsed: Rc::new(Cell::new(0.0)),
            rev: LiveRev::new(),
            system_reduced_motion: Cell::new(false),
        }
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        if !app.look.snow {
            return app.snow.started_at.take().is_some();
        }
        let still = is_still(app);
        let snow = &mut app.snow;
        let Some(started) = snow.started_at else {
            snow.started_at = Some(clock);
            snow.elapsed.set(0.0);
            if !still {
                tx.wake_after(FRAME_STEP);
            }
            return true;
        };
        if !still {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "seconds of snowfall fit f32"
            )]
            snow.elapsed.set((clock - started).max(0.0) as f32);
            snow.rev.bump();
            tx.wake_after(FRAME_STEP);
        }
        false
    }
}

/// Seconds of snowfall the canvas last painted.
#[cfg(test)]
pub(crate) fn elapsed(app: &App) -> f32 {
    app.snow.elapsed.get()
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    app.snow
        .system_reduced_motion
        .set(frame.cx.system_reduced_motion());
    if !app.look.snow || app.snow.started_at.is_none() {
        return None;
    }
    let still = !app.look.animations || frame.cx.is_reduced_motion();
    let elapsed = Rc::clone(&app.snow.elapsed);
    let colors = scene::Colors::from_look(&app.look);
    let canvas = canvas_with_live(&app.snow.rev, move |size, _scale, shape| {
        scene::paint(
            shape,
            size,
            scene::Moment::new(elapsed.get(), still),
            colors,
        )
    })
    .a11y_hidden()
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    let overlay = el()
        .key(OVERLAY_KEY)
        .role("none")
        .a11y_hidden()
        .inert()
        .instant_changes()
        .transition(Transition::none())
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(canvas);
    frame
        .layer
        .push(strata_platform::dnd::pass_through(overlay));
    None
}
