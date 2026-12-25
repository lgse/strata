// SPDX-License-Identifier: MIT

//! The updates every window knows of, and the check that finds them.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc, sync::Arc};

use rune::Tx;
use strata_desktop::services::extras::{
    Index,
    updates::{self as service, Check, Places, Update},
};

use super::{ExtrasState, Page, actions, refresh_installed};
use crate::{App, settings_dialog::updates::for_each_window, shell};

#[derive(Default)]
struct Found {
    updates: Vec<Update>,
    /// The updates the user was told about, by [`seen_key`].
    seen: BTreeSet<String>,
    checking: bool,
}

thread_local! {
    static FOUND: RefCell<Found> = RefCell::default();
}

/// What a new start of Strata knows: nothing but what is on the disk.
#[cfg(test)]
pub(super) fn forget() {
    FOUND.take();
}

fn seen_key(update: &Update) -> String {
    let kind = if update.plugin {
        "plugin"
    } else {
        "integration"
    };
    format!("{kind} {} {}", update.id, update.release)
}

/// How many updates a notice is about, by page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) plugins: usize,
    pub(crate) integrations: usize,
}

pub(super) fn places(app: &App) -> Places {
    Places {
        plugins: crate::plugins::service(app).plugins_dir(),
        providers: app.settings_dialog.integrations.source.root.clone(),
    }
}

impl Page {
    fn updates(self, update: &Update) -> bool {
        update.plugin == (self == Self::Plugins)
    }
}

pub(in crate::settings_dialog) fn count(page: Page) -> usize {
    FOUND.with_borrow(|found| found.updates.iter().filter(|u| page.updates(u)).count())
}

/// The updates found since the user last looked at the page that lists them.
pub(crate) fn notice(app: &App) -> Option<Notice> {
    if !shell::preferences(app).check_for_updates {
        return None;
    }
    let unseen = |page: Page| {
        let new = FOUND.with_borrow(|found| {
            let mut updates = found.updates.iter().filter(|u| page.updates(u));
            updates.any(|update| !found.seen.contains(&seen_key(update)))
        });
        if new { count(page) } else { 0 }
    };
    let notice = Notice {
        plugins: unseen(Page::Plugins),
        integrations: unseen(Page::Integrations),
    };
    (notice.plugins + notice.integrations > 0).then_some(notice)
}

/// The user looked at `page`, which shows its updates.
pub(in crate::settings_dialog) fn page_shown(app: &App, page: Page) {
    let seen = FOUND.with_borrow_mut(|found| {
        let shown = found.updates.iter().filter(|u| page.updates(u));
        let new: Vec<String> = shown
            .map(seen_key)
            .filter(|key| !found.seen.contains(key))
            .collect();
        if new.is_empty() {
            return None;
        }
        found.seen.extend(new);
        let current: BTreeSet<String> = found.updates.iter().map(seen_key).collect();
        found.seen.retain(|key| current.contains(key));
        Some(found.seen.clone())
    });
    let Some(seen) = seen else {
        return;
    };
    let cache = app.settings_dialog.extras.cache.clone();
    gio::spawn_blocking(move || {
        if let Err(error) = cache.write_seen(&seen) {
            tracing::warn!(%error, "unable to record the updates shown");
        }
    });
    redraw();
}

/// Takes what was read from the disk. `seen` only adds: a page may have been shown since.
pub(super) fn publish(updates: Vec<Update>, seen: BTreeSet<String>) {
    let changed = FOUND.with_borrow_mut(|found| {
        found.seen.extend(seen);
        let changed = found.updates != updates;
        found.updates = updates;
        changed
    });
    if changed {
        redraw();
    }
}

fn redraw() {
    for_each_window(|_| {});
}

/// Asks the repository for updates if something is installed from it, and installs those the
/// user allowed Strata to install unasked.
pub(in crate::settings_dialog) fn check(app: &App) {
    if FOUND.with_borrow_mut(|found| std::mem::replace(&mut found.checking, true)) {
        return;
    }
    let ExtrasState { source, cache, .. } = &app.settings_dialog.extras;
    let (source, cache) = (source.clone(), cache.clone());
    let places = places(app);
    let install_plugins = shell::preferences(app).install_plugin_updates;
    let plugins = crate::plugins::service(app);
    // Not tied to this window, which may close before the answer comes.
    glib::MainContext::default().spawn_local(async move {
        let work = move || {
            let checked = service::check(&places, (&source, &cache), install_plugins);
            (checked, cache.read_seen())
        };
        let result = gio::spawn_blocking(work).await;
        FOUND.with_borrow_mut(|found| found.checking = false);
        match result {
            Ok((Some(Ok(check)), seen)) => finish(check, seen, &plugins),
            Ok((Some(Err(error)), _)) => {
                tracing::warn!(%error, "unable to check for plugin and integration updates");
            }
            Ok((None, _)) | Err(_) => {}
        }
    });
}

fn finish(check: Check, seen: BTreeSet<String>, plugins: &Rc<crate::plugins::PluginService>) {
    if check.installed {
        plugins.reload_all();
    }
    publish(check.updates, seen);
    share(&Arc::new(check.index));
}

/// Gives every window the list one of them downloaded. Each offers what its own list has, so
/// one left with an older list would count other updates and install other versions.
pub(super) fn share(index: &Arc<Index>) {
    let index = Arc::clone(index);
    for_each_window(move |app| {
        let held = &mut app.settings_dialog.extras.index;
        if held.as_ref().is_some_and(|held| Arc::ptr_eq(held, &index)) {
            return;
        }
        *held = Some(Arc::clone(&index));
        if app.settings_dialog.is_open() {
            refresh_installed(app);
        }
    });
}

fn ready(page: Page) -> Vec<String> {
    FOUND.with_borrow(|found| {
        let updates = found.updates.iter().filter(|u| page.updates(u));
        updates
            .filter(|update| !update.needs_decision())
            .map(|update| update.id.clone())
            .collect()
    })
}

/// Whether [`update_all`] has anything to do.
pub(super) fn any_ready(page: Page) -> bool {
    !ready(page).is_empty()
}

/// The updates [`update_all`] starts: those nothing is changing yet. A second change of an
/// entry would download it again and meet the first.
fn idle(app: &App, page: Page) -> Vec<String> {
    let dialog = &app.settings_dialog;
    let changing = |id: &String| match page {
        Page::Plugins => dialog.extras.busy.contains(id),
        Page::Integrations => dialog.integrations.busy.contains_key(id),
    };
    let mut ready = ready(page);
    ready.retain(|id| !changing(id));
    ready
}

pub(super) fn any_idle(app: &App, page: Page) -> bool {
    !idle(app, page).is_empty()
}

/// Installs the updates that need no decision. The others stay listed, each with its question.
pub(super) fn update_all(app: &mut App, page: Page, tx: &mut Tx) {
    for id in idle(app, page) {
        match page {
            Page::Plugins => actions::install_plugin(app, &id, false, tx),
            Page::Integrations => actions::update_integration(app, &id, tx),
        }
    }
}
