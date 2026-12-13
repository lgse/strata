// SPDX-License-Identifier: MIT

//! Sections the user makes in the sidebar: their menus, and the changes the menus make.
//!
//! A section is a saved preference that lists pinned folders by URI. The bookmarks file still
//! holds every pin and orders them, so other file managers see the same pins, ungrouped.

use std::collections::HashSet;

use rune::Tx;
use strata_components::{
    context_menu::{Item, MenuModel, Section as MenuSection},
    sidebar::{ItemId, Section},
};
use strata_core::{i18n::tr, model::Location};
use strata_desktop::settings::{
    Preferences, SidebarSection,
    sidebar_sections::{self, Shift},
};
use strata_fs::adapters::bookmarks;
use strata_kit::icons::IconName;

use super::{KEY, menu::MenuRow, places::pin_uri, relist};
use crate::{App, shell};

pub(crate) mod dialog;

#[cfg(test)]
mod tests;

pub(super) const NEW: MenuRow = MenuRow::new("section-new", "New Section…", IconName::Plus);
pub(super) const RENAME: MenuRow =
    MenuRow::new("section-rename", "Rename Section…", IconName::Rename);
pub(super) const MOVE_UP: MenuRow =
    MenuRow::new("section-move-up", "Move Section Up", IconName::Up);
pub(super) const MOVE_DOWN: MenuRow =
    MenuRow::new("section-move-down", "Move Section Down", IconName::Down);
pub(super) const REMOVE: MenuRow =
    MenuRow::new("section-remove", "Remove Section", IconName::Minus).dangerous();

/// The submenu on a pin's menu. Its targets' actions are `section-move-to:<target>`.
const MOVE_TO: &str = "section-move-to";
const TO_PINNED: &str = "section-move-to:pinned";
const TO_NEW: &str = "section-move-to:new";

/// The ids of the folded sections.
pub(super) fn collapsed(settings: &Preferences) -> HashSet<u32> {
    settings
        .sidebar_sections
        .iter()
        .filter(|section| section.collapsed)
        .map(|section| section.id)
        .collect()
}

/// The menu of a heading, or of the sidebar's blank space (`None`).
pub(super) fn heading_model(settings: &Preferences, section: Option<Section>) -> MenuModel {
    let Some(Section::Custom(id)) = section else {
        return MenuModel::new().section(MenuSection::new([NEW.item()]));
    };
    let sections = &settings.sidebar_sections;
    let can = |shift| sidebar_sections::can_shift(sections, id, shift);
    MenuModel::new()
        .section(MenuSection::new([
            RENAME.item(),
            MOVE_UP.item().enabled(can(Shift::Up)),
            MOVE_DOWN.item().enabled(can(Shift::Down)),
        ]))
        .section(MenuSection::new([NEW.item()]))
        .section(MenuSection::new([REMOVE.item()]))
}

/// "Move to Section" on the menu of the pin at `location`: PINNED, each section, and a new one.
pub(super) fn move_to(settings: &Preferences, location: &Location) -> MenuSection {
    let sections = sidebar_sections::listed(&settings.sidebar_sections);
    let home = pin_uri(location).and_then(|uri| sidebar_sections::section_of(&sections, &uri));
    let pinned = Item::new(TO_PINNED, tr("sidebar_section.pinned")).checked(home.is_none());
    let made = sections.iter().map(|section| {
        Item::new(format!("{MOVE_TO}:{}", section.id), section.name.clone())
            .checked(home == Some(section.id))
    });
    let targets = MenuSection::new(std::iter::once(pinned).chain(made));
    let new = MenuSection::new([Item::new(TO_NEW, tr(NEW.label())).icon(IconName::Plus)]);
    MenuSection::new([
        Item::submenu(MOVE_TO, tr("Move to Section"), [targets, new]).icon(IconName::FolderInput),
    ])
}

/// Whether a pin's menu action is one of "Move to Section"'s.
pub(super) fn is_move(action: &str) -> bool {
    action.starts_with(MOVE_TO)
}

/// A target of "Move to Section" was chosen for the pin `item`, at `location`.
pub(super) fn move_chosen(
    app: &mut App,
    (item, location): (&ItemId, &Location),
    action: &str,
    tx: &mut Tx,
) {
    let target = match action {
        TO_NEW => {
            let anchor = Some(item.key(KEY));
            return dialog::open_new(app, Some(location.clone()), anchor, tx);
        }
        TO_PINNED => Section::Pinned,
        made => match made
            .strip_prefix(MOVE_TO)
            .and_then(|rest| rest.strip_prefix(':'))
            .and_then(|id| id.parse().ok())
        {
            Some(id) => Section::Custom(id),
            None => return,
        },
    };
    list_under(app, std::slice::from_ref(location), target);
}

/// A row of a heading's menu, or of the blank space's, was chosen.
pub(super) fn chosen(app: &mut App, section: Option<Section>, action: &str, tx: &mut Tx) {
    if action == NEW.id {
        let anchor = section.map(|section| section.heading_key(KEY));
        return dialog::open_new(app, None, anchor, tx);
    }
    let Some(Section::Custom(id)) = section else {
        return;
    };
    if action == RENAME.id {
        dialog::open_rename(app, id, tx);
    } else if action == MOVE_UP.id {
        change(app, |sections| {
            sidebar_sections::shift(sections, id, Shift::Up)
        });
    } else if action == MOVE_DOWN.id {
        change(app, |sections| {
            sidebar_sections::shift(sections, id, Shift::Down)
        });
    } else if action == REMOVE.id {
        change(app, |sections| sidebar_sections::remove(sections, id));
    }
}

/// Applies `edit` to the saved sections. When it changed them, saves them and lists the
/// sidebar again.
fn change(app: &mut App, edit: impl FnOnce(&mut Vec<SidebarSection>) -> bool) -> bool {
    let mut sections = shell::preferences(app).sidebar_sections.clone();
    if !edit(&mut sections) {
        return false;
    }
    shell::saved(app).change(move |settings| settings.sidebar_sections = sections);
    if app.sidebar.started {
        relist(app, None);
    }
    true
}

/// Lists the pins at `locations` under `section`: PINNED, or one the user made. Whether that
/// changed the sidebar.
pub(super) fn list_under(app: &mut App, locations: &[Location], section: Section) -> bool {
    let to = match section {
        Section::Pinned => None,
        Section::Custom(id) => Some(id),
        Section::Devices => return false,
    };
    let uris: Vec<String> = locations.iter().filter_map(pin_uri).collect();
    change(app, |sections| {
        sidebar_sections::assign(sections, &uris, to)
    })
}

/// Folders the store no longer pins leave their sections: pinned again, they list under PINNED.
/// The caller lists the sidebar again.
pub(super) fn forget_unpinned(app: &mut App, unpinned: &[Location]) {
    if unpinned.is_empty() || shell::preferences(app).sidebar_sections.is_empty() {
        return;
    }
    // A hidden tab hears of an unpinning late: the folder may be pinned again by now.
    let pinned = bookmarks::current();
    let gone: Vec<String> = unpinned
        .iter()
        .filter(|location| !pinned.iter().any(|(kept, _)| kept == *location))
        .filter_map(pin_uri)
        .collect();
    let mut sections = shell::preferences(app).sidebar_sections.clone();
    if sidebar_sections::assign(&mut sections, &gone, None) {
        shell::saved(app).change(move |settings| settings.sidebar_sections = sections);
    }
}

/// Makes a section named `name`, with the pin at `pin` under it. Its id, unless the name is
/// taken or unfit.
fn create(app: &mut App, name: &str, pin: Option<&Location>) -> Option<u32> {
    let mut made = None;
    change(app, |sections| {
        made = sidebar_sections::add(sections, name);
        if let (Some(id), Some(uri)) = (made, pin.and_then(pin_uri)) {
            sidebar_sections::assign(sections, &[uri], Some(id));
        }
        made.is_some()
    });
    made
}

fn rename(app: &mut App, id: u32, name: &str) -> bool {
    change(app, |sections| sidebar_sections::rename(sections, id, name))
}
