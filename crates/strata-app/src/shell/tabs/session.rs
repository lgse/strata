// SPDX-License-Identifier: MIT

use std::{path::PathBuf, time::Duration};

use rune::Tx;
use strata_core::model::Location;
use strata_desktop::tabs_session::{self, RestoredSession};
use strata_fs::{
    adapters::{mount_lanes, probes},
    app::Browser,
    services::LocationValidationError,
};

use super::{
    App, Here, close, give_back_the_keyboard, located, mark_restored_remote, open, preferences,
    publish, set_awaited, settle, show, shown_tab, tab_browser, tabs,
};
use crate::slots::TabKey;

pub(crate) fn queue_clean_start(app: &mut App) {
    app.window.tabs.persist = false;
    let later = app.window.events.later();
    later.then(start_clean);
    // Wakes the windowed host's embedded GLib loop so `pump` runs without waiting on input.
    glib::idle_add_local_once(|| {});
}

fn start_clean(app: &mut App, tx: &mut Tx) -> bool {
    app.window.tabs.persist = false;
    start_shown_tab(app, tx);
    open_default_folder(app, shown_tab(app), tx);
    true
}

pub(crate) fn queue_plain_start(app: &mut App, restored: Option<RestoredSession>) {
    app.window.tabs.persist = true;
    let later = app.window.events.later();
    later.then(move |app, tx| start_plain(app, restored, tx));
    // Wakes the windowed host's embedded GLib loop so `pump` runs without waiting on input.
    glib::idle_add_local_once(|| {});
}

pub(crate) fn queue_present_start(app: &mut App) {
    app.window.tabs.persist = true;
    let later = app.window.events.later();
    let restore = preferences(app).restore_tabs;
    glib::MainContext::default().spawn_local(async move {
        let restored = if restore {
            let read = gio::spawn_blocking(tabs_session::load_restorable).await;
            read.ok().flatten()
        } else {
            None
        };
        later.then(move |app, tx| start_plain(app, restored, tx));
    });
}

pub(crate) fn start_plain(app: &mut App, restored: Option<RestoredSession>, tx: &mut Tx) -> bool {
    app.window.tabs.persist = true;
    if preferences(app).restore_tabs
        && let Some(session) = restored.filter(|session| !session.tabs.is_empty())
    {
        if restore_session(app, session, tx) {
            return true;
        }
        // Restoring was skipped because a modal was already open; do not overwrite the saved session.
        app.window.tabs.persist = false;
    }
    persist_session(app);
    start_shown_tab(app, tx);
    open_default_folder(app, shown_tab(app), tx);
    true
}

fn start_shown_tab(app: &mut App, tx: &mut Tx) {
    let parts = app.window.here.parts;
    for part in parts.active() {
        (part.tab_shown)(app, tx);
    }
    if !super::super::modal_open(app) {
        give_back_the_keyboard(app, tx);
    }
}

pub(crate) fn restore_session(app: &mut App, session: RestoredSession, tx: &mut Tx) -> bool {
    if session.tabs.is_empty() || super::super::modal_open(app) {
        return false;
    }
    app.window.tabs.restoring = true;
    let active = session.active.min(session.tabs.len() - 1);
    let mut chosen = shown_tab(app);
    for (index, location) in session.tabs.into_iter().enumerate() {
        let key = if index == 0 {
            shown_tab(app)
        } else {
            open(app, None, tabs(app).len(), tx)
        };
        if index == active {
            chosen = key;
        }
        reopen_tab(app, key, location, tx);
    }
    if chosen != shown_tab(app) && tabs(app).contains(&chosen) {
        show(app, chosen, tx);
    } else {
        super::super::retitle_now(app, tx);
        start_shown_tab(app, tx);
    }
    app.window.tabs.restoring = false;
    true
}

pub(crate) fn fallback_restored_tab(app: &mut App, key: TabKey, tx: &mut Tx) {
    set_awaited(app, key, None);
    if tabs(app).len() > 1 && !super::super::modal_open(app) {
        close(app, key, tx);
    } else {
        if key == shown_tab(app) {
            super::super::retitle_now(app, tx);
        }
        open_default_folder(app, key, tx);
    }
}

fn reopen_tab(app: &mut App, key: TabKey, location: Location, tx: &mut Tx) {
    if location.native_path().is_none() {
        reopen_remote_tab(app, key, location, tx);
        return;
    }
    open_checked(
        app,
        CheckedTab {
            key,
            location: location.clone(),
        },
        tx,
        fallback_restored_tab,
    );
    set_awaited(app, key, Some(location));
    if key == shown_tab(app) {
        app.retitle(tx);
    }
}

fn reopen_remote_tab(app: &mut App, key: TabKey, location: Location, tx: &mut Tx) {
    if key == shown_tab(app) {
        publish(app);
    }
    let Some(browser) = tab_browser(app, key).cloned() else {
        return;
    };
    browser.navigate_location(location.clone(), true);
    if browser.active_location().is_none() {
        set_awaited(app, key, Some(location));
        mark_restored_remote(app, key);
    }
    settle(app, tx);
    if key == shown_tab(app) {
        app.retitle(tx);
    }
}

pub(crate) fn open_default_folder(app: &mut App, key: TabKey, tx: &mut Tx) {
    let home = Location::local(crate::launch::home_directory());
    let Some(saved) = preferences(app).default_directory.clone() else {
        navigate_tab(app, key, home, tx);
        return;
    };
    let checked = CheckedTab {
        key,
        location: Location::local(&saved),
    };
    open_checked(app, checked, tx, move |app, key, tx| {
        if preferences(app).default_directory.as_ref() == Some(&saved) {
            super::super::saved(app).change(|prefs| prefs.default_directory = None);
        }
        navigate_tab(app, key, home, tx);
    });
}

struct CheckedTab {
    key: TabKey,
    location: Location,
}

fn open_checked(
    app: &mut App,
    CheckedTab { key, location }: CheckedTab,
    tx: &mut Tx,
    absent: impl FnOnce(&mut App, TabKey, &mut Tx) + 'static,
) {
    let Some(path) = location.native_path().map(PathBuf::from) else {
        navigate_tab(app, key, location, tx);
        return;
    };
    let Some(browser) = tab_browser(app, key) else {
        return;
    };
    let generation = browser.bump_navigation_generation();
    let later = app.window.events.later();
    glib::MainContext::default().spawn_local(async move {
        let gone = folder_is_gone(path).await;
        later.then(move |app, tx| {
            let Some(browser) = tab_browser(app, key).cloned() else {
                return false;
            };
            if browser.navigation_generation() != generation {
                return false;
            }
            if gone {
                absent(app, key, tx);
            } else {
                navigate_tab(app, key, location, tx);
            }
            true
        });
    });
    tx.wake_after(Duration::ZERO);
}

async fn folder_is_gone(path: PathBuf) -> bool {
    glib::future_with_timeout(mount_lanes::STALLED_AFTER, async {
        match probes::folder(&path).await {
            Err(LocationValidationError::NotDirectory) => true,
            Err(LocationValidationError::Missing) => probes::folder_was_deleted(&path).await,
            _ => false,
        }
    })
    .await
    .unwrap_or(false)
}

fn navigate_tab(app: &mut App, key: TabKey, location: Location, tx: &mut Tx) {
    if key == shown_tab(app) {
        publish(app);
        app.browser.navigate_location(location, true);
        settle(app, tx);
        return;
    }
    let Some(browser) = tab_browser(app, key).cloned() else {
        return;
    };
    browser.navigate_location(location, true);
    settle(app, tx);
}

pub(crate) fn observe_locations(app: &mut App) {
    let mut changed = observe_tab(&mut app.window.here, &app.browser);
    for (_, parked) in &mut app.window.tabs.parked {
        changed |= observe_tab(&mut parked.here, &parked.browser);
    }
    if changed {
        persist_session(app);
    }
}

fn observe_tab(here: &mut Here, browser: &Browser) -> bool {
    here.prune_stale_awaited(browser);
    if browser.navigation_update_in_progress() {
        return false;
    }
    here.tab_location.refresh(
        browser,
        super::awaited_location(here.awaited.as_ref(), browser),
    );
    // Exclude `awaited` placeholders here so session restoration persists once the browser actually arrives.
    let current = here.tab_location.current(browser, None);
    if here.observed == current {
        return false;
    }
    here.observed = current;
    true
}

/// Queues a write of `tabs.toml` for the persisting window (`TabWindow::persist_session`).
pub(crate) fn persist_session(app: &App) {
    if !app.window.tabs.persist || app.window.tabs.restoring {
        return;
    }
    if !preferences(app).restore_tabs {
        tabs_session::remove();
        return;
    }
    let shown = shown_tab(app);
    let mut locations = Vec::with_capacity(tabs(app).len());
    let mut active = 0;
    for &key in tabs(app) {
        let Some(location) = located(app, key) else {
            continue;
        };
        if key == shown {
            active = locations.len();
        }
        locations.push(location);
    }
    if locations.is_empty() {
        return;
    }
    tabs_session::save(&locations, active);
}

#[cfg(test)]
mod tests;
