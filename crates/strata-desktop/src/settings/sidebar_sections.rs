// SPDX-License-Identifier: MIT

//! Sidebar sections the user made: a name, and the pinned folders listed under it.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// The longest name a section takes, in characters.
pub const NAME_LIMIT: usize = 40;

/// One section the user made. Pinned folders outside every section stay under PINNED.
///
/// Every field has a default, so a hand-edited entry with one unreadable field keeps the rest.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct SidebarSection {
    /// Unique among the saved sections, and kept across renames and moves.
    pub id: u32,
    pub name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
    /// The URIs of the pinned folders listed here. The bookmarks file orders them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
}

/// Why a section cannot take a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    TooLong,
    ControlCharacter,
    /// Another section has the name, compared without case.
    Taken,
}

/// Which way a section moves among the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Up,
    Down,
}

fn folded(name: &str) -> String {
    name.trim().to_lowercase()
}

/// What stops a section from being named `name`. `renamed` is the section taking the name, if
/// it exists already: it may keep its own.
pub fn name_problem(
    sections: &[SidebarSection],
    name: &str,
    renamed: Option<u32>,
) -> Option<NameProblem> {
    let name = name.trim();
    if name.is_empty() {
        return Some(NameProblem::Empty);
    }
    if name.chars().count() > NAME_LIMIT {
        return Some(NameProblem::TooLong);
    }
    if name.chars().any(char::is_control) {
        return Some(NameProblem::ControlCharacter);
    }
    let wanted = folded(name);
    sections
        .iter()
        .any(|section| Some(section.id) != renamed && folded(&section.name) == wanted)
        .then_some(NameProblem::Taken)
}

/// The sections a sidebar lists: one per id, each named, with every pin in the first section
/// that lists it. A hand-edited file may hold less tidy ones.
pub fn listed(sections: &[SidebarSection]) -> Vec<SidebarSection> {
    let mut ids = HashSet::new();
    let mut pins = HashSet::new();
    sections
        .iter()
        .filter(|section| !section.name.trim().is_empty() && ids.insert(section.id))
        .map(|section| SidebarSection {
            name: section.name.trim().to_owned(),
            pins: section
                .pins
                .iter()
                .filter(|uri| pins.insert(uri.as_str()))
                .cloned()
                .collect(),
            ..section.clone()
        })
        .collect()
}

/// Adds a section named `name` after the others, and returns its id.
pub fn add(sections: &mut Vec<SidebarSection>, name: &str) -> Option<u32> {
    if name_problem(sections, name, None).is_some() {
        return None;
    }
    let id = sections
        .iter()
        .map(|section| section.id)
        .max()
        .map_or(Some(1), |last| last.checked_add(1))?;
    sections.push(SidebarSection {
        id,
        name: name.trim().to_owned(),
        collapsed: false,
        pins: Vec::new(),
    });
    Some(id)
}

/// Renames section `id`. False when nothing changed.
pub fn rename(sections: &mut [SidebarSection], id: u32, name: &str) -> bool {
    if name_problem(sections, name, Some(id)).is_some() {
        return false;
    }
    let name = name.trim();
    match sections.iter_mut().find(|section| section.id == id) {
        Some(section) if section.name != name => {
            name.clone_into(&mut section.name);
            true
        }
        _ => false,
    }
}

/// Removes section `id`: its pins stay pinned, under PINNED. False when there is none.
pub fn remove(sections: &mut Vec<SidebarSection>, id: u32) -> bool {
    let before = sections.len();
    sections.retain(|section| section.id != id);
    sections.len() != before
}

/// Whether section `id` has a neighbour on that side to trade places with.
pub fn can_shift(sections: &[SidebarSection], id: u32, shift: Shift) -> bool {
    neighbour(sections, id, shift).is_some()
}

fn neighbour(sections: &[SidebarSection], id: u32, shift: Shift) -> Option<(usize, usize)> {
    let at = sections.iter().position(|section| section.id == id)?;
    let other = match shift {
        Shift::Up => at.checked_sub(1)?,
        Shift::Down => at + 1,
    };
    (other < sections.len()).then_some((at, other))
}

/// Moves section `id` one place up or down. False at the end it moves toward.
pub fn shift(sections: &mut [SidebarSection], id: u32, shift: Shift) -> bool {
    match neighbour(sections, id, shift) {
        Some((at, other)) => {
            sections.swap(at, other);
            true
        }
        None => false,
    }
}

/// Lists the pins `uris` under section `to`, or under PINNED for `None`: no other section keeps
/// them. False when nothing changed, as when `to` is not a section.
pub fn assign(sections: &mut [SidebarSection], uris: &[String], to: Option<u32>) -> bool {
    if to.is_some_and(|id| !sections.iter().any(|section| section.id == id)) {
        return false;
    }
    let mut changed = false;
    for section in sections.iter_mut() {
        changed |= if Some(section.id) == to {
            take(section, uris)
        } else {
            give_up(section, uris)
        };
    }
    changed
}

/// Lists under `section` those of `uris` it lacks. Whether it took any.
fn take(section: &mut SidebarSection, uris: &[String]) -> bool {
    let before = section.pins.len();
    for uri in uris {
        if !section.pins.contains(uri) {
            section.pins.push(uri.clone());
        }
    }
    section.pins.len() != before
}

/// Drops `uris` from `section`. Whether it listed any.
fn give_up(section: &mut SidebarSection, uris: &[String]) -> bool {
    let before = section.pins.len();
    section.pins.retain(|pin| !uris.contains(pin));
    section.pins.len() != before
}

/// Folds or unfolds section `id`. False when nothing changed.
pub fn set_collapsed(sections: &mut [SidebarSection], id: u32, collapsed: bool) -> bool {
    match sections.iter_mut().find(|section| section.id == id) {
        Some(section) if section.collapsed != collapsed => {
            section.collapsed = collapsed;
            true
        }
        _ => false,
    }
}

/// The section that lists the pin `uri`, if one does.
pub fn section_of(sections: &[SidebarSection], uri: &str) -> Option<u32> {
    sections
        .iter()
        .find(|section| section.pins.iter().any(|pin| pin == uri))
        .map(|section| section.id)
}

#[cfg(test)]
mod tests;
