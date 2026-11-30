// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, PointerPress, Tx};
use strata_components::{
    context_menu::{ContextMenu, Item, MenuIntent, MenuModel, MenuTarget, Section},
    contract::Point,
    sidebar::{ItemId, LockState},
};
use strata_core::{i18n::tr, model::Location};
use strata_desktop::settings::Preferences;
use strata_fs::adapters::bookmarks;
use strata_kit::icons::IconName;

use super::{
    devices::{self, DeviceMenuInfo, MediaRelease},
    places::Row,
    relist,
    trash::{self, Contents},
};
use crate::{
    App,
    commands::{self, On},
    shell,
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
    const fn new(id: &'static str, label: &'static str, icon: IconName) -> Self {
        Self {
            id,
            label,
            icon,
            danger: false,
        }
    }

    fn item(self) -> Item {
        Item::new(self.id, tr(self.label))
            .icon(self.icon)
            .danger(self.danger)
    }
}

pub(super) const OPEN_IN_TAB: MenuRow =
    MenuRow::new("open-in-tab", "Open in New Tab", IconName::Plus);
pub(super) const CONNECT: MenuRow =
    MenuRow::new("connect-to-server", "Connect to server…", IconName::Plus);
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
        sections.push(vec![DISCONNECT]);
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

/// What a menu was opened on: a place/pin row, or a device row.
enum Target {
    Place {
        item: ItemId,
        location: Location,
    },
    Device {
        id: String,
        root: Option<Location>,
        network: bool,
    },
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
                Target::Device {
                    id: info.id,
                    root: info.root,
                    network: info.network,
                },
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
            (
                sections_to_model(sections),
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
    let at = under(
        pointed,
        model.width_with_min(&app.look, min_width(&app.look)),
    );
    tx.focus(item.key(super::KEY), by_keys);
    app.sidebar
        .menu
        .open(MenuTarget::Other(Rc::new(target)), at, model);
    if opens_trash {
        trash::refresh(app);
    }
    true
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
    let Some(item) = tx.focused().and_then(focused_item) else {
        return false;
    };
    if tx.key_repeat() {
        return true;
    }
    open(app, &item, None, tx)
}

fn under([x, y, w, h]: [f32; 4], width: f32) -> Point {
    Point::new(x + (w - width) / 2.0, y + h)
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
    .build(app, &app.look, layer)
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
            } else {
                commands::run(app, &action, On::Place(location.clone()), tx);
            }
        }
        Target::Device { id, root, network } => {
            chosen_device(app, (id, root.as_ref(), *network), &action, tx);
        }
    }
}

fn chosen_device(
    app: &mut App,
    (id, root, network): (&str, Option<&Location>, bool),
    action: &str,
    tx: &mut Tx,
) {
    match action {
        action if action == OPEN_IN_TAB.id => {
            if let Some(root) = root {
                commands::run(app, OPEN_IN_TAB.id, On::Place(root.clone()), tx);
            }
        }
        action if action == PROPERTIES.id => {
            if network {
                if let Some(root) = root {
                    commands::run(app, PROPERTIES.id, On::Place(root.clone()), tx);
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
        action if action == EJECT.id || action == UNMOUNT.id => devices::release(app, id, tx),
        action if action == DISCONNECT.id => devices::disconnect(app, id, tx),
        _ => {}
    }
}

fn unpin(app: &mut App, item: &ItemId, location: &Location, tx: &mut Tx) {
    match item {
        ItemId::Place(id) => {
            let id = id.clone();
            shell::saved(app).change(|settings| hide_place(settings, &id));
            relist(app);
            if let Some(key) = app.sidebar.first_key() {
                tx.focus(&key, tx.by_keys());
            }
        }
        ItemId::Pin(_) => unpin_location(location.clone()),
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

fn unpin_location(location: Location) {
    let edit = move |contents: &[u8]| {
        let mut places = bookmarks::parse_pinned_places(contents);
        let before = places.len();
        places.retain(|(pinned, _)| *pinned != location);
        (places.len() != before).then(|| bookmarks::serialize_pinned_places(&places).into_bytes())
    };
    glib::MainContext::default().spawn_local(async move {
        if let Err(error) = bookmarks::update(edit).await {
            tracing::warn!(%error, "the pinned folders could not be saved");
        }
    });
}
