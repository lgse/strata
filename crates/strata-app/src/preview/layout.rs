// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::{
    columns::width as column_width,
    preview_drawer::{Arrangement, DrawerRules, columns_reserved_width, solve},
};

use super::session;
use crate::{App, shell, sidebar::SidebarFit};

const RAIL_RELEASE_MARGIN: f32 = 24.0;

pub(super) fn arrangement(app: &App) -> Arrangement {
    if session::browsing_columns(app) {
        let fit = crate::columns::view(app).fit(app, &DrawerRules::STRATA);
        Arrangement::Columns(fit)
    } else if session::browsing_icons(app) {
        Arrangement::Icons
    } else {
        Arrangement::List
    }
}

/// Whether the basket's drawer has the slot Columns keeps free for a preview. An open preview
/// stays beside the drawer; only the empty reservation gives way, so the two together do not
/// push the parent columns out of the window.
pub(super) fn covered(app: &App) -> bool {
    crate::basket::is_open(app) && !app.preview.drawer.is_open()
}

pub(crate) fn draws_divider(app: &App) -> bool {
    if covered(app) {
        return false;
    }
    let Some(available) = app.preview.last_split_width else {
        return false;
    };
    let arrangement = arrangement(app);
    let solved = solve(
        &DrawerRules::STRATA,
        &arrangement,
        available,
        app.preview.drawer.manual_width(),
    );
    let has_body = app.preview.current.is_some() || app.preview.reserves_empty_preview(app);
    if app.preview.drawer.is_open() && has_body && solved.fits {
        return true;
    }
    let keeps_slot = app.preview.drawer.is_reserved() || app.preview.drawer.is_open();
    matches!(arrangement, Arrangement::Columns(_)) && keeps_slot && solved.empty_slot > 0.0
}

pub(super) fn on_split_layout(app: &mut App, rect: [f32; 4], tx: &mut Tx) {
    let width = rect[2];
    if !width.is_finite() || width <= 0.0 {
        tx.live_only();
        return;
    }
    let width_changed = app
        .preview
        .last_split_width
        .is_none_or(|prev| (prev - width).abs() > 0.5);
    app.preview.last_split_width = Some(width);
    let content_width = width + sidebar_layout_width(app);
    app.preview.last_content_width = Some(content_width);

    publish_column_width_cap(app, width);
    let railed = sync_sidebar_rail(app, content_width);
    let busy = app.preview.drawer.is_dragging() || app.columns.is_resizing();
    if width_changed && session::browsing_columns(app) && !busy {
        app.columns.reveal_active(&app.look, tx);
        return;
    }
    if !width_changed && !railed {
        tx.live_only();
    }
}

pub(super) fn sync_sidebar_rail_cached(app: &mut App) -> bool {
    let Some(content_width) = app.preview.last_content_width else {
        return false;
    };
    sync_sidebar_rail(app, content_width)
}

pub(super) fn sync_column_width_cap_cached(app: &mut App) {
    if let Some(split_width) = app.preview.last_split_width {
        publish_column_width_cap(app, split_width);
    }
}

fn sidebar_layout_width(app: &App) -> f32 {
    if app.chooser.is_confined() {
        return 0.0;
    }
    app.sidebar.shown_width(&app.look)
}

fn publish_column_width_cap(app: &mut App, split_width: f32) {
    let standard = column_width::drawn(column_width::STANDARD, column_width::scale(&app.look));
    let keeps_slot = app.preview.drawer.is_open() || app.preview.reserves_column_space(app);
    let reserved = if keeps_slot && !covered(app) {
        columns_reserved_width(
            &DrawerRules::STRATA,
            standard,
            app.preview.drawer.manual_width(),
        )
    } else {
        0.0
    };
    let floor = standard.min(split_width);
    let cap = (split_width - reserved - shell::sidebar_held_back(app)).max(floor);
    app.columns.set_width_cap(Some(cap));
}

fn columns_files_need(app: &App, rules: &DrawerRules) -> f32 {
    let focused = crate::columns::view(app).fit(app, rules).keep_focused;
    if focused > 0.0 {
        focused.min(rules.files_min)
    } else {
        rules.files_min
    }
}

fn sidebar_needs(app: &App, rules: &DrawerRules, preview: bool) -> f32 {
    if !preview {
        return rules.files_min;
    }
    let files_need = if session::browsing_columns(app) {
        columns_files_need(app, rules)
    } else {
        rules.files_min
    };
    files_need + rules.line + app.preview.drawer.demand(rules)
}

fn sync_sidebar_rail(app: &mut App, content_width: f32) -> bool {
    if !app.sidebar.is_started()
        || app.chooser.is_confined()
        || app.preview.drawer.is_dragging()
        || app.columns.is_resizing()
    {
        return false;
    }
    let rules = &DrawerRules::STRATA;
    let room_after_full_sidebar = content_width - app.sidebar.full_width();
    let preview = app.preview.preview_present(app) && !covered(app);
    let needs = sidebar_needs(app, rules, preview);
    let margin = if preview && app.sidebar.is_auto_railed() {
        RAIL_RELEASE_MARGIN
    } else {
        0.0
    };
    let fits = room_after_full_sidebar >= needs + margin;
    app.sidebar.observe_fit(SidebarFit { fits, preview })
}

#[cfg(test)]
mod tests;
