// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};

use rune::Tx;
use strata_components::{
    contract::ThumbKey,
    search_palette::{Answer, Hint, IdleText, PaletteItem, PaletteMode, PaletteQuery},
};
use strata_core::{
    i18n::{count, tr},
    model::Location,
};
use strata_desktop::{
    keys::{
        Keys,
        bindings::{DOWN, OPEN_CONTAINING_FOLDER, UP},
        shown,
    },
    settings::Preferences,
};
use strata_fs::services::{SearchItem, SearchLimits, is_uri_path};
use strata_kit::icons::IconName;

use crate::{
    App,
    filter::{
        limits,
        session::{Batch, Input, Scope},
    },
    location::labels::with_keys,
    shell,
    slots::{SavedGlyph, path_customization},
};

/// Ctrl+K's mode over `roots` ([`super::roots`]), in the catalogs' words.
pub(super) fn mode(roots: &[PathBuf], chooser: bool) -> PaletteMode {
    let locations: Vec<String> = roots
        .iter()
        .map(|root| root.display().to_string())
        .collect();
    let remote = roots
        .first()
        .filter(|root| is_uri_path(root))
        .map(|root| Location::uri(root.to_string_lossy()));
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
        hints: hints(chooser),
        count: items,
        ..PaletteMode::search(&locations)
    }
}

pub(super) fn items(n: usize) -> String {
    count("items", n)
}

/// `search_footer`: the arrows, Enter, and the key for a result's folder.
pub(super) fn hints(chooser: bool) -> Vec<Hint> {
    let enter = if chooser { tr("select") } else { tr("open") };
    vec![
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
    ]
}

/// Search scope, visibility, and limits snapshotted when Ctrl+K opens.
#[derive(Clone, Debug, Default)]
pub(super) struct Snapshot {
    roots: Vec<PathBuf>,
    exclusions: Vec<String>,
    show_hidden: bool,
    limits: SearchLimits,
}

impl Snapshot {
    pub(super) fn capture(app: &App) -> Self {
        let preferences = shell::preferences(app);
        let active = app.browser.active_location();
        Self {
            roots: super::roots::remote_root(active.as_ref())
                .map(|root| vec![root])
                .unwrap_or_else(super::roots::global_search_roots),
            exclusions: preferences.search_exclusions.clone(),
            show_hidden: app.browser.preferences().show_hidden,
            limits: limits(preferences),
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
}

pub(super) fn asked(app: &mut App, query: &PaletteQuery) {
    app.palette.asked = query.generation;
    let input = app.palette.search.input();
    let limits = app.palette.search.limits;
    let later = app.palette.later.clone();
    let deliver = move |batch: Batch| {
        later.then(move |app: &mut App, tx: &mut Tx| delivered(app, batch, tx));
    };
    let text = query.text.trim();
    if text.is_empty() {
        super::thumbs::clear(app);
        app.palette.session.prepare(input, limits, deliver);
        app.palette.session.expect("");
        return;
    }
    app.palette.session.update(input, text, limits, deliver);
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
