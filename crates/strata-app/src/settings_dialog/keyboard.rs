// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::rc::Rc;

use rune::{El, TextEdit, Tx, col, row, text};
use strata_components::controls::settings_search::SettingsSearch;
use strata_core::i18n::tr;
use strata_desktop::keys::{Active, Command, Keymap, Map, conflicts::Policy};
use strata_fs::services::ActionCatalog;

use super::{
    controls::{
        PageCtx, SearchField, action_surface, form_button, group_card, search_field,
        segmented_toggles,
    },
    responsive::ResponsiveLayout,
    search_index::KEYBOARD_SHORTCUTS,
};
use crate::{App, buttons, shell};

mod capture;
mod messages;
mod names;
pub(super) mod reset_all;
mod rows;
mod sections;
#[cfg(test)]
mod tests;

pub(super) use capture::is_capturing;
pub(super) use names::search_targets;
#[cfg(test)]
pub(super) use names::target_id;
pub(super) use reset_all::build_dialog as build_reset_all_dialog;

const SEARCH_KEY: &str = "settings-keymap-search";
const RESET_ALL_KEY: &str = "settings-keymap-reset-all";
const MAPS_KEY: &str = "settings-keymap-maps";

pub(crate) struct KeyboardState {
    /// Whether the page has shown yet, which sets the table it shows first.
    built: bool,
    shown: Map,
    pub(super) query: TextEdit,
    capture: Option<capture::Capturing>,
    confirm: Option<Map>,
    /// The Settings-wide search `(query, revision)` we already followed across tables.
    followed_search: Option<(String, u64)>,
}

impl Default for KeyboardState {
    fn default() -> Self {
        Self {
            built: false,
            shown: Map::Default,
            query: TextEdit::default(),
            capture: None,
            confirm: None,
            followed_search: None,
        }
    }
}

impl KeyboardState {
    /// The first time the page shows, it shows the table of the mode in force.
    pub(super) fn build_once(&mut self, tenxer_mode: bool) {
        if !self.built {
            self.built = true;
            self.shown = if tenxer_mode {
                Map::Tenxer
            } else {
                Map::Default
            };
        }
    }

    /// Settings closed: a capture and Reset all's confirmation end with it, and the rest stays.
    pub(super) fn closed(&mut self) {
        self.capture = None;
        self.confirm = None;
        self.query.focused = false;
        self.followed_search = None;
    }

    pub(super) fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    pub(super) fn end_capture(&mut self) {
        self.capture = None;
    }
}

type Section = (&'static str, Vec<Command>);

/// What every row of the shown table reads.
pub(super) struct Page<'a> {
    pub(super) ctx: PageCtx<'a>,
    pub(super) app: &'a App,
    pub(super) layout: ResponsiveLayout,
    pub(super) keymap: Rc<Keymap>,
    pub(super) policy: Policy,
    pub(super) catalog: Option<Rc<ActionCatalog>>,
    query: String,
}

impl<'a> Page<'a> {
    pub(super) fn of(ctx: PageCtx<'a>) -> Self {
        let app = ctx.app;
        Self {
            ctx,
            app,
            layout: ctx.layout,
            keymap: shell::live_keys(app).keymap(),
            policy: policy(app),
            catalog: app.custom_actions.catalog(),
            query: app
                .settings_dialog
                .keyboard
                .query
                .text
                .trim()
                .to_lowercase(),
        }
    }

    fn matches(&self, command: Command) -> bool {
        self.ctx
            .search
            .shows_row(self.app, &names::target_id(command))
            && names::search_names(command, self.catalog.as_deref()).contains(&self.query)
    }

    /// The sections and the rows the keybind search leaves under each.
    fn filtered(&self, sections: &[Section]) -> Vec<Section> {
        sections
            .iter()
            .map(|(title, commands)| {
                let shown = commands.iter().copied().filter(|c| self.matches(*c));
                (*title, shown.collect::<Vec<_>>())
            })
            .filter(|(_, commands)| !commands.is_empty())
            .collect()
    }
}

pub(super) fn policy(app: &App) -> Policy {
    Policy {
        type_to_search: shell::preferences(app).type_to_search,
    }
}

/// Ensures the shared custom-action registry is initialized and observed when
/// Keyboard is shown, then follows any active Settings-wide search.
pub(super) fn on_shown(app: &mut App, force_follow_search: bool) {
    super::actions::ensure_observing(app);
    let _ = crate::custom_actions::shared_registry(app);
    follow_search(app, force_follow_search);
}

/// Switches to the other keymap table when Settings-wide search leaves no rows
/// in the shown table while matching at least one in the hidden table.
pub(super) fn follow_search(app: &mut App, force: bool) -> bool {
    if !app.settings_dialog.search.searching() {
        app.settings_dialog.keyboard.followed_search = None;
        return false;
    }
    if app.settings_dialog.page != super::PageId::Keyboard {
        return false;
    }
    let search = super::controls::search_handle();
    let stamp = (
        app.settings_dialog.search.query().to_owned(),
        app.settings_dialog.index.revision,
    );
    if !force && app.settings_dialog.keyboard.followed_search.as_ref() == Some(&stamp) {
        return false;
    }
    app.settings_dialog.keyboard.followed_search = Some(stamp);
    let shown = app.settings_dialog.keyboard.shown;
    let other = match shown {
        Map::Default => Map::Tenxer,
        Map::Tenxer => Map::Default,
    };
    if !has_search_match(app, &search, shown) && has_search_match(app, &search, other) {
        show(app, other);
        return true;
    }
    false
}

fn has_search_match(app: &App, search: &SettingsSearch<App>, map: Map) -> bool {
    sections::sections(map)
        .into_iter()
        .flat_map(|(_, commands)| commands)
        .any(|command| search.shows_row(app, &names::target_id(command)))
}

pub(super) fn build(ctx: PageCtx<'_>) -> Vec<El> {
    let app = ctx.app;
    if !ctx.search.shows_row(app, KEYBOARD_SHORTCUTS) {
        return Vec::new();
    }
    let page = Page::of(ctx);
    let shown = app.settings_dialog.keyboard.shown;
    let all = sections::sections(shown);
    let tables = page.filtered(&all);
    let overridden = all
        .iter()
        .flat_map(|(_, commands)| commands)
        .any(|command| page.keymap.overrides(shown, *command));
    let mut content = vec![controls(&page, tables.is_empty(), overridden)];
    let findings = rows::audit(&page, shown);
    for (index, (title, commands)) in tables.into_iter().enumerate() {
        content.push(heading(app, title, index == 0));
        let rows = commands
            .into_iter()
            .map(|command| {
                let found = findings.get(&command).map_or(&[][..], Vec::as_slice);
                let row_el = rows::command_row(&page, shown, command, found);
                ctx.search
                    .row(app, &app.look, &names::target_id(command), row_el)
            })
            .collect();
        content.extend(group_card(&app.look, rows));
    }
    content
}

/// The first heading sits right under the page's controls.
fn heading(app: &App, title: &str, first: bool) -> El {
    let look = &app.look;
    text(tr(title))
        .font(fonts::heading(look))
        .color(look.kit.c.text_muted)
        .px(4.0)
        .pt(if first { 0.0 } else { 30.0 })
        .pb(10.0)
}

fn controls(page: &Page<'_>, no_match: bool, overridden: bool) -> El {
    let app = page.app;
    let look = &app.look;
    let toolbar = if page.layout.narrow_controls {
        col()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(map_switcher(app).w_full().min_w(0.0))
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .child(reset_all_button(app, overridden)),
            )
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .items_center()
            .child(map_switcher(app))
            .child(col().grow(1.0))
            .child(reset_all_button(app, overridden))
    };
    let mut controls = col()
        .w_full()
        .gap(12.0)
        .pb(24.0)
        .child(toolbar)
        .child(keybind_search(app));
    if no_match {
        controls = controls.child(
            text(tr("No matching shortcuts"))
                .font(fonts::description(look))
                .color(look.kit.c.text_muted),
        );
    }
    controls
}

pub(super) fn map_segment_key(map: Map) -> String {
    let idx = match map {
        Map::Default => 0,
        Map::Tenxer => 1,
    };
    format!("{MAPS_KEY}-{idx}")
}

fn map_switcher(app: &App) -> El {
    let shown = app.settings_dialog.keyboard.shown;
    let choice = |label: &str, map: Map| -> super::controls::SegmentChoice {
        (
            tr(label),
            shown == map,
            Rc::new(move |app: &mut App, _: &mut Tx| show(app, map)),
        )
    };
    segmented_toggles(
        &app.look,
        MAPS_KEY,
        None,
        vec![
            choice("Default", Map::Default),
            choice("10xer mode", Map::Tenxer),
        ],
    )
}

fn reset_all_button(app: &App, overridden: bool) -> El {
    let button = form_button(tr("Reset all"))
        .disabled(!overridden)
        .on_press(reset_all::ask)
        .build(&app.look.kit)
        .description(tr(
            "Restore the shipped keys of every action in the shown mode.",
        ));
    let button = action_surface(&app.look, button)
        .h(fonts::text(&app.look).line_height + 15.0)
        .px(10.0);
    buttons::on_return(RESET_ALL_KEY, button)
}

fn keybind_search(app: &App) -> El {
    search_field(
        app,
        SearchField {
            key: SEARCH_KEY,
            clear_key: "settings-keymap-search-clear",
            label: tr("Search keybinds"),
            edit: |app| &app.settings_dialog.keyboard.query,
            edit_mut: |app| &mut app.settings_dialog.keyboard.query,
            width: None,
        },
    )
}

/// Shows `map`'s table, ending any capture.
fn show(app: &mut App, map: Map) {
    let state = &mut app.settings_dialog.keyboard;
    state.end_capture();
    state.shown = map;
}

/// The page's turn: a capture whose button lost the keyboard ends.
pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    capture::follow_focus(app, tx)
}
