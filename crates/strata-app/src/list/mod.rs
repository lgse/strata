// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::{
    collection::pointer::PointerIntent,
    context_menu::AnchorEdge,
    list_table::{ColumnLayout, ColumnWidths, ListTableLabels, ListTableState, MenuAt},
    scroll::{Autoscroll, AutoscrollPointer, Target},
};
use strata_core::{i18n::tr, util::DateFormat};
use strata_desktop::settings::Preferences;

use crate::{
    App,
    fills::Fills,
    plugins::ComposedColumn,
    single::{Made, Single},
    slots::Setup,
};

mod columns;
pub(crate) mod dates;
mod part;
mod thumbs;
pub(crate) mod view;

pub(crate) use columns::cell_texts;
pub(crate) use part::tick_active;

pub(crate) const VIEW: &str = "list";

pub(crate) fn origin_drag(app: &mut App, d: &mut rune::Drag, clears: bool, tx: &mut Tx) {
    let c = if app.filter.pane.shows() {
        view::results(app)
    } else {
        view::ticked(app)
    };
    c.origin_drag(app, (d, clears), tx);
}

pub(crate) fn use_chooser_widths(app: &mut App) {
    let settings = crate::shell::preferences(app);
    let plugins_config = app.plugins.service().plugins_config_snapshot();
    app.list.widths =
        columns::effective_widths(settings, true, &app.list.plugin_columns, &plugins_config);
}

/// Refreshes active plugin columns, effective layout, and effective widths for the List view.
pub(crate) fn sync_plugin_columns(app: &mut App) -> bool {
    let loc = app
        .list
        .single
        .pane
        .listing()
        .map(|listing| listing.location().clone())
        .or_else(|| app.browser.active_location());
    let next_cols = loc
        .as_ref()
        .map(|loc| app.plugins.columns_for_location(loc))
        .unwrap_or_default();
    let settings = crate::shell::preferences(app);
    let chooser = app.browser.is_chooser_mode();
    let plugins_config = app.plugins.service().plugins_config_snapshot();
    let next_layout = columns::effective_layout(settings, &next_cols, &plugins_config);
    let next_widths = columns::effective_widths(settings, chooser, &next_cols, &plugins_config);
    if app.list.plugin_columns == next_cols
        && app.list.layout == next_layout
        && app.list.widths == next_widths
    {
        return false;
    }
    app.list.plugin_columns = next_cols;
    app.list.layout = next_layout;
    app.list.widths = next_widths;
    app.list
        .fills
        .set_details(columns::fill_details(&app.list.layout));
    true
}

pub(crate) struct List {
    pub(crate) single: Single,
    table: ListTableState,
    autoscroll: Autoscroll,
    /// The columns shown, in order: the saved `list_column_order` and `list_hidden_columns`,
    /// merged with currently active plugin columns and `plugins.toml` overrides.
    layout: ColumnLayout,
    /// The column widths set by hand: the saved `browser_list_columns`, merged with plugin widths.
    widths: ColumnWidths,
    /// Currently active plugin columns for the shown directory (or last-active same-scope hint).
    plugin_columns: Vec<ComposedColumn>,
    headings: columns::Headings,
    /// The columns menu's and its button's words (`column_options.rs`, `list_pane.rs`).
    menu_labels: ListTableLabels,
    /// The metadata fills of the rows near the viewport, with a folder's item count.
    fills: Fills,
    date_format: DateFormat,
    /// Whether the saved date format is relative ("5m ago"), whose text moves with the clock.
    relative_dates: bool,
    /// When the relative dates read again.
    dates: dates::Dates,
    /// The rows' thumbnails, from the window's store.
    thumbs: thumbs::Thumbs,
}

impl List {
    fn with_setup(setup: &Setup<'_>) -> Self {
        let settings: &Preferences = setup.settings;
        let table = ListTableState::new();
        let autoscroll = Autoscroll::new();
        let mut single = Single::new(Made {
            key: VIEW,
            wrap_rows: false,
            left_leaves: true,
            described: tr("List view"),
            menu_at: AnchorEdge::Center,
            worn: setup.worn.clone(),
        });
        single.pane.parts_mut().1.controllers.pointer = Some(Box::new(
            AutoscrollPointer::new(
                Some(Box::new(PointerIntent::new())),
                autoscroll.clone(),
                VIEW,
                table.feed().clone(),
            )
            .sideways(Target::horizontal(
                format!("{VIEW}-scroll"),
                table.sideways_feed().clone(),
            )),
        ));
        let date_format = DateFormat::parse(&settings.date_format);
        let layout = columns::layout(settings);
        let fills = Fills::new(columns::fill_details(&layout));
        Self {
            single,
            table,
            autoscroll,
            layout,
            widths: columns::widths(settings),
            plugin_columns: Vec::new(),
            headings: columns::Headings::translated(),
            menu_labels: columns::menu_labels(),
            fills,
            date_format,
            relative_dates: date_format == DateFormat::Relative,
            dates: dates::Dates::default(),
            thumbs: thumbs::Thumbs::new(setup.later.clone()),
        }
    }

    pub(crate) fn autoscroll(&self) -> &Autoscroll {
        &self.autoscroll
    }

    pub(crate) fn viewport(&self) -> strata_components::contract::Rect {
        self.table.viewport()
    }

    #[cfg(test)]
    pub(crate) fn sync_columns(&mut self, settings: &Preferences, chooser: bool) {
        let empty = strata_desktop::settings::plugins::PluginsConfig::default();
        self.layout = columns::effective_layout(settings, &self.plugin_columns, &empty);
        self.widths = columns::effective_widths(settings, chooser, &self.plugin_columns, &empty);
        self.fills.set_details(columns::fill_details(&self.layout));
    }

    pub(crate) fn plugin_columns(&self) -> &[ComposedColumn] {
        &self.plugin_columns
    }

    pub(crate) fn sync_date_format(&mut self, format: DateFormat) {
        self.date_format = format;
        self.relative_dates = format == DateFormat::Relative;
    }

    pub(crate) fn is_relative_dates(&self) -> bool {
        self.relative_dates
    }

    pub(crate) fn cancel_thumbnails(&mut self, tickets: &[strata_components::thumbnails::Ticket]) {
        self.thumbs.cancel(tickets);
    }
}

pub(crate) fn locate_thumbnail(
    app: &App,
    id: strata_components::contract::EntryId,
) -> Option<(usize, usize)> {
    thumbs::locate(app, id)
}

pub(crate) fn customize_columns(app: &mut App, tx: &mut Tx) {
    let at = if app.filter.pane.shows() {
        MenuAt::Button
    } else {
        MenuAt::Headings(None)
    };
    view::table(app).open_columns_menu(app, at, Some((VIEW.to_owned(), true)), tx);
}

#[cfg(test)]
impl List {
    pub(crate) fn source(&self) -> &dyn strata_components::contract::EntrySource {
        self.single.pane.source()
    }
}

#[cfg(test)]
mod tests;
