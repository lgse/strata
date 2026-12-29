// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rune::Tx;
use strata_components::{
    contract::ThumbKey,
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
        Binding, Key, Keys, Shown,
        bindings::{DOWN, OPEN_CONTAINING_FOLDER, UP},
        shown,
    },
    settings::Preferences,
};
use strata_fs::services::{SearchItem, SearchLimits, is_uri_path};
use strata_kit::icons::IconName;
use strata_plugin_ir::SearchResult;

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
    let mut providers = vec![PaletteProvider {
        id: String::new(),
        label: tr("Name search"),
    }];
    providers.extend(snapshot.providers.iter().map(|provider| PaletteProvider {
        id: provider.id.clone(),
        label: provider.label.clone(),
    }));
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
        description: Some(match &remote {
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
        }),
        list_label: tr("Search results"),
        idle: Some(match &remote {
            Some(_) => {
                let text = tr("Type to search this remote location");
                IdleText {
                    cleared: text.clone(),
                    first: text,
                }
            }
            None => IdleText {
                first: tr("Type to search Home and mounted drives"),
                cleared: tr(
                    "Type to search Home and mounted drives\nFuzzy matching · try a name or path fragment",
                ),
            },
        }),
        searching: tr("Searching…"),
        no_results: no_results.clone(),
        no_results_empty: no_results,
        busy: tr("Indexing files…"),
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
            Keys::One(Shown::Binding(Binding::plain(Key::Tab))),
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
}

impl Snapshot {
    pub(super) fn capture(app: &App) -> Self {
        let preferences = shell::preferences(app);
        let active = app.browser.active_location();
        let chooser = app.browser.is_chooser_mode();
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
                crate::plugins::service(app).search_providers()
            },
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

pub(super) fn asked(app: &mut App, query: &PaletteQuery) {
    app.palette.asked = query.generation;
    let text = query.text.trim().to_owned();
    if !app.palette.provider.is_empty() {
        asked_provider(app, &text, query.generation);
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

/// The user asked for the search source `id`: switch and re-run the current query.
pub(super) fn provider_changed(app: &mut App, id: &str, tx: &mut Tx) {
    if !id.is_empty() && !app.palette.search.providers.iter().any(|p| p.id == id) {
        return;
    }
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

fn asked_provider(app: &mut App, text: &str, generation: u64) {
    super::thumbs::clear(app);
    app.palette.found.clear();
    app.palette.provider_found.clear();
    if text.is_empty() {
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
    crate::plugins::service(app).request_search(&app.palette.provider, text, callback);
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
    match outcome {
        SearchOutcome::Failed(message) => {
            let text =
                rust_i18n::t!("Search provider failed: %{message}", message = message).into_owned();
            let _ = app.palette.state.fail(generation, text);
            true
        }
        SearchOutcome::Results(response) => {
            let found = response.results;
            let items = {
                let preferences = shell::preferences(app);
                found
                    .iter()
                    .map(|item| provider_item(item, preferences))
                    .collect()
            };
            app.palette.provider_found = found
                .iter()
                .map(|item| (item.path.clone(), item.clone()))
                .collect();
            let answer = Answer::new(generation, items).done();
            let changed = app.palette.state.deliver(answer, tx).changed;
            if changed {
                tx.wake_after(Duration::ZERO);
            }
            changed
        }
    }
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

/// A search provider's result: the file name over its path and optional location, with its
/// optional snippet.
fn provider_item(found: &SearchResult, preferences: &Preferences) -> PaletteItem {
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
    let detail = match found.location.as_ref() {
        Some(location) if !location.is_empty() => format!("{}  ·  {}", found.path, location),
        _ => found.path.clone(),
    };
    let built = PaletteItem::new(found.path.clone(), name, detail)
        .icon(icon)
        .icon_key(icon_key)
        .maybe_color(color)
        .maybe_glyph(glyph.map(SavedGlyph::into_owned_glyph));
    match found.snippet.as_ref() {
        Some(snippet) => built.snippet(snippet.clone()),
        None => built,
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
    let built = PaletteItem::new(path, found.name.clone(), detail)
        .icon(icon)
        .icon_key(icon_key)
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
