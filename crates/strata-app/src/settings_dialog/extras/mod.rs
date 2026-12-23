// SPDX-License-Identifier: MIT

//! Community plugins and integrations on the Plugins and Integrations pages. The list is
//! downloaded only when the user opens it or has installed something from it; until then the
//! pages show what the last download says about the installed ones.

mod actions;
mod community;
mod installed;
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
    extras::{Entry, ExtrasError, ExtrasSource, Index, IndexCache, Kind, plugins},
    integration_catalog::{self, RequirementResult},
};

pub(super) use actions::update_integration;
pub(super) use community::section;
pub(super) use installed::{integration_offer, plugin_badges, plugin_controls};

use super::{PageId, step_aside};
use crate::{App, slots::Later};

pub(super) const BROWSE_KEY: &str = "extras-browse";
const UPDATE_ALL_KEY: &str = "extras-update-all";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Plugins,
    Integrations,
}

impl Page {
    fn lists(self, entry: &Entry) -> bool {
        matches!(entry.kind, Kind::Plugin(_)) == (self == Self::Plugins)
    }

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

/// The community list, which stays closed until the user opens it.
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
        updates::publish(updates, seen);
        app.settings_dialog.is_open()
    });
}

fn browse(app: &mut App, tx: &mut Tx) {
    if app.settings_dialog.extras.browse == Browse::Loading {
        return;
    }
    let ring = step_aside(app, tx);
    let state = &mut app.settings_dialog.extras;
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
            if Page::shown(app).is_some_and(|page| keyboard_waits(app, tx, page, &button)) {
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
