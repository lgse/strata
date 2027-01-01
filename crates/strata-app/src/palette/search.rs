// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rune::{Chord, Tx};
use strata_components::{
    contract::ThumbKey,
    media_player::time as media_time,
    search_palette::{
        Answer, Hint, IdleText, PaletteItem, PaletteMode, PaletteProvider, PaletteQuery,
    },
};
use strata_core::{
    i18n::{count, tr},
    model::Location,
};
use strata_desktop::{
    keys::{
        Command, Keys, Map,
        bindings::{DOWN, NEXT_SEARCH_SOURCE, OPEN_CONTAINING_FOLDER, PREVIOUS_SEARCH_SOURCE, UP},
        shown,
    },
    settings::Preferences,
};
use strata_fs::services::{SearchItem, SearchLimits, is_uri_path};
use strata_kit::icons::IconName;
use strata_plugin_ir::{SearchResult, SearchTarget};

use crate::{
    App,
    filter::{
        limits,
        session::{Batch, Input, Scope},
    },
    location::labels::with_keys,
    plugins::{SearchOutcome, SearchProviderInfo},
    shell,
    slots::{SavedGlyph, path_customization},
};

/// Ctrl+K's mode over `roots` ([`super::roots`]), in the catalogs' words.
pub(super) fn mode(snapshot: &Snapshot, chooser: bool, active: &str) -> PaletteMode {
    let roots = snapshot.roots();
    let locations: Vec<String> = roots
        .iter()
        .map(|root| root.display().to_string())
        .collect();
    let remote = roots
        .first()
        .filter(|root| is_uri_path(root))
        .map(|root| Location::uri(root.to_string_lossy()));
    let providers = sources(snapshot);
    let active_provider = providers
        .iter()
        .position(|provider| provider.id == active)
        .unwrap_or(0);
    let switchable = providers.len() > 1 && !chooser;
    let prompt = tr("Search files and folders…");
    let no_results = tr("No matching files or folders");
    PaletteMode {
        title: prompt.clone(),
        field_label: prompt.clone(),
        placeholder: prompt,
        description: Some(scope_description(remote.as_ref(), &locations)),
        list_label: tr("Search results"),
        idle: Some(match active_provider {
            0 => idle_text(remote.is_some()),
            index => provider_idle_text(&providers[index].label),
        }),
        searching: tr("Searching…"),
        no_results: no_results.clone(),
        no_results_empty: no_results,
        // A provider runs the query itself: nothing is indexed.
        busy: match active_provider {
            0 => tr("Indexing files…"),
            _ => tr("Searching…"),
        },
        partial: tr("Partial results"),
        hints: hints_with_switch(chooser, switchable),
        count: items,
        providers,
        active_provider,
        provider_label: if switchable {
            tr("Search source")
        } else {
            String::new()
        },
        snippets: active_provider != 0,
        ..PaletteMode::search(&locations)
    }
}

/// The built-in name search, then each provider the snapshot lists.
fn sources(snapshot: &Snapshot) -> Vec<PaletteProvider> {
    let mut providers = vec![PaletteProvider {
        id: String::new(),
        label: tr("Name search"),
    }];
    providers.extend(snapshot.providers.iter().map(|provider| PaletteProvider {
        id: provider.id.clone(),
        label: provider.label.clone(),
    }));
    providers
}

fn scope_description(remote: Option<&Location>, locations: &[String]) -> String {
    match remote {
        // `display_path` redacts credentials.
        Some(location) => rust_i18n::t!(
            "Search locations:\n%{locations}",
            locations = location.display_path()
        )
        .into_owned(),
        None => rust_i18n::t!(
            "Search locations:\n%{locations}\nGVfs remote shares are not included.",
            locations = locations.join("\n")
        )
        .into_owned(),
    }
}

fn idle_text(remote: bool) -> IdleText {
    if remote {
        let text = tr("Type to search this remote location");
        return IdleText {
            cleared: text.clone(),
            first: text,
        };
    }
    IdleText {
        first: tr("Type to search Home and mounted drives"),
        cleared: tr(
            "Type to search Home and mounted drives\nFuzzy matching · try a name or path fragment",
        ),
    }
}

/// A provider searches its own sources: say which one answers.
fn provider_idle_text(provider: &str) -> IdleText {
    let first = rust_i18n::t!("Type to search with %{provider}", provider = provider).into_owned();
    let from = rust_i18n::t!(
        "Results come from the %{provider} plugin",
        provider = provider
    );
    IdleText {
        cleared: format!("{first}\n{from}"),
        first,
    }
}

pub(super) fn source_keys(app: &App) -> (Vec<Chord>, Vec<Chord>) {
    let _ = shell::live_keys(app);
    let map = Map::active();
    let chords = |command: Command| {
        command
            .bindings_in(map)
            .into_iter()
            .filter_map(crate::shortcuts::binding_chord)
            .collect()
    };
    (chords(NEXT_SEARCH_SOURCE), chords(PREVIOUS_SEARCH_SOURCE))
}

pub(super) fn items(n: usize) -> String {
    count("items", n)
}

/// `search_footer`: the arrows, Enter, and the key for a result's folder.
pub(super) fn hints(chooser: bool) -> Vec<Hint> {
    hints_with_switch(chooser, false)
}

fn hints_with_switch(chooser: bool, switchable: bool) -> Vec<Hint> {
    let enter = if chooser { tr("select") } else { tr("open") };
    let mut hints = vec![
        Hint::text(with_keys(
            "%{keys}  navigate",
            None,
            Keys::Any(shown![UP.alternate(0), DOWN.alternate(0)]),
        )),
        Hint::icon(IconName::Enter, enter),
        Hint::icon(
            IconName::FolderOpen,
            with_keys(
                "%{keys}  open containing folder",
                None,
                Keys::One(OPEN_CONTAINING_FOLDER.shown()),
            ),
        ),
    ];
    if switchable {
        hints.push(Hint::text(with_keys(
            "%{keys}  switch source",
            None,
            Keys::Any(shown![NEXT_SEARCH_SOURCE, PREVIOUS_SEARCH_SOURCE]),
        )));
    }
    hints
}

/// Search scope, visibility, and limits snapshotted when Ctrl+K opens.
#[derive(Clone, Debug, Default)]
pub(super) struct Snapshot {
    roots: Vec<PathBuf>,
    exclusions: Vec<String>,
    show_hidden: bool,
    limits: SearchLimits,
    providers: Vec<SearchProviderInfo>,
    /// What `providers` was read at: the plugin service's revisions and global switch.
    providers_read: ((u64, u64), bool),
}

impl Snapshot {
    pub(super) fn capture(app: &App) -> Self {
        let preferences = shell::preferences(app);
        let active = app.browser.active_location();
        let chooser = app.browser.is_chooser_mode();
        let plugins = crate::plugins::service(app);
        Self {
            roots: super::roots::remote_root(active.as_ref())
                .map(|root| vec![root])
                .unwrap_or_else(super::roots::global_search_roots),
            exclusions: preferences.search_exclusions.clone(),
            show_hidden: app.browser.preferences().show_hidden,
            limits: limits(preferences),
            providers: if chooser {
                Vec::new()
            } else {
                plugins.search_providers("")
            },
            providers_read: (plugins.ui_revision(), plugins.globally_enabled()),
        }
    }

    pub(super) fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    fn input(&self) -> Input {
        Input {
            scope: Scope::Trees {
                roots: self.roots.clone(),
                exclusions: self.exclusions.clone(),
            },
            show_hidden: self.show_hidden,
        }
    }

    #[cfg(test)]
    pub(super) fn with_roots(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            ..Self::default()
        }
    }
}

pub(super) fn asked(app: &mut App, query: &PaletteQuery, tx: &mut Tx) {
    app.palette.asked = query.generation;
    let text = query.text.trim().to_owned();
    if !app.palette.provider.is_empty() {
        asked_provider(app, &text, query.generation, tx);
        return;
    }
    let input = app.palette.search.input();
    let limits = app.palette.search.limits;
    let later = app.palette.later.clone();
    let deliver = move |batch: Batch| {
        later.then(move |app: &mut App, tx: &mut Tx| delivered(app, batch, tx));
    };
    if text.is_empty() {
        super::thumbs::clear(app);
        app.palette.session.prepare(input, limits, deliver);
        app.palette.session.expect("");
        return;
    }
    app.palette.session.update(input, &text, limits, deliver);
}

/// The user asked for the search source `id`: switch and re-run the current query. A source
/// that has gone since the palette last looked falls back to name search.
pub(super) fn provider_changed(app: &mut App, id: &str, tx: &mut Tx) {
    reload_providers(app);
    let id = if offered(app, id) { id } else { "" };
    switch_source(app, id, tx);
}

/// The plugins changed while the palette is open: list the sources again, and fall back to
/// name search if the active one went away.
pub(super) fn providers_changed(app: &mut App, tx: &mut Tx) -> bool {
    if !app.palette.state.is_open() || super::jump::is_open(app) || !reload_providers(app) {
        return false;
    }
    let active = app.palette.provider.clone();
    let id = if offered(app, &active) {
        active
    } else {
        String::new()
    };
    switch_source(app, &id, tx);
    true
}

fn offered(app: &App, id: &str) -> bool {
    id.is_empty() || app.palette.search.providers.iter().any(|p| p.id == id)
}

/// Reads the search providers again if the plugins changed; whether the list did.
fn reload_providers(app: &mut App) -> bool {
    if app.browser.is_chooser_mode() {
        return false;
    }
    let plugins = crate::plugins::service(app);
    let read = (plugins.ui_revision(), plugins.globally_enabled());
    let snapshot = &mut app.palette.search;
    if snapshot.providers_read == read {
        return false;
    }
    snapshot.providers_read = read;
    let providers = plugins.search_providers(&app.palette.provider);
    if snapshot.providers == providers {
        return false;
    }
    snapshot.providers = providers;
    true
}

fn switch_source(app: &mut App, id: &str, tx: &mut Tx) {
    app.palette.provider = id.to_owned();
    app.palette.session.cancel();
    app.palette.found.clear();
    app.palette.provider_found.clear();
    super::thumbs::clear(app);
    let mode = mode(
        &app.palette.search,
        app.browser.is_chooser_mode(),
        &app.palette.provider,
    );
    let polled = app.palette.state.set_mode(mode);
    super::route(app, polled, tx);
}

/// Asks the active provider; the rows shown keep their results until its answer replaces them.
fn asked_provider(app: &mut App, text: &str, generation: u64, tx: &mut Tx) {
    super::thumbs::clear(app);
    if text.is_empty() {
        // Nothing to ask: the idle text shows, and the spinner stops.
        app.palette.provider_found.clear();
        let _ = app
            .palette
            .state
            .deliver(Answer::new(generation, Vec::new()).done(), tx);
        return;
    }
    let plugin_id = app.palette.provider.clone();
    let later = app.palette.later.clone();
    let callback = move |outcome: SearchOutcome| {
        let plugin_id = plugin_id.clone();
        later.then(move |app: &mut App, tx: &mut Tx| {
            provider_delivered(app, &plugin_id, generation, outcome, tx)
        });
    };
    let requester = shell::window_id(app);
    crate::plugins::service(app).request_search(requester, &app.palette.provider, text, callback);
}

fn provider_delivered(
    app: &mut App,
    plugin_id: &str,
    generation: u64,
    outcome: SearchOutcome,
    tx: &mut Tx,
) -> bool {
    if !app.palette.state.is_open()
        || app.palette.provider != plugin_id
        || app.palette.asked != generation
    {
        return false;
    }
    let response = match outcome {
        SearchOutcome::Results(response) => response,
        // A cancelled query of the current generation still ends, with nothing found.
        SearchOutcome::Cancelled => Default::default(),
        SearchOutcome::Failed(message) => {
            let text =
                rust_i18n::t!("Search provider failed: %{message}", message = message).into_owned();
            let _ = app.palette.state.fail(generation, text);
            return true;
        }
        SearchOutcome::Unavailable => {
            let text = rust_i18n::t!("The search provider is not available").into_owned();
            let _ = app.palette.state.fail(generation, text);
            return true;
        }
    };
    let found = response.results;
    let items = {
        let preferences = shell::preferences(app);
        found
            .iter()
            .enumerate()
            .map(|(index, item)| provider_item(index, item, preferences))
            .collect()
    };
    app.palette.provider_found = found
        .into_iter()
        .enumerate()
        .map(|(index, item)| (provider_id(index, &item), item))
        .collect();
    let answer = Answer::new(generation, items).done();
    let changed = app.palette.state.deliver(answer, tx).changed;
    if changed {
        tx.wake_after(Duration::ZERO);
    }
    changed
}

/// A batch for the query the field holds: every result so far, done once the index is read.
fn delivered(app: &mut App, batch: Batch, tx: &mut Tx) -> bool {
    if !app.palette.state.is_open() || batch.generation != app.palette.session.generation() {
        return false;
    }
    let (found, extended) = if app.browser.is_chooser_mode() {
        crate::filter::eligible_results(&app.browser, &app.palette.session, &batch)
    } else {
        (batch.items, false)
    };
    let generation = app.palette.asked;
    app.palette.found = found.iter().map(|item| (id(item), item.clone())).collect();
    super::thumbs::replace(app, &found, generation);
    let preferences = shell::preferences(app);
    let items = found
        .iter()
        .enumerate()
        .map(|(index, found)| {
            item_with_thumb(found, app.palette.thumbs.thumbnail_at(index), preferences)
        })
        .collect();
    let palette = &mut app.palette;
    let mut answer = Answer::new(palette.asked, items);
    if !batch.indexing && !extended {
        answer = answer.done();
    }
    if batch.coverage.is_partial() {
        answer = answer.partial(batch.coverage.message());
    }
    let changed = palette.state.deliver(answer, tx).changed;
    if changed {
        tx.wake_after(Duration::ZERO);
    }
    changed
}

pub(super) fn id(item: &SearchItem) -> String {
    item.path.to_string_lossy().into_owned()
}

/// `result_row`: the name over the full path, which names the row; no characters marked.
pub(super) fn item(found: &SearchItem, preferences: &Preferences) -> PaletteItem {
    item_with_thumb(found, None, preferences)
}

/// A provider result's row id: its place in the answer, then its path, since one file can match
/// more than once.
fn provider_id(index: usize, found: &SearchResult) -> String {
    format!("{index}:{}", found.path)
}

/// A search provider's result: the file name over its path and optional location, with its
/// optional snippet.
fn provider_item(index: usize, found: &SearchResult, preferences: &Preferences) -> PaletteItem {
    let path = Path::new(&found.path);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| found.path.clone());
    let icon = match found.is_directory {
        true => IconName::Folder,
        false => IconName::File,
    };
    let icon_key = match found.is_directory {
        true => crate::entry_icon::FOLDER,
        false => crate::entry_icon::icon_for_name(&name),
    };
    let (color, glyph) = path_customization(preferences, path);
    let location = found
        .location
        .as_deref()
        .filter(|location| !location.is_empty())
        .map(str::to_owned)
        .or_else(|| found.target.map(target_text));
    let detail = match location {
        Some(location) => format!("{}  ·  {}", found.path, location),
        None => found.path.clone(),
    };
    let icon_category = (!found.is_directory)
        .then(|| crate::entry_icon::category_for_name(&name))
        .flatten();
    let built = PaletteItem::new(provider_id(index, found), name, detail)
        .icon(icon)
        .icon_key(icon_key)
        .maybe_icon_category(icon_category)
        .maybe_color(color)
        .maybe_glyph(glyph.map(SavedGlyph::into_owned_glyph));
    match found.snippet.as_ref() {
        Some(snippet) => built.snippet(snippet.clone()),
        None => built,
    }
}

fn target_text(target: SearchTarget) -> String {
    match target {
        SearchTarget::Page { page } => rust_i18n::t!("page %{page}", page = page).into_owned(),
        SearchTarget::Line { line, .. } => rust_i18n::t!("line %{line}", line = line).into_owned(),
        SearchTarget::Time { time } => media_time::clock(Duration::from_secs_f64(time.max(0.0))),
    }
}

fn item_with_thumb(
    found: &SearchItem,
    thumb: Option<ThumbKey>,
    preferences: &Preferences,
) -> PaletteItem {
    let icon = match found.is_directory {
        true => IconName::Folder,
        false => IconName::File,
    };
    let icon_key = match found.is_directory {
        true => crate::entry_icon::FOLDER,
        false => crate::entry_icon::icon_for_name(&found.name),
    };
    let (color, glyph) = path_customization(preferences, &found.path);
    let path = id(found);
    // A remote hit's path line reads as the location bar does, not percent-encoded.
    let detail = match is_uri_path(&found.path) {
        true => found.location().display_path(),
        false => path.clone(),
    };
    let icon_category = (!found.is_directory)
        .then(|| crate::entry_icon::category_for_name(&found.name))
        .flatten();
    let built = PaletteItem::new(path, found.name.clone(), detail)
        .icon(icon)
        .icon_key(icon_key)
        .maybe_icon_category(icon_category)
        .symlink(found.kind.is_symbolic_link())
        .maybe_color(color)
        .maybe_glyph(glyph.map(SavedGlyph::into_owned_glyph));
    match thumb {
        Some(key) => built.thumb(key),
        None => built,
    }
}

#[cfg(test)]
mod tests;
