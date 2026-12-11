// SPDX-License-Identifier: MIT

mod measure;
#[cfg(test)]
mod tests;
mod view;

use rune::Tx;
use strata_components::{contract::EntryKind, dialog::EntryIcon};
use strata_core::{
    i18n::{count, file_size, tr},
    model::{FileEntry, Location, MetadataValue},
};
use strata_desktop::{
    keys::{Map, bindings::ACTIONS_SIZE},
    settings::Preferences,
};
use strata_fs::adapters::directory_summary::DirectorySummary;

use crate::{
    App,
    clipboard::paths::is_trash_root,
    commands::{Action, Call, Holds, Keys, Outcome, Stage},
    drive_ops, filter,
    properties::measure::directory_counts_label,
    shell,
    slots::{Later, Part, Place, SavedGlyph, Setup, path_customization},
    tenxer::focused_listing_depth,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenAttempt {
    Started,
    Unavailable,
}

#[derive(Default)]
struct Tasks {
    measure: Option<glib::JoinHandle<()>>,
    drive: Option<glib::JoinHandle<()>>,
}

impl Tasks {
    fn abort_all(&mut self) {
        if let Some(handle) = self.measure.take() {
            handle.abort();
        }
        if let Some(handle) = self.drive.take() {
            handle.abort();
        }
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        self.abort_all();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ItemStatus {
    Pending,
    Measuring(u64),
    Known { bytes: u64, truncated: bool },
    Unavailable,
}

pub(super) struct ItemBreakdown {
    pub(super) name: String,
    pub(super) location: Location,
    pub(super) is_directory: bool,
    pub(super) icon: &'static str,
    pub(super) status: ItemStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DriveSpace {
    Pending,
    Known { total: u64, available: u64 },
    Unavailable,
}

pub(super) struct Dialog {
    pub(super) generation: u64,
    pub(super) location: Option<Location>,
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) header_icon: Option<EntryIcon>,
    pub(super) size: String,
    pub(super) spinning: bool,
    pub(super) contains: Option<String>,
    pub(super) warning: Option<String>,
    pub(super) drive_space: DriveSpace,
    pub(super) items: Vec<ItemBreakdown>,
}

pub(crate) struct SizeCalculator {
    later: Later<App>,
    dialog: Option<Dialog>,
    open: bool,
    opened: u64,
    tasks: Tasks,
}

impl Part for SizeCalculator {
    const PLACE: Place<App> = Place::Dialogs(view::build);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            dialog: None,
            open: false,
            opened: 0,
            tasks: Tasks::default(),
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.size_calculator
            .open
            .then_some(Holds::Modal { field: false })
    }

    fn customized(app: &mut App) {
        refresh_customization(app);
    }

    fn tab_hidden(app: &mut App, _tx: &mut Tx) {
        dismiss(app);
    }

    const COMMANDS: &'static [Action<App>] = &[Action::new("size-calculator", command)
        .command(ACTIONS_SIZE)
        .keys(&[
            Keys::at(Stage::DirectCommands, &[ACTIONS_SIZE.in_map(Map::Default)])
                .when(|app, at| !shell::preferences(app).tenxer_mode && !at.text() && at.in_view()),
        ])];
}

pub(super) fn dismiss(app: &mut App) {
    app.size_calculator.open = false;
    app.size_calculator.tasks.abort_all();
}

fn command(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    match open_for_focus(app) {
        OpenAttempt::Started => Outcome::Ran,
        OpenAttempt::Unavailable => Outcome::Declined,
    }
}

enum Target {
    CurrentFolder(Location),
    SingleItem {
        entry: Box<FileEntry>,
        drive_location: Location,
    },
    Selection {
        entries: Vec<FileEntry>,
        drive_location: Location,
    },
}

/// Opens the size calculator popup for the selected items, or the current folder when nothing is selected.
pub(crate) fn open_for_focus(app: &mut App) -> OpenAttempt {
    let Some(target) = resolve_target(app) else {
        return OpenAttempt::Unavailable;
    };
    match target {
        Target::CurrentFolder(location) => open_current_folder(app, location),
        Target::SingleItem {
            entry,
            drive_location,
        } => open_single_item(app, *entry, drive_location),
        Target::Selection {
            entries,
            drive_location,
        } => open_selection(app, entries, drive_location),
    }
    OpenAttempt::Started
}

fn resolve_target(app: &mut App) -> Option<Target> {
    if let Some(entries) = filter::targets::selected(app)
        && !entries.is_empty()
    {
        return Some(target_for_entries(app, entries));
    }
    shell::publish(app);
    let depth = focused_listing_depth(app)?;
    let selected = app.browser.filled_entries(depth);
    if !selected.is_empty() {
        return Some(target_for_entries(app, selected));
    }
    let folder = app.browser.location_at(depth)?;
    if folder.is_recent_location() {
        return None;
    }
    Some(Target::CurrentFolder(folder))
}

fn target_for_entries(app: &App, mut entries: Vec<FileEntry>) -> Target {
    let drive_location = focused_listing_depth(app)
        .and_then(|depth| app.browser.location_at(depth))
        .filter(|location| !location.is_recent_location())
        .unwrap_or_else(|| entries[0].location.clone());
    if entries.len() == 1 {
        Target::SingleItem {
            entry: Box::new(entries.pop().expect("one")),
            drive_location,
        }
    } else {
        Target::Selection {
            entries,
            drive_location,
        }
    }
}

fn open_current_folder(app: &mut App, location: Location) {
    let header_icon = build_header_icon(&location, None, true, shell::preferences(app));
    let (drive_space, drive_task) = start_drive_space(&location);
    let generation = begin_dialog(
        app,
        Dialog {
            generation: 0,
            location: Some(location.clone()),
            title: location.display_name(),
            subtitle: tr("Current folder"),
            header_icon: Some(header_icon),
            size: file_size(0),
            spinning: true,
            contains: Some(directory_counts_label(&DirectorySummary::default())),
            warning: None,
            drive_space,
            items: Vec::new(),
        },
        drive_task,
    );
    app.size_calculator.tasks.measure = Some(measure::spawn_folder(
        app.size_calculator.later.clone(),
        generation,
        location,
    ));
}

fn open_single_item(app: &mut App, entry: FileEntry, drive_location: Location) {
    let is_directory = entry.is_directory();
    let measuring_folder = is_directory || is_trash_root(&entry.location);
    let known_size = (!measuring_folder)
        .then(|| crate::listing::known(&entry.size))
        .flatten();
    let needs_file_query = !measuring_folder && matches!(entry.size, MetadataValue::Unknown);
    let spinning = measuring_folder || needs_file_query;
    let size = if measuring_folder {
        file_size(0)
    } else if let Some(bytes) = known_size {
        file_size(bytes)
    } else if needs_file_query {
        "—".to_owned()
    } else {
        tr("Unavailable")
    };
    let subtitle = tr(if is_directory {
        "Selected folder"
    } else {
        "Selected file"
    });
    let header_icon = build_header_icon(
        &entry.location,
        Some(&entry),
        is_directory,
        shell::preferences(app),
    );
    let (drive_space, drive_task) = start_drive_space(&drive_location);
    let location = entry.location.clone();
    let generation = begin_dialog(
        app,
        Dialog {
            generation: 0,
            location: Some(location.clone()),
            title: entry.display_name,
            subtitle,
            header_icon: Some(header_icon),
            size,
            spinning,
            contains: measuring_folder
                .then(|| directory_counts_label(&DirectorySummary::default())),
            warning: None,
            drive_space,
            items: Vec::new(),
        },
        drive_task,
    );
    let later = app.size_calculator.later.clone();
    if measuring_folder {
        app.size_calculator.tasks.measure =
            Some(measure::spawn_folder(later, generation, location));
    } else if needs_file_query {
        app.size_calculator.tasks.measure = Some(measure::spawn_file(later, generation, location));
    }
}

fn open_selection(app: &mut App, entries: Vec<FileEntry>, drive_location: Location) {
    let items: Vec<ItemBreakdown> = entries.iter().map(breakdown_from_entry).collect();
    let needs_async = items
        .iter()
        .any(|item| matches!(item.status, ItemStatus::Pending));
    let initial_summary = measure::initial_selection_summary(&entries);
    let (size, contains, warning) = if needs_async {
        (
            crate::properties::measure::size_label(&initial_summary),
            tr("Calculating…"),
            crate::properties::measure::measurement_warning_text(&initial_summary),
        )
    } else {
        (
            crate::properties::measure::size_label(&initial_summary),
            directory_counts_label(&initial_summary),
            crate::properties::measure::measurement_warning_text(&initial_summary),
        )
    };
    let title =
        rust_i18n::t!("%{items} selected", items = count("items", entries.len())).into_owned();
    let (drive_space, drive_task) = start_drive_space(&drive_location);
    let generation = begin_dialog(
        app,
        Dialog {
            generation: 0,
            location: None,
            title,
            subtitle: tr("Selected items"),
            header_icon: None,
            size,
            spinning: needs_async,
            contains: Some(contains),
            warning,
            drive_space,
            items,
        },
        drive_task,
    );
    if needs_async {
        app.size_calculator.tasks.measure = Some(measure::spawn_selection(
            app.size_calculator.later.clone(),
            generation,
            entries,
        ));
    }
}

fn breakdown_from_entry(entry: &FileEntry) -> ItemBreakdown {
    let is_directory = entry.is_directory();
    let status = if is_directory {
        ItemStatus::Pending
    } else {
        match entry.size {
            MetadataValue::Known(bytes) => ItemStatus::Known {
                bytes,
                truncated: false,
            },
            MetadataValue::Unknown => ItemStatus::Pending,
            MetadataValue::Unavailable => ItemStatus::Unavailable,
        }
    };
    ItemBreakdown {
        name: entry.display_name.clone(),
        location: entry.location.clone(),
        is_directory,
        icon: crate::entry_icon::entry_icon(entry),
        status,
    }
}

fn begin_dialog(app: &mut App, mut dialog: Dialog, drive_location: Option<Location>) -> u64 {
    let state = &mut app.size_calculator;
    state.tasks.abort_all();
    state.opened += 1;
    let generation = state.opened;
    dialog.generation = generation;
    state.dialog = Some(dialog);
    state.open = true;
    if let Some(remote) = drive_location {
        state.tasks.drive = Some(measure::spawn_drive_space(
            state.later.clone(),
            generation,
            remote,
        ));
    }
    generation
}

/// Returns immediate local filesystem usage, or `Pending` plus the location to probe asynchronously.
fn start_drive_space(location: &Location) -> (DriveSpace, Option<Location>) {
    if let Some(path) = location.native_path() {
        let space = match drive_ops::usage_for_path(path) {
            Some((total, available)) => DriveSpace::Known { total, available },
            None => DriveSpace::Unavailable,
        };
        return (space, None);
    }
    (DriveSpace::Pending, Some(location.clone()))
}

fn build_header_icon(
    location: &Location,
    entry: Option<&FileEntry>,
    is_directory: bool,
    preferences: &Preferences,
) -> EntryIcon {
    let kind = if is_directory {
        EntryKind::Folder
    } else {
        EntryKind::File
    };
    let icon = entry.map_or(crate::entry_icon::FOLDER, crate::entry_icon::entry_icon);
    let (color, glyph) = location
        .native_path()
        .map(|path| path_customization(preferences, path))
        .unwrap_or((None, None));
    EntryIcon::new(kind, icon)
        .maybe_glyph(glyph.map(SavedGlyph::into_owned_glyph))
        .maybe_color(color)
}

fn refresh_customization(app: &mut App) {
    let Some(location) = app
        .size_calculator
        .dialog
        .as_ref()
        .and_then(|dialog| dialog.location.as_ref())
    else {
        return;
    };
    let (color, glyph) = location
        .native_path()
        .map(|path| path_customization(shell::preferences(app), path))
        .unwrap_or((None, None));
    let glyph = glyph.map(SavedGlyph::into_owned_glyph);
    if let Some(icon) = app
        .size_calculator
        .dialog
        .as_mut()
        .and_then(|dialog| dialog.header_icon.as_mut())
    {
        icon.color = color;
        icon.glyph = glyph;
    }
}
