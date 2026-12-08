// SPDX-License-Identifier: MIT

use rune::{El, Tx};
use strata_components::header;
use strata_core::{
    i18n::tr,
    model::{SortDirection, SortKey},
};
use strata_kit::icons::IconName;

use super::{Opener, active_plugin_sort, open_at, plugin, toggle};
use crate::{App, buttons};

pub(crate) fn direction_enabled(app: &App, depth: usize) -> bool {
    if active_plugin_sort(app, depth).is_some() {
        return true;
    }
    let prefs = app.browser.column_preferences(depth).unwrap_or_default();
    !matches!(prefs.sort_key, SortKey::DeviceOrder | SortKey::Unsorted)
}

pub(crate) fn column(app: &App, depth: usize) -> [El; 2] {
    let direction = buttons::on_return(
        format!("columns-sort-direction-{depth}"),
        direction_button(app, depth),
    )
    .tab_index(-1);
    let anchor = format!("columns-sort-{depth}");
    let menu = buttons::on_return(anchor.clone(), menu_button(app, depth, &anchor)).tab_index(-1);
    [direction, menu]
}

/// The single-pane direction button and Sort by, over the view keyed `view`.
pub(crate) fn direction_and_menu(app: &App, view: &str) -> Vec<El> {
    let Some(depth) = app.browser.active_depth() else {
        return Vec::new();
    };
    let anchor = format!("{view}-sort");
    vec![
        buttons::on_return(
            format!("{view}-sort-direction"),
            direction_button(app, depth),
        ),
        buttons::on_return(anchor.clone(), menu_button(app, depth, &anchor)),
    ]
}

fn menu_button(app: &App, depth: usize, anchor: &str) -> El {
    let look = &app.look;
    let pressed = open_at(app, anchor);
    let owned = anchor.to_owned();
    let press = move |app: &mut App, tx: &mut Tx| {
        let opener = Opener {
            depth,
            anchor: owned.clone(),
        };
        toggle(app, opener, tx);
    };
    header::action(look, IconName::ViewSettings, &app.sort.labels.choose)
        .on_press_tx(press)
        .build(&look.accent_icon_kit())
        .expanded(pressed)
}

fn direction_button(app: &App, depth: usize) -> El {
    let look = &app.look;
    let (descending, fixed, name) = if let Some(active) = active_plugin_sort(app, depth) {
        let descending = active.direction == SortDirection::Descending;
        let label = tr(if descending {
            "Descending — click to reverse"
        } else {
            "Ascending — click to reverse"
        });
        (descending, false, label)
    } else {
        let prefs = app.browser.column_preferences(depth).unwrap_or_default();
        let descending = prefs.sort_direction == SortDirection::Descending;
        let fixed = matches!(prefs.sort_key, SortKey::DeviceOrder | SortKey::Unsorted);
        let label = tr(if prefs.sort_key == SortKey::Unsorted {
            "Unsorted"
        } else if fixed {
            "Device order follows discovery; choose a sort field to reverse its direction"
        } else if descending {
            "Descending — click to reverse"
        } else {
            "Ascending — click to reverse"
        });
        (descending, fixed, label)
    };
    let icon = if descending {
        IconName::SortDescending
    } else {
        IconName::SortAscending
    };
    header::action(look, icon, &name)
        .disabled(fixed)
        .on_press_tx(move |app: &mut App, tx: &mut Tx| reverse(app, depth, tx))
        .build(&look.accent_icon_kit())
}

fn reverse(app: &mut App, depth: usize, tx: &mut Tx) {
    if plugin::flip_direction(app, depth, tx) {
        return;
    }
    let browser = app.browser.clone();
    let prefs = browser.column_preferences(depth).unwrap_or_default();
    if prefs.sort_key == SortKey::DeviceOrder {
        return;
    }
    let direction = match prefs.sort_direction {
        SortDirection::Ascending => SortDirection::Descending,
        SortDirection::Descending => SortDirection::Ascending,
    };
    browser.set_sort_direction(depth, direction);
}
