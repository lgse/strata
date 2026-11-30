// SPDX-License-Identifier: MIT

use rune::{El, Tx, row};
use strata_components::{columns::HeaderCx, header};
use strata_core::i18n::tr;
use strata_desktop::keys::{Keys, bindings::NEW_FOLDER};
use strata_kit::icons::IconName;

use super::{empty_trash, leftovers, refresh};
use crate::{
    App, buttons,
    commands::{self, On},
    location::labels::with_keys,
    shell,
};

pub(super) fn chooser_new_folder_shown(app: &App) -> bool {
    app.browser.is_chooser_mode() && app.chooser.allows_create()
}

fn chooser_new_folder(app: &App, depth: usize) -> Option<El> {
    if !chooser_new_folder_shown(app) {
        return None;
    }
    let look = &app.look;
    let tooltip = with_keys(
        "New Folder (%{keys})",
        Some("New Folder"),
        Keys::One(NEW_FOLDER.shown()),
    );
    let button = header::action(look, IconName::FolderPlus, &tooltip)
        .label(tr("New Folder"))
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            commands::run(app, "new-folder", On::Column(depth), tx);
        })
        .build(&look.accent_icon_kit());
    Some(button)
}

fn insert_chooser_new_folder(
    app: &App,
    (view, depth): (&str, usize),
    list: bool,
    actions: &mut Vec<El>,
) {
    let Some(button) = chooser_new_folder(app, depth) else {
        return;
    };
    let at = if list { actions.len() } else { 0 };
    actions.insert(at, buttons::on_return(format!("{view}-new-folder"), button));
}

pub(super) fn pane(app: &App, view: &str) -> Vec<El> {
    let Some(depth) = app.browser.active_depth() else {
        return Vec::new();
    };
    let list = view == crate::list::VIEW;
    let mut actions = Vec::new();
    if list {
        actions.extend(crate::sort::list_menu(app, view));
    }
    if let Some(button) = leftovers::built(app, depth) {
        actions.push(buttons::on_return(format!("{view}-leftovers"), button));
    }
    if let Some(button) = empty_trash::built(app, depth) {
        actions.push(buttons::on_return(format!("{view}-empty-trash"), button));
    }
    insert_chooser_new_folder(app, (view, depth), list, &mut actions);
    actions.push(buttons::on_return(
        format!("{view}-refresh"),
        refresh::built(app, depth),
    ));
    if list {
        actions.extend(crate::sort::recent_direction(app, view));
    }
    actions
}

/// The actions in the header of the Columns column `cx` names.
pub(crate) fn column(app: &App, cx: &HeaderCx) -> Option<El> {
    let depth = cx.depth;
    let tenxer = shell::preferences(app).tenxer_mode;
    let mut actions = row().gap(app.look.frame.inset).items_center();
    let mut any = false;
    if let Some(button) = leftovers::built(app, depth) {
        let key = format!("columns-leftovers-{depth}");
        actions = actions.child(buttons::on_return(key, button).tab_index(-1));
        any = true;
    }
    if let Some(button) = empty_trash::built(app, depth) {
        let key = format!("columns-empty-trash-{depth}");
        actions = actions.child(buttons::on_return(key, button).tab_index(-1));
        any = true;
    }
    if !tenxer && let Some(button) = chooser_new_folder(app, depth) {
        let key = format!("columns-new-folder-{depth}");
        actions = actions.child(buttons::on_return(key, button).tab_index(-1));
        any = true;
    }
    if tenxer {
        return any.then_some(actions);
    }
    let refresh = buttons::on_return(
        format!("columns-refresh-{depth}"),
        refresh::built(app, depth),
    )
    .tab_index(-1);
    actions = actions.child(refresh);
    actions = actions.children(crate::sort::column(app, depth));
    Some(actions.children(crate::filter::column_actions(app, depth)))
}
