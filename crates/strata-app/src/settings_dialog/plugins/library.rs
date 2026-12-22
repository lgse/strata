// SPDX-License-Identifier: MIT

//! One list of every plugin: those on the disk and those the community list offers, in the
//! order the page shows them, and the search field and filters that narrow it.

use std::collections::BTreeSet;

use rune::TextEdit;
use strata_core::i18n::tr;
use strata_desktop::services::extras::Entry;
use strata_kit::search::search_fold;
use strata_plugin_ir::{PluginCategory, PluginDescriptor, shown_topics};

use super::super::extras;
use crate::{App, plugins::PluginText};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Status {
    #[default]
    All,
    /// On the disk: bundled, from the community list, or put in the folder by hand.
    Installed,
    Updates,
}

#[derive(Default)]
pub(in crate::settings_dialog) struct LibraryState {
    pub(super) query: TextEdit,
    pub(super) status: Status,
    pub(super) category: Option<PluginCategory>,
    pub(super) topic: Option<String>,
    /// Whether the rows about the plugins folder and updates show.
    pub(super) options_open: bool,
    /// The plugins that were on when the page opened, which lead the list. They stay there until
    /// Settings closes, so that a switch or an install never moves a row under the pointer.
    leading: Option<BTreeSet<String>>,
}

impl LibraryState {
    pub(super) fn closed(&mut self) {
        *self = Self::default();
    }

    /// Takes the plugins that are on as the ones that lead, once every worker has reported.
    pub(super) fn lead_with(&mut self, descriptors: &[PluginDescriptor]) {
        if self.leading.is_none() {
            let on = descriptors.iter().filter(|desc| desc.enabled);
            self.leading = Some(on.map(|desc| desc.manifest.id.clone()).collect());
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Item<'a> {
    Installed(&'a PluginDescriptor),
    Offered(&'a Entry),
}

/// A plugin as the list files it.
pub(super) struct Listed<'a> {
    pub(super) item: Item<'a>,
    pub(super) id: &'a str,
    pub(super) name: String,
    pub(super) version: Option<String>,
    pub(super) description: String,
    pub(super) category: PluginCategory,
    pub(super) topics: Vec<&'a str>,
    /// Everything the search field matches, folded.
    words: String,
    update: bool,
}

/// What the page shows of the list, and how many plugins each category chip would show.
pub(super) struct Shown<'a> {
    pub(super) rows: Vec<Listed<'a>>,
    pub(super) total: usize,
    pub(super) per_category: [usize; PluginCategory::ALL.len()],
}

pub(super) fn category_label(category: PluginCategory) -> String {
    tr(match category {
        PluginCategory::Developer => "plugin_category.developer",
        PluginCategory::Network => "plugin_category.network",
        PluginCategory::Media => "plugin_category.media",
        PluginCategory::Documents => "plugin_category.documents",
        PluginCategory::Security => "plugin_category.security",
        PluginCategory::System => "plugin_category.system",
        PluginCategory::Other => "plugin_category.other",
    })
}

fn installed<'a>(app: &'a App, desc: &'a PluginDescriptor) -> Listed<'a> {
    let manifest = &desc.manifest;
    let text = PluginText::of(desc);
    let listing = extras::plugin_listing(app, &manifest.id);
    let named = shown_topics(&manifest.topics);
    let topics = match listing {
        Some(listing) if named.is_empty() => listing.topics.iter().map(String::as_str).collect(),
        _ => named,
    };
    let category = manifest
        .category
        .or(listing.map(|listing| listing.category));
    Listed {
        item: Item::Installed(desc),
        id: &manifest.id,
        name: text.tr(&manifest.name),
        version: Some(manifest.version.clone()),
        description: text.tr(&manifest.description),
        category: category.unwrap_or_default(),
        topics,
        words: String::new(),
        update: extras::has_update(app, &manifest.id),
    }
}

fn offered<'a>(entry: &'a Entry, listing: &'a extras::PluginListing) -> Listed<'a> {
    Listed {
        item: Item::Offered(entry),
        id: &entry.id,
        name: entry.shown_name().to_owned(),
        version: entry.version.as_ref().map(ToString::to_string),
        description: entry.shown_description().to_owned(),
        category: listing.category,
        topics: listing.topics.iter().map(String::as_str).collect(),
        words: entry.maintainer.clone().unwrap_or_default(),
        update: false,
    }
}

impl Listed<'_> {
    fn index_words(&mut self) {
        let mut words = format!(
            "{} {} {} {} {}",
            self.name,
            self.description,
            self.id,
            category_label(self.category),
            self.words
        );
        for topic in &self.topics {
            words.push(' ');
            words.push_str(topic);
        }
        self.words = search_fold(&words);
    }

    fn matches(&self, state: &LibraryState, query: &[String]) -> bool {
        let status = match state.status {
            Status::All => true,
            Status::Installed => matches!(self.item, Item::Installed(_)),
            Status::Updates => self.update,
        };
        let topic = state.topic.as_deref();
        status
            && topic.is_none_or(|topic| self.topics.contains(&topic))
            && query.iter().all(|word| self.words.contains(word))
    }
}

/// Every plugin, the ones that lead first and then by name.
fn every<'a>(app: &'a App, descriptors: &'a [PluginDescriptor]) -> Vec<Listed<'a>> {
    let state = &app.settings_dialog.plugins.library;
    let mut rows: Vec<Listed<'a>> = descriptors
        .iter()
        .map(|desc| installed(app, desc))
        .collect();
    let on_disk: BTreeSet<&str> = rows.iter().map(|row| row.id).collect();
    let offers = extras::offered_plugins(app);
    rows.extend(
        offers
            .filter(|(entry, _)| !on_disk.contains(entry.id.as_str()))
            .map(|(entry, listing)| offered(entry, listing)),
    );
    let leads = |row: &Listed<'_>| match (&state.leading, row.item) {
        (Some(leading), _) => leading.contains(row.id),
        (None, Item::Installed(desc)) => desc.enabled,
        (None, Item::Offered(_)) => false,
    };
    rows.sort_by_cached_key(|row| (!leads(row), search_fold(&row.name), row.id.to_owned()));
    rows
}

/// The rows of the list. `unfiltered` leaves the page's own search field and filters out,
/// for a search of all of Settings, which decides by itself.
pub(super) fn shown<'a>(
    app: &'a App,
    descriptors: &'a [PluginDescriptor],
    unfiltered: bool,
) -> Shown<'a> {
    let state = &app.settings_dialog.plugins.library;
    let mut rows = every(app, descriptors);
    let total = rows.len();
    let mut per_category = [0; PluginCategory::ALL.len()];
    if unfiltered {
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
