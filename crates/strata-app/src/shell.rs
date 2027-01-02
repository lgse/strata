// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    rc::{Rc, Weak},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use rune::{Cx, Tx, WindowBackdrop, WindowHandle};
use strata_components::contract::EntryId;
use strata_components::header::WindowChrome;
use strata_components::thumbnails::{Settings, ThumbnailStore};
use strata_core::model::Location;
use strata_desktop::settings::{
    TouchpadScrollSpeed, TrashedCustomizations, sort_preferences, trashed::TrashedValues,
};
use strata_fs::{
    adapters::{LocalFileSource, LocalOperationProvider, RecentRemovalState},
    app::{Browser, BrowserEvent, FreshnessInput},
    services::ItemIdentity,
};

use crate::{
    App, Built, PARTS,
    commands::{self, Holds, Live},
    events, filter, folder_views, launch, pane,
    settings::Saved,
    slots::{Entry, Heard, Ids, Inbox, Later, Registry, Setup, ShownView, TabKey, View, Worn},
    startup::UiThread,
};

mod activity;
mod chrome;
pub(crate) mod close_guard;
mod held;
mod ids_prune;
mod preferences;
mod presence;
mod siblings;
pub(crate) mod tab_location;
pub(crate) mod tabs;
mod thumbnail_budget;
pub(crate) mod view_modes;

use activity::activity_label;
pub(crate) use activity::{begin_activity, begin_activity_later};
#[cfg(test)]
pub(crate) use chrome::ACTIVITY_KEY;
pub(crate) use chrome::{
    Face, close_window, files_boundary, header_last, restart_application_async, view,
};
use chrome::{Labels, close_window_for_restart};
#[cfg(test)]
pub(crate) use chrome::{header_commands, restart_application};
pub(crate) use held::{held_modifiers, modifiers};
#[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
pub(crate) use preferences::set_system_dark;
use preferences::{PowerMonitorGuard, WindowServices, sync_browser_freshness};
pub(crate) use preferences::{
    adopt_custom_themes, adopt_omarchy, adopt_overrides, adopt_window_radius,
    follow_another_window, follow_look, follow_look_tx, language_restart_required,
    reload_custom_themes, resync_column_sorts, sync_default_preferences, sync_folder_sorts,
    sync_freshness, sync_live_preferences, sync_preserve_fill_on_removal, themes,
};
#[cfg(test)]
pub(crate) use preferences::{reload_omarchy, reload_overrides};
pub(crate) use presence::window_shown;
pub(crate) use siblings::{
    all_browsers, for_each_window, live_update_preferences, register_formatting, share_settings,
    window_id, window_later,
};
use tabs::{Here, Tabs};

/// What the window keeps for itself, beside the parts' state.
pub(crate) struct Window {
    /// Which of the process's windows this is: none has the same.
    id: u64,
    settings: Saved,
    events: Inbox<App>,
    /// The shown tab's own bits: the view it shows, and what its views share.
    here: Here,
    /// The window's tabs, and what each hidden one keeps.
    tabs: Tabs,
    /// Which view the shown tab shows, as a part the window keeps one of reads it later.
    shown: ShownView,
    /// `(view_kind, mounted_at_commit)` last built by `chrome::Placed::build`, so a view swap
    /// lands its entering subtree whole across every measure pass of that commit.
    rendered_view: Cell<Option<(std::any::TypeId, u64)>>,
    /// `(tab_key, mounted_at_commit)` last built by `chrome::view`, so a tab switch lands its
    /// entering subtree whole across every measure pass of that commit.
    rendered_tab: Cell<Option<(TabKey, u64)>>,
    /// The table that names an entry for the components: every part holds the same one.
    ids: Ids,
    /// A navigation or tab close may leave stale IDs until queued updates settle.
    ids_prune_pending: bool,
    /// The saved item colours and icons, indexed by [`EntryId`].
    worn: Rc<Worn>,
    /// Customizations of trashed items kept in memory for Put back or undo during this session.
    trashed_customizations: TrashedValues<TrashedCustomizations>,
    /// Whether queued item relocations, removals or restores mutated `settings` this batch.
    customizations_dirty: bool,
    /// The browser's active location as of the last `poll`: what the title names.
    location: Option<Location>,
    title: String,
    /// Latest window-manager chrome snapshot read from `Cx` during `view` (for `header_last`).
    chrome: Cell<WindowChrome>,
    /// Whether the active surface and compositor support `WindowBackdrop::Blur`.
    backdrop_blur_supported: Cell<bool>,
    /// Last `WindowBackdrop` requested from Rune for this window.
    requested_backdrop: Cell<WindowBackdrop>,
    applied_touchpad_speed: Option<TouchpadScrollSpeed>,
    /// Native window handle bound in `on_window`, used when blur support changes asynchronously.
    window_handle: Option<WindowHandle>,
    /// Link back to the owning browser window when this `App` hosts a standalone preview window.
    preview_host: Option<crate::preview::window::PreviewWindowHost>,
    #[cfg(test)]
    close_requested: bool,
    #[cfg(test)]
    file_source: Option<Rc<dyn strata_fs::services::FileSource>>,
    #[cfg(test)]
    open_argument_probe: Option<Rc<dyn crate::application::argument::ProbeOps>>,
    #[cfg(test)]
    open_argument_connecting_delay: Option<std::time::Duration>,
    /// Whether the window has keyboard focus.
    active: bool,
    /// Whether the window is on screen ([`presence`]).
    on_screen: bool,
    /// The modifier keys held down in the window ([`held`]).
    held: rune::Mods,
    /// What the key catalog reads of the settings at each press and label.
    keys: Rc<Live>,
    labels: Labels,
    applied: (u64, u64),
    thumbnails: ThumbnailStore,
    /// Shared image cache for mipmapped uploads (`ImageCache::rgba_into`); `None` in headless tests.
    image_cache: Option<std::sync::Arc<rune::ImageCache>>,
    /// The store's place in the process's budget ([`thumbnail_budget`]).
    _thumbnail_share: thumbnail_budget::Share,
    /// Requeues thumbnails stopped by a file operation once its fence lifts.
    _thumbnail_operations: strata_core::file_activity::Subscription,
    /// The per-folder views, one store for the process ([`crate::folder_views`]).
    folder_views: folder_views::Kept,
    /// Theme library, Omarchy state, and system appearance monitor (`crate::theme`).
    themes: crate::theme::ThemeEngine,
    /// Whether the host allows motion (`Offscreen::without_animations` clears it).
    animations_allowed: bool,
    /// Active desktop reduced-motion preference synced from `Cx::system_reduced_motion()`.
    system_reduced_motion: bool,
    /// Latest `Cx::system_reduced_motion()` observed during `shell::view`.
    seen_system_reduced_motion: Cell<bool>,
    /// Active desktop text-scaling factor baked into `App::look` and `ResponsiveLayout`.
    text_scale: f32,
    /// Latest sanitized `Cx::system_text_scale()` observed during `shell::view`.
    seen_text_scale: Cell<f32>,
    /// System power-saver state (`gio::PowerProfileMonitor`).
    power_saver: bool,
    _power_monitor: Option<PowerMonitorGuard>,
    /// In-flight deduplication state for `recent:///` registry removals.
    recent_removal: RecentRemovalState,
    /// Whether a modal layer was open at the last poll ([`grab`]).
    grab: grab::Grab,
    /// In-flight background activities shown in the header bar ([`activity`]).
    activity: activity::ActivityState,
    /// Closing shield lifecycle for animated top-level dialogs built in `Slot::Dialogs`.
    dialog_shield: strata_components::dialog::ClosingShield,
    size: (f32, f32),
    /// The size of the window's first layout.
    opened_size: (f32, f32),
}

/// Rows handed over between two frames after the first 128: enough to keep Rune's O(k) key scans
/// (#203) few, and little enough that a large folder does not freeze the window while it fills.
const RUNE_TAIL_PUBLISH_CHUNK: usize = 16_384;

fn browser_with_source(
    source: Rc<dyn strata_fs::services::FileSource>,
    saved: &strata_desktop::settings::Preferences,
) -> Rc<Browser> {
    let browser = Browser::with_preferences(source, sort_preferences(saved));
    browser.set_publication_chunks(RUNE_TAIL_PUBLISH_CHUNK, RUNE_TAIL_PUBLISH_CHUNK);
    browser.set_operation_provider(Rc::new(LocalOperationProvider));
    browser.set_preserve_fill_on_removal(saved.tenxer_mode);
    browser
}

fn browser_for(saved: &strata_desktop::settings::Preferences) -> Rc<Browser> {
    browser_with_source(Rc::new(LocalFileSource), saved)
}

#[cfg(test)]
fn browser_for_window(
    window: &Window,
    saved: &strata_desktop::settings::Preferences,
) -> Rc<Browser> {
    match &window.file_source {
        Some(source) => browser_with_source(Rc::clone(source), saved),
        None => browser_for(saved),
    }
}

pub(super) struct TabAttach<'a> {
    pub(super) events: &'a Inbox<App>,
    pub(super) folder_views: &'a folder_views::Kept,
    pub(super) freshness_hold: &'a Rc<Cell<bool>>,
    pub(super) power_saver: bool,
    /// The presence the new tab's browser starts with ([`presence`]).
    pub(super) presence: strata_fs::app::Presence,
}

fn attach(
    ctx: TabAttach<'_>,
    (browser, parts): (&Rc<Browser>, Registry<'static, App>),
    setup: &Setup<'_>,
    key: TabKey,
) -> bool {
    let grouped = parts
        .shown()
        .is_some_and(|view| mount(browser, view, setup.settings));
    let mut listeners = parts.listeners(setup);
    listeners.push(Box::new(hear));
    ctx.events.observe_for(browser, listeners, Some(key));
    let queue = ctx.events.later();
    // The browser's sort or hidden-files choice changed: the saved settings follow it.
    browser.observe_preferences(move |view| {
        queue.then(move |app: &mut App, _: &mut Tx| {
            app.window.settings.store_view(view);
            false
        });
    });
    let queue = ctx.events.later();
    let observed = Rc::downgrade(browser);
    browser.observe(move |event| follow_item_lifecycle(event, key, &observed, &queue));
    let queue = ctx.events.later();
    browser.observe_navigation(move || {
        queue.then(move |app: &mut App, tx: &mut Tx| tabs::refresh_location(app, key, tx));
    });
    crate::transfer::observe_tab_operations(browser, key, ctx.events.later());
    ctx.folder_views.follow_sorts(browser, setup.settings);
    let hold = Rc::clone(ctx.freshness_hold);
    browser.set_freshness_hold(move || hold.get());
    sync_browser_freshness(
        browser,
        parts.shown(),
        setup.settings.watch_network_folders,
        ctx.power_saver,
    );
    presence::give(browser, ctx.presence);
    grouped
}

fn follow_item_lifecycle(
    event: &BrowserEvent,
    key: TabKey,
    browser: &Weak<Browser>,
    queue: &Later<App>,
) {
    match event {
        BrowserEvent::ItemRelocated { from, to, merged } => {
            on_item_relocated(from, to, *merged, queue);
        }
        BrowserEvent::ItemRemoved {
            location,
            trash_identity,
        } => {
            on_item_removed(location, *trash_identity, queue);
        }
        BrowserEvent::ItemRestored { location, identity } => {
            on_item_restored(location, *identity, queue);
        }
        BrowserEvent::LoadFailed {
            depth, not_mounted, ..
        } => {
            if *not_mounted
                && let Some(location) = browser.upgrade().and_then(|b| b.location_at(*depth))
            {
                crate::remote_status::mark_error(&location);
            }
            on_load_failed(*depth, browser, queue);
        }
        BrowserEvent::LoadFinished {
            depth, kept: false, ..
        } => {
            if let Some(b) = browser.upgrade()
                && !b.column_disconnected(*depth)
                && let Some(location) = b.location_at(*depth)
            {
                crate::remote_status::clear_error(&location);
            }
        }
        BrowserEvent::ColumnDisconnected {
            depth,
            disconnected,
        } => {
            if let Some(location) = browser.upgrade().and_then(|b| b.location_at(*depth)) {
                if *disconnected {
                    crate::remote_status::mark_error(&location);
                } else {
                    crate::remote_status::clear_error(&location);
                }
            }
            crate::host::queues::wake_pending();
        }
        BrowserEvent::LocationNavigationRejected { error, .. } => {
            on_location_navigation_rejected(key, error, browser, queue);
        }
        _ => {}
    }
}

fn on_location_navigation_rejected(
    key: TabKey,
    error: &strata_fs::services::LocationValidationError,
    browser: &Weak<Browser>,
    queue: &Later<App>,
) {
    if matches!(
        error,
        strata_fs::services::LocationValidationError::NotMounted(_)
            | strata_fs::services::LocationValidationError::Mountable(_)
    ) {
        return;
    }
    let Some(generation) = browser
        .upgrade()
        .map(|browser| browser.navigation_generation())
    else {
        return;
    };
    queue.then(move |app: &mut App, tx: &mut Tx| {
        tabs::clear_awaited_for_generation(app, key, generation, tx)
    });
}

fn on_item_relocated(from: &Location, to: &Location, merged: bool, queue: &Later<App>) {
    if from.native_path().is_none() {
        return;
    }
    let (from, to) = (from.clone(), to.clone());
    queue.then(move |app: &mut App, tx: &mut Tx| {
        if let Some(from_path) = from.native_path() {
            app.window.customizations_dirty |= app.window.settings.mutate(|preferences| {
                preferences.relocate_item_customizations(from_path, to.native_path(), merged)
            });
        }
        folder_views::relocate(app, &from, &to, merged, tx)
    });
}

fn on_item_removed(location: &Location, trash_identity: Option<ItemIdentity>, queue: &Later<App>) {
    if location.native_path().is_none() {
        return;
    }
    let location = location.clone();
    queue.then(move |app: &mut App, tx: &mut Tx| {
        if let Some(path) = location.native_path() {
            let Window {
                settings,
                trashed_customizations,
                customizations_dirty,
                ..
            } = &mut app.window;
            *customizations_dirty |= settings.mutate(|preferences| {
                preferences.forget_item_customizations(path, trash_identity, trashed_customizations)
            });
        }
        folder_views::forget_within(app, &location, trash_identity, tx)
    });
}

fn on_item_restored(location: &Location, identity: Option<ItemIdentity>, queue: &Later<App>) {
    if location.native_path().is_none() || identity.is_none() {
        return;
    }
    let location = location.clone();
    queue.then(move |app: &mut App, tx: &mut Tx| {
        if let (Some(path), Some(identity)) = (location.native_path(), identity) {
            let Window {
                settings,
                trashed_customizations,
                customizations_dirty,
                ..
            } = &mut app.window;
            *customizations_dirty |= settings.mutate(|preferences| {
                preferences.restore_item_customizations(path, identity, trashed_customizations)
            });
        }
        folder_views::restore(app, &location, identity, tx)
    });
}

fn on_load_failed(depth: usize, browser: &Weak<Browser>, queue: &Later<App>) {
    let Some(location) = browser
        .upgrade()
        .and_then(|browser| browser.location_at(depth))
    else {
        return;
    };
    if location.native_path().is_none() {
        return;
    }
    queue.then(move |app: &mut App, _: &mut Tx| {
        folder_views::forget_missing_folder(app, &location);
        false
    });
}

fn hear(event: &BrowserEvent, _: &Browser, heard: &mut Heard<'_, App>) {
    let moved = matches!(
        event,
        BrowserEvent::Reset
            | BrowserEvent::ColumnsTruncated { .. }
            | BrowserEvent::ColumnAdded { .. }
            | BrowserEvent::ColumnsRelocated { .. }
            | BrowserEvent::FocusChanged { .. }
            | BrowserEvent::SelectionSetChanged { .. }
    );
    if moved {
        heard.then(App::retitle);
    }
    if let BrowserEvent::FolderSortChosen {
        location,
        sort_key,
        sort_direction,
        name_comparison,
    } = event
    {
        let (location, options) = (
            location.clone(),
            (*sort_key, *sort_direction, *name_comparison),
        );
        heard.then(move |app: &mut App, tx: &mut Tx| {
            folder_views::chosen(app, &location, options, tx);
            false
        });
    }
}

/// Names the window for the shown tab, whether or not its location changed.
fn retitle_now(app: &mut App, tx: &mut Tx) {
    app.window.location = None;
    app.retitle(tx);
}

fn grouping_changed(app: &App) -> bool {
    shown_view(app).is_some_and(|view| {
        let wanted = preferences(app).group_by_type && view.supports_type_grouping;
        wanted != app.window.here.grouped
    })
}

const PREVIEW_WINDOW_PARTS: &[Entry<App>] = &[
    Entry::of::<crate::menus::Menu>("menu"),
    Entry::of::<crate::preview::Preview>("preview"),
    Entry::of::<crate::tenxer::Tenxer>("tenxer"),
    Entry::of::<crate::plugins::Plugins>("plugins"),
    Entry::of::<crate::dnd::Dnd>("dnd"),
    Entry::of::<crate::archive::Archive>("archive"),
    Entry::of::<crate::open_failed::OpenFailed>("open_failed"),
    Entry::of::<crate::open_with::OpenWith>("open_with"),
    Entry::of::<crate::error_dialog::ErrorDialog>("error_dialog"),
];

impl App {
    pub(crate) fn new(ui: &UiThread, settings: Saved) -> Self {
        Self::over(PARTS, ui, settings)
    }

    pub(crate) fn new_chooser(
        ui: &UiThread,
        settings: Saved,
        spec: (
            crate::portal::ChooserRequest,
            Rc<crate::chooser::source::ChooserFileSource>,
            Option<crate::chooser::state::DestinationHost>,
            crate::portal::Completion,
        ),
    ) -> Self {
        let (request, source, destination_host, completion) = spec;
        let saved = settings.preferences();
        let browser = Browser::with_preferences(source.clone(), sort_preferences(saved));
        browser.set_chooser_mode(true);
        browser.set_operation_provider(Rc::new(LocalOperationProvider));
        browser.set_preserve_fill_on_removal(saved.tenxer_mode);
        let title = request.title.clone();
        let mut app = Self::over_browser(PARTS, settings, (browser, title));
        let _ = ui;
        crate::chooser::mount_request(&mut app, request, source, (destination_host, completion));
        crate::preview::sync_chooser_mode(&mut app);
        // Choosers never run `start`, which queues this for browser windows.
        app.queue_saved_font();
        app
    }

    pub(crate) fn new_preview_window(
        _ui: &UiThread,
        settings: Saved,
        host: crate::preview::window::PreviewWindowHost,
        active: bool,
    ) -> Self {
        let browser = browser_for(settings.preferences());
        let title = strata_core::i18n::tr("Preview");
        let mut app =
            Self::over_browser_kind(PREVIEW_WINDOW_PARTS, settings, (browser, title), true);
        app.window.preview_host = Some(host);
        if !active {
            app.window.active = false;
            app.window.settings.set_window_active(false);
            follow_look(&mut app);
        }
        app.queue_saved_font();
        app
    }

    pub(crate) fn is_preview_window(&self) -> bool {
        self.window.preview_host.is_some()
    }

    pub(crate) fn preview_host(&self) -> Option<&crate::preview::window::PreviewWindowHost> {
        self.window.preview_host.as_ref()
    }

    pub(crate) fn preview_host_mut(
        &mut self,
    ) -> Option<&mut crate::preview::window::PreviewWindowHost> {
        self.window.preview_host.as_mut()
    }

    pub(crate) fn set_window_title(&mut self, title: String) {
        self.window.title = title;
    }

    pub(crate) fn over(parts: &'static [Entry<App>], _ui: &UiThread, settings: Saved) -> Self {
        let browser = browser_for(settings.preferences());
        Self::over_browser(parts, settings, (browser, title_for(None)))
    }

    #[cfg(test)]
    pub(crate) fn with_source(
        source: Rc<dyn strata_fs::services::FileSource>,
        _ui: &UiThread,
        settings: Saved,
    ) -> Self {
        let browser = browser_with_source(Rc::clone(&source), settings.preferences());
        let mut app = Self::over_browser(PARTS, settings, (browser, title_for(None)));
        app.window.file_source = Some(source);
        app
    }

    fn over_browser(
        parts: &'static [Entry<App>],
        settings: Saved,
        (browser, title): (Rc<Browser>, String),
    ) -> Self {
        let is_chooser = browser.is_chooser_mode();
        Self::over_browser_kind(parts, settings, (browser, title), is_chooser)
    }

    fn over_browser_kind(
        parts: &'static [Entry<App>],
        mut settings: Saved,
        (browser, title): (Rc<Browser>, String),
        secondary: bool,
    ) -> Self {
        let events = Inbox::new();
        if !secondary {
            crate::settings_dialog::register_updates_window(events.later());
        }
        let services = WindowServices::load(&mut settings, &events.later(), secondary);
        let saved = settings.preferences();
        strata_core::util::set_date_format(saved.date_format());
        let (built, mut window, look) =
            Window::build(parts, settings, (events, &browser, services));
        window.title = title;
        let app = Self::assemble(look, browser, window, built);
        if !secondary {
            siblings::register_tab_activity(app.window.id, app.transfer.preparing_count());
            siblings::register_tab_activity(app.window.id, app.undo.checking_count());
            siblings::register_tab_activity(app.window.id, app.trash.emptying_count());
        }
        app
    }

    /// The window's size in whole points, once it has been laid out.
    pub(crate) fn window_size(&self) -> Option<(i32, i32)> {
        whole_points(self.window.size)
    }

    pub(crate) fn open(&self, location: Location) {
        self.browser.navigate(location);
    }

    /// Queues the saved interface font as a families transaction: Rune starts every
    /// window in the bundled families, and a window whose `Look` already holds the
    /// font sees no change for `Theme::apply_tx` to pick up.
    pub(crate) fn queue_saved_font(&self) {
        self.window.events.later().then(|app, tx| {
            let Some(font) = &app.look.font else {
                return false;
            };
            tx.set_font_families(font.ui.clone(), font.mono.clone());
            true
        });
    }

    pub(crate) fn start(&mut self, initial: launch::Initial) {
        crate::remote_status::ensure_watching();
        self.queue_saved_font();
        match initial {
            launch::Initial::Explicit(location) => self.open(location),
            launch::Initial::Plain(restored) => tabs::session::queue_plain_start(self, restored),
            launch::Initial::Present => tabs::session::queue_present_start(self),
            launch::Initial::Argument(location) => {
                crate::application::open_argument(self, location)
            }
            launch::Initial::Unavailable(target) => {
                crate::application::open_unavailable(self, target)
            }
            launch::Initial::Reveal(request) => crate::application::open_reveal(self, request),
            launch::Initial::Unlock(target) => {
                tabs::session::queue_clean_start(self);
                crate::sidebar::unlock_argument::begin(self, target);
            }
        }
        crate::settings_dialog::schedule_startup_update_check(self);
        crate::theme::schedule_legacy_stylesheet_notice(self);
    }

    pub(crate) fn retitle(&mut self, tx: &mut Tx) -> bool {
        if self.is_preview_window() {
            return false;
        }
        let key = self.window.here.key;
        tabs::refresh_tab_location(self, key);
        let location = tabs::located(self, key);
        if location == self.window.location {
            return false;
        }
        if !self.browser.is_chooser_mode() {
            self.window.title = title_for(location.as_ref());
        }
        tx.set_title(self.window.title.clone());
        self.window.location = location;
        self.window.ids_prune_pending = true;
        true
    }

    fn chrome(&self) -> WindowChrome {
        self.window.chrome.get()
    }
}

impl App {
    pub(crate) fn take_yield_paint(&self) -> bool {
        self.window.events.take_yield_paint()
    }
}

/// What the offscreen host reads.
#[cfg(any(test, feature = "qa"))]
impl App {
    /// The window title this state last asked for.
    pub(crate) fn title(&self) -> &str {
        &self.window.title
    }
}

#[cfg(any(test, feature = "qa", feature = "rune-tooling"))]
impl App {
    /// Whether the browser has sent something `poll` has not applied.
    pub(crate) fn has_queued_changes(&self) -> bool {
        !self.window.events.is_empty()
    }
}

#[cfg(any(test, feature = "qa"))]
pub(crate) fn hidden_tabs(app: &App) -> impl Iterator<Item = (TabKey, bool)> {
    let events = &app.window.events;
    let held = app.window.tabs.held();
    held.map(|(key, held)| (key, held.accounted(events.queued_for(key))))
}

/// What the tests read.
#[cfg(test)]
impl App {
    pub(crate) fn browser(&self) -> &Rc<Browser> {
        &self.browser
    }

    pub(crate) fn location(&self) -> Option<&Location> {
        self.window.location.as_ref()
    }

    /// How many rows the browser's events have had copied out of it.
    pub(crate) fn rows_copied(&self) -> u64 {
        self.window.events.copied()
    }

    /// The way into the window's queue, as `Setup::later` hands it to a part.
    pub(crate) fn later(&self) -> crate::slots::Later<Self> {
        self.window.events.later()
    }
}

pub(crate) fn saved(app: &mut App) -> &mut Saved {
    &mut app.window.settings
}

#[cfg(test)]
pub(crate) fn saved_previewing(app: &App) -> bool {
    app.window.settings.is_theme_previewing()
}

/// Turns off motion for the host (`Offscreen::without_animations`), overriding `reduce_motion`.
#[cfg(any(test, feature = "qa"))]
pub(crate) fn disable_animations(app: &mut App) {
    app.window.animations_allowed = false;
    app.look.animations = false;
}

/// Sets whether the host allows motion and re-resolves the active look, overriding
/// `saved.reduce_motion` without mutating saved preferences.
#[cfg(any(test, feature = "qa"))]
pub(crate) fn set_animations_allowed(app: &mut App, allowed: bool) {
    app.window.animations_allowed = allowed;
    app.window.themes.override_animations(Some(allowed));
    follow_look(app);
}

/// The saved settings as they are now, for a build or a reader that does not change them.
pub(crate) fn preferences(app: &App) -> &strata_desktop::settings::Preferences {
    app.window.settings.preferences()
}

fn whole_points((width, height): (f32, f32)) -> Option<(i32, i32)> {
    #[expect(clippy::cast_possible_truncation, reason = "a window's size fits i32")]
    let size = (width.round() as i32, height.round() as i32);
    (size.0.min(size.1) > 0).then_some(size)
}

/// The size a free-standing window was given since it opened. A maximized, fullscreen or tiled
/// window's size is the compositor's.
pub(crate) fn resized_to(app: &App) -> Option<(i32, i32)> {
    let chrome = app.chrome();
    let arranged = chrome.maximized == Some(true)
        || chrome.fullscreen == Some(true)
        || chrome.tiled_edges.is_some_and(rune::TiledEdges::any);
    app.window_size()
        .filter(|size| !arranged && Some(*size) != whole_points(app.window.opened_size))
}

/// The saved surface transparency and frosted glass settings.
pub(crate) fn transparency(app: &App) -> strata_desktop::settings::TransparencyPreferences {
    app.window.settings.transparency()
}

/// The active desktop text-scaling factor applied to this window's [`Look`].
pub(crate) fn text_scale(app: &App) -> f32 {
    app.window.text_scale
}

/// The window's saved item colours and icons, indexed by [`EntryId`].
pub(crate) fn worn(app: &App) -> &Rc<Worn> {
    &app.window.worn
}

pub(crate) fn refresh_worn(app: &mut App) {
    let next = app.window.worn.version().wrapping_add(1);
    app.window.worn = Worn::from_preferences(
        app.window.settings.preferences(),
        &app.window.ids,
        next,
        app.browser.selects_files(),
    );
    let parts = app.window.here.parts;
    for part in parts.active() {
        (part.customized)(app);
    }
}

/// Changes an item's saved colour or icon, rebuilds [`worn`], and tells the active parts.
pub(crate) fn change_customization(
    app: &mut App,
    change: impl FnOnce(&mut strata_desktop::settings::Preferences),
) {
    app.window.settings.change(change);
    refresh_worn(app);
}

fn title_for(location: Option<&Location>) -> String {
    location.map_or_else(
        || "Strata".to_owned(),
        |location| format!("{} — Strata", tabs::label(Some(location))),
    )
}

pub(crate) fn bind_window_handle(app: &mut App, window: WindowHandle) {
    let desired = preferences::desired_window_backdrop(
        app.look.transparency.frosted_glass,
        app.window.backdrop_blur_supported.get(),
    );
    if app.window.requested_backdrop.get() != desired {
        app.window.requested_backdrop.set(desired);
        window.set_window_backdrop(desired);
    }
    app.window.window_handle = Some(window);
}

pub(crate) fn window_handle(app: &App) -> Option<&WindowHandle> {
    app.window.window_handle.as_ref()
}

pub(crate) fn window_header_labels(app: &App) -> &strata_components::header::HeaderLabels {
    &app.window.labels.window
}

pub(crate) fn for_each_parked_preview(app: &mut App, f: impl FnMut(&mut crate::preview::Preview)) {
    app.window.tabs.for_each_parked_preview_mut(f);
}

pub(crate) fn backdrop_blur_supported(app: &App) -> bool {
    app.window.backdrop_blur_supported.get()
}

#[cfg(test)]
pub(crate) fn requested_window_backdrop(app: &App) -> WindowBackdrop {
    app.window.requested_backdrop.get()
}

#[cfg(test)]
pub(crate) fn close_requested(app: &App) -> bool {
    app.window.close_requested
}

#[cfg(test)]
pub(crate) fn open_argument_probe(
    app: &App,
) -> Option<Rc<dyn crate::application::argument::ProbeOps>> {
    app.window.open_argument_probe.clone()
}

#[cfg(test)]
pub(crate) fn set_open_argument_probe(
    app: &mut App,
    probe: Option<Rc<dyn crate::application::argument::ProbeOps>>,
) {
    app.window.open_argument_probe = probe;
}

#[cfg(test)]
pub(crate) fn open_argument_connecting_delay(app: &App) -> Option<std::time::Duration> {
    app.window.open_argument_connecting_delay
}

#[cfg(test)]
pub(crate) fn set_open_argument_connecting_delay(
    app: &mut App,
    delay: Option<std::time::Duration>,
) {
    app.window.open_argument_connecting_delay = delay;
}

fn sync_backdrop_from_cx(app: &App, cx: &Cx<App>) {
    let supported = cx.window_backdrop_supported(WindowBackdrop::Blur);
    app.window.backdrop_blur_supported.set(supported);
    let desired =
        preferences::desired_window_backdrop(app.look.transparency.frosted_glass, supported);
    if app.window.requested_backdrop.get() == desired {
        return;
    }
    app.window.requested_backdrop.set(desired);
    if let Some(window) = &app.window.window_handle {
        window.set_window_backdrop(desired);
    } else {
        app.window.events.later().then(move |_, tx: &mut Tx| {
            tx.set_window_backdrop(desired);
            false
        });
    }
}

fn sync_text_scale_from_cx(app: &App, cx: &Cx<App>) {
    let scale = crate::theme::sanitize_text_scale(cx.system_text_scale());
    if app.window.seen_text_scale.get().to_bits() == scale.to_bits() {
        return;
    }
    app.window.seen_text_scale.set(scale);
    app.window
        .events
        .later()
        .then(move |app: &mut App, tx: &mut Tx| preferences::set_text_scale_tx(app, scale, tx));
    crate::host::queues::wake_pending();
}

fn sync_reduced_motion_from_cx(app: &App, cx: &Cx<App>) {
    let reduced = cx.system_reduced_motion();
    if app.window.seen_system_reduced_motion.get() == reduced {
        return;
    }
    app.window.seen_system_reduced_motion.set(reduced);
    app.window
        .events
        .later()
        .then(move |app: &mut App, tx: &mut Tx| {
            preferences::set_system_reduced_motion_tx(app, reduced, tx)
        });
    crate::host::queues::wake_pending();
}

fn thumbnail_store(saved: &strata_desktop::settings::Preferences) -> ThumbnailStore {
    crate::thumbnails::set_worker_limit(saved.thumbnail_workers);
    let mut store = ThumbnailStore::new(Settings::default().budget(thumbnail_budget::share()));
    let _ = store.set_enabled(saved.show_thumbnails);
    store
}

struct FirstTab {
    built: Built,
    here: Here,
    tabs: Tabs,
    shown: ShownView,
    ids: Ids,
    worn: Rc<Worn>,
    folder_views: folder_views::Kept,
}

impl FirstTab {
    fn build(
        parts: &'static [Entry<App>],
        saved: &strata_desktop::settings::Preferences,
        events: &Inbox<App>,
        (browser, power_saver): (&Rc<Browser>, bool),
    ) -> Self {
        let later = events.later();
        let ids = Ids::default();
        let worn = Worn::from_preferences(saved, &ids, 0, browser.selects_files());
        debug_assert_eq!(Registry::check(parts, commands::own()), Ok(()));
        let registry = Registry::new(parts, &saved.browser_mode);
        let (key, tabs) = Tabs::first();
        let mut here = Here::new(key, registry);
        let shown = registry.shown_now();
        let tab_later = events.later_for(Some(key));
        let tab = Setup {
            settings: saved,
            ids: &ids,
            worn: &worn,
            later: &tab_later,
            shown: &here.shown,
        };
        let window_setup = Setup {
            later: &later,
            shown: &shown,
            ..tab
        };
        let folder_views = folder_views::Kept::load(later.clone());
        here.grouped = attach(
            TabAttach {
                events,
                folder_views: &folder_views,
                freshness_hold: &here.freshness_hold,
                power_saver,
                // A window starts with the keyboard, as `Window::build` says it does.
                presence: strata_fs::app::Presence::Focused,
            },
            (browser, registry),
            &tab,
            key,
        );
        let built = Built::new(&tab, &window_setup);
        Self {
            built,
            here,
            tabs,
            shown,
            ids,
            worn,
            folder_views,
        }
    }
}

impl Window {
    fn build(
        parts: &'static [Entry<App>],
        settings: Saved,
        (events, browser, services): (Inbox<App>, &Rc<Browser>, WindowServices),
    ) -> (Built, Self, strata_kit::look::Look) {
        let saved = settings.preferences();
        let first = FirstTab::build(parts, saved, &events, (browser, services.power_saver));
        let keys = Live::registered(saved, first_window_reports().as_deref());
        let thumbnail_share = thumbnail_budget::Share::join(&events.later());
        let thumbnail_operations = crate::thumbnails::watch_operations(&events.later());
        crate::thumbnails::watch_volumes(&events.later());
        let thumbnails = thumbnail_store(saved);
        let preview = settings.theme_preview();
        let text_scale = crate::theme::initial_text_scale();
        let look = services.themes.build_look(
            saved,
            crate::theme::LookContext {
                transparency: settings.transparency(),
                animations_allowed: true,
                system_reduced_motion: false,
                window_active: true,
                text_scale,
                preview: preview.as_ref(),
            },
        );
        let id = siblings::next_id();
        siblings::register(id, &events.later(), browser);
        let window = Self {
            id,
            settings,
            events,
            here: first.here,
            tabs: first.tabs,
            shown: first.shown,
            rendered_view: Cell::new(None),
            rendered_tab: Cell::new(None),
            ids: first.ids,
            ids_prune_pending: false,
            worn: first.worn,
            trashed_customizations: TrashedValues::default(),
            customizations_dirty: false,
            location: None,
            title: title_for(None),
            chrome: Cell::new(WindowChrome::default()),
            backdrop_blur_supported: Cell::new(false),
            requested_backdrop: Cell::new(WindowBackdrop::None),
            applied_touchpad_speed: None,
            window_handle: None,
            preview_host: None,
            #[cfg(test)]
            close_requested: false,
            #[cfg(test)]
            file_source: None,
            #[cfg(test)]
            open_argument_probe: None,
            #[cfg(test)]
            open_argument_connecting_delay: None,
            active: true,
            on_screen: true,
            held: rune::Mods::default(),
            keys,
            labels: Labels::translated(),
            applied: (0, 0),
            thumbnails,
            image_cache: None,
            _thumbnail_share: thumbnail_share,
            _thumbnail_operations: thumbnail_operations,
            folder_views: first.folder_views,
            themes: services.themes,
            animations_allowed: true,
            system_reduced_motion: false,
            seen_system_reduced_motion: Cell::new(false),
            text_scale,
            seen_text_scale: Cell::new(text_scale),
            power_saver: services.power_saver,
            _power_monitor: services.power_monitor,
            recent_removal: RecentRemovalState::new(),
            grab: grab::Grab::default(),
            activity: activity::ActivityState::default(),
            dialog_shield: strata_components::dialog::ClosingShield::default(),
            size: (0.0, 0.0),
            opened_size: (0.0, 0.0),
        };
        (first.built, window, look)
    }

    /// The window's thumbnails, for a view's handlers: borrow this field with the view's own.
    pub(crate) fn thumbnails_mut(&mut self) -> &mut ThumbnailStore {
        &mut self.thumbnails
    }

    /// Binds a shared [`rune::ImageCache`] for mipmapped thumbnail and preview uploads.
    pub(crate) fn set_image_cache(&mut self, cache: std::sync::Arc<rune::ImageCache>) {
        self.thumbnails.set_cache(std::sync::Arc::clone(&cache));
        self.image_cache = Some(cache);
    }

    pub(crate) fn image_cache(&self) -> Option<&std::sync::Arc<rune::ImageCache>> {
        self.image_cache.as_ref()
    }

    pub(crate) fn folder_views(&self) -> &folder_views::Kept {
        &self.folder_views
    }

    pub(crate) fn folder_views_mut(&mut self) -> &mut folder_views::Kept {
        &mut self.folder_views
    }

    pub(crate) fn themes_mut(&mut self) -> &mut crate::theme::ThemeEngine {
        &mut self.themes
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        siblings::unregister(self.id);
    }
}

/// Uploads straight-alpha RGBA8 pixels into `pixels`, generating mipmaps via `cache` when available.
pub(crate) fn upload_rgba(
    cache: Option<&rune::ImageCache>,
    pixels: &rune::Pixels,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
) {
    match cache {
        Some(cache) => cache.rgba_into(pixels, width, height, rgba),
        None => pixels.set(width, height, rgba),
    }
}

/// Where each folder was left, which the single-pane views share.
pub(crate) fn restore_memory(app: &App) -> &pane::Memory {
    &app.window.here.restore
}

/// The window's thumbnails, as a view's build reads them.
pub(crate) fn thumbnails(app: &App) -> &ThumbnailStore {
    &app.window.thumbnails
}

/// The window's in-flight state for removing entries from `recent:///`.
pub(crate) fn recent_removal(app: &App) -> &RecentRemovalState {
    &app.window.recent_removal
}

pub(crate) fn shown_view(app: &App) -> Option<&'static View<App>> {
    app.window.here.parts.shown()
}

pub(crate) fn show_view(app: &mut App, mode: &str, tx: &mut Tx) -> bool {
    let mut parts = app.window.here.parts;
    if !parts.show(mode) {
        return false;
    }
    let Some(view) = parts.shown() else {
        return false;
    };
    let leaving_columns = app
        .window
        .here
        .parts
        .shown()
        .is_some_and(|leaving| leaving.returns.is_some());
    app.columns.clear_location_hold();
    tabs::release_any_pressed_location_hold(app, tx);
    publish(app);
    app.browser.leave_visual();
    let returning_mirrors = view.returns.map(|mirrors| mirrors(app));
    if leaving_columns && returning_mirrors.is_none() {
        app.browser.leave_columns();
    }
    // Heard by the view that leaves: the view that comes reads what it left.
    let child =
        returning_mirrors.and_then(|mirrors| app.browser.follow_selection_on_return(mirrors));
    app.window.here.parts = parts;
    app.window.here.shown.follow(parts);
    app.window.shown.follow(parts);
    crate::thumbnails::drop_nonshown(app);
    // What the view showed last before it was switched away is stale: it is not remembered.
    app.window.here.restore.set_replaying(true);
    rebuild(app, view, tx);
    app.window.here.restore.set_replaying(false);
    if let Some((depth, location)) = child {
        app.browser.show_child(depth, location);
    }
    settle(app, tx);
    for part in parts.active() {
        (part.switched)(app, tx);
    }
    true
}

fn rebuild(app: &mut App, view: &View<App>, tx: &mut Tx) {
    let parts = app.window.here.parts;
    for part in parts.active() {
        (part.customized)(app);
    }
    app.window.here.grouped = mount(&app.browser, view, preferences(app));
    let rebuilt = events::replay(&app.browser, &app.window.ids);
    for change in rebuilt.changes {
        (view.apply)(app, change, tx);
    }
    for part in parts.active() {
        (part.caught_up)(app);
    }
}

fn mount(
    browser: &Rc<Browser>,
    view: &View<App>,
    saved: &strata_desktop::settings::Preferences,
) -> bool {
    let grouped = saved.group_by_type && view.supports_type_grouping;
    browser.set_type_grouping(grouped);
    browser.set_freshness(FreshnessInput {
        scope: view.rechecks,
        watch_network_folders: saved.watch_network_folders,
        ..browser.freshness_input()
    });
    grouped
}

pub(crate) fn regroup(app: &mut App, tx: &mut Tx) {
    let Some(view) = shown_view(app) else {
        return;
    };
    settle(app, tx);
    rebuild(app, view, tx);
    settle(app, tx);
}

/// The id the components know the entry at `location` by.
pub(crate) fn id_of(app: &App, location: &Location) -> EntryId {
    app.window.ids.of(location)
}

/// A new id that stands for no location: a row the components must tell apart from the listing's
/// row for the same file.
pub(crate) fn fresh_id(app: &App) -> EntryId {
    app.window.ids.fresh()
}

/// The id the entry at `location` has been given, if any, without issuing one.
pub(crate) fn known_id(app: &App, location: &Location) -> Option<EntryId> {
    app.window.ids.known(location)
}

pub(crate) fn arrows_scoped(app: &App) -> bool {
    let saved = preferences(app);
    saved.tenxer_mode || saved.arrow_navigation_scoped
}

pub(crate) fn focus_sidebar(app: &mut App, tx: &mut Tx) -> bool {
    let Some(key) = app
        .window
        .here
        .parts
        .sidebar()
        .and_then(|sidebar| (sidebar.focus)(app))
    else {
        return false;
    };
    app.sidebar.clear_previous_focus();
    tx.focus(key, true);
    true
}

pub(crate) fn leave_view_at_start(app: &mut App, tx: &mut Tx) -> bool {
    if arrows_scoped(app) {
        return false;
    }
    focus_sidebar(app, tx)
}

pub(crate) fn sidebar_held_back(app: &App) -> f32 {
    app.window
        .here
        .parts
        .sidebar()
        .map_or(0.0, |sidebar| (sidebar.held_back)(app))
}

pub(crate) fn view_focus(app: &App) -> Option<&'static str> {
    shown_view(app).map(|view| view.focus)
}

pub(crate) fn listing_viewports(app: &App) -> Vec<String> {
    match view_focus(app) {
        Some(crate::columns::VIEW) => app.columns.listing_viewports(),
        Some(key) => vec![strata_components::collection::element::viewport_path(key)],
        None => Vec::new(),
    }
}

pub(crate) fn sync_freshness_hold(app: &App) {
    let held = app.rename.holds_freshness() || app.new_item.is_pending();
    app.window.here.freshness_hold.set(held);
}

#[cfg(any(test, feature = "qa"))]
pub(crate) fn disarm_closing_dialog_shield(app: &App) {
    if app.window.dialog_shield.is_closing() {
        app.window.dialog_shield.disarm();
    }
}

pub(crate) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let mut ran = settle(app, tx);
    folder_views::poll(app, clock, tx);
    let parts = app.window.here.parts;
    for part in parts.active() {
        ran |= (part.poll)(app, clock, tx);
    }
    if !app.window.events.is_empty() {
        ran |= settle(app, tx);
    }
    ran |= app.window.dialog_shield.poll::<App>(clock, tx);
    ran |= sync_listing_focus(app, tx);
    ran |= grab::follow(app, tx);
    sync_freshness_hold(app);
    ids_prune::prune_if_needed(app);
    ran
}

fn sync_collection_focus(
    collection: &mut strata_components::collection::element::CollectionState,
    focused: bool,
) -> bool {
    if collection.focused() == focused {
        return false;
    }
    collection.set_focused(focused);
    true
}

fn sync_listing_focus(app: &mut App, tx: &Tx) -> bool {
    let preview_owns = crate::preview::owns_focus(app);
    let focused = tx.focused();
    let shows_hits = app.filter.pane.shows();

    let columns_focused = focused == Some(crate::columns::VIEW) && !preview_owns;
    let mut changed = app.columns.sync_focus(columns_focused);
    let context_depth = (app.menu.state.is_open()
        && app.menu.state.target().is_some_and(|t| {
            matches!(
                t,
                strata_components::context_menu::MenuTarget::Entry(_)
                    | strata_components::context_menu::MenuTarget::Background
            )
        }))
    .then_some(app.menu.depth());
    changed |= app.columns.sync_context_selection(context_depth);

    let list_active = focused == Some(crate::list::VIEW) && !preview_owns;
    let icons_active = focused == Some(crate::icons::VIEW) && !preview_owns;
    changed |= sync_collection_focus(
        app.list.single.pane.parts_mut().1,
        list_active && !shows_hits,
    );
    changed |= sync_collection_focus(
        app.icons.single.pane.parts_mut().1,
        icons_active && !shows_hits,
    );
    changed |= sync_collection_focus(
        app.filter.pane.parts_mut().1,
        (list_active || icons_active) && shows_hits,
    );
    changed
}

pub(crate) fn publish(app: &mut App) {
    let parts = app.window.here.parts;
    for part in parts.active() {
        (part.publish)(app);
    }
}

pub(crate) fn settle(app: &mut App, tx: &mut Tx) -> bool {
    publish(app);
    let mut changed = apply_queued(app, tx);
    preferences::sync_touchpad_scroll_speed(app, tx);
    changed |= preferences::sync_columns_width_ratio(app, tx);
    publish(app);
    sync_freshness_hold(app);
    view_modes::follow(app, tx) || changed
}

fn apply_queued(app: &mut App, tx: &mut Tx) -> bool {
    let window = &mut app.window;
    if window.events.is_empty() {
        return false;
    }
    let (heard, copied) = (window.events.heard(), window.events.copied());
    tracing::trace!(
        events = heard - window.applied.0,
        rows = copied - window.applied.1,
        "browser events reached the interface"
    );
    window.applied = (heard, copied);
    let mut changed = false;
    while let Some(queued) = app.window.events.pop() {
        match queued.tab {
            Some(tab) if tab != app.window.here.key => {
                changed |= app.window.tabs.hold(tab, queued);
            }
            _ => changed |= (queued.update)(app, tx),
        }
    }
    tabs::session::observe_locations(app);
    if std::mem::take(&mut app.window.customizations_dirty) {
        app.window.settings.commit();
        refresh_worn(app);
        changed = true;
    }
    let parts = app.window.here.parts;
    for part in parts.active() {
        (part.caught_up)(app);
    }
    note_first_batch(app, tx);
    changed
}

static FIRST_BATCH_ARMED: AtomicBool = AtomicBool::new(false);

fn note_first_batch(app: &App, tx: &mut Tx) {
    if FIRST_BATCH_ARMED.load(Ordering::Relaxed) {
        return;
    }
    let entries = filter::Where::shown(app)
        .zip(app.browser.active_depth())
        .map_or(0, |(view, depth)| view.listing_len(app, depth));
    if entries == 0 {
        return;
    }
    FIRST_BATCH_ARMED.store(true, Ordering::Relaxed);
    let applied = Instant::now();
    tx.after_presented(move |_: &mut App, outcome, _| {
        if outcome.is_presented() {
            strata_core::metrics::mark_first_batch_rendered(entries, applied);
        } else {
            // The frame never showed the rows: re-arm for the next update.
            FIRST_BATCH_ARMED.store(false, Ordering::Relaxed);
        }
    });
}

pub(crate) fn parts(app: &App) -> Registry<'static, App> {
    app.window.here.parts
}

/// Whether any active part holds a modal layer (`TabWindow::blocked`).
pub(crate) fn modal_open(app: &App) -> bool {
    parts(app)
        .active()
        .any(|part| matches!((part.keyboard)(app), Some(Holds::Modal { .. })))
}

/// Whether this window currently has keyboard focus.
pub(crate) fn window_active(app: &App) -> bool {
    app.window.active
}

/// Whether this window is currently on screen.
pub(crate) fn window_on_screen(app: &App) -> bool {
    app.window.on_screen
}

fn first_window_reports() -> Option<std::path::PathBuf> {
    static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let first = !REPORTED.swap(true, std::sync::atomic::Ordering::Relaxed);
    first.then(strata_desktop::settings::settings_path)
}

pub(crate) fn live_keys(app: &App) -> &Live {
    let live = &app.window.keys;
    live.follow(app.window.settings.preferences());
    // A window built later, a chooser among them, took the catalog's source and may be gone.
    Live::activate(live);
    live
}

mod grab;
#[cfg(test)]
mod tests;
