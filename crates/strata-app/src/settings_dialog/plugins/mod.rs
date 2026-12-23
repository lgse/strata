// SPDX-License-Identifier: MIT

mod chips;
mod color_field;
mod fields;
mod general;
mod library;
mod list;
mod schema_form;
mod toolbar;

#[cfg(test)]
mod tests;

pub(super) use fields::{BadgeTone, badge_pill};

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use rune::{El, TextEdit, Tx};
use strata_components::controls::{
    color_picker::Srgba,
    number_field::{NumberFieldState, Range},
};
use strata_components::scroll::Bar;
use strata_core::i18n::tr;
use strata_core::model::Location;
use strata_fs::services::{ListenerGuard, io_error_message};
use strata_plugin_ir::PluginDescriptor;

use super::controls::{PageCtx, settings_bar};
use super::slider_field::SliderFieldState;
use crate::{
    App,
    error_dialog::{self, Error},
    plugins::{PluginChange, PluginService},
    slots::{Later, WeakLater},
};

pub(super) const GLOBAL_ENABLE_KEY: &str = "plugins-enabled";
pub(super) const PLUGINS_FOLDER_KEY: &str = "plugins-folder";
const DISCOVERY_RECHECK: Duration = Duration::from_millis(50);

type PluginChangeCallback = Rc<dyn Fn(PluginChange)>;
pub(super) type NumericCommitFn = Rc<dyn Fn(&mut App, f64)>;

pub(super) fn plugin_target_id(id: &str) -> String {
    format!("plugin:{id}")
}

pub(super) fn setting_target_id(plugin_id: &str, key: &str) -> String {
    format!("plugin-setting:{plugin_id}:{key}")
}

pub(super) fn plugin_id_from_target(target: &str) -> Option<&str> {
    if let Some(id) = target.strip_prefix("plugin:") {
        return (!id.is_empty()).then_some(id);
    }
    target
        .strip_prefix("plugin-setting:")
        .and_then(|rest| rest.split_once(':'))
        .map(|(id, _)| id)
        .filter(|id| !id.is_empty())
}

pub(super) struct PluginsPageState {
    later: Later<App>,
    observer: Option<ListenerGuard<PluginChangeCallback>>,
    library: library::LibraryState,
    /// The row that is open: a plugin on the disk or one the community list offers.
    pub(super) selected_id: Option<String>,
    collapsed_query: Option<String>,
    synced_plugin_id: Option<String>,
    synced_revision: (u64, u64),
    pub(super) text_edits: HashMap<String, TextEdit>,
    pub(super) string_list_drafts: HashMap<String, TextEdit>,
    pub(super) slider_fields: HashMap<String, SliderFieldState>,
    pub(super) number_fields: HashMap<String, NumberFieldState>,
    pub(super) numeric_commits: HashMap<String, NumericCommitFn>,
    color_pickers: HashMap<String, color_field::PluginColorState>,
    pub(super) recent_colors: Vec<Srgba>,
    pub(super) revealed_secrets: HashSet<String>,
    pub(super) open_choice_key: Option<String>,
    pub(super) choice_bar: Bar,
    pub(super) traceback_bar: Bar,
    pub(super) fallback_slider: SliderFieldState,
    pub(super) fallback_number: NumberFieldState,
    pub(super) fallback_text: TextEdit,
    fallback_color: color_field::PluginColorState,
}

impl PluginsPageState {
    pub(super) fn new(later: Later<App>) -> Self {
        let fallback_range = Range::new(0.0, 1.0, 1.0);
        Self {
            later,
            observer: None,
            library: library::LibraryState::default(),
            selected_id: None,
            collapsed_query: None,
            synced_plugin_id: None,
            synced_revision: (0, 0),
            text_edits: HashMap::new(),
            string_list_drafts: HashMap::new(),
            slider_fields: HashMap::new(),
            number_fields: HashMap::new(),
            numeric_commits: HashMap::new(),
            color_pickers: HashMap::new(),
            recent_colors: Vec::new(),
            revealed_secrets: HashSet::new(),
            open_choice_key: None,
            choice_bar: settings_bar(),
            traceback_bar: settings_bar(),
            fallback_slider: SliderFieldState::new(0.0, fallback_range, ""),
            fallback_number: NumberFieldState::new(0.0, fallback_range),
            fallback_text: TextEdit::default(),
            fallback_color: color_field::PluginColorState::fallback(),
        }
    }

    pub(super) fn is_observing(&self) -> bool {
        self.observer.is_some()
    }

    pub(super) fn popover_open(&self) -> bool {
        self.open_choice_key.is_some() || self.color_pickers.values().any(|c| c.picker.is_open())
    }

    pub(super) fn has_focused_field(&self) -> bool {
        self.library.query.focused
            || self.text_edits.values().any(|edit| edit.focused)
            || self.string_list_drafts.values().any(|edit| edit.focused)
            || self.slider_fields.values().any(SliderFieldState::focused)
            || self.number_fields.values().any(|nf| nf.edit().focused)
            || self
                .color_pickers
                .values()
                .any(|color| color.picker.edit().focused)
    }

    pub(super) fn hold_fields(&mut self, held: bool) {
        for field in self.slider_fields.values_mut() {
            field.hold(held);
        }
        for field in self.number_fields.values_mut() {
            field.hold(held);
        }
        for color in self.color_pickers.values_mut() {
            color.picker.hold(held);
        }
    }

    pub(super) fn release_bars(&self) {
        self.choice_bar.release();
        self.traceback_bar.release();
    }

    pub(super) fn close_color_popovers(&mut self) {
        for color in self.color_pickers.values_mut() {
            color.picker.dismiss();
            color.opening_raw = None;
        }
    }

    pub(super) fn close_popovers(&mut self) {
        self.open_choice_key = None;
        self.choice_bar.release();
        self.close_color_popovers();
    }

    pub(super) fn prune_transient_fields(&mut self) {
        self.text_edits.clear();
        self.string_list_drafts.clear();
        self.slider_fields.clear();
        self.number_fields.clear();
        self.numeric_commits.clear();
        self.color_pickers.clear();
        self.revealed_secrets.clear();
        self.synced_plugin_id = None;
        self.close_popovers();
        self.traceback_bar.release();
    }

    pub(super) fn closed(&mut self) {
        self.observer = None;
        self.library.closed();
        self.selected_id = None;
        self.collapsed_query = None;
        self.synced_plugin_id = None;
        self.synced_revision = (0, 0);
        self.prune_transient_fields();
    }
}

pub(super) fn ensure_observing(app: &mut App) {
    if !app.settings_dialog.plugins.is_observing() {
        let service = crate::plugins::service(app);
        let weak = app.settings_dialog.plugins.later.downgrade();
        if !service.discovered() {
            refresh_once_discovered(Rc::clone(&service), weak.clone());
        }
        let guard = service.observe(Rc::new(move |_| refresh_page(&weak)));
        app.settings_dialog.plugins.observer = Some(guard);
        super::extras::refresh_installed(app);
    }
    sync_selected_plugin_state(app);
}

fn refresh_page(page: &WeakLater<App>) {
    if let Some(later) = page.upgrade() {
        later.then(|app, _| {
            if !app.settings_dialog.is_open() {
                return false;
            }
            super::sync_search_index(app);
            sync_selected_plugin_state(app);
            true
        });
        crate::host::queues::wake_pending();
    }
}

/// A worker with no plugin of its kind reports nothing when its first discovery is done, so a
/// page opened before that looks again itself, until the list it shows is the whole one.
fn refresh_once_discovered(service: Rc<PluginService>, page: WeakLater<App>) {
    glib::timeout_add_local(DISCOVERY_RECHECK, move || {
        if page.is_live() && !service.discovered() {
            return glib::ControlFlow::Continue;
        }
        refresh_page(&page);
        glib::ControlFlow::Break
    });
}

pub(super) fn select_plugin(app: &mut App, plugin_id: &str) {
    let state = &mut app.settings_dialog.plugins;
    state.collapsed_query = None;
    state.selected_id = Some(plugin_id.to_owned());
    sync_selected_plugin_state(app);
}

pub(super) fn reveal_plugin(app: &mut App, plugin_id: &str, tx: &mut Tx) {
    reveal_row(app, plugin_id, list::trigger_key(plugin_id), tx);
}

/// Opens the row of `plugin_id`, whose disclosure is `trigger`, and brings it into view.
fn reveal_row(app: &mut App, plugin_id: &str, trigger: String, tx: &mut Tx) {
    select_plugin(app, plugin_id);
    // Collapsing a long drawer above this one can move the trigger offscreen.
    tx.scroll_into_view_in(super::controls::PAGE_SCROLL, list::SUMMARY_KEY);
    tx.scroll_into_view_in(super::controls::PAGE_SCROLL, trigger);
}

fn collapse_plugin(app: &mut App) {
    let dialog = &mut app.settings_dialog;
    dialog.plugins.selected_id = None;
    // Live search opens its first match. Respect a manual collapse until the query changes.
    dialog.plugins.collapsed_query = dialog
        .search
        .searching()
        .then(|| dialog.search.query().to_owned());
    sync_selected_plugin_state(app);
}

pub(super) fn close_open_popover(app: &mut App, restore_focus: bool, tx: &mut Tx) -> bool {
    if color_field::close_open_picker(app, restore_focus, tx) {
        return true;
    }
    let Some(id) = app.settings_dialog.plugins.open_choice_key.take() else {
        return false;
    };
    app.settings_dialog.plugins.choice_bar.release();
    if restore_focus {
        tx.focus(fields::choice_toggle_key(&id), true);
    }
    true
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    let mut commits: Vec<(NumericCommitFn, f64)> = Vec::new();
    {
        let state = &mut app.settings_dialog.plugins;
        for (key, slider) in &mut state.slider_fields {
            if let Some(outcome) = slider.poll_blur() {
                changed = true;
                if let Some(value) = outcome
                    && let Some(commit) = state.numeric_commits.get(key).cloned()
                {
                    commits.push((commit, value));
                }
            }
        }
        for (key, number) in &mut state.number_fields {
            if let Some(outcome) = number.poll_blur() {
                changed = true;
                if let Some(value) = outcome
                    && let Some(commit) = state.numeric_commits.get(key).cloned()
                {
                    commits.push((commit, value));
                }
            }
        }
    }
    for (commit, value) in commits {
        commit(app, value);
    }
    changed |= color_field::poll_pickers(app, tx);
    if app.settings_dialog.page == super::PageId::Plugins {
        changed |= sync_selected_plugin_state(app);
    }
    changed
}

pub(super) fn open_plugins_folder(app: &mut App) {
    let dir = crate::plugins::service(app).plugins_dir();
    if let Err(err) = std::fs::create_dir_all(&dir) {
        error_dialog::show(
            app,
            Error::new(tr("Unable to open plugins folder"), io_error_message(&err)),
        );
        return;
    }
    super::close_settings(app);
    app.open(Location::local(dir));
}

pub(super) fn sync_selected_plugin_state(app: &mut App) -> bool {
    let dialog = &mut app.settings_dialog;
    if dialog.plugins.collapsed_query.as_deref() != Some(dialog.search.query()) {
        dialog.plugins.collapsed_query = None;
    }
    let service = crate::plugins::service(app);
    let rev = service.ui_revision();
    let descriptors = service.effective_descriptors();
    if service.discovered() {
        app.settings_dialog.plugins.library.lead_with(&descriptors);
    }
    let active_id = resolve_rows(app, &descriptors).open.map(str::to_owned);
    let active = active_id
        .as_deref()
        .and_then(|id| descriptors.iter().find(|desc| desc.manifest.id == id));
    let active_id = active.map(|desc| desc.manifest.id.clone());
    let active_changed = app.settings_dialog.plugins.synced_plugin_id != active_id;
    let rev_changed = app.settings_dialog.plugins.synced_revision != rev;
    if !active_changed && !rev_changed {
        return false;
    }
    if active_changed {
        app.settings_dialog.plugins.prune_transient_fields();
        app.settings_dialog.plugins.synced_plugin_id = active_id;
    }
    app.settings_dialog.plugins.synced_revision = rev;
    match active {
        Some(desc) => fields::sync_schema_fields(&mut app.settings_dialog.plugins, &app.look, desc),
        None => app.settings_dialog.plugins.prune_transient_fields(),
    }
    true
}

fn plugin_matches_search(
    app: &App,
    search: &strata_components::controls::settings_search::SettingsSearch<App>,
    desc: &PluginDescriptor,
) -> bool {
    if search.shows_row(app, &plugin_target_id(&desc.manifest.id)) {
        return true;
    }
    desc.manifest
        .settings_schema
        .iter()
        .any(|field| search.shows_row(app, &setting_target_id(&desc.manifest.id, &field.key)))
}

/// The rows the page lists and the one that is open.
struct Rows<'a> {
    shown: library::Shown<'a>,
    open: Option<&'a str>,
}

/// A search of all of Settings lists the plugins on the disk that it matches and opens the
/// first. Without one, the page's own search field and filters decide.
fn resolve_rows<'a>(app: &'a App, descriptors: &'a [PluginDescriptor]) -> Rows<'a> {
    let plugins = &app.settings_dialog.plugins;
    let searching = app.settings_dialog.search.searching();
    let mut shown = library::shown(app, descriptors, searching);
    if searching {
        let search = super::controls::search_handle();
        shown.rows.retain(|row| match row.item {
            library::Item::Installed(desc) => plugin_matches_search(app, &search, desc),
            library::Item::Offered(_) => false,
        });
    }
    let selected = plugins.selected_id.as_deref();
    let open = selected
        .and_then(|selected| shown.rows.iter().find(|row| row.id == selected))
        .or_else(|| {
            let first = shown.rows.first();
            first.filter(|_| searching && plugins.collapsed_query.is_none())
        })
        .map(|row| row.id);
    Rows { shown, open }
}

pub(super) fn build(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Vec<El> {
    let service = crate::plugins::service(ctx.app);
    let descriptors = service.effective_descriptors();
    let Rows { shown, open } = resolve_rows(ctx.app, &descriptors);

    let mut items = general::build(ctx);
    if !ctx.app.settings_dialog.search.searching() {
        items.push(toolbar::build(ctx, &shown));
    }
    items.extend(list::build_list(ctx, &shown, open, menu_layer));
    items
}

/// Where the keyboard goes after the community list changed a plugin: to its row, which is
/// one the list offers again after a removal, when the page still shows those.
pub(super) fn focus_after_change(app: &App, id: &str, removed: bool) -> String {
    if !removed {
        return list::trigger_key(id);
    }
    let offered = super::extras::plugin_listing(app, id).is_some();
    if offered && app.settings_dialog.plugins.library.status == super::library::Status::All {
        list::offered_trigger_key(id)
    } else {
        super::extras::BROWSE_KEY.to_owned()
    }
}
