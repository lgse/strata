// SPDX-License-Identifier: MIT

//! The Columns view's icon and thumbnail size: one saved size for every column of every folder.

use rune::Tx;
use strata_components::icons_grid::SizeCommand;
use strata_kit::{
    look::Look,
    slots::collection::{row_icon_points, zoomed_row_height},
    typography::BASE_PX,
};

use crate::{
    App,
    appearance::thumbnail_size::{self, points, saved},
    shell,
};

/// The size without a chosen one, in points at the default text size.
pub(crate) const BASE_ICON: f32 = 17.0;

/// The saved size, or `None` while icons follow the text size.
pub(super) fn chosen(app: &App) -> Option<f32> {
    shell::preferences(app).columns_thumbnail_size.map(points)
}

/// GTK's 1.307692 rem file icon, [`BASE_ICON`] at 13 point text, or the `chosen` size. Both grow
/// with the text.
pub(super) fn icon_points(look: &Look, chosen: Option<f32>) -> f32 {
    let text_scaled = (look.kit.ty.ui.size * BASE_ICON / BASE_PX).round();
    row_icon_points(look, look.row.columns, text_scaled, chosen)
}

/// A row's height without its gaps.
pub(super) fn row_height(look: &Look, chosen: Option<f32>) -> f32 {
    zoomed_row_height(look, look.row.columns, chosen)
}

/// The size the slider and the notice say, in points at the default text size.
pub(crate) fn shown(app: &App) -> i32 {
    saved(chosen(app).unwrap_or(BASE_ICON))
}

pub(crate) fn apply(app: &mut App, command: SizeCommand, tx: &mut Tx) {
    let size = match command {
        SizeCommand::Step(steps) => {
            let from = chosen(app).unwrap_or(BASE_ICON);
            Some(saved(app.look.row_icons.step(from, steps)))
        }
        SizeCommand::Reset => None,
    };
    set(app, size, tx);
    thumbnail_size::notify(app, shown(app), tx);
}

/// Saves and shows `size`; `None` follows the text size.
pub(crate) fn set(app: &mut App, size: Option<i32>, tx: &mut Tx) {
    if shell::preferences(app).columns_thumbnail_size != size {
        shell::saved(app).change(|settings| settings.columns_thumbnail_size = size);
    }
    follow(app, tx);
}

/// Lays the columns out again after the saved size changed, here or in another window.
pub(super) fn follow(app: &mut App, tx: &mut Tx) -> bool {
    let size = chosen(app);
    if app.columns.size == size {
        return false;
    }
    app.columns.size = size;
    app.columns.keep_cursor_shown(tx);
    true
}

#[cfg(test)]
mod tests;
