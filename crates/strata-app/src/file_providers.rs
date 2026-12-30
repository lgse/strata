// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use rune::{Pixels, Tx};
use strata_components::{
    context_menu::{Item, Section},
    contract::EntryId,
    progress_dock::Notice,
};
use strata_core::i18n::tr;
use strata_desktop::services::integration_catalog::Category;
use strata_fs::services::file_providers as protocol;
use strata_kit::icons::IconName;

use crate::{
    App,
    error_dialog::{self, Error},
    pane::Pane,
    shell,
    slots::{Later, Part, Place, Scope, Setup, WeakLater},
};

mod freshness;
mod hub;
pub(crate) mod menus;

use hub::{Effect, Hub, Pending, Provider, TargetedEffect, request, spawn_discovery};
use menus::OpenMenu;

const MAX_VISIBLE_SLOTS: usize = 1024;
const NOTICE_SECONDS: f64 = 4.0;
const TICK_INTERVAL: Duration = Duration::from_millis(100);
/// The longest a menu stays undrawn for its providers' answers, so their rows do not push the
/// others about. A provider that misses it adds its rows to the menu on screen.
const MENU_WAIT: Duration = Duration::from_millis(80);
const MENU_POLL: Duration = Duration::from_millis(4);

thread_local! {
    /// Process-wide file-provider hub shared by every open window on the UI thread.
    static SHARED_HUB: RefCell<Weak<RefCell<SharedHub>>> = const { RefCell::new(Weak::new()) };
}

fn next_slot_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn shared_hub() -> Rc<RefCell<SharedHub>> {
    SHARED_HUB.with(|cell| {
        if let Some(existing) = cell.borrow().upgrade() {
            return existing;
        }
        let created = Rc::new(RefCell::new(SharedHub::new()));
        *cell.borrow_mut() = Rc::downgrade(&created);
        created
    })
}

struct SharedHub {
    started: bool,
    timer: Option<Rc<Cell<bool>>>,
    hub: Hub,
    windows: Vec<(u64, WeakLater<App>)>,
}

impl Drop for SharedHub {
    fn drop(&mut self) {
        self.stop_timer();
    }
}

impl SharedHub {
    fn new() -> Self {
        Self {
            started: false,
            timer: None,
            hub: Hub::new(),
            windows: Vec::new(),
        }
    }

    fn register_window(&mut self, slot_id: u64, later: WeakLater<App>) {
        self.windows
            .retain(|(id, existing)| *id != slot_id && existing.is_live());
        self.windows.push((slot_id, later));
    }

    fn unregister_window(&mut self, slot_id: u64) {
        self.windows
            .retain(|(id, later)| *id != slot_id && later.is_live());
        if self.windows.is_empty() {
            self.stop_timer();
        }
    }

    fn stop_timer(&mut self) {
        if let Some(token) = self.timer.take() {
            token.set(false);
        }
    }

    fn ensure_started(shared: &Rc<RefCell<Self>>) {
        let should_arm = {
            let mut state = shared.borrow_mut();
            if !state.started {
                state.started = true;
                state.hub.discovery = Some(spawn_discovery());
                true
            } else {
                !state.hub.idle() && state.timer.is_none()
            }
        };
        if should_arm {
            Self::start_timer(shared);
        }
    }

    fn start_timer(shared: &Rc<RefCell<Self>>) {
        let token = {
            let mut state = shared.borrow_mut();
            if state.timer.is_some() {
                return;
            }
            let token = Rc::new(Cell::new(true));
            state.timer = Some(token.clone());
            token
        };
        let weak = Rc::downgrade(shared);
        glib::timeout_add_local(TICK_INTERVAL, move || {
            if !token.get() {
                return glib::ControlFlow::Break;
            }
            let Some(shared) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if tick_shared(&shared) {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    fn live_windows(&mut self) -> Vec<(u64, Later<App>)> {
        self.windows.retain(|(_, later)| later.is_live());
        self.windows
            .iter()
            .filter_map(|(id, weak)| weak.upgrade().map(|later| (*id, later)))
            .collect()
    }
}

#[derive(Clone, Default)]
struct Presented {
    version: u64,
    badge_key: Option<(String, String)>,
    badge: Option<Pixels>,
    description: String,
}

impl Presented {
    fn is_decorated(&self) -> bool {
        self.badge_key.is_some() || !self.description.is_empty()
    }
}

pub(crate) struct FileProviders {
    slot_id: u64,
    shared: Rc<RefCell<SharedHub>>,
    open_menu: OpenMenu,
    menu_wait: Duration,
    presented: HashMap<EntryId, Presented>,
    next_version: u64,
}

impl Drop for FileProviders {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared.try_borrow_mut() {
            shared.unregister_window(self.slot_id);
        }
    }
}

impl FileProviders {
    fn ensure_started(&self) {
        SharedHub::ensure_started(&self.shared);
    }

    fn clear_all_presentations(&mut self) -> bool {
        let mut changed = false;
        for entry in self.presented.values_mut() {
            if entry.is_decorated() {
                self.next_version += 1;
                entry.version = self.next_version;
                entry.badge_key = None;
                entry.badge = None;
                entry.description.clear();
                changed = true;
            }
        }
        changed
    }

    fn update_presentations(&mut self, visible: &[(EntryId, String)]) -> bool {
        let mut changed = false;
        let mut seen_ids = HashSet::with_capacity(visible.len());
        {
            let shared = self.shared.borrow();
            let mut table = PresentationTable {
                presented: &mut self.presented,
                next_version: &mut self.next_version,
            };
            for (id, path) in visible {
                seen_ids.insert(*id);
                changed |= table.present_entry(&shared.hub, *id, path);
            }
        }
        changed | self.clear_unseen(&seen_ids)
    }

    fn clear_unseen(&mut self, seen_ids: &HashSet<EntryId>) -> bool {
        let mut changed = false;
        self.presented.retain(|id, entry| {
            if seen_ids.contains(id) {
                return true;
            }
            if entry.is_decorated() {
                changed = true;
            }
            false
        });
        changed
    }
}

struct PresentationTable<'a> {
    presented: &'a mut HashMap<EntryId, Presented>,
    next_version: &'a mut u64,
}

impl PresentationTable<'_> {
    fn present_entry(&mut self, hub: &Hub, id: EntryId, path: &str) -> bool {
        let badges = hub.badges(path);
        let description = badges
            .iter()
            .map(|b| format!("{}: {}", b.provider, b.description))
            .collect::<Vec<_>>()
            .join("; ");
        let first = badges.first();
        let badge_key = first.map(|b| (b.provider.to_owned(), b.icon_id.to_owned()));
        let badge = first.map(|b| b.pixels.clone());
        if badge_key.is_none() && description.is_empty() {
            return self
                .presented
                .remove(&id)
                .is_some_and(|entry| entry.is_decorated());
        }
        let entry = self.presented.entry(id).or_default();
        if entry.badge_key == badge_key && entry.description == description {
            return false;
        }
        *self.next_version += 1;
        entry.version = *self.next_version;
        entry.badge_key = badge_key;
        entry.badge = badge;
        entry.description = description;
        true
    }
}

fn tick_shared(shared: &Rc<RefCell<SharedHub>>) -> bool {
    let (idle, effects, windows) = {
        let mut state = shared.borrow_mut();
        if state.timer.is_none() {
            return false;
        }
        let windows = state.live_windows();
        if windows.is_empty() {
            state.stop_timer();
            return false;
        }
        let mut effects = Vec::new();
        state.hub.drain(&mut effects);
        let idle = state.hub.idle();
        if idle {
            state.stop_timer();
        }
        (idle, effects, windows)
    };
    dispatch_effects(effects, &windows);
    for (_, later) in &windows {
        later.then(move |app, tx| sync_window(app, idle, tx));
    }
    crate::host::queues::wake_pending();
    !idle
}

fn dispatch_effects(effects: Vec<TargetedEffect>, windows: &[(u64, Later<App>)]) {
    for TargetedEffect { owner, effect } in effects {
        if let Some((_, later)) = windows.iter().find(|(id, _)| *id == owner) {
            later.then(move |app, tx| apply_effects(app, vec![effect], tx));
        }
    }
}

fn sync_window(app: &mut App, idle: bool, _tx: &mut Tx) -> bool {
    if idle {
        let cleared = app.file_providers.clear_all_presentations();
        let menu_changed = refresh_open_menu(app);
        return cleared || menu_changed;
    }
    let visible = visible_native_entries(app);
    let paths: Vec<String> = visible.iter().map(|(_, p)| p.clone()).collect();
    app.file_providers
        .shared
        .borrow_mut()
        .hub
        .request_missing_decorations(&paths);
    let dec_changed = app.file_providers.update_presentations(&visible);
    let menu_changed = refresh_open_menu(app);
    dec_changed || menu_changed
}

fn refresh_open_menu(app: &mut App) -> bool {
    if !app.menu.state.is_open() {
        app.file_providers.open_menu.clear();
        return false;
    }
    let Some(key) = app.file_providers.open_menu.key().cloned() else {
        return false;
    };
    let send_to_available = app.file_providers.open_menu.send_to_available();
    let built = {
        let mut shared = app.file_providers.shared.borrow_mut();
        let result = shared.hub.menu(&key);
        menus::build_menu(&shared.hub.providers, result, send_to_available)
    };
    let slot = app.menu.provider_slot();
    let (state, open_send_to) = app.menu.state_and_send_to_mut();
    app.file_providers
        .open_menu
        .refresh_with_send_to(state, slot, built, |model, send_to| {
            open_send_to.apply_providers(model, send_to)
        })
}

fn apply_effects(app: &mut App, effects: Vec<Effect>, tx: &mut Tx) -> bool {
    let had_effects = !effects.is_empty();
    for effect in effects {
        match effect {
            Effect::Dialog(detail) => {
                error_dialog::show(
                    app,
                    Error::information(
                        tr("File availability"),
                        tr("Reported by the file provider"),
                        detail,
                    ),
                );
            }
            Effect::Notice { heading, message } => {
                let notice = Notice::new(message)
                    .heading(heading)
                    .shown_for(NOTICE_SECONDS);
                crate::transfer::show_notice(app, notice, tx);
            }
        }
    }
    had_effects
}

fn visible_native_entries(app: &App) -> Vec<(EntryId, String)> {
    let Some(view) = shell::shown_view(app) else {
        return Vec::new();
    };
    let view_rows = &view.rows;
    let rows = if (view.shows)("list") {
        pane_visible_rows(&app.list.single.pane, app)
    } else if (view.shows)("icons") {
        pane_visible_rows(&app.icons.single.pane, app)
    } else {
        app.columns.visible_rows()
    };
    let mut out = Vec::with_capacity(rows.len().min(MAX_VISIBLE_SLOTS));
    for (depth, id) in rows {
        if out.len() >= MAX_VISIBLE_SLOTS {
            break;
        }
        let location = crate::filter::targets::at(app, depth, id)
            .map(|e| e.location)
            .or_else(|| {
                let pos = (view_rows.position)(app, (depth, id))?;
                Some(app.browser.entry_at(depth, pos)?.location)
            });
        if let Some(path) = location
            .as_ref()
            .and_then(|loc| valid_native_path(loc.native_path()))
        {
            out.push((id, path));
        }
    }
    out
}

pub(crate) fn visible_row_range(len: usize, vis: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let start = vis.start.min(len);
    let end = vis.end.min(len);
    if start >= end {
        0..len.min(protocol::PATH_LIMIT)
    } else {
        start..end
    }
}

fn pane_visible_rows(pane: &Pane, app: &App) -> Vec<(usize, EntryId)> {
    if app.filter.pane.shows() {
        let Some(depth) = pane.depth().or_else(|| app.browser.active_depth()) else {
            return Vec::new();
        };
        let source = app.filter.pane.source();
        let range = visible_row_range(source.len(), app.filter.pane.collection().visible_range());
        return range.map(|i| (depth, source.id_at(i))).collect();
    }
    let (Some(depth), Some(listing)) = (pane.depth(), pane.listing()) else {
        return Vec::new();
    };
    use strata_components::contract::EntrySource as _;
    let range = visible_row_range(listing.len(), pane.collection().visible_range());
    range.map(|i| (depth, listing.id_at(i))).collect()
}

fn valid_native_path(path: Option<&Path>) -> Option<String> {
    let text = path?.to_str()?;
    (Path::new(text).is_absolute() && text.len() <= 16384 && !text.contains('\0'))
        .then(|| text.to_owned())
}

/// Starts watching a newly opened context menu and returns its initial provider sections
/// and `Send to…` items.
pub(crate) fn begin_menu(
    app: &mut App,
    paths: Option<Vec<PathBuf>>,
    background: bool,
    send_to_available: bool,
    _tx: &mut Tx,
) -> (Vec<Section>, Vec<Item>) {
    app.file_providers.ensure_started();
    let key = paths.and_then(|paths| menus::menu_key(&paths, background));
    let built = {
        let mut shared = app.file_providers.shared.borrow_mut();
        let initial = match &key {
            Some(k) => shared.hub.menu(k),
            None => Vec::new(),
        };
        menus::build_menu(&shared.hub.providers, initial, send_to_available)
    };
    app.file_providers
        .open_menu
        .begin_with_send_to(key, send_to_available, built)
}

/// Leaves the menu just opened undrawn until its providers answer, or for `MENU_WAIT` at most.
/// Does nothing when no provider was asked, or when each has an earlier answer to show.
pub(crate) fn conceal_until_answered(app: &mut App) {
    let Some(key) = app.file_providers.open_menu.key().cloned() else {
        return;
    };
    if !app.file_providers.shared.borrow().hub.awaits_menu(&key) {
        return;
    }
    app.menu.state.conceal();
    let waiting = app.file_providers.open_menu.begin_wait();
    let deadline = Instant::now() + app.file_providers.menu_wait;
    let shared = Rc::downgrade(&app.file_providers.shared);
    let later = shell::window_later(app).downgrade();
    glib::timeout_add_local(MENU_POLL, move || {
        let (true, Some(shared), Some(later)) = (waiting.get(), shared.upgrade(), later.upgrade())
        else {
            return glib::ControlFlow::Break;
        };
        if Instant::now() < deadline && !menu_answered(&shared, &key) {
            return glib::ControlFlow::Continue;
        }
        let waiting = waiting.clone();
        later.then(move |app: &mut App, _| {
            if !waiting.replace(false) {
                return false;
            }
            refresh_open_menu(app);
            app.menu.state.reveal()
        });
        crate::host::queues::wake_pending();
        glib::ControlFlow::Break
    });
}

/// Takes in what the providers sent since the last look, which `TICK_INTERVAL` is too slow for.
fn menu_answered(shared: &Rc<RefCell<SharedHub>>, key: &menus::MenuKey) -> bool {
    let (answered, effects, windows) = {
        let mut state = shared.borrow_mut();
        let mut effects = Vec::new();
        state.hub.drain(&mut effects);
        (!state.hub.awaits_menu(key), effects, state.live_windows())
    };
    dispatch_effects(effects, &windows);
    answered
}

/// Stops watching the active context menu when it closes or is replaced by a non-provider menu.
pub(crate) fn clear_menu(app: &mut App) {
    app.file_providers.open_menu.clear();
}

/// Dispatches an activated `"provider:<idx>:<id>"` item from the context menu.
pub(crate) fn activate_menu_action(app: &mut App, action: &str, tx: &mut Tx) {
    let Some(chosen) = app.file_providers.open_menu.take_activation(action) else {
        app.file_providers.open_menu.clear();
        return;
    };
    let owner = app.file_providers.slot_id;
    let immediate = {
        let mut shared = app.file_providers.shared.borrow_mut();
        if chosen.provider >= shared.hub.providers.len() {
            return;
        }
        let mut req = request("activate", chosen.paths, chosen.background);
        req.action = Some(chosen.action_id);
        req.context = chosen.context;
        shared.hub.send(
            chosen.provider,
            req,
            Pending::Activate(chosen.provider, owner),
        )
    };
    SharedHub::start_timer(&app.file_providers.shared);
    if let Some(TargetedEffect { effect, .. }) = immediate {
        apply_effects(app, vec![effect], tx);
    }
}

fn reset_window_for_reload(app: &mut App) -> bool {
    let cleared_presentations = app.file_providers.clear_all_presentations();
    // Retain `open_menu.key` while the menu stays open so rediscovered providers repopulate it,
    // while immediately stripping stale provider sections and leaf activations.
    let cleared_menu = if app.menu.state.is_open() && app.file_providers.open_menu.key().is_some() {
        let slot = app.menu.provider_slot();
        let (state, open_send_to) = app.menu.state_and_send_to_mut();
        app.file_providers.open_menu.refresh_with_send_to(
            state,
            slot,
            (Vec::new(), Vec::new(), HashMap::new()),
            |model, send_to| open_send_to.apply_providers(model, send_to),
        )
    } else {
        app.file_providers.open_menu.clear();
        false
    };
    cleared_presentations || cleared_menu
}

/// The semantic icon standing for an integration without artwork of its own.
pub(crate) fn category_icon(category: Option<Category>) -> IconName {
    match category {
        Some(Category::Cloud) => IconName::Cloud,
        Some(Category::Devices) => IconName::Smartphone,
        Some(Category::VersionControl) => IconName::GitBranch,
        Some(Category::Other) | None => IconName::Blocks,
    }
}

/// Stops running providers and rediscovers registrations under the providers config directory.
/// Returns whether the calling window's visible provider state changed and needs a redraw.
pub(crate) fn reload(app: &mut App) -> bool {
    let self_id = app.file_providers.slot_id;
    let others = {
        let mut shared = app.file_providers.shared.borrow_mut();
        shared.started = true;
        shared.hub.reload(spawn_discovery());
        shared.live_windows()
    };
    SharedHub::start_timer(&app.file_providers.shared);
    let changed = reset_window_for_reload(app);
    for (id, later) in others {
        if id != self_id {
            later.then(|other, _| reset_window_for_reload(other));
        }
    }
    crate::host::queues::wake_pending();
    changed
}

/// Stops the shared hub's timer and provider clients when the process shuts down.
pub(crate) fn shutdown() {
    let existing = SHARED_HUB.with(|cell| cell.borrow().upgrade());
    if let Some(shared) = existing
        && let Ok(mut state) = shared.try_borrow_mut()
    {
        state.stop_timer();
        state.hub.shutdown();
    }
}

pub(crate) fn badge_version(app: &App, id: EntryId) -> u64 {
    app.file_providers
        .presented
        .get(&id)
        .map_or(0, |p| p.version)
}

pub(crate) fn badge_pixels(app: &App, id: EntryId) -> Option<Pixels> {
    app.file_providers
        .presented
        .get(&id)
        .and_then(|p| p.badge.clone())
}

pub(crate) fn badge_description(app: &App, id: EntryId) -> Option<&str> {
    app.file_providers
        .presented
        .get(&id)
        .map(|p| p.description.as_str())
        .filter(|d| !d.is_empty())
}

pub(crate) fn combine_description(base: Option<String>, extra: Option<&str>) -> Option<String> {
    match (
        base.filter(|b| !b.is_empty()),
        extra.filter(|e| !e.is_empty()),
    ) {
        (Some(base), Some(extra)) => Some(format!("{base}, {extra}")),
        (Some(base), None) => Some(base),
        (None, Some(extra)) => Some(extra.to_owned()),
        (None, None) => None,
    }
}

impl Part for FileProviders {
    const PLACE: Place<App> = Place::Overlays(|_, _| None);
    const SCOPE: Scope = Scope::Window;

    fn new(setup: &Setup<'_>) -> Self {
        let slot_id = next_slot_id();
        let shared = shared_hub();
        shared
            .borrow_mut()
            .register_window(slot_id, setup.later.downgrade());
        Self {
            slot_id,
            shared,
            open_menu: OpenMenu::default(),
            menu_wait: MENU_WAIT,
            presented: HashMap::new(),
            next_version: 0,
        }
    }

    fn poll(app: &mut App, _: f64, _: &mut Tx) -> bool {
        app.file_providers.ensure_started();
        false
    }
}

#[cfg(test)]
mod tests;
