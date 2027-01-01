// SPDX-License-Identifier: MIT

use std::io;

use rune::{El, Tx};
use strata_components::context_menu::ContextMenuState;
use strata_components::contract::dnd::DropHover;
use strata_components::sidebar::{
    DeviceLabels, DropSite, ItemId, PinVerdict, PlacesSidebar, Section, SidebarData, SidebarIntent,
    SidebarLabels, SidebarState, Step, Via,
};
use strata_core::{
    i18n::{count, tr},
    model::Location,
};
use strata_desktop::settings::sidebar_sections;
use strata_fs::{
    adapters::bookmarks::{self, BookmarkWatch},
    app::{Browser, BrowserEvent},
    services::io_error_message,
};
use strata_kit::{look::Look, slots::sidebar as slot};

use crate::{
    App,
    commands::{self, Action, Holds, On},
    error_dialog::{self, Error},
    shell,
    slots::{self, Frame, Later, Listener, Part, Place, Setup},
};

mod devices;
mod drops;
mod header;
mod keys;
mod menu;
mod pin;
mod places;
mod plugins;
pub(crate) use pin::{pin_alias, set_pin_alias};
mod reorder;
pub(crate) mod sections;
mod trash;
pub(crate) mod update_notice;
mod width;

pub(crate) use devices::unlock_argument;
pub(crate) use devices::{NetworkShare, SystemMountEntry};
pub(crate) use drops::spring_open;
pub(crate) use keys::restore_focus;
pub(crate) use menu::open_focused as open_focused_context_menu;
pub(crate) use plugins::resolve_plugin_uri;
pub(crate) use width::toggle_face;

pub(crate) fn refresh_trash(app: &mut App) {
    trash::refresh(app);
}

/// Element key of the sidebar's Trash icon target for flight and pulse motion effects.
pub(crate) fn trash_target() -> String {
    strata_components::sidebar::trash_target_key(KEY)
}

/// Element key of the sidebar's scroll viewport for clipping Trash flight targets.
pub(crate) fn scroll_viewport() -> String {
    format!("{KEY}-scroll")
}

use menu::OPEN_IN_TAB;
use places::{Environment, Listed, Navigation};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PinState {
    Available,
    Pinned,
    Unavailable,
}

/// Whether the full sidebar fits beside the content, and whether a preview took part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SidebarFit {
    pub(crate) fits: bool,
    pub(crate) preview: bool,
}

/// The key every element of the sidebar's starts with.
const KEY: &str = "sidebar";

/// The sidebar's list: what takes the keyboard from the view while no row is open.
const LIST: &str = "sidebar-list";

/// How long `SIDEBAR_FOCUS` waits for a hidden or freshly started sidebar to mount and take focus
/// before dropping a pending `previous_focus` (covers disclosure animation and avoids sticking if
/// Rune drops `focus_when_shown` on intervening input).
pub(super) const REVEAL_FOCUS_GRACE_SECONDS: f64 = 1.0;

pub(crate) struct Sidebar {
    state: SidebarState,
    listed: Listed,
    /// The pins as the store last gave them.
    pins: Vec<(Location, String)>,
    /// The row that carries the accent: the active location's.
    current: Option<ItemId>,
    later: Later<App>,
    /// Held while the sidebar shows: the store calls only the watches still held.
    watch: Option<BookmarkWatch>,
    /// Live watcher for desktop recent-files tracking (`org.gnome.desktop.privacy`).
    recent_watch: Option<places::RecentTrackingWatch>,
    #[cfg(test)]
    recent_backend_override: Option<bool>,
    /// The element Up left for the header's toggle, which Down from the header comes back to.
    header_entry: Option<String>,
    /// The element focused before entering the sidebar via `SIDEBAR_FOCUS`.
    previous_focus: Option<String>,
    /// Deadline (`Tx::clock`) until which `SIDEBAR_FOCUS` waits for a reveal/mount to take focus.
    awaiting_reveal_until: Option<f64>,
    /// A row's context menu ([`menu`]).
    menu: ContextMenuState,
    /// Tracks whether the sidebar menu was open on the last poll so closing over a vanished anchor
    /// never leaves focus at `None`.
    menu_was_open: bool,
    /// Deferred focus fallback when a stale sidebar menu closes outside a `Tx` (`prefer_device`).
    menu_focus_fallback: Option<bool>,
    /// What the Trash holds, for its menu ([`trash`]).
    trash: trash::Probe,
    /// Validated folder names for the latest foreign drag over `PINNED` gaps.
    foreign_pins: drops::ForeignPinCache,
    /// DEVICES ([`devices`]).
    devices: devices::Devices,
    plugins: plugins::PluginSections,
    /// Mirrors `app.browser.is_chooser_mode()` for keyboard focus and custom section visibility.
    local_only: bool,
    last_fit: Option<SidebarFit>,
    started: bool,
}

impl Part for Sidebar {
    const PLACE: Place<App> = Place::Sidebar(slots::Sidebar {
        build,
        focus: |app| {
            if app.chooser.is_confined() {
                return None;
            }
            app.sidebar.focus_key()
        },
        held_back: |app| {
            if app.chooser.is_confined() {
                return 0.0;
            }
            app.sidebar.held_back(&app.look)
        },
    });

    const COMMANDS: &'static [Action<App>] = &[
        pin::ACTION,
        width::TOGGLE,
        keys::FOCUS,
        keys::TO_LEFT,
        keys::TO_DOWN,
        keys::TO_UP,
        keys::TO_RIGHT,
        header::TO_LEFT,
        header::TO_DOWN,
        header::TO_UP,
        header::TO_RIGHT,
    ];

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            state: SidebarState::default(),
            listed: Listed::default(),
            pins: Vec::new(),
            current: None,
            later: setup.later.clone(),
            watch: None,
            recent_watch: None,
            #[cfg(test)]
            recent_backend_override: None,
            header_entry: None,
            previous_focus: None,
            awaiting_reveal_until: None,
            menu: ContextMenuState::default(),
            menu_was_open: false,
            menu_focus_fallback: None,
            trash: trash::Probe::default(),
            foreign_pins: drops::ForeignPinCache::default(),
            devices: devices::Devices::default(),
            plugins: plugins::PluginSections::default(),
            local_only: false,
            last_fit: None,
            started: false,
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.sidebar.menu.is_open().then_some(Holds::Menu)
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, _, heard| {
            if changes_active_place(event) {
                heard.then(|app: &mut App, _: &mut Tx| app.sidebar.follow(&app.browser));
            }
            if trash::changes_contents(event) {
                heard.then(|app: &mut App, _: &mut Tx| trash::refresh(app));
            }
            if changes_drive_usage(event) {
                heard.then(|_: &mut App, _: &mut Tx| {
                    devices::recheck_usage();
                    false
                });
            }
        }))
    }

    fn customized(app: &mut App) {
        relist_if_started(app);
    }

    fn tab_hidden(app: &mut App, _tx: &mut Tx) {
        app.sidebar.clear_previous_focus();
        app.sidebar.state.scroll_bar.release();
    }

    fn tab_shown(app: &mut App, tx: &mut Tx) {
        if !app.sidebar.started {
            start(app, Some(tx));
            return;
        }
        sync_preferences(app, tx);
        devices::refresh_if_stale(app, Some(tx));
        relist(app, Some(tx));
        let _ = sync_plugin_sections(app, Some(tx));
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        if !app.sidebar.started {
            start(app, Some(tx));
            return true;
        }
        let focused = menu::sync_closed_focus(app, tx);
        sync_previous_focus(app, clock, tx);
        focused
    }
}

fn focus_in_sidebar(tx: &Tx) -> bool {
    tx.focused().is_some_and(|key| key.starts_with(KEY))
}

fn sync_previous_focus(app: &mut App, clock: f64, tx: &Tx) {
    if app.sidebar.previous_focus.is_none() {
        app.sidebar.awaiting_reveal_until = None;
        return;
    }
    if app.sidebar.state.width.shown() == Step::Hidden || app.chooser.is_confined() {
        app.sidebar.clear_previous_focus();
        return;
    }
    let focused = tx.focused();
    if focused.is_some_and(|key| key.starts_with(KEY)) {
        app.sidebar.awaiting_reveal_until = None;
        return;
    }
    if !awaiting_reveal(&app.sidebar, focused, clock) {
        app.sidebar.clear_previous_focus();
    }
}

fn awaiting_reveal(sidebar: &Sidebar, focused: Option<&str>, clock: f64) -> bool {
    let Some(until) = sidebar.awaiting_reveal_until else {
        return focused.is_none();
    };
    clock < until && focused.is_none_or(|key| Some(key) == sidebar.previous_focus.as_deref())
}

pub(super) fn leave_hidden_sidebar(app: &mut App, tx: &mut Tx) {
    app.sidebar.menu.close();
    app.sidebar.clear_previous_focus();
    if focus_in_sidebar(tx)
        && let Some(view) = shell::view_focus(app)
    {
        tx.focus(view, true);
    }
}

/// Applies shared sidebar width and collapsed-section settings to an already started sidebar.
/// Choosers keep their own unsaved width step (`docs/preferences.md`).
pub(crate) fn sync_preferences(app: &mut App, tx: &mut Tx) {
    if !app.sidebar.started {
        return;
    }
    let saved = shell::preferences(app);
    let step = saved_step(saved.sidebar_expanded, saved.sidebar_compact);
    let collapsed = (
        saved.sidebar_pinned_collapsed,
        saved.sidebar_devices_collapsed,
    );
    let custom_collapsed = sections::collapsed(saved);
    let system_mounts_changed = !app.sidebar.devices.system_mounts.follows(saved);
    let sync_width = !app.browser.is_chooser_mode() && app.sidebar.state.width.chosen() != step;
    let state = &mut app.sidebar.state;
    if sync_width {
        state.width.choose(step);
        state.scroll_bar.release();
    }
    (state.pinned_collapsed, state.devices_collapsed) = collapsed;
    state.custom_collapsed = custom_collapsed;
    if sync_width && step == Step::Hidden {
        leave_hidden_sidebar(app, tx);
    }
    menu::places_changed(app, Some(tx));
    if system_mounts_changed {
        devices::refresh(app, Some(tx));
    } else {
        devices::redress(app, Some(tx));
    }
}

pub(crate) fn refresh_devices(app: &mut App, tx: Option<&mut Tx>) {
    if app.sidebar.started {
        devices::refresh(app, tx);
    }
}

pub(crate) fn available_system_mounts(app: &App) -> &[SystemMountEntry] {
    app.sidebar.devices.system_mounts.available()
}

pub(crate) fn sync_plugin_sections(app: &mut App, mut tx: Option<&mut Tx>) -> bool {
    let local_only = app.browser.is_chooser_mode();
    app.sidebar.local_only = local_only;
    let sections = app.plugins.service().composed_sidebar_sections();
    let changed = app
        .sidebar
        .plugins
        .sync(sections, local_only, &mut app.sidebar.state);
    if changed {
        devices::redress(app, tx.as_deref_mut());
        return true;
    }
    let followed = app.sidebar.follow(&app.browser);
    menu::custom_changed(app, tx);
    followed
}

/// Refreshes sidebar device display names (e.g. after updating Strata device labels).
pub(crate) fn redress_devices(app: &mut App) {
    if app.sidebar.started {
        devices::redress(app, None);
    }
}

pub(crate) fn network_shares(app: &App) -> Vec<NetworkShare> {
    app.sidebar.devices.network_shares()
}

#[cfg(test)]
pub(crate) fn seed_shares_for_test(
    app: &mut App,
    roots: &[&str],
    events: &std::rc::Rc<std::cell::RefCell<Vec<(String, &'static str)>>>,
) {
    devices::seed_shares_for_test(app, roots, events);
}

pub(crate) fn disconnect_share(app: &mut App, id: &str, tx: &mut Tx) {
    devices::disconnect(app, id, tx);
}

/// Rebuilds the active tab's sidebar rows when sidebar settings changed while it is shown.
pub(crate) fn relist_if_started(app: &mut App) {
    if app.sidebar.started {
        relist(app, None);
    }
}

fn changes_drive_usage(event: &BrowserEvent) -> bool {
    match event {
        BrowserEvent::TransferFinished { .. } => true,
        BrowserEvent::BackgroundOperation { event, .. } => changes_drive_usage(event),
        _ => false,
    }
}

fn changes_active_place(event: &BrowserEvent) -> bool {
    matches!(
        event,
        BrowserEvent::Reset
            | BrowserEvent::ColumnAdded { .. }
            | BrowserEvent::ColumnsTruncated { .. }
            | BrowserEvent::ColumnsRelocated { .. }
            | BrowserEvent::FocusChanged { .. }
            | BrowserEvent::LocationNavigationRejected { .. }
    )
}

/// The step the saved settings start the sidebar on.
fn saved_step(expanded: bool, compact: bool) -> Step {
    match (expanded, compact) {
        (false, _) => Step::Hidden,
        (true, true) => Step::Rail,
        (true, false) => Step::Full,
    }
}

/// The step a sidebar starts on: full in chooser mode, otherwise the saved preference.
fn initial_step(app: &App) -> Step {
    if app.browser.is_chooser_mode() {
        Step::Full
    } else {
        let saved = shell::preferences(app);
        saved_step(saved.sidebar_expanded, saved.sidebar_compact)
    }
}

fn start(app: &mut App, mut tx: Option<&mut Tx>) {
    let initial = initial_step(app);
    let saved = shell::preferences(app);
    let mut state = SidebarState::new(&app.look);
    state.width.choose(initial);
    state.pinned_collapsed = saved.sidebar_pinned_collapsed;
    state.devices_collapsed = saved.sidebar_devices_collapsed;
    state.custom_collapsed = sections::collapsed(saved);
    let sidebar = &mut app.sidebar;
    state.pin_check = sidebar.state.pin_check.clone();
    sidebar.state = state;
    sidebar.started = true;
    let later = sidebar.later.clone();
    sidebar.watch = Some(bookmarks::watch_changes(move |pins| {
        heard_pins(&later, pins);
        true
    }));
    let later = sidebar.later.clone();
    sidebar.recent_watch = places::RecentTrackingWatch::start(move || {
        heard_recent_tracking(&later);
    });
    let (pins, read) = bookmarks::current_and_whether_read();
    sidebar.pins = pins;
    if read {
        pin::forget_missing_aliases(app);
    }
    relist(app, tx.as_deref_mut());
    devices::start(app, tx.as_deref_mut());
    let _ = sync_plugin_sections(app, tx);
    trash::start(app);
}

fn heard_recent_tracking(later: &Later<App>) {
    later.then(|app: &mut App, tx: &mut Tx| {
        if app.sidebar.started {
            relist(app, Some(tx));
        }
        true
    });
    crate::host::queues::wake_pending();
}

/// The store read the bookmarks file again, or could not.
fn heard_pins(later: &Later<App>, pins: Result<&Vec<(Location, String)>, &io::Error>) {
    match pins {
        Ok(pins) => {
            let pins = pins.clone();
            later.then(move |app: &mut App, tx: &mut Tx| adopt_pins(app, pins, Some(tx)));
        }
        Err(error) => tracing::warn!(%error, "the pinned folders could not be read"),
    }
}

/// Takes the store's pins and lists them. False when they are the ones already listed.
fn adopt_pins(app: &mut App, pins: Vec<(Location, String)>, tx: Option<&mut Tx>) -> bool {
    if app.sidebar.pins == pins {
        return false;
    }
    let unpinned: Vec<Location> = app
        .sidebar
        .pins
        .iter()
        .map(|(location, _)| location)
        .filter(|location| !pins.iter().any(|(kept, _)| kept == *location))
        .cloned()
        .collect();
    app.sidebar.pins = pins;
    sections::forget_unpinned(app, &unpinned);
    relist(app, tx);
    true
}

fn relist_environment(app: &App) -> Environment {
    let env = Environment::current(app.sidebar.recent_watch.as_ref()).chooser(
        app.browser.is_chooser_mode(),
        crate::chooser::local_only(app),
    );
    #[cfg(test)]
    if let Some(backend) = app.sidebar.recent_backend_override {
        let tracking = app
            .sidebar
            .recent_watch
            .as_ref()
            .is_none_or(places::RecentTrackingWatch::is_enabled);
        return Environment {
            recent: tracking && backend,
            ..env
        };
    }
    env
}

fn relist(app: &mut App, mut tx: Option<&mut Tx>) {
    let env = relist_environment(app);
    app.sidebar.local_only = env.chooser;
    let listed = places::listed(shell::preferences(app), &app.sidebar.pins, &env);
    let custom_collapsed = sections::collapsed(shell::preferences(app));
    app.sidebar.listed = listed;
    app.sidebar.state.custom_collapsed = custom_collapsed;
    // A drag held across the change would carry a row that may no longer be where it was.
    app.sidebar.state.cancel_reorders();
    menu::places_changed(app, tx.as_deref_mut());
    // A device's label is a setting too.
    devices::redress(app, tx);
}

impl Sidebar {
    fn focus_key(&self) -> Option<String> {
        if self.state.width.shown() == Step::Hidden {
            return None;
        }
        let key = self
            .current
            .as_ref()
            .map_or_else(|| LIST.to_owned(), |item| item.key(KEY));
        Some(key)
    }

    fn held_back(&self, look: &Look) -> f32 {
        if self.state.width.shown() != Step::Rail {
            return 0.0;
        }
        let rail = slot::rail_width(look);
        (self.state.width.full_width() - rail).max(0.0)
    }

    pub(crate) fn is_started(&self) -> bool {
        self.started
    }

    pub(crate) fn clear_previous_focus(&mut self) {
        self.previous_focus = None;
        self.awaiting_reveal_until = None;
    }

    pub(crate) fn pin_state(&self, location: &Location) -> PinState {
        if Environment::directories().is_standard(location) {
            return PinState::Unavailable;
        }
        let pins = if self.started {
            std::borrow::Cow::Borrowed(self.pins.as_slice())
        } else {
            std::borrow::Cow::Owned(bookmarks::current())
        };
        if pins.iter().any(|(pinned, _)| pinned == location) {
            PinState::Pinned
        } else {
            PinState::Available
        }
    }

    /// The width a full sidebar takes from the window, its margins included.
    pub(crate) fn full_width(&self, look: &Look) -> f32 {
        self.state.width.full_width() + slot::margin_x(look)
    }

    pub(crate) fn shown_width(&self, look: &Look) -> f32 {
        if !self.started {
            return 0.0;
        }
        match self.state.width.shown() {
            Step::Full => self.full_width(look),
            Step::Rail => slot::rail_width(look) + slot::margin_x(look),
            Step::Hidden => 0.0,
        }
    }

    pub(crate) fn is_auto_railed(&self) -> bool {
        self.state.width.auto_rail()
    }

    /// Applies an edge-triggered fit verdict to a full sidebar, returning whether auto-rail changed.
    pub(crate) fn observe_fit(&mut self, fit: SidebarFit) -> bool {
        let prev = self.last_fit.replace(fit);
        if prev == Some(fit) {
            return false;
        }
        let before = self.state.width.auto_rail();
        if fit.fits {
            self.state.width.set_auto_rail(false);
        } else if self.state.width.chosen() == Step::Full
            && prev.is_none_or(|prev| prev.fits || (!prev.preview && fit.preview))
        {
            self.state.width.set_auto_rail(true);
        }
        let changed = self.state.width.auto_rail() != before;
        if changed {
            self.state.scroll_bar.release();
        }
        changed
    }

    #[cfg(test)]
    pub(super) fn watch_recent_tracking_in(
        &mut self,
        source: &gio::SettingsSchemaSource,
        backend: &gio::SettingsBackend,
        backend_supported: bool,
    ) {
        let later = self.later.clone();
        self.recent_watch =
            places::RecentTrackingWatch::start_in(Some(source), Some(backend), move || {
                heard_recent_tracking(&later)
            });
        self.recent_backend_override = Some(backend_supported);
    }

    pub(crate) fn drop_over(&self) -> Option<&(DropSite, DropHover)> {
        self.state.drop_over()
    }

    pub(crate) fn item_location(&self, item: &ItemId) -> Option<&Location> {
        self.location_of(item).map(|row| &row.location)
    }

    pub(crate) fn set_local_pin_verdict(&mut self, verdict: PinVerdict) {
        self.state.pin_check.local = verdict;
    }

    pub(crate) fn end_external_drag(&mut self) {
        self.state.pin_check.local = PinVerdict::Unchecked;
        self.state.end_drag();
    }

    /// The row's location, mounted devices' included.
    fn location_of(&self, item: &ItemId) -> Option<&places::Row> {
        self.rows().find(|row| &row.item == item)
    }

    /// Whether a place or pin row is drawn: a folded section keeps only the open pin.
    fn row_shown(&self, item: &ItemId) -> bool {
        match self.listed.section_of(item) {
            Some(section) => !self.state.collapsed(section) || self.current.as_ref() == Some(item),
            None => true,
        }
    }

    /// The headings drawn over pins, in order: PINNED while it lists one, then the user's.
    fn pin_headings(&self) -> impl Iterator<Item = Section> + '_ {
        let pinned = (!self.listed.pins.is_empty()).then_some(Section::Pinned);
        let custom = self.listed.sections.iter().map(|section| section.section());
        pinned.into_iter().chain(custom)
    }

    fn heading_shown(&self, section: Section) -> bool {
        match section {
            Section::Devices => !self.devices.shown().is_empty(),
            pins => self.pin_headings().any(|shown| shown == pins),
        }
    }

    /// Every row that opens a location, in the order they are drawn.
    fn rows(&self) -> impl Iterator<Item = &places::Row> {
        self.listed
            .rows
            .iter()
            .chain(self.devices.rows())
            .chain(self.plugins.rows())
    }

    fn follow(&mut self, browser: &Browser) -> bool {
        let active = browser.active_location();
        let at = |row: &places::Row| {
            active
                .as_ref()
                .is_some_and(|location| crate::open_failed::same_location(location, &row.location))
        };
        let kept = self
            .current
            .as_ref()
            .and_then(|item| self.location_of(item))
            .filter(|row| at(row));
        let unfolded = |row: &places::Row| !self.plugins.is_folded(&row.item);
        let current = kept
            .filter(|row| unfolded(row))
            .or_else(|| self.rows().find(|row| at(row) && unfolded(row)))
            .or(kept)
            .or_else(|| self.rows().find(|row| at(row)))
            .map(|row| row.item.clone())
            .or_else(|| {
                active
                    .as_ref()
                    .and_then(|loc| self.plugins.match_claimed_location(loc, self.local_only))
            });
        if current == self.current {
            return false;
        }
        self.current = current;
        true
    }
}

/// Where the pins go, in the order they are drawn and numbered: PINNED's, then each section's.
pub(crate) fn visible_pins(app: &App) -> Vec<Location> {
    if app.sidebar.started {
        return app.sidebar.listed.pin_locations();
    }
    let env = Environment::directories();
    places::listed(shell::preferences(app), &bookmarks::current(), &env).pin_locations()
}

#[cfg(test)]
pub(crate) fn pin_key(location: &Location) -> String {
    ItemId::Pin(places::pin_id(location)).key(KEY)
}

#[cfg(test)]
impl Sidebar {
    pub(crate) fn places(&self) -> &[strata_components::sidebar::Place] {
        &self.listed.places
    }

    pub(crate) fn first_place_location(&self) -> Location {
        self.listed.rows[0].location.clone()
    }

    pub(crate) fn step(&self) -> Step {
        self.state.width.shown()
    }

    pub(crate) fn collapsed_sections(&self) -> (bool, bool) {
        (self.state.pinned_collapsed, self.state.devices_collapsed)
    }

    pub(crate) fn keycaps_shown(&self) -> bool {
        self.state.keycaps
    }

    pub(crate) fn system_drives_listed_with(&self) -> (bool, &[String]) {
        self.devices.system_mounts.listed_with()
    }

    /// The sections the user made, as listed: each one's name and whether it is folded.
    pub(crate) fn user_sections(&self) -> Vec<(String, bool)> {
        let folded = &self.state.custom_collapsed;
        let listed = self.listed.sections.iter();
        listed
            .map(|section| (section.name.clone(), folded.contains(&section.id)))
            .collect()
    }
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let sidebar = &app.sidebar;
    if !sidebar.started || app.chooser.is_confined() {
        sidebar.state.scroll_bar.release();
        return None;
    }
    let (pinned, devices) = (tr("PINNED"), tr("DEVICES"));
    let [eject, unmount, safely_remove, unlock, lock, releasing] = [
        "Eject",
        "Unmount",
        "Safely Remove",
        "Unlock",
        "Lock",
        "Writing data to the drive. Do not unplug it.",
    ]
    .map(tr);
    let data = SidebarData {
        places: &sidebar.listed.places,
        pins: &sidebar.listed.pins,
        sections: &sidebar.listed.sections,
        devices: sidebar.devices.shown(),
        current: sidebar.current.as_ref(),
        labels: SidebarLabels {
            pinned: &pinned,
            devices: &devices,
            rows: |rows| count("items", rows),
            device: DeviceLabels {
                eject: &eject,
                unmount: &unmount,
                safely_remove: &safely_remove,
                unlock: &unlock,
                lock: &lock,
                releasing: &releasing,
            },
        },
    };
    let custom_sections = sidebar
        .plugins
        .build_custom_sections(&app.look, app.browser.is_chooser_mode());
    let menu = menu::element(app, frame.layer);
    Some(element(app, &app.look, data, &custom_sections).child(menu))
}

fn element(
    app: &App,
    look: &Look,
    data: SidebarData<'_>,
    custom_sections: &[strata_components::sidebar::CustomSection],
) -> El {
    let mut sidebar = PlacesSidebar::new(
        &app.sidebar.state,
        |app: &mut App| &mut app.sidebar.state,
        data,
    )
    .custom_sections(custom_sections)
    .key(KEY)
    .dnd(crate::dnd::binder(app))
    .content_types(crate::dnd::CONTENT_TYPES)
    .drop_action(drops::drop_action)
    .reorder(true)
    .confined_grip(app.browser.is_chooser_mode())
    // A middle click opens a row in a new tab once a part registers the command.
    .open_in_new_tab(!app.browser.is_chooser_mode() && commands::has(app, OPEN_IN_TAB.id))
    .tenxer(shell::preferences(app).tenxer_mode)
    .trash_icon(|el| crate::motion::dress_trash_icon(app, el))
    .on_background_drag(crate::pointer::leading_origin_drag)
    .on_intent(heard);
    if let Some(notices) = update_notice::for_sidebar(app) {
        sidebar = sidebar.footer(move |step| update_notice::build(look, &notices, step));
    }
    sidebar.build(look)
}

/// What the sidebar asked for.
fn heard(app: &mut App, intent: SidebarIntent, tx: &mut Tx) {
    match intent {
        SidebarIntent::Open { item, via } => open(app, &item, via, tx),
        SidebarIntent::OpenInNewTab { item } => {
            if let Some(row) = app.sidebar.location_of(&item) {
                let place = On::Place(row.location.clone());
                commands::run(app, OPEN_IN_TAB.id, place, tx);
            }
        }
        SidebarIntent::ContextMenu {
            item: Some(item),
            point,
        } => {
            menu::open(app, &item, Some(point), tx);
        }
        SidebarIntent::Unlock(id) => devices::unlock(app, &id),
        SidebarIntent::Lock(id) => devices::lock(app, &id),
        SidebarIntent::Eject(id) => devices::release(app, &id, tx),
        SidebarIntent::LeaveToFiles => restore_focus(app, tx),
        SidebarIntent::MovePlace { from, landing, .. } => reorder::move_place(app, from, landing),
        SidebarIntent::MovePin {
            section,
            from,
            landing,
            ..
        } => reorder::move_pin(app, section, from, landing),
        SidebarIntent::MovePinAcross { item, gap } => reorder::move_pin_across(app, &item, &gap),
        SidebarIntent::ContextMenu { item: None, point } => {
            menu::open_heading(app, None, Some(point), tx);
        }
        SidebarIntent::SectionMenu { section, point } => {
            menu::open_heading(app, Some(section), Some(point), tx);
        }
        SidebarIntent::DropInto { item, dropped } => drops::drop_into(app, &item, dropped, tx),
        SidebarIntent::PinHover {
            serial,
            uris,
            local,
        } => drops::pin_hover(
            app,
            drops::PinHover {
                serial,
                uris,
                local,
            },
            tx,
        ),
        SidebarIntent::PinDrop { gap, dropped } => drops::pin_drop(app, gap, dropped, tx),
        SidebarIntent::RowDragStart { .. }
        | SidebarIntent::RowDragMove { .. }
        | SidebarIntent::RowDragEnd { .. } => drops::row_drag(app, intent, tx),
        SidebarIntent::DropHover {
            site: DropSite::Background,
            hover,
        } if hover != DropHover::Left && app.sidebar.listed.pins.is_empty() => {
            // Entering blank sidebar space with zero pins mounts the revealed PINNED section on
            // the next frame; repick so the empty pin drop zone underneath activates immediately.
            crate::dnd::repick(app, tx);
        }
        SidebarIntent::ContributedToggled { id, collapsed } => {
            if let Some((plugin_id, section_id)) = plugins::split_section_key(&id) {
                crate::plugins::service(app)
                    .set_sidebar_section_collapsed(plugin_id, section_id, collapsed);
            }
        }
        SidebarIntent::ContributedMenu { id, point } => {
            menu::open_section(app, &id, Some(point), tx);
        }
        SidebarIntent::SectionToggled { section, collapsed } => {
            save_fold(app, section, collapsed);
        }
        _ => {}
    }
}

fn save_fold(app: &mut App, section: Section, collapsed: bool) {
    shell::saved(app).change(|settings| match section {
        Section::Pinned => settings.sidebar_pinned_collapsed = collapsed,
        Section::Devices => settings.sidebar_devices_collapsed = collapsed,
        Section::Custom(id) => {
            sidebar_sections::set_collapsed(&mut settings.sidebar_sections, id, collapsed);
        }
    });
}

pub(crate) fn show_keycaps(app: &mut App, shown: bool) {
    if shown && app.sidebar.started {
        relist(app, None);
    }
    app.sidebar.state.keycaps = shown;
}

pub(crate) fn sync_pins_from_store(app: &mut App) {
    if !app.sidebar.started {
        return;
    }
    adopt_pins(app, bookmarks::current(), None);
}

/// Persists a bookmarks edit via the shared store, showing an error dialog if saving fails.
pub(crate) fn update_bookmarks_or_report(
    later: Later<App>,
    edit: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + 'static,
) {
    glib::MainContext::default().spawn_local(async move {
        if let Err(error) = bookmarks::update(edit).await {
            let detail = io_error_message(&error);
            later.then(move |app: &mut App, _: &mut Tx| {
                error_dialog::show(
                    app,
                    Error::new(tr("Unable to update pinned folders"), detail),
                );
                true
            });
            crate::host::queues::wake_pending();
        }
    });
}

/// Opens a row's location, with its row marked before the folder opens.
fn open(app: &mut App, item: &ItemId, via: Via, tx: &mut Tx) {
    let Some(row) = app.sidebar.location_of(item).cloned() else {
        // An unmounted volume: it opens once mounted.
        if let ItemId::Device(id) = item {
            devices::mount(app, id);
        }
        return;
    };
    let tenxer = shell::preferences(app).tenxer_mode;
    let before = app.browser.active_location();
    app.sidebar.current = Some(row.item);
    let select_first = via == Via::Keyboard && !tenxer;
    shell::publish(app);
    let browser = app.browser.clone();
    match row.navigation {
        Navigation::Direct => browser.navigate_with_selection(row.location, select_first),
        Navigation::Validate => browser.navigate_location(row.location, select_first),
    }
    shell::settle(app, tx);
    let moved = app.browser.active_location() != before;
    if moved {
        app.sidebar.clear_previous_focus();
    }
    if returns_focus_to_view(tenxer, via, moved)
        && let Some(view) = shell::view_focus(app)
    {
        tx.focus(view, true);
    }
}

fn returns_focus_to_view(tenxer: bool, via: Via, moved: bool) -> bool {
    tenxer && via == Via::Keyboard && moved
}

#[cfg(test)]
mod tests;
