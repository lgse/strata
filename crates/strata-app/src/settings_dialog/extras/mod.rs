// SPDX-License-Identifier: MIT

//! Community plugins and integrations on the Plugins and Integrations pages. Either page
//! downloads the list when it opens, unless the user turned checking for updates off. Until
//! then both show what the last download says.

mod actions;
mod community;
mod installed;
mod offered;
mod plugin_list;
#[cfg(test)]
mod tests;
pub(super) mod updates;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use rune::Tx;
use strata_core::i18n::tr;
use strata_desktop::services::{
    extras::{Entry, ExtrasError, ExtrasSource, Index, IndexCache, Kind, PluginInfo, plugins},
    integration_catalog::{self, Category, RequirementResult},
};

pub(super) use actions::{install_key as integration_install_key, update_integration};
pub(super) use community::{
    install_button as integration_install_button, review as integration_review,
};
pub(super) use installed::{has_update, integration_offer, plugin_badges, plugin_controls};
pub(super) use offered::{
    alerts as offered_alerts, install_button, maintained_by, maintainer_note,
    permissions as offered_permissions,
};
pub(super) use plugin_list::{automatic_row, list_notice, load_button, moved_notes, update_all};

use super::{PageId, step_aside};
use crate::{App, shell, slots::Later};

/// How the community list files a plugin.
pub(super) type PluginListing = PluginInfo;

pub(super) const BROWSE_KEY: &str = "extras-browse";
const UPDATE_ALL_KEY: &str = "extras-update-all";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Plugins,
    Integrations,
}

impl Page {
    fn id(self) -> PageId {
        match self {
            Self::Plugins => PageId::Plugins,
            Self::Integrations => PageId::Integrations,
        }
    }

    fn shown(app: &App) -> Option<Self> {
        [Self::Plugins, Self::Integrations]
            .into_iter()
            .find(|page| app.settings_dialog.page == page.id())
    }
}

/// The community list, which stays closed until a page that shows it downloads it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Browse {
    Closed,
    Loading,
    Open,
    Failed(String),
}

/// What an integration would run, shown for the user to agree to before it is installed.
struct Review {
    entry: integration_catalog::Entry,
    commit: String,
    requirements: Vec<RequirementResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PluginChange {
    Update,
    Remove,
}

pub(super) struct ExtrasState {
    later: Later<App>,
    pub(super) source: ExtrasSource,
    pub(super) cache: IndexCache,
    index: Option<Arc<Index>>,
    browse: Browse,
    plugins: BTreeMap<String, plugins::Installed>,
    /// Drops an answer about the installed plugins that a later question has overtaken.
    installed_generation: u64,
    busy: HashSet<String>,
    messages: HashMap<String, String>,
    /// A change that would discard edits to the plugin, waiting for the user to agree.
    confirm: Option<(String, PluginChange)>,
    review: Option<Review>,
    /// Told apart so that a download the user walked away from does not open anything.
    session: u64,
    /// Whether opening a page that shows the list may download it. Off in tests, which must
    /// not reach GitHub; one about the download turns it on for its own repository.
    pub(super) loads_unasked: bool,
    /// Whether the plugins on the disk were looked at, so that one not found among those from
    /// the list is the user's own.
    installed_known: bool,
}

impl ExtrasState {
    pub(super) fn new(later: Later<App>) -> Self {
        Self {
            later,
            source: ExtrasSource::default(),
            cache: IndexCache::user(),
            index: None,
            browse: Browse::Closed,
            plugins: BTreeMap::new(),
            installed_generation: 0,
            busy: HashSet::new(),
            messages: HashMap::new(),
            confirm: None,
            review: None,
            session: 0,
            loads_unasked: !cfg!(test),
            installed_known: false,
        }
    }

    pub(super) fn closed(&mut self) {
        self.session += 1;
        self.browse = Browse::Closed;
        self.messages.clear();
        self.confirm = None;
        self.review = None;
    }

    fn plugin_entry(&self, id: &str) -> Option<&Entry> {
        self.index.as_ref()?.plugin(id)
    }

    /// Whether the user put the plugin in the folder: Strata never updates or removes it.
    pub(super) fn is_local(&self, id: &str) -> bool {
        self.installed_known && !self.plugins.contains_key(id)
    }

    fn integration_entry(&self, id: &str) -> Option<&Entry> {
        self.index.as_ref()?.integration(id)
    }

    fn is_removed(&self, page: Page, id: &str) -> bool {
        self.index.as_ref().is_some_and(|index| {
            index
                .removed
                .iter()
                .any(|removed| removed.id == id && removed.plugin == (page == Page::Plugins))
        })
    }
}

/// Runs `work` off the UI thread and hands its result to `done`; `None` if it panicked.
fn run<T: Send + 'static>(
    app: &App,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&mut App, Option<T>, &mut Tx) -> bool + 'static,
) {
    let weak = app.settings_dialog.extras.later.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let result = gio::spawn_blocking(work).await.ok();
        if let Some(later) = weak.upgrade() {
            later.then(move |app, tx| done(app, result, tx));
        }
    });
}

/// Whether an answer on `page` may move the keyboard: the page still shows, and the keyboard is
/// nowhere, on the page's entry in the rail, where a press with the pointer leaves it, or on one
/// of `asked_from`, which waiting disabled or the answer took away. Elsewhere, the user moved it.
fn keyboard_waits(app: &App, tx: &Tx, page: Page, asked_from: &[String]) -> bool {
    let dialog = &app.settings_dialog;
    if !dialog.is_open() || dialog.page != page.id() {
        return false;
    }
    tx.focused().is_none_or(|focused| {
        focused == page.id().nav_key() || asked_from.iter().any(|key| key == focused)
    })
}

/// Reads the cached list and which plugins came from it. Contacts nothing.
pub(super) fn refresh_installed(app: &mut App) {
    let places = updates::places(app);
    let state = &mut app.settings_dialog.extras;
    state.installed_generation += 1;
    let generation = state.installed_generation;
    let (known, cache) = (state.index.clone(), state.cache.clone());
    let read = move || {
        let index = known.or_else(|| cache.read().map(Arc::new));
        let installed: BTreeMap<_, _> = plugins::installed_ids(&places.plugins)
            .into_iter()
            .filter_map(|id| plugins::installed(&places.plugins, &id).map(|found| (id, found)))
            .collect();
        let updates = index.as_ref().map(|index| places.updates(index));
        (
            index,
            installed,
            updates.unwrap_or_default(),
            cache.read_seen(),
        )
    };
    run(app, read, move |app, result, _| {
        let state = &mut app.settings_dialog.extras;
        let Some((index, installed, updates, seen)) = result else {
            return false;
        };
        if state.installed_generation != generation {
            return false;
        }
        if state.index.is_none() {
            state.index = index;
        }
        state.plugins = installed;
        state.installed_known = true;
        updates::publish(updates, seen);
        app.settings_dialog.is_open()
    });
}

/// The plugins of the community list, with how it files each.
pub(super) fn offered_plugins(app: &App) -> impl Iterator<Item = (&Entry, &PluginListing)> {
    let index = cfg!(feature = "online")
        .then_some(app.settings_dialog.extras.index.as_ref())
        .flatten();
    let entries = index.into_iter().flat_map(|index| &index.entries);
    entries.filter_map(|entry| match &entry.kind {
        Kind::Plugin(listing) => Some((entry, listing)),
        Kind::Integration(_) => None,
    })
}

pub(super) fn plugin_listing<'a>(app: &'a App, id: &str) -> Option<&'a PluginListing> {
    match &app.settings_dialog.extras.plugin_entry(id)?.kind {
        Kind::Plugin(listing) => Some(listing),
        Kind::Integration(_) => None,
    }
}

/// The integrations of the community list, with the category it files each under.
pub(super) fn offered_integrations(app: &App) -> impl Iterator<Item = (&Entry, Category)> {
    let index = cfg!(feature = "online")
        .then_some(app.settings_dialog.extras.index.as_ref())
        .flatten();
    let entries = index.into_iter().flat_map(|index| &index.entries);
    entries.filter_map(|entry| match &entry.kind {
        Kind::Integration(info) => Some((entry, info.category)),
        Kind::Plugin(_) => None,
    })
}

/// Whether a list was downloaded, now or before.
pub(super) fn list_loaded(app: &App) -> bool {
    app.settings_dialog.extras.index.is_some()
}

pub(super) fn integration_unmaintained(app: &App, id: &str) -> bool {
    let entry = app.settings_dialog.extras.integration_entry(id);
    entry.is_some_and(|entry| entry.unmaintained)
}

/// Who answers for a community integration, when the list says.
pub(super) fn integration_maintainer(app: &App, id: &str) -> Option<String> {
    maintained_by(app.settings_dialog.extras.integration_entry(id)?)
}

/// Why downloading a community integration failed.
pub(super) fn integration_message<'a>(app: &'a App, id: &str) -> Option<&'a String> {
    app.settings_dialog.extras.messages.get(id)
}

/// Whether a page downloads the list when it opens: the user left checking for updates on,
/// which is what tells Strata it may ask GitHub unasked.
fn loads_unasked(app: &App) -> bool {
    cfg!(feature = "online")
        && app.settings_dialog.extras.loads_unasked
        && shell::preferences(app).check_for_updates
        && !super::updates::qa_mode_active()
}

/// Settings shows a page that lists the community's work: its updates are seen, and the list
/// is downloaded, once for as long as Settings stays open. A download that failed waits for
/// the user to try again.
pub(super) fn page_shown(app: &mut App) {
    let Some(page) = Page::shown(app) else {
        return;
    };
    updates::page_shown(app, page);
    let closed = app.settings_dialog.extras.browse == Browse::Closed;
    if closed && loads_unasked(app) {
        load(app, None);
    }
}

fn browse(app: &mut App, tx: &mut Tx) {
    let ring = step_aside(app, tx);
    load(app, Some(ring));
}

/// `asked_with` is whether the keyboard asked, when the user did; nobody did otherwise, and
/// the answer leaves the keyboard where it is.
fn load(app: &mut App, asked_with: Option<bool>) {
    let state = &mut app.settings_dialog.extras;
    if state.browse == Browse::Loading {
        return;
    }
    state.browse = Browse::Loading;
    let session = state.session;
    let (source, cache) = (state.source.clone(), state.cache.clone());
    run(
        app,
        move || cache.refresh(&source),
        move |app, result, tx| {
            let state = &mut app.settings_dialog.extras;
            let outcome = match result {
                Some(Ok(index)) => {
                    let index = Arc::new(index);
                    state.index = Some(Arc::clone(&index));
                    updates::share(&index);
                    refresh_installed(app);
                    Browse::Open
                }
                Some(Err(error)) => {
                    tracing::warn!(%error, "unable to load the community list");
                    Browse::Failed(error_text(&error))
                }
                None => Browse::Failed(tr("The change failed.")),
            };
            let state = &mut app.settings_dialog.extras;
            if state.session != session {
                return false;
            }
            state.browse = outcome;
            // The button could not hold the keyboard while the list loaded.
            let button = [BROWSE_KEY.to_owned()];
            if let Some(ring) = asked_with
                && Page::shown(app).is_some_and(|page| keyboard_waits(app, tx, page, &button))
            {
                tx.focus_when_shown(BROWSE_KEY, ring);
            }
            true
        },
    );
}

fn error_text(error: &ExtrasError) -> String {
    match error {
        ExtrasError::Network(error) => error.message(),
        ExtrasError::Index(_) => {
            tr("The community list could not be read. Try again later or update Strata.")
        }
        ExtrasError::Entry(_) => {
            tr("The downloaded files are not the published ones. Nothing was changed.")
        }
        ExtrasError::Unsupported => tr("This needs a newer version of Strata."),
    }
}
