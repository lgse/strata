// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, PointerPress, Tx};
use strata_components::{
    context_menu::{ContextMenu, Item, MenuIntent, MenuModel, MenuTarget, Section},
    contract::Point,
    sidebar::{ItemId, LockState, Section as Heading, Step},
};
use strata_core::{i18n::tr, model::Location};
use strata_desktop::settings::Preferences;
use strata_fs::adapters::bookmarks;
use strata_kit::icons::IconName;

use super::{
    devices::{self, DeviceMenuInfo, MediaRelease},
    places::Row,
    relist, sections,
    trash::{self, Contents},
};
use crate::{
    App,
    commands::{self, On},
    shell,
    slots::Later,
};

#[cfg(test)]
mod tests;

/// The menu's key: its surface is `sidebar-menu-menu`, its rows `sidebar-menu-item-<action>`.
const KEY: &str = "sidebar-menu";

const MIN_WIDTH: f32 = 230.0;

fn min_width(look: &strata_kit::look::Look) -> f32 {
    let scale = strata_kit::typography::factor(look.kit.ty.ui_compact.size);
    (MIN_WIDTH * scale).round()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MenuRow {
    pub(super) id: &'static str,
    label: &'static str,
    icon: IconName,
    danger: bool,
}

impl MenuRow {
    pub(super) const fn new(id: &'static str, label: &'static str, icon: IconName) -> Self {
        Self {
            id,
            label,
            icon,
            danger: false,
        }
    }

    pub(super) const fn dangerous(mut self) -> Self {
        self.danger = true;
        self
    }

    /// The row's English text: its catalog key.
    pub(super) const fn label(self) -> &'static str {
        self.label
    }

    pub(super) fn item(self) -> Item {
        Item::new(self.id, tr(self.label))
            .icon(self.icon)
            .danger(self.danger)
    }
}

pub(super) const OPEN_IN_TAB: MenuRow =
    MenuRow::new("open-in-tab", "Open in New Tab", IconName::Plus);
pub(super) const CONNECT: MenuRow =
    MenuRow::new("connect-to-server", "Connect to server…", IconName::Plus);
const RENAME_PIN: MenuRow = MenuRow::new("pin-rename", "Rename…", IconName::Rename);
pub(super) const UNPIN: MenuRow = MenuRow::new("unpin", "Unpin", IconName::Pin);
pub(super) const CUSTOMIZE: MenuRow = MenuRow::new("customize", "Customize…", IconName::Palette);
pub(super) const PROPERTIES: MenuRow =
    MenuRow::new("properties", "Properties", IconName::Properties);
/// The trash part's command (`crate::trash::empty`).
pub(super) const EMPTY_TRASH: MenuRow = MenuRow {
    danger: true,
    ..MenuRow::new("empty-trash", "Empty Trash…", IconName::Trash)
};
pub(super) const UNLOCK: MenuRow = MenuRow::new("device-unlock", "Unlock", IconName::Lock);
pub(super) const LOCK: MenuRow = MenuRow::new("device-lock", "Lock", IconName::Unlock);
pub(super) const MOUNT: MenuRow = MenuRow::new("device-mount", "Mount", IconName::Drive);
pub(super) const FORMAT: MenuRow = MenuRow {
    danger: true,
    ..MenuRow::new("device-format", "Format…", IconName::Shredder)
};
pub(super) const SET_LABEL: MenuRow =
    MenuRow::new("device-set-label", "Set label…", IconName::Rename);
pub(super) const EJECT: MenuRow = MenuRow::new("device-eject", "Eject", IconName::Eject);
pub(super) const UNMOUNT: MenuRow = MenuRow::new("device-unmount", "Unmount", IconName::Eject);
pub(super) const SAFELY_REMOVE: MenuRow =
    MenuRow::new("device-safely-remove", "Safely Remove", IconName::Eject);
pub(super) const DISCONNECT: MenuRow = MenuRow {
    danger: true,
    ..MenuRow::new("device-disconnect", "Disconnect", IconName::Eject)
};

fn is_trash(item: &ItemId) -> bool {
    matches!(item, ItemId::Place(id) if id == "trash")
}

pub(super) fn rows(row: &Row, trash: Contents, chooser: bool) -> Vec<Vec<MenuRow>> {
    let mut sections = Vec::new();
    if !chooser {
        sections.push(vec![OPEN_IN_TAB]);
    }
    if is_trash(&row.item) {
        sections.push(vec![UNPIN, PROPERTIES]);
        if trash == Contents::NonEmpty {
            sections.push(vec![EMPTY_TRASH]);
        }
        return sections;
    }
    let mut actions = Vec::new();
    if matches!(&row.item, ItemId::Place(id) if id == "network") {
        actions.push(CONNECT);
    }
    if matches!(row.item, ItemId::Pin(_)) {
        actions.push(RENAME_PIN);
    }
    actions.push(UNPIN);
    if row.location.native_path().is_some() {
        actions.push(CUSTOMIZE);
    }
    actions.push(PROPERTIES);
    sections.push(actions);
    sections
}

pub(super) fn device_rows(info: &DeviceMenuInfo, chooser: bool) -> Vec<Vec<MenuRow>> {
    if info.pending {
        return Vec::new();
    }
    if info.network {
        let mut sections = Vec::new();
        if !chooser && info.root.is_some() {
            sections.push(vec![OPEN_IN_TAB]);
        }
        if info.root.is_some() {
            sections.push(vec![PROPERTIES]);
        }
        if info.can_disconnect {
            sections.push(vec![DISCONNECT]);
        }
        return sections;
    }
    let mut sections = Vec::new();
    if !chooser && info.root.is_some() {
        sections.push(vec![OPEN_IN_TAB]);
    }
    let mut actions = Vec::new();
    if let Some(lock) = info.lock {
        actions.push(match lock {
            LockState::Locked => UNLOCK,
            LockState::Unlocked => LOCK,
        });
    }
    if let Some(release) = info.release {
        actions.push(match release {
            MediaRelease::EjectVolume | MediaRelease::EjectMount => EJECT,
            MediaRelease::PowerOffDrive => SAFELY_REMOVE,
            MediaRelease::UnmountMount => UNMOUNT,
        });
    }
    if info.can_mount && info.root.is_none() && info.lock != Some(LockState::Locked) {
        actions.push(MOUNT);
    }
    if info.can_format {
        actions.push(FORMAT);
    }
    if info.can_label {
        actions.push(SET_LABEL);
    }
    if info.has_properties {
        actions.push(PROPERTIES);
    }
    if !actions.is_empty() {
        sections.push(actions);
    }
    sections
}

fn sections_to_model(sections: Vec<Vec<MenuRow>>) -> MenuModel {
    sections
        .into_iter()
        .fold(MenuModel::new(), |model, section| {
            model.section(Section::new(section.into_iter().map(MenuRow::item)))
        })
}

pub(super) fn model(row: &Row, trash: Contents, chooser: bool) -> MenuModel {
    sections_to_model(rows(row, trash, chooser))
}

/// What a menu was opened on: a place/pin row, a device row, or a heading.
enum Target {
    Place {
        item: ItemId,
        location: Location,
    },
    Device {
        id: String,
    },
    /// A section's heading, or the sidebar's blank space (`None`).
    Heading(Option<Heading>),
}

impl Target {
    fn anchor_key(&self) -> String {
        match self {
            Self::Place { item, .. } => item.key(super::KEY),
            Self::Device { id } => ItemId::Device(id.clone()).key(super::KEY),
            Self::Heading(Some(section)) => section.heading_key(super::KEY),
            Self::Heading(None) => super::LIST.to_owned(),
        }
    }
}

pub(super) fn open(app: &mut App, item: &ItemId, point: Option<PointerPress>, tx: &mut Tx) -> bool {
    let chooser = app.browser.is_chooser_mode();
    let (model, target, opens_trash) = match item {
        ItemId::Device(id) => {
            let Some(info) = app.sidebar.devices.menu_info(id) else {
                return false;
            };
            let sections = device_rows(&info, chooser);
            if sections.is_empty() {
                return false;
            }
            (
                sections_to_model(sections),
                Target::Device { id: info.id },
                false,
            )
        }
        ItemId::Place(_) | ItemId::Pin(_) => {
            let Some(row) = app.sidebar.location_of(item) else {
                return false;
            };
            let sections = rows(row, app.sidebar.trash.contents, chooser);
            if sections.is_empty() {
                return false;
            }
            let model = sections_to_model(sections);
            let model = match item {
                ItemId::Pin(_) => {
                    model.section(sections::move_to(shell::preferences(app), &row.location))
                }
                _ => model,
            };
            (
                model,
                Target::Place {
                    item: item.clone(),
                    location: row.location.clone(),
                },
                is_trash(item),
            )
        }
    };
    let by_keys = tx.by_keys();
    let keyboard = by_keys.then(|| app.sidebar.state.row_box(item)).flatten();
    let pointed = keyboard.unwrap_or_else(|| point.map_or([0.0; 4], |p| [p.x, p.y, 0.0, 0.0]));
    let at = under(pointed);
    app.sidebar.menu_focus_fallback = None;
    tx.focus(item.key(super::KEY), by_keys);
    app.sidebar
        .menu
        .open(MenuTarget::Other(Rc::new(target)), at, model);
    if opens_trash {
        trash::refresh(app);
    }
    true
}

/// Opens the menu of a heading, or of the sidebar's blank space (`None`): the sections' actions.
pub(super) fn open_heading(
    app: &mut App,
    section: Option<Heading>,
    point: Option<PointerPress>,
    tx: &mut Tx,
) -> bool {
    let model = sections::heading_model(shell::preferences(app), section);
    let by_keys = tx.by_keys();
    let keyboard = section
        .filter(|_| by_keys)
        .and_then(|section| app.sidebar.state.heading_box(section));
    let pointed = keyboard.unwrap_or_else(|| point.map_or([0.0; 4], |p| [p.x, p.y, 0.0, 0.0]));
    app.sidebar.menu_focus_fallback = None;
    if let Some(section) = section {
        tx.focus(section.heading_key(super::KEY), by_keys);
    }
    app.sidebar.menu.open(
        MenuTarget::Other(Rc::new(Target::Heading(section))),
        under(pointed),
        model,
    );
    true
}

fn focused_heading(focused: &str) -> Option<Heading> {
    let id = focused
        .strip_prefix(super::KEY)?
        .strip_prefix("-heading-")?;
    match id {
        "pinned" => Some(Heading::Pinned),
        "devices" => Some(Heading::Devices),
        made => made
            .strip_prefix("custom-")?
            .parse()
            .ok()
            .map(Heading::Custom),
    }
}

fn focused_item(focused: &str) -> Option<ItemId> {
    let rest = focused.strip_prefix(super::KEY)?.strip_prefix('-')?;
    rest.strip_prefix("place-")
        .map(|id| ItemId::Place(id.to_owned()))
        .or_else(|| {
            rest.strip_prefix("pin-")
                .map(|id| ItemId::Pin(id.to_owned()))
        })
        .or_else(|| {
            rest.strip_prefix("device-")
                .map(|id| ItemId::Device(id.to_owned()))
        })
}

/// Opens the context menu of the focused sidebar row, if that row has one.
pub(crate) fn open_focused(app: &mut App, tx: &mut Tx) -> bool {
    let heading = tx.focused().and_then(focused_heading);
    let Some(item) = tx.focused().and_then(focused_item) else {
        return match heading {
            Some(_) if tx.key_repeat() => true,
            Some(section) => open_heading(app, Some(section), None, tx),
            None => false,
        };
    };
    if tx.key_repeat() {
        return true;
    }
    open(app, &item, None, tx)
}

/// The point the menu centres under: the pointer, or the middle of a row's bottom edge.
fn under([x, y, w, h]: [f32; 4]) -> Point {
    Point::new(x + w / 2.0, y + h)
}

/// The probe found the Trash's contents changed: an open Trash menu takes them at once.
pub(super) fn contents_changed(app: &mut App) {
    let Some(MenuTarget::Other(target)) = app.sidebar.menu.target() else {
        return;
    };
    let Some(Target::Place { item, .. }) = target.downcast_ref::<Target>() else {
        return;
    };
    if !is_trash(item) {
        return;
    }
    let Some(row) = app.sidebar.location_of(item) else {
        return;
    };
    let model = model(
        row,
        app.sidebar.trash.contents,
        app.browser.is_chooser_mode(),
    );
    app.sidebar.menu.update_model(model);
}

/// Keeps an open device context menu aligned with `app.sidebar.devices`:
/// closes it and moves focus to a live target when the device disappears or
/// loses all actions (such as entering pending release), or updates its model
/// in place when the device's state changes.
pub(super) fn devices_changed(app: &mut App, tx: Option<&mut Tx>) {
    let Some(id) = open_device_id(app) else {
        return;
    };
    let chooser = app.browser.is_chooser_mode();
    let sections = app
        .sidebar
        .devices
        .menu_info(&id)
        .filter(|_| sidebar_is_visible(app) && !app.sidebar.state.devices_collapsed)
        .map(|info| device_rows(&info, chooser))
        .unwrap_or_default();
    if sections.is_empty() {
        close_with_fallback(app, true, tx);
        return;
    }
    let updated = sections_to_model(sections);
    if app.sidebar.menu.model() != Some(&updated) {
        app.sidebar.menu.update_model(updated);
    }
}

/// Closes an open place, pin or heading context menu if its row is no longer shown,
/// moving focus to a live target.
pub(super) fn places_changed(app: &mut App, tx: Option<&mut Tx>) {
    let Some(MenuTarget::Other(target)) = app.sidebar.menu.target().cloned() else {
        return;
    };
    let Some(target) = target.downcast_ref::<Target>() else {
        return;
    };
    if matches!(target, Target::Device { .. }) {
        return;
    }
    if live_anchor_key(app, target).is_none() {
        close_with_fallback(app, false, tx);
    }
}

fn focus_in_menu(tx: &Tx) -> bool {
    tx.focused().is_some_and(|key| key.starts_with(KEY))
}

/// Ensures a closing sidebar menu never leaves keyboard focus at `None`,
/// including when closed outside a `Tx` or after its anchor row unmounted.
pub(super) fn sync_closed_focus(app: &mut App, tx: &mut Tx) -> bool {
    if app.sidebar.menu.is_open() {
        app.sidebar.menu_was_open = true;
        app.sidebar.menu_focus_fallback = None;
        return false;
    }
    if let Some(prefer_device) = app.sidebar.menu_focus_fallback.take() {
        app.sidebar.menu_was_open = false;
        if tx.focused().is_none() || focus_in_menu(tx) {
            return focus_fallback(app, prefer_device, tx);
        }
        return false;
    }
    if !app.sidebar.menu_was_open || focus_in_menu(tx) {
        return false;
    }
    app.sidebar.menu_was_open = false;
    if tx.focused().is_none() {
        return focus_fallback(app, false, tx);
    }
    false
}

fn open_device_id(app: &App) -> Option<String> {
    let MenuTarget::Other(target) = app.sidebar.menu.target()? else {
        return None;
    };
    let Target::Device { id } = target.downcast_ref::<Target>()? else {
        return None;
    };
    Some(id.clone())
}

fn sidebar_is_visible(app: &App) -> bool {
    app.sidebar.started
        && !app.chooser.is_confined()
        && app.sidebar.state.width.shown() != Step::Hidden
}

fn live_pin_key(app: &App, location: &Location) -> Option<String> {
    let row = app
        .sidebar
        .listed
        .rows
        .iter()
        .find(|row| matches!(row.item, ItemId::Pin(_)) && row.location == *location)?;
    app.sidebar
        .row_shown(&row.item)
        .then(|| row.item.key(super::KEY))
}

fn live_anchor_key(app: &App, target: &Target) -> Option<String> {
    if !sidebar_is_visible(app) {
        return None;
    }
    match target {
        Target::Device { id } => {
            if app.sidebar.state.devices_collapsed {
                return None;
            }
            app.sidebar
                .devices
                .shown()
                .iter()
                .find(|device| device.id == *id && !device.pending)
                .map(|device| ItemId::Device(device.id.clone()).key(super::KEY))
        }
        Target::Place { item, location } => match item {
            ItemId::Place(_) => app.sidebar.location_of(item).map(|_| item.key(super::KEY)),
            ItemId::Pin(_) => live_pin_key(app, location),
            ItemId::Device(_) => None,
        },
        Target::Heading(None) => Some(super::LIST.to_owned()),
        Target::Heading(Some(section)) => app
            .sidebar
            .heading_shown(*section)
            .then(|| section.heading_key(super::KEY)),
    }
}

fn fallback_focus(app: &App, prefer_device: bool) -> Option<String> {
    if sidebar_is_visible(app) {
        if prefer_device {
            if !app.sidebar.state.devices_collapsed
                && let Some(device) = app.sidebar.devices.shown().iter().find(|d| !d.pending)
            {
                return Some(ItemId::Device(device.id.clone()).key(super::KEY));
            }
            if !app.sidebar.devices.shown().is_empty() {
                return Some(super::keys::DEVICES_HEADING.to_owned());
            }
        }
        if let Some(key) = app.sidebar.first_key() {
            return Some(key);
        }
    }
    shell::view_focus(app).map(str::to_owned)
}

fn focus_fallback(app: &App, prefer_device: bool, tx: &mut Tx) -> bool {
    let Some(key) = fallback_focus(app, prefer_device) else {
        return false;
    };
    tx.focus(key, tx.focus_visible() || tx.by_keys());
    true
}

fn return_fallback_focus(app: &App, prefer_device: bool, tx: &mut Tx) {
    if let Some(key) = fallback_focus(app, prefer_device) {
        tx.return_focus(key, tx.focus_visible() || tx.by_keys());
    }
}

fn close_with_fallback(app: &mut App, prefer_device: bool, tx: Option<&mut Tx>) {
    if app.sidebar.menu.close().is_none() {
        return;
    }
    match tx {
        Some(tx) => {
            app.sidebar.menu_focus_fallback = None;
            focus_fallback(app, prefer_device, tx);
        }
        None => {
            app.sidebar.menu_focus_fallback = Some(prefer_device);
        }
    }
}

/// The menu's anchor, with its surfaces in `layer` while it is open.
pub(super) fn element(app: &App, layer: &mut Vec<El>) -> El {
    ContextMenu::new(
        KEY,
        |app: &App| &app.sidebar.menu,
        |app: &mut App| &mut app.sidebar.menu,
    )
    .name(tr("Context menu"))
    .min_width(min_width(&app.look))
    .on_intent(chosen)
    .on_dismiss_tx(dismissed)
    .build(app, &app.look, layer)
}

fn dismissed(app: &mut App, target: MenuTarget, tx: &mut Tx) {
    let MenuTarget::Other(target) = target else {
        return;
    };
    let Some(target) = target.downcast_ref::<Target>() else {
        return;
    };
    let original = target.anchor_key();
    match live_anchor_key(app, target) {
        Some(live) if live == original => {}
        Some(live) => tx.focus(live, tx.focus_visible() || tx.by_keys()),
        None => {
            focus_fallback(app, matches!(target, Target::Device { .. }), tx);
        }
    }
}

fn ensure_focus_after_action(app: &App, target: &Target, tx: &mut Tx) {
    let original = target.anchor_key();
    match live_anchor_key(app, target) {
        Some(live) if live == original => {}
        Some(live) => tx.return_focus(live, tx.focus_visible() || tx.by_keys()),
        None => return_fallback_focus(app, matches!(target, Target::Device { .. }), tx),
    }
}

/// A row of the menu was chosen; the menu has closed.
fn chosen(app: &mut App, intent: MenuIntent, tx: &mut Tx) {
    let MenuIntent::Activate { target, action } = intent;
    let MenuTarget::Other(target) = target else {
        return;
    };
    let Some(target) = target.downcast_ref::<Target>() else {
        return;
    };
    match target {
        Target::Place { item, location } => {
            if &*action == UNPIN.id {
                unpin(app, item, location, tx);
            } else if &*action == RENAME_PIN.id {
                if let Some(anchor) = live_pin_key(app, location) {
                    crate::drive_dialogs::open_pin_label(app, location, anchor, tx);
                }
            } else if sections::is_move(&action) {
                sections::move_chosen(app, (item, location), &action, tx);
            } else {
                commands::run(app, &action, On::Place(location.clone()), tx);
            }
        }
        Target::Device { id } => {
            chosen_device(app, id, &action, tx);
        }
        Target::Heading(section) => sections::chosen(app, *section, &action, tx),
    }
    ensure_focus_after_action(app, target, tx);
}

fn chosen_device(app: &mut App, id: &str, action: &str, tx: &mut Tx) {
    let Some(info) = app.sidebar.devices.menu_info(id) else {
        return;
    };
    if info.pending {
        return;
    }
    match action {
        action if action == OPEN_IN_TAB.id => {
            if let Some(root) = info.root {
                commands::run(app, OPEN_IN_TAB.id, On::Place(root), tx);
            }
        }
        action if action == PROPERTIES.id => {
            if info.network {
                if let Some(root) = info.root {
                    commands::run(app, PROPERTIES.id, On::Place(root), tx);
                }
            } else {
                devices::open_properties(app, id, tx);
            }
        }
        action if action == SET_LABEL.id => devices::open_set_label(app, id, tx),
        action if action == FORMAT.id => devices::open_format(app, id, tx),
        action if action == UNLOCK.id => devices::unlock(app, id),
        action if action == LOCK.id => devices::lock(app, id),
        action if action == MOUNT.id => devices::mount(app, id),
        action if [EJECT.id, UNMOUNT.id, SAFELY_REMOVE.id].contains(&action) => {
            devices::release(app, id, tx);
        }
        action if action == DISCONNECT.id && info.can_disconnect => {
            devices::disconnect(app, id, tx);
        }
        _ => {}
    }
}

fn unpin(app: &mut App, item: &ItemId, location: &Location, tx: &mut Tx) {
    match item {
        ItemId::Place(id) => {
            let id = id.clone();
            shell::saved(app).change(|settings| hide_place(settings, &id));
            relist(app, Some(tx));
            focus_fallback(app, false, tx);
        }
        ItemId::Pin(_) => unpin_location(app.sidebar.later.clone(), location.clone()),
        ItemId::Device(_) => {}
    }
}

/// The setting that shows the built-in place `id` (`set_sidebar_show_*`).
fn hide_place(settings: &mut Preferences, id: &str) {
    let shown = match id {
        "home" => &mut settings.sidebar_show_home,
        "trash" => &mut settings.sidebar_show_trash,
        "network" => &mut settings.sidebar_show_network,
        "recent" => &mut settings.sidebar_show_recent,
        "desktop" => &mut settings.sidebar_show_desktop,
        "documents" => &mut settings.sidebar_show_documents,
        "downloads" => &mut settings.sidebar_show_downloads,
        "music" => &mut settings.sidebar_show_music,
        "pictures" => &mut settings.sidebar_show_pictures,
        "videos" => &mut settings.sidebar_show_videos,
        _ => return,
    };
    *shown = false;
}

fn unpin_location(later: Later<App>, location: Location) {
    let edit = move |contents: &[u8]| {
        let mut places = bookmarks::parse_pinned_places(contents);
        let before = places.len();
        places.retain(|(pinned, _)| *pinned != location);
        (places.len() != before).then(|| bookmarks::serialize_pinned_places(&places).into_bytes())
    };
    super::update_bookmarks_or_report(later, edit);
}
