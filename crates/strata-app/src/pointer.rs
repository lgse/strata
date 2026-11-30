// SPDX-License-Identifier: MIT

mod marquee;
#[cfg(test)]
mod tests;

use rune::{El, Tx};
use strata_components::scroll::{Autoscroll, Shield, Stop};
use strata_core::i18n::tr;

use crate::{
    App,
    slots::{Frame, Part, Place, Setup},
};

pub(crate) use marquee::leading_origin_drag;

pub(crate) struct Pointer {
    origin: marquee::OriginState,
    label: String,
    /// Frame clock where `poll` deferred autoscroll until this frame's queued input finishes.
    deferred_drive: Option<u64>,
}

fn active_autoscroll(app: &App) -> &Autoscroll {
    for autoscroll in [
        app.columns.autoscroll(),
        app.icons.autoscroll(),
        app.list.autoscroll(),
        app.filter.pane.autoscroll(),
    ] {
        if autoscroll.active() {
            return autoscroll;
        }
    }
    app.columns.autoscroll()
}

/// Stops any active autoscroll immediately and halts any running scroll glides.
pub(crate) fn stop_autoscroll(app: &mut App, tx: &mut Tx) -> bool {
    app.columns.autoscroll().stop_now(tx)
        | app.icons.autoscroll().stop_now(tx)
        | app.list.autoscroll().stop_now(tx)
        | app.filter.pane.autoscroll().stop_now(tx)
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    if let Some(shield) = Shield::new(active_autoscroll, |app: &App| &app.look)
        .label(app.pointer.label.clone())
        .on_stop(|app: &mut App, stop| {
            if stop == Stop::Escape {
                crate::tenxer::cancel_chord(app);
            }
        })
        .build(app)
    {
        frame.layer.push(shield);
    }
    None
}

impl Part for Pointer {
    const PLACE: Place<App> = Place::Overlays(build);

    fn new(_: &Setup<'_>) -> Self {
        Self {
            origin: marquee::OriginState::default(),
            label: tr("Autoscroll"),
            deferred_drive: None,
        }
    }

    fn switched(app: &mut App, tx: &mut Tx) {
        stop_autoscroll(app, tx);
        marquee::cancel(app, tx);
    }

    fn tab_hidden(app: &mut App, tx: &mut Tx) {
        stop_autoscroll(app, tx);
        marquee::cancel(app, tx);
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        let autoscroll = active_autoscroll(app).clone();
        let stamp = clock.to_bits();
        if tx.input_waiting() && app.pointer.deferred_drive != Some(stamp) {
            if autoscroll.active() {
                app.pointer.deferred_drive = Some(stamp);
                tx.request_poll();
            }
            return false;
        }
        app.pointer.deferred_drive = None;
        autoscroll.drive(clock, app.look.animations, tx)
    }
}
