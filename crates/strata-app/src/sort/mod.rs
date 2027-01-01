// SPDX-License-Identifier: MIT

mod controls;
pub(crate) mod headings;
mod keys;
mod menu;
pub(crate) mod plugin;

use rune::{El, Tx};
use strata_core::{
    i18n::tr,
    model::{Location, SortKey},
};
use strata_fs::app::BrowserEvent;

use crate::{
    App,
    commands::{Action, Holds},
    popover, shell,
    slots::{Frame, Listener, Part, Place, Setup},
};

pub(crate) use controls::{column, direction_and_menu, direction_enabled};
pub(crate) use plugin::{
    active_for as active_plugin_sort, clear_all as clear_all_plugin_sorts,
    clear_plugin as clear_plugin_by_id, flush_deferred as flush_deferred_plugin_sorts,
    sync_all as sync_plugin_sorts,
};

/// The sort controls' state: the open menu, if any, per-tab plugin sort state, and the words.
pub(crate) struct Sort {
    open: Option<Open>,
    plugin: plugin::PluginSortState,
    labels: Labels,
}

/// The open menu: the column it sorts, the button it hangs from, and what it opened over.
struct Open {
    depth: usize,
    anchor: String,
    over: Option<Location>,
    /// The shown view's listing as it opened.
    view: Option<&'static str>,
    /// Frame clock when a disappearing row queued `tx.focus(SURFACE, false)`, so a same-frame
    /// follow-up poll does not misread the still-focused disappearing row as focus leaving.
    focusing_surface_at: Option<f64>,
}

/// The words, translated once: the language changes only on restart.
pub(crate) struct Labels {
    choose: String,
    sort_by: String,
    name_order: String,
    natural: String,
    alphabetical: String,
    case_sensitive: String,
    folders_first: String,
    hidden_last: String,
    make_default: String,
    reset: String,
    device_order_description: String,
    /// The fields' names, in [`menu::FIELDS`]' order.
    fields: Vec<String>,
}

impl Labels {
    fn translated() -> Self {
        Self {
            choose: tr("Choose sort field"),
            sort_by: tr("SORT BY"),
            name_order: tr("NAME ORDER"),
            natural: tr("Natural"),
            alphabetical: tr("Alphabetical"),
            case_sensitive: tr("Case-sensitive names"),
            folders_first: tr("Folders first"),
            hidden_last: tr("Hidden files last"),
            make_default: tr("Make default"),
            reset: tr("Reset to default sort"),
            device_order_description: tr(
                "Append photos as the device lists them; not necessarily chronological. Selecting this reloads the library.",
            ),
            fields: menu::FIELDS.iter().map(|(label, ..)| tr(label)).collect(),
        }
    }

    fn field(&self, key: SortKey) -> &str {
        menu::FIELDS
            .iter()
            .position(|(_, field, _)| *field == key)
            .map_or(&self.fields[0], |at| &self.fields[at])
    }
}

/// What opens the menu: the column and its button's key.
pub(crate) struct Opener {
    pub(crate) depth: usize,
    pub(crate) anchor: String,
}

pub(crate) fn toggle(app: &mut App, opener: Opener, tx: &mut Tx) {
    if app
        .sort
        .open
        .as_ref()
        .is_some_and(|open| open.anchor == opener.anchor)
    {
        close(app);
        return;
    }
    let view = shell::view_focus(app);
    let over = app.browser.location_at(opener.depth);
    app.sort.open = Some(Open {
        depth: opener.depth,
        anchor: opener.anchor,
        over,
        view,
        focusing_surface_at: None,
    });
    if let Some(first) = menu::stops(app).first() {
        tx.focus_when_shown(first.as_ref(), tx.by_keys());
    }
}

fn close(app: &mut App) {
    app.sort.open = None;
}

/// Whether the menu is open over the column at `depth`, for its button's pressed state.
fn open_at(app: &App, anchor: &str) -> bool {
    app.sort
        .open
        .as_ref()
        .is_some_and(|open| open.anchor == anchor)
}

impl Sort {
    /// Whether the sort menu currently holds focus.
    pub(crate) fn holds_focus(&self) -> bool {
        self.open.is_some()
    }

    pub(crate) fn clear_parked_plugin_sorts(&mut self) {
        self.plugin.clear_all();
    }

    pub(crate) fn remove_parked_plugin(&mut self, plugin_id: &str) -> bool {
        self.plugin.remove_plugin(plugin_id)
    }
}

pub(super) fn focus_surface(app: &mut App, tx: &mut Tx) {
    if let Some(open) = app.sort.open.as_mut() {
        open.focusing_surface_at = Some(tx.clock());
    }
    tx.focus(menu::SURFACE, false);
}

fn follow(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(open) = app.sort.open.as_ref() else {
        return false;
    };
    let focusing_surface = open.focusing_surface_at == Some(clock);
    let left = !focusing_surface
        && popover::focus_left(tx, &open.anchor, &menu::stops(app), &[menu::SURFACE]);
    let moved =
        shell::view_focus(app) != open.view || app.browser.location_at(open.depth) != open.over;
    if left || moved {
        close(app);
        return true;
    }
    false
}

/// The menu's surface, in the layer while it is open.
fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    menu::build(app, frame);
    None
}

impl Part for Sort {
    const PLACE: Place<App> = Place::Overlays(build);

    const COMMANDS: &'static [Action<App>] = keys::COMMANDS;

    fn new(_: &Setup<'_>) -> Self {
        Self {
            open: None,
            plugin: plugin::PluginSortState::default(),
            labels: Labels::translated(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, _, heard| match event {
            BrowserEvent::Reset => {
                heard.then(|app: &mut App, tx: &mut Tx| {
                    app.sort.plugin.clear_columns();
                    plugin::sync_all(app, false, tx)
                });
            }
            BrowserEvent::ColumnsTruncated { len, .. } => {
                let len = *len;
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    app.sort.plugin.prune_columns_from(len);
                    plugin::sync_all(app, false, tx)
                });
            }
            BrowserEvent::ColumnAdded { depth, .. } => {
                let depth = *depth;
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    app.sort.plugin.prune_columns_from(depth);
                    plugin::sync_all(app, false, tx)
                });
            }
            BrowserEvent::ColumnReloaded { .. }
            | BrowserEvent::ColumnsRelocated { .. }
            | BrowserEvent::SortingFinished { .. } => {
                heard.then(|app: &mut App, tx: &mut Tx| plugin::sync_all(app, true, tx));
            }
            _ => {}
        }))
    }

    fn switched(app: &mut App, tx: &mut Tx) {
        plugin::transfer_on_view_switch(app, tx);
    }

    fn tab_shown(app: &mut App, tx: &mut Tx) {
        plugin::sync_all(app, false, tx);
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        let followed = follow(app, clock, tx);
        let flushed = plugin::flush_deferred(app, tx);
        followed | flushed
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.sort.open.is_some().then_some(Holds::Popover)
    }
}

#[cfg(test)]
mod tests;
