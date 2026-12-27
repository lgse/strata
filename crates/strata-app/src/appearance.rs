// SPDX-License-Identifier: MIT

use rune::{El, Tx};

use crate::{
    App,
    commands::{Action, Holds},
    slots::{Frame, Part, Place, Setup},
};

pub(crate) mod density;
mod popover;
mod size_slider;
pub(crate) mod text_size;
mod thumbnail_section;
pub(crate) mod thumbnail_size;
pub(crate) mod views;
pub(crate) mod wheel;

pub(crate) use popover::{button_icon, face};

pub(crate) struct Appearance {
    popover: popover::State,
    density: density::Sliders,
    thumbnails: thumbnail_section::Thumbnails,
    wheel: wheel::WheelZoom,
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    popover::build(app, frame);
    None
}

impl Part for Appearance {
    const PLACE: Place<App> = Place::Overlays(build);

    fn new(_: &Setup<'_>) -> Self {
        Self {
            popover: popover::State::translated(),
            density: density::Sliders::translated(),
            thumbnails: thumbnail_section::Thumbnails::translated(),
            wheel: wheel::WheelZoom::default(),
        }
    }

    const COMMANDS: &'static [Action<App>] = &[
        popover::TOGGLE,
        thumbnail_size::LARGER,
        thumbnail_size::SMALLER,
        thumbnail_size::RESET,
    ];

    fn keyboard(app: &App) -> Option<Holds> {
        app.appearance.popover.is_open().then_some(Holds::Popover)
    }

    fn poll(app: &mut App, _: f64, tx: &mut Tx) -> bool {
        popover::follow(app, tx)
    }
}

#[cfg(test)]
mod tests;
