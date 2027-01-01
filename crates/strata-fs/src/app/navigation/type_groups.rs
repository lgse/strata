// SPDX-License-Identifier: MIT

use std::{cmp::Ordering, rc::Rc};

use crate::{
    model::{FileEntry, SortDirection, SortKey, ViewPreferences},
    services::{FOLDER_TYPE_NAME, OTHER_TYPE_NAME, entry_type_description_for_name},
};

use super::{ColumnState, NavigationState, compare_display_names};

pub fn compare_type_groups(left: &str, right: &str, preferences: ViewPreferences) -> Ordering {
    if preferences.sort_key != SortKey::Type {
        return compare_ranked_groups(left, right);
    }
    if left.is_empty() || right.is_empty() {
        return left.cmp(right);
    }
    if preferences.folders_first {
        let folders = (right == FOLDER_TYPE_NAME).cmp(&(left == FOLDER_TYPE_NAME));
        if folders != Ordering::Equal {
            return folders;
        }
    }
    let order = (left == OTHER_TYPE_NAME)
        .cmp(&(right == OTHER_TYPE_NAME))
        .then_with(|| compare_display_names(left, right));
    match preferences.sort_direction {
        SortDirection::Ascending => order,
        SortDirection::Descending => order.reverse(),
    }
}

/// Folders first and Other last, whatever the listing is sorted by.
fn compare_ranked_groups(left: &str, right: &str) -> Ordering {
    fn rank(label: &str) -> u8 {
        match label {
            "" => 0,
            FOLDER_TYPE_NAME => 1,
            OTHER_TYPE_NAME => 3,
            _ => 2,
        }
    }
    rank(left).cmp(&rank(right)).then_with(|| {
        left.chars()
            .flat_map(char::to_lowercase)
            .cmp(right.chars().flat_map(char::to_lowercase))
    })
}

impl ColumnState {
    pub(super) fn shows_type_groups(&self) -> bool {
        let unsettled_camera = self.location.is_camera_photo_root()
            && (self.load_state == super::LoadState::Loading
                || self.preferences.sort_key == SortKey::DeviceOrder);
        self.type_grouping && !self.location.is_recent_root() && !unsettled_camera
    }

    pub(super) fn first_displayed_entry(&self) -> Option<usize> {
        if self.lists_in_displayed_order() {
            return self.first_visible();
        }
        if self.preferences.sort_key == SortKey::Type {
            return self.extreme_in_groups(Ordering::Less, |_| true);
        }
        // Under any other sort the Folder group comes first, so a listed folder
        // spares a type lookup for every entry.
        self.first_visible_folder()
            .or_else(|| self.first_in_file_groups())
    }

    /// A type sort lists the entries in group order, unless hidden ones come after every group.
    fn lists_in_displayed_order(&self) -> bool {
        !self.shows_type_groups()
            || (self.preferences.sort_key == SortKey::Type
                && !(self.preferences.hidden_last && self.preferences.show_hidden))
    }

    fn first_visible_folder(&self) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.is_directory() && self.shows(entry))
    }

    pub(super) fn last_displayed_entry(&self) -> Option<usize> {
        if self.lists_in_displayed_order() {
            return self.last_visible();
        }
        if self.preferences.sort_key == SortKey::Type {
            return self.extreme_in_groups(Ordering::Greater, |_| true);
        }
        // The Folder group comes first, so with no files the last folder is last.
        self.last_in_file_groups().or_else(|| self.last_visible())
    }

    fn first_in_file_groups(&self) -> Option<usize> {
        self.extreme_in_groups(Ordering::Less, |entry| !entry.is_directory())
    }

    fn last_in_file_groups(&self) -> Option<usize> {
        self.extreme_in_groups(Ordering::Greater, |entry| !entry.is_directory())
    }

    fn extreme_in_groups(
        &self,
        target: Ordering,
        considers: impl Fn(&FileEntry) -> bool,
    ) -> Option<usize> {
        let mut tracker = GroupExtreme::new(target, self.preferences);
        for (position, entry) in self.entries.iter().enumerate() {
            if considers(entry) && self.shows(entry) {
                let desc = entry_type_description_for_name(entry.kind, &entry.display_name);
                tracker.consider(position, desc);
            }
        }
        tracker.position()
    }
}

struct GroupExtreme {
    target: Ordering,
    preferences: ViewPreferences,
    best: Option<(Rc<str>, usize)>,
    rejected: Vec<Rc<str>>,
}

impl GroupExtreme {
    fn new(target: Ordering, preferences: ViewPreferences) -> Self {
        Self {
            target,
            preferences,
            best: None,
            rejected: Vec::new(),
        }
    }

    fn position(&self) -> Option<usize> {
        self.best.as_ref().map(|(_, pos)| *pos)
    }

    fn consider(&mut self, position: usize, desc: Rc<str>) {
        let Some((best_desc, best_pos)) = &mut self.best else {
            self.best = Some((desc, position));
            return;
        };
        if Rc::ptr_eq(best_desc, &desc) {
            if self.target == Ordering::Greater {
                *best_pos = position;
            }
            return;
        }
        if self.rejected.iter().any(|seen| Rc::ptr_eq(seen, &desc)) {
            return;
        }
        self.compare_new_type(position, desc);
    }

    fn compare_new_type(&mut self, position: usize, desc: Rc<str>) {
        let Some((best_desc, best_pos)) = &mut self.best else {
            return;
        };
        let ord = compare_type_groups(&desc, best_desc, self.preferences);
        if ord == self.target {
            let previous = std::mem::replace(best_desc, desc);
            push_bounded(&mut self.rejected, previous);
            *best_pos = position;
        } else if ord == Ordering::Equal {
            if self.target == Ordering::Greater {
                *best_pos = position;
            }
        } else {
            push_bounded(&mut self.rejected, desc);
        }
    }
}

fn push_bounded(rejected: &mut Vec<Rc<str>>, desc: Rc<str>) {
    if rejected.len() < 32 {
        rejected.push(desc);
    }
}

impl NavigationState {
    pub fn set_type_grouping(&mut self, grouped: bool) {
        self.type_grouping = grouped;
        for column in &mut self.columns {
            column.type_grouping = grouped;
        }
    }

    pub fn shows_type_groups(&self, depth: usize) -> bool {
        self.columns
            .get(depth)
            .is_some_and(ColumnState::shows_type_groups)
    }
}
