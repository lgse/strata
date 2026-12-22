// SPDX-License-Identifier: MIT

//! One list of every integration: those installed and those the bundled catalog and the
//! community list offer, in the order the page shows them, and the search field and filters
//! that narrow it.

use std::collections::BTreeSet;

use rune::{Pixels, TextEdit};
use strata_core::i18n::tr;
use strata_desktop::services::{
    extras::Entry as Offer,
    integration_catalog::{Category, Status as CatalogStatus},
};
use strata_kit::search::search_fold;

use super::{
    CatalogRow, IntegrationsState, ManualRow, enabled_key, install_key,
    installed::{self, Installed},
    list,
};
use crate::{
    App,
    settings_dialog::{extras, library::Status},
};

#[derive(Default)]
pub(in crate::settings_dialog) struct LibraryState {
    pub(super) query: TextEdit,
    pub(super) status: Status,
    pub(super) category: Option<Category>,
    /// The integrations that were installed when the page first listed them, which lead the
    /// list. They stay there until Settings closes, so that an install or a removal never
    /// moves a row under the pointer.
    leading: Option<BTreeSet<String>>,
}

impl LibraryState {
    /// Takes the installed integrations as the ones that lead, the first time they are known.
    pub(super) fn lead_with<'a>(&mut self, installed: impl Iterator<Item = &'a str>) {
        if self.leading.is_none() {
            self.leading = Some(installed.map(str::to_owned).collect());
        }
    }
}

/// Who brings an integration's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// Strata itself.
    Bundled,
    /// The community list.
    Community,
    /// The user, who put them in the folder. Strata never updates it.
    Manual,
}

pub(super) enum State<'a> {
    Installed(Installed),
    /// The bundled catalog offers it.
    Bundled(&'a CatalogRow),
    /// The community list offers it.
    Community(&'a Offer),
}

/// An integration as the list files it.
pub(super) struct Listed<'a> {
    pub(super) state: State<'a>,
    pub(super) source: Source,
    pub(super) id: &'a str,
    pub(super) name: String,
    pub(super) version: Option<String>,
    pub(super) description: String,
    pub(super) category: Category,
    pub(super) logo: Option<&'a Pixels>,
    /// Whether this Strata can install it.
    pub(super) supported: bool,
    /// Whether what it needs was looked for on this computer, or is being looked for.
    pub(super) checked: bool,
    /// Everything the search field matches, folded.
    words: String,
}

/// What the page shows of the list, and how many integrations each category chip would show.
pub(super) struct Shown<'a> {
    pub(super) rows: Vec<Listed<'a>>,
    pub(super) total: usize,
    pub(super) per_category: [usize; Category::ALL.len()],
}

pub(super) fn category_label(category: Category) -> String {
    tr(match category {
        Category::Cloud => "Cloud",
        Category::Devices => "Devices",
        Category::VersionControl => "Version control",
        Category::Other => "Other",
    })
}

fn catalog<'a>(app: &App, row: &'a CatalogRow) -> Listed<'a> {
    let entry = &row.entry;
    let source = match (&row.status, &row.extra) {
        (CatalogStatus::Manual, _) => Source::Manual,
        (_, Some(_)) => Source::Community,
        (_, None) => Source::Bundled,
    };
    Listed {
        state: installed::of_catalog(app, row).map_or(State::Bundled(row), State::Installed),
        source,
        id: &entry.id,
        name: entry.shown_name().to_owned(),
        version: entry.version.clone(),
        description: entry.shown_description().to_owned(),
        category: entry.category,
        logo: row.logo.as_ref(),
        supported: entry.supported,
        checked: true,
        words: entry.maintainer.clone(),
    }
}

fn manual(row: &ManualRow) -> Listed<'_> {
    Listed {
        state: State::Installed(installed::of_manual(row)),
        source: Source::Manual,
        id: &row.installation.id,
        name: row.installation.name.clone(),
        version: None,
        description: String::new(),
        category: Category::Other,
        logo: row.logo.as_ref(),
        supported: true,
        checked: false,
        words: String::new(),
    }
}

fn offered(entry: &Offer, category: Category) -> Listed<'_> {
    Listed {
        state: State::Community(entry),
        source: Source::Community,
        id: &entry.id,
        name: entry.shown_name().to_owned(),
        version: entry.version.as_ref().map(ToString::to_string),
        description: entry.shown_description().to_owned(),
        category,
        logo: None,
        supported: entry.supported,
        checked: false,
        words: entry.maintainer.clone().unwrap_or_default(),
    }
}

impl Listed<'_> {
    pub(super) fn installed(&self) -> Option<&Installed> {
        match &self.state {
            State::Installed(installed) => Some(installed),
            State::Bundled(_) | State::Community(_) => None,
        }
    }

    pub(super) fn has_update(&self) -> bool {
        self.installed()
            .is_some_and(|installed| installed.update.is_some())
    }

    /// The control of the row that takes the keyboard after a change: the switch of an
    /// installed one, Install of one that can be installed, and else the row itself.
    fn control_key(&self, state: &IntegrationsState) -> String {
        let locked = state.busy.contains_key(self.id) || state.confirmations.contains_key(self.id);
        match &self.state {
            _ if locked => list::trigger_key(self.id),
            State::Installed(_) => enabled_key(self.id),
            State::Bundled(_) if self.supported => install_key(self.id),
            State::Community(_) if self.supported => extras::integration_install_key(self.id),
            State::Bundled(_) | State::Community(_) => list::trigger_key(self.id),
        }
    }

    fn index_words(&mut self) {
        let words = format!(
            "{} {} {} {} {}",
            self.name,
            self.description,
            self.id,
            category_label(self.category),
            self.words
        );
        self.words = search_fold(&words);
    }

    fn matches(&self, state: &LibraryState, query: &[String]) -> bool {
        let status = match state.status {
            Status::All => true,
            Status::Installed => self.installed().is_some(),
            Status::Updates => self.has_update(),
        };
        status && query.iter().all(|word| self.words.contains(word))
    }
}

/// Every integration, the ones that lead first and then by name. Nothing until the folder was
/// looked at: an installed one would show as one to install.
fn every(app: &App) -> Vec<Listed<'_>> {
    let state = &app.settings_dialog.integrations;
    if !state.loaded {
        return Vec::new();
    }
    let mut rows: Vec<Listed<'_>> = state.rows.iter().map(|row| catalog(app, row)).collect();
    rows.extend(state.manual.iter().map(manual));
    let offers = extras::offered_integrations(app);
    rows.extend(
        offers
            .filter(|(entry, _)| !state.has(&entry.id))
            .map(|(entry, category)| offered(entry, category)),
    );
    let leads = |row: &Listed<'_>| match &state.library.leading {
        Some(leading) => leading.contains(row.id),
        None => row.installed().is_some(),
    };
    rows.sort_by_cached_key(|row| (!leads(row), search_fold(&row.name), row.id.to_owned()));
    rows
}

/// The rows of the list. `unfiltered` leaves the page's own search field and filters out and
/// lists what is installed, for a search of all of Settings, which decides by itself.
pub(super) fn shown(app: &App, unfiltered: bool) -> Shown<'_> {
    let state = &app.settings_dialog.integrations.library;
    let mut rows = every(app);
    let total = rows.len();
    let mut per_category = [0; Category::ALL.len()];
    if unfiltered {
        rows.retain(|row| row.installed().is_some());
        return Shown {
            rows,
            total,
            per_category,
        };
    }
    let query: Vec<String> = search_fold(state.query.text.trim())
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    rows.iter_mut().for_each(Listed::index_words);
    rows.retain(|row| row.matches(state, &query));
    for row in &rows {
        per_category[row.category as usize] += 1;
    }
    rows.retain(|row| {
        state
            .category
            .is_none_or(|category| row.category == category)
    });
    Shown {
        rows,
        total,
        per_category,
    }
}

/// Where `id` stands in the list the page shows, if it does.
pub(super) fn position(app: &App, id: &str) -> Option<usize> {
    shown(app, false).rows.iter().position(|row| row.id == id)
}

/// Where the keyboard goes after a change to `id`: to its row, or when the change took the
/// row away, to the one that stands at `index` now, or the last. None in an empty list.
pub(super) fn focus_after_change(app: &App, id: &str, index: Option<usize>) -> Option<String> {
    let state = &app.settings_dialog.integrations;
    let shown = shown(app, false);
    let own = shown.rows.iter().find(|row| row.id == id);
    let near = || {
        let last = shown.rows.len().checked_sub(1)?;
        shown.rows.get(index.unwrap_or(0).min(last))
    };
    own.or_else(near).map(|row| row.control_key(state))
}
