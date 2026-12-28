// SPDX-License-Identifier: MIT

use std::{
    collections::{HashMap, HashSet},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use gio::prelude::*;
use glib::UserDirectory;
use strata_components::sidebar::{ItemId, Pin, PinSection, Place, Section};
use strata_core::{
    i18n::{tr, uppercase},
    model::Location,
};
use strata_desktop::{
    keys::{
        self as key_catalog, Command, Keys, Map,
        bindings::{
            GO_DOCUMENTS, GO_DOWNLOADS, GO_HOME, GO_MUSIC, GO_NETWORK, GO_PICTURES, GO_RECENT,
            GO_TRASH, GO_VIDEOS, PIN_NUMBERS,
        },
    },
    settings::{Preferences, SidebarSection, sidebar_sections},
};
use strata_kit::icons::IconName;

use crate::slots::path_customization;

/// Every built-in place, in the order a sidebar with no saved order shows them.
pub(super) const STANDARD_PLACE_IDS: &[&str] = &[
    "home",
    "trash",
    "network",
    "recent",
    "desktop",
    "documents",
    "downloads",
    "music",
    "pictures",
    "videos",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Navigation {
    Direct,
    Validate,
}

/// A row of the sidebar: its id in the component, and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub(super) item: ItemId,
    pub(super) location: Location,
    pub(super) navigation: Navigation,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Listed {
    pub(super) places: Vec<Place>,
    /// The pins under PINNED: those no section the user made lists.
    pub(super) pins: Vec<Pin>,
    pub(super) sections: Vec<PinSection>,
    /// Every place and pin, in the order they are drawn.
    pub(super) rows: Vec<Row>,
}

impl Listed {
    fn pins_in(&self, section: Section) -> &[Pin] {
        match section {
            Section::Pinned => &self.pins,
            Section::Devices => &[],
            Section::Custom(id) => self
                .sections
                .iter()
                .find(|listed| listed.id == id)
                .map_or(&[], |listed| &listed.pins),
        }
    }

    pub(super) fn section_of(&self, item: &ItemId) -> Option<Section> {
        let ItemId::Pin(id) = item else {
            return None;
        };
        std::iter::once(Section::Pinned)
            .chain(self.sections.iter().map(PinSection::section))
            .find(|section| self.pins_in(*section).iter().any(|pin| &pin.id == id))
    }

    pub(super) fn locations_in(&self, section: Section) -> Vec<Location> {
        self.pins_in(section)
            .iter()
            .filter_map(|pin| {
                let item = pin.item();
                self.rows.iter().find(|row| row.item == item)
            })
            .map(|row| row.location.clone())
            .collect()
    }

    pub(super) fn refresh_pin_paths(&mut self) {
        let pins = self.pins.iter_mut().chain(
            self.sections
                .iter_mut()
                .flat_map(|section| &mut section.pins),
        );
        // list_pins appends the rows in the same order as the sections.
        let rows = self
            .rows
            .iter()
            .filter(|row| matches!(row.item, ItemId::Pin(_)));
        for (pin, row) in pins.zip(rows) {
            if row.location.uri_value().is_some() {
                update_pin_status(pin, &row.location);
            }
        }
    }

    pub(super) fn pin_locations(&self) -> Vec<Location> {
        self.rows
            .iter()
            .filter(|row| matches!(row.item, ItemId::Pin(_)))
            .map(|row| row.location.clone())
            .collect()
    }
}

/// A pin's key in the sections the user made: its URI, as the bookmarks file writes it.
pub(super) fn pin_uri(location: &Location) -> Option<String> {
    location
        .native_path()
        .map(|path| gio::File::for_path(path).uri().to_string())
        .or_else(|| location.uri_value().map(str::to_owned))
}

pub(super) struct Environment {
    pub(super) home: PathBuf,
    pub(super) special: fn(UserDirectory) -> Option<PathBuf>,
    pub(super) recent: bool,
    pub(super) chooser: bool,
    pub(super) local_only: bool,
}

impl Environment {
    /// This process's: `$HOME`, GLib's user folders, desktop recent-files tracking,
    /// and the `recent` scheme of GIO's VFS.
    pub(super) fn current(watch: Option<&RecentTrackingWatch>) -> Self {
        Self::with_recent(RecentAvailability::from_runtime(watch).is_available())
    }

    /// This process's `$HOME` and GLib's user folders, without querying GSettings or GIO VFS.
    pub(super) fn directories() -> Self {
        Self::with_recent(false)
    }

    fn with_recent(recent: bool) -> Self {
        Self {
            home: home_directory(),
            special: glib::user_special_dir,
            recent,
            chooser: false,
            local_only: false,
        }
    }

    pub(super) fn chooser(mut self, chooser: bool, local_only: bool) -> Self {
        self.chooser = chooser;
        self.local_only = local_only;
        self
    }

    pub(super) fn is_standard(&self, location: &Location) -> bool {
        let Some(path) = location.native_path() else {
            return false;
        };
        path == self.home
            || [
                UserDirectory::Desktop,
                UserDirectory::Documents,
                UserDirectory::Downloads,
                UserDirectory::Music,
                UserDirectory::Pictures,
                UserDirectory::Videos,
            ]
            .into_iter()
            .filter_map(self.special)
            .any(|standard| standard == path)
    }
}

fn home_directory() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

const GNOME_PRIVACY_SCHEMA: &str = "org.gnome.desktop.privacy";
const REMEMBER_RECENT_FILES_KEY: &str = "remember-recent-files";

/// Watches `org.gnome.desktop.privacy`'s `remember-recent-files` key and disconnects on drop.
pub(super) struct RecentTrackingWatch {
    settings: gio::Settings,
    handler: Option<glib::SignalHandlerId>,
}

impl RecentTrackingWatch {
    /// Connects to the default schema source when the privacy schema and key exist.
    pub(super) fn start(on_change: impl Fn() + 'static) -> Option<Self> {
        Self::start_in(
            gio::SettingsSchemaSource::default().as_ref(),
            None,
            on_change,
        )
    }

    pub(super) fn start_in(
        source: Option<&gio::SettingsSchemaSource>,
        backend: Option<&gio::SettingsBackend>,
        on_change: impl Fn() + 'static,
    ) -> Option<Self> {
        let schema = source
            .and_then(|source| source.lookup(GNOME_PRIVACY_SCHEMA, true))
            .filter(|schema| schema.has_key(REMEMBER_RECENT_FILES_KEY))?;
        let settings = gio::Settings::new_full(&schema, backend, None);
        let handler = settings.connect_changed(Some(REMEMBER_RECENT_FILES_KEY), move |_, _| {
            on_change();
        });
        // Read the key once so GLib/dconf subscribes to changes on this key.
        let _ = settings.boolean(REMEMBER_RECENT_FILES_KEY);
        Some(Self {
            settings,
            handler: Some(handler),
        })
    }

    pub(super) fn is_enabled(&self) -> bool {
        self.settings.boolean(REMEMBER_RECENT_FILES_KEY)
    }
}

impl Drop for RecentTrackingWatch {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            self.settings.disconnect(handler);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RecentAvailability {
    pub(super) platform_tracking_enabled: bool,
    pub(super) runtime_backend_supported: bool,
}

impl RecentAvailability {
    pub(super) fn from_runtime(watch: Option<&RecentTrackingWatch>) -> Self {
        Self {
            platform_tracking_enabled: watch.is_none_or(RecentTrackingWatch::is_enabled),
            runtime_backend_supported: recent_backend_supported(),
        }
    }

    pub(super) fn is_available(self) -> bool {
        self.platform_tracking_enabled && self.runtime_backend_supported
    }
}

fn recent_backend_supported() -> bool {
    gio::Vfs::default()
        .supported_uri_schemes()
        .iter()
        .any(|scheme| scheme.as_str().eq_ignore_ascii_case("recent"))
}

pub(super) fn resolve_place_order(persisted: &[String]) -> Vec<&'static str> {
    let mut order: Vec<&'static str> = Vec::new();
    for id in persisted {
        if let Some(known) = STANDARD_PLACE_IDS.iter().copied().find(|known| known == id)
            && !order.contains(&known)
        {
            order.push(known);
        }
    }
    for (index, &id) in STANDARD_PLACE_IDS.iter().enumerate() {
        if !order.contains(&id) {
            let at = STANDARD_PLACE_IDS[..index]
                .iter()
                .rev()
                .find_map(|earlier| order.iter().position(|place| place == earlier))
                .map_or(0, |position| position + 1);
            order.insert(at, id);
        }
    }
    order
}

/// What the sidebar lists for `settings` and the saved `pins`.
pub(super) fn listed(
    settings: &Preferences,
    pins: &[(Location, String)],
    environment: &Environment,
) -> Listed {
    let mut listed = Listed::default();
    for id in resolve_place_order(&settings.sidebar_order) {
        if let Some((place, location, navigation)) = place(id, settings, environment) {
            listed.rows.push(Row {
                item: place.item(),
                location,
                navigation,
            });
            listed.places.push(place);
        }
    }
    list_pins(&mut listed, settings, pins, environment);
    listed
}

/// The pins `environment` shows, grouped as they are drawn and numbered: PINNED's first, then
/// each section's the user made.
fn grouped_pins<'a>(
    sections: &[SidebarSection],
    pins: &'a [(Location, String)],
    environment: &Environment,
) -> Vec<Vec<&'a (Location, String)>> {
    let homes: HashMap<&str, usize> = sections
        .iter()
        .enumerate()
        .flat_map(|(index, section)| section.pins.iter().map(move |uri| (uri.as_str(), index)))
        .collect();
    let mut groups = vec![Vec::new(); sections.len() + 1];
    let shown = pins.iter().filter(|(location, _)| {
        !environment.is_standard(location)
            && (!environment.local_only || location.native_path().is_some())
    });
    for entry in shown {
        let home = pin_uri(&entry.0).and_then(|uri| homes.get(uri.as_str()).copied());
        groups[home.map_or(0, |index| index + 1)].push(entry);
    }
    groups
}

fn list_pins(
    listed: &mut Listed,
    settings: &Preferences,
    pins: &[(Location, String)],
    environment: &Environment,
) {
    let sections = sidebar_sections::listed(&settings.sidebar_sections);
    let mut used_ids = HashSet::new();
    let mut next_suffix = HashMap::new();
    let mut ordinal = 0;
    let groups = grouped_pins(&sections, pins, environment);
    for (group, entries) in groups.into_iter().enumerate() {
        let mut built = Vec::with_capacity(entries.len());
        for entry in entries {
            let id = unique_pin_id(&entry.0, &mut used_ids, &mut next_suffix);
            let pin = build_pin(ordinal, id, entry, settings);
            ordinal += 1;
            listed.rows.push(Row {
                item: pin.item(),
                location: entry.0.clone(),
                navigation: Navigation::Validate,
            });
            built.push(pin);
        }
        match group.checked_sub(1).map(|index| &sections[index]) {
            None => listed.pins = built,
            Some(section) => listed.sections.push(
                PinSection::new(section.id, uppercase(&section.name), built)
                    .name(section.name.as_str()),
            ),
        }
    }
}

/// Stable component ID for a pinned location, independent of list position.
pub(super) fn pin_id(location: &Location) -> String {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    let mut hash = OFFSET_BASIS;
    let mut feed = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
    };
    if let Some(path) = location.native_path() {
        feed(b"path:");
        feed(path.as_os_str().as_bytes());
    } else if let Some(uri) = location.uri_value() {
        feed(b"uri:");
        feed(uri.as_bytes());
    }
    format!("{hash:016x}")
}

fn unique_pin_id(
    location: &Location,
    used: &mut HashSet<String>,
    next_suffix: &mut HashMap<String, usize>,
) -> String {
    let base = pin_id(location);
    if used.insert(base.clone()) {
        return base;
    }
    let suffix = next_suffix.entry(base.clone()).or_insert(2);
    loop {
        let candidate = format!("{base}#{}", *suffix);
        *suffix += 1;
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
}

// GVfs can expose a local mount path while navigation still needs the original URI.
pub(super) fn location_description(location: &Location) -> String {
    let Some(uri) = location.uri_value() else {
        return location.display_path();
    };
    if let Some(path) = gio::File::for_uri(uri).path() {
        return path.to_string_lossy().into_owned();
    }
    // Keep account names, but omit any query tokens or fragments.
    match uri.split_once(['?', '#']) {
        Some((address, _)) => Location::uri(address).display_path(),
        None => location.display_path(),
    }
}

fn update_pin_status(pin: &mut Pin, location: &Location) {
    let description = location_description(location);
    pin.error = crate::remote_status::is_errored(location);
    pin.description = Some(if pin.error {
        rust_i18n::t!("%{location} — Disconnected", location = description).into_owned()
    } else {
        description
    });
}

fn build_pin(
    ordinal: usize,
    id: String,
    (location, name): &(Location, String),
    settings: &Preferences,
) -> Pin {
    let label = super::pin_alias(settings, location).unwrap_or(name);
    let mut pin = Pin::new(id, label).accepts_drops(location.native_path().is_some());
    update_pin_status(&mut pin, location);
    let pin = match pin_keycap(ordinal) {
        Some(cap) => pin.keycap(cap),
        None => pin,
    };
    decorate_pin(pin, settings, location.native_path())
}

fn with_place_keycap(place: Place, step: Command) -> Place {
    let cap =
        key_catalog::label_in_map(&rust_i18n::locale(), &Keys::One(step.shown()), Map::Tenxer);
    if cap.is_empty() {
        place
    } else {
        place.keycap(cap)
    }
}

fn pin_keycap(ordinal: usize) -> Option<String> {
    let pin = u8::try_from(ordinal + 1)
        .ok()
        .filter(|pin| PIN_NUMBERS.contains(*pin))?;
    let cap = key_catalog::digit_label(PIN_NUMBERS.step(), pin);
    (!cap.is_empty()).then_some(cap)
}

fn standard_place_chord_key(id: &str) -> Option<Command> {
    match id {
        "documents" => Some(GO_DOCUMENTS),
        "downloads" => Some(GO_DOWNLOADS),
        "music" => Some(GO_MUSIC),
        "pictures" => Some(GO_PICTURES),
        "videos" => Some(GO_VIDEOS),
        _ => None,
    }
}

/// One built-in place, or none when the settings hide it or it has no folder.
fn place(
    id: &'static str,
    settings: &Preferences,
    environment: &Environment,
) -> Option<(Place, Location, Navigation)> {
    match id {
        "home" => settings.sidebar_show_home.then(|| {
            let location = Location::local(&environment.home);
            let place =
                Place::folder(id, tr("Home"), IconName::Home).description(location.display_path());
            let place = with_place_keycap(place, GO_HOME);
            let place = decorate_place(place, settings, &environment.home);
            (place, location, Navigation::Validate)
        }),
        "trash" => (!environment.chooser && settings.sidebar_show_trash).then(|| {
            let place = Place::trash(tr("Trash"), false).description("trash:///");
            let place = with_place_keycap(place, GO_TRASH);
            (place, Location::uri("trash:///"), Navigation::Direct)
        }),
        "network" => (!environment.chooser && settings.sidebar_show_network).then(|| {
            let location = Location::uri("network:///");
            let place = Place::other(id, tr("Network"), IconName::Network)
                .description(location.display_path());
            let place = with_place_keycap(place, GO_NETWORK);
            (place, location, Navigation::Validate)
        }),
        "recent" => (settings.sidebar_show_recent && environment.recent).then(|| {
            let place = Place::other(id, tr("Recent"), IconName::Recent).description("recent:///");
            let place = with_place_keycap(place, GO_RECENT);
            (place, Location::uri("recent:///"), Navigation::Direct)
        }),
        _ => standard_place(id, settings, environment),
    }
}

/// A user folder: Desktop, Documents and the rest (`append_standard_place`).
fn standard_place(
    id: &'static str,
    settings: &Preferences,
    environment: &Environment,
) -> Option<(Place, Location, Navigation)> {
    let (icon, name, directory, shown) = match id {
        "desktop" => (
            IconName::Folder,
            "Desktop",
            UserDirectory::Desktop,
            settings.sidebar_show_desktop,
        ),
        "documents" => (
            IconName::Documents,
            "Documents",
            UserDirectory::Documents,
            settings.sidebar_show_documents,
        ),
        "downloads" => (
            IconName::Downloads,
            "Downloads",
            UserDirectory::Downloads,
            settings.sidebar_show_downloads,
        ),
        "music" => (
            IconName::Music,
            "Music",
            UserDirectory::Music,
            settings.sidebar_show_music,
        ),
        "pictures" => (
            IconName::Pictures,
            "Pictures",
            UserDirectory::Pictures,
            settings.sidebar_show_pictures,
        ),
        "videos" => (
            IconName::Videos,
            "Videos",
            UserDirectory::Videos,
            settings.sidebar_show_videos,
        ),
        _ => return None,
    };
    let path = shown
        .then(|| (environment.special)(directory))
        .flatten()
        .filter(|path| shows_standard_place(id, path, &environment.home))?;
    let location = Location::local(&path);
    let place = Place::folder(id, tr(name), icon).description(location.display_path());
    let place = match standard_place_chord_key(id) {
        Some(step) => with_place_keycap(place, step),
        None => place,
    };
    let place = decorate_place(place, settings, &path);
    Some((place, location, Navigation::Direct))
}

fn decorate_place(place: Place, settings: &Preferences, path: &Path) -> Place {
    let (color, glyph) = path_customization(settings, path);
    let place = place.tint(color);
    match glyph {
        Some(glyph) => place.icon(glyph.to_row_icon()),
        None => place,
    }
}

fn decorate_pin(pin: Pin, settings: &Preferences, path: Option<&Path>) -> Pin {
    let Some(path) = path else {
        return pin;
    };
    let (color, glyph) = path_customization(settings, path);
    let pin = pin.tint(color);
    match glyph {
        Some(glyph) => pin.icon(glyph.to_row_icon()),
        None => pin,
    }
}

/// `should_show_standard_place`: a Desktop that is the home folder is not listed twice.
fn shows_standard_place(id: &str, path: &Path, home: &Path) -> bool {
    id != "desktop" || path != home
}

#[cfg(test)]
mod tests;
