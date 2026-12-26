// SPDX-License-Identifier: MIT

use crate::model::{Location, SortOptions};

use super::{
    MAX_ICONS_THUMBNAIL_SIZE, MIN_ICONS_THUMBNAIL_SIZE, Preferences, clamp_row_thumbnail_size,
    folder_views::{FolderKey, FolderViews, key_for_location, known_view_mode},
    sort_preferences,
};

#[cfg(test)]
mod tests;

pub fn remembered_key(settings: &Preferences, location: &Location) -> Option<FolderKey> {
    if !settings.remember_folder_views {
        return None;
    }
    key_for_location(location)
}

pub fn icons_size_for(
    settings: &Preferences,
    location: Option<&Location>,
    own: impl FnOnce(&FolderKey) -> Option<i32>,
) -> i32 {
    location
        .and_then(|location| remembered_key(settings, location))
        .and_then(|key| own(&key))
        .unwrap_or(settings.icons_thumbnail_size)
}

/// Where a changed size is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconsSizeKept {
    /// Folders' views are not remembered: the size is the default, in `settings.toml`.
    Default(i32),
    /// The folder's own, or `None` where it equals the default.
    Folder(FolderKey, Option<i32>),
    /// A location with no key keeps a changed size only while it is shown.
    Shown,
}

pub fn keep_icons_size(
    settings: &Preferences,
    location: Option<&Location>,
    size: i32,
) -> IconsSizeKept {
    let size = size.clamp(MIN_ICONS_THUMBNAIL_SIZE, MAX_ICONS_THUMBNAIL_SIZE);
    if !settings.remember_folder_views {
        return IconsSizeKept::Default(size);
    }
    match location.and_then(key_for_location) {
        Some(key) => {
            IconsSizeKept::Folder(key, (size != settings.icons_thumbnail_size).then_some(size))
        }
        None => IconsSizeKept::Shown,
    }
}

/// The folder's own List size, else the default. `None` follows the text size.
pub fn list_size_for(
    settings: &Preferences,
    location: Option<&Location>,
    own: impl FnOnce(&FolderKey) -> Option<i32>,
) -> Option<i32> {
    location
        .and_then(|location| remembered_key(settings, location))
        .and_then(|key| own(&key))
        .or(settings.list_thumbnail_size)
}

/// Where a changed List size is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListSizeKept {
    /// Folders' views are not remembered: the size is the default, in `settings.toml`.
    Default(Option<i32>),
    /// The folder's own, or `None` where it equals the default.
    Folder(FolderKey, Option<i32>),
    /// A location with no key keeps a changed size only while it is shown.
    Shown,
}

/// Where `size` is kept. `None` resets: a folder drops its own size and takes the default.
pub fn keep_list_size(
    settings: &Preferences,
    location: Option<&Location>,
    size: Option<i32>,
) -> ListSizeKept {
    let size = size.map(clamp_row_thumbnail_size);
    if !settings.remember_folder_views {
        return ListSizeKept::Default(size);
    }
    match location.and_then(key_for_location) {
        Some(key) => {
            ListSizeKept::Folder(key, size.filter(|_| size != settings.list_thumbnail_size))
        }
        None => ListSizeKept::Shown,
    }
}

/// The view a folder opens in: its own, else the default.
pub fn view_mode_for<'a>(
    settings: &'a Preferences,
    location: &Location,
    own: impl FnOnce(&FolderKey) -> Option<&'static str>,
) -> &'a str {
    settings
        .remember_folder_view_modes
        .then(|| key_for_location(location))
        .flatten()
        .and_then(|key| own(&key))
        .unwrap_or(&settings.browser_mode)
}

/// Where a chosen view is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewModeKept {
    /// Views are not remembered per folder: the view is the default, in `settings.toml`.
    Default,
    /// The folder's own, or `None` where it equals the default.
    Folder(FolderKey, Option<&'static str>),
    /// A location with no key keeps a chosen view only while it is shown.
    Shown,
}

pub fn keep_view_mode(
    settings: &Preferences,
    location: Option<&Location>,
    mode: &'static str,
) -> ViewModeKept {
    if !settings.remember_folder_view_modes {
        return ViewModeKept::Default;
    }
    let own = (known_view_mode(&settings.browser_mode) != Some(mode)).then_some(mode);
    match location.and_then(key_for_location) {
        Some(key) => ViewModeKept::Folder(key, own),
        None => ViewModeKept::Shown,
    }
}

/// What remembering folders' views again drops from them: the sorts and sizes that equal the
/// defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prune {
    sort: SortOptions,
    icons_size: i32,
    list_size: Option<i32>,
}

impl Prune {
    /// Drops what equals the default. Says whether anything went.
    pub fn apply(self, views: &mut FolderViews) -> bool {
        views.prune_default_sort(self.sort)
            | views.prune_default_icons_size(self.icons_size)
            | self
                .list_size
                .is_some_and(|size| views.prune_default_list_size(size))
    }
}

pub fn set_remember_folder_views(settings: &mut Preferences, enabled: bool) -> Option<Prune> {
    settings.remember_folder_views = enabled;
    enabled.then(|| Prune {
        sort: sort_preferences(settings).sort_options(),
        icons_size: settings.icons_thumbnail_size,
        list_size: settings.list_thumbnail_size,
    })
}
