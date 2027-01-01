// SPDX-License-Identifier: MIT

mod actions;
mod drive_space;
mod items;
mod measure;
mod media;
mod permissions;
mod rows;
#[cfg(test)]
mod tests;
mod view;

use std::path::Path;

use gio::prelude::*;
use rune::Tx;
use strata_components::{
    contract::{EntryId, EntryKind},
    dialog::EntryIcon,
};
use strata_core::{
    i18n::{count, file_size, tr},
    model::{FileEntry, Location},
    util::{DateDisplay, modified_date_for_seconds},
};
use strata_desktop::{
    keys::{
        Map, Modifiers,
        bindings::{ACTIONS_SIZE, PROPERTIES},
    },
    settings::Preferences,
};
use strata_fs::{
    adapters::{
        CONTENT_TYPE_ATTRIBUTES, content_type_of, directory_summary::DirectorySummary,
        gio_file_for_location, info_is_hidden,
    },
    app::{Browser, BrowserEvent},
    services::{LocationValidationError, refine_reported_content_type},
};

use self::{drive_space::DriveSpace, items::Item};
use crate::{
    App,
    clipboard::paths::{is_trash, is_trash_root},
    commands::{Action, Call, Holds, Keys, On, Outcome, Stage},
    filter, menus, shell,
    slots::{Heard, Later, Listener, Part, Place, SavedGlyph, Setup, path_customization},
    tenxer::focused_listing_depth,
};

#[derive(Default)]
struct Tasks {
    info: Option<glib::JoinHandle<()>>,
    measure: Option<glib::JoinHandle<()>>,
    drive: Option<glib::JoinHandle<()>>,
    media: media::ActiveLoad,
}

impl Tasks {
    fn abort_all(&mut self) {
        for handle in [&mut self.info, &mut self.measure, &mut self.drive] {
            if let Some(handle) = handle.take() {
                handle.abort();
            }
        }
        self.media.abort();
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        self.abort_all();
    }
}

struct Single {
    generation: u64,
    location: Location,
    entry: Option<FileEntry>,
    rename_depth: Option<usize>,
    is_directory: bool,
    name: String,
    subtitle: String,
    header_icon: EntryIcon,
    size: String,
    spinning: bool,
    contains: Option<String>,
    warning: Option<String>,
    /// The free space of the folder's drive; files and Trash show none.
    drive_space: Option<DriveSpace>,
    modified_unix_seconds: Option<i64>,
    modified: String,
    opens_with: String,
    hidden: String,
    copied: bool,
    media: media::Section,
    permissions: permissions::Editor,
}

struct Selection {
    generation: u64,
    title: String,
    size: String,
    spinning: bool,
    contains: String,
    warning: Option<String>,
    items: Vec<Item>,
}

enum Dialog {
    Single(Box<Single>),
    Selection(Selection),
}

struct Notice {
    title: String,
    message: String,
    generation: u64,
}

struct PendingReveal {
    directory: Location,
    generation: u64,
}

pub(crate) struct Properties {
    later: Later<App>,
    dialog: Option<Dialog>,
    open: bool,
    opened: u64,
    notice: Option<Notice>,
    notice_open: bool,
    notices: u64,
    pending_reveal: Option<PendingReveal>,
    tasks: Tasks,
}

impl Part for Properties {
    const PLACE: Place<App> = Place::Dialogs(view::build);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            dialog: None,
            open: false,
            opened: 0,
            notice: None,
            notice_open: false,
            notices: 0,
            pending_reveal: None,
            tasks: Tasks::default(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(hear_reveal))
    }

    fn keyboard(app: &App) -> Option<Holds> {
        (app.properties.open || app.properties.notice_open).then_some(Holds::Modal { field: false })
    }

    fn customized(app: &mut App) {
        refresh_customization(app);
    }

    fn tab_hidden(app: &mut App, _tx: &mut Tx) {
        app.properties.pending_reveal = None;
        dismiss(app);
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("properties", command)
            .command(PROPERTIES)
            .keys(&[Keys::at(
                Stage::PropertiesCommand,
                &[PROPERTIES.ignoring(Modifiers::SUPER_MASK)],
            )
            .when(|_, at| !at.text() && !at.within(crate::shelf::PART))]),
        Action::new("properties-size", size_command)
            .command(ACTIONS_SIZE)
            .keys(&[
                Keys::at(Stage::DirectCommands, &[ACTIONS_SIZE.in_map(Map::Default)]).when(
                    |app, at| !shell::preferences(app).tenxer_mode && !at.text() && at.in_view(),
                ),
            ]),
    ];
}

fn dismiss(app: &mut App) {
    app.properties.open = false;
    app.properties.notice_open = false;
    app.properties.tasks.abort_all();
}

fn close_notice(app: &mut App) {
    app.properties.notice_open = false;
}

fn show_notice(app: &mut App, title: String, message: String) {
    let state = &mut app.properties;
    state.notices += 1;
    state.notice = Some(Notice {
        title,
        message,
        generation: state.notices,
    });
    state.notice_open = true;
}

fn command(app: &mut App, call: &Call<'_>, _tx: &mut Tx) -> Outcome {
    match &call.on {
        On::Focus => show_focused(app),
        On::Row((depth, id)) => show_row(app, *depth, *id),
        On::Column(depth) => show_column(app, *depth),
        On::Place(location) => {
            show_location(app, location.clone(), None);
            Outcome::Ran
        }
    }
}

fn show_row(app: &mut App, depth: usize, id: EntryId) -> Outcome {
    if crate::remote_status::out_of_reach(app, Some(depth), &[]) {
        return Outcome::Ran;
    }
    let Some((entry, entries)) = menus::context_entries(app, depth, id) else {
        return Outcome::Declined;
    };
    if crate::remote_status::out_of_reach(app, None, &entries) {
        return Outcome::Ran;
    }
    if entries.len() > 1 {
        show_selection(app, entries);
    } else {
        show_entry(app, entry, Some(depth));
    }
    Outcome::Ran
}

fn show_column(app: &mut App, depth: usize) -> Outcome {
    if crate::remote_status::out_of_reach(app, Some(depth), &[]) {
        return Outcome::Ran;
    }
    let Some(location) = app.browser.location_at(depth) else {
        return Outcome::Declined;
    };
    show_location(app, location, Some(depth));
    Outcome::Ran
}

fn show_focused(app: &mut App) -> Outcome {
    if let Some((selected, depth)) = filter::targets::selected_with_depth(app) {
        return show_focused_filtered(app, selected, depth);
    }
    if crate::remote_status::out_of_reach(app, app.browser.active_depth(), &[]) {
        return Outcome::Ran;
    }
    let selected = app.browser.selected_entries();
    if selected.len() > 1 {
        if !crate::remote_status::out_of_reach(app, None, &selected) {
            show_selection(app, selected);
        }
        return Outcome::Ran;
    }
    show_focused_single(app)
}

fn show_focused_filtered(app: &mut App, selected: Vec<FileEntry>, depth: usize) -> Outcome {
    if selected.is_empty() {
        return Outcome::Declined;
    }
    let _ = show_filtered_entries(app, selected, depth);
    Outcome::Ran
}

fn show_focused_single(app: &mut App) -> Outcome {
    let Some(entry) = app.browser.focused_entry() else {
        return Outcome::Declined;
    };
    let depth = app.browser.focused_item().map(|(depth, _, _)| depth);
    if crate::remote_status::out_of_reach(app, depth, std::slice::from_ref(&entry)) {
        return Outcome::Ran;
    }
    show_entry(app, entry, depth);
    Outcome::Ran
}

fn show_filtered_entries(app: &mut App, selected: Vec<FileEntry>, depth: usize) -> bool {
    if crate::remote_status::out_of_reach(app, Some(depth), &selected) {
        return false;
    }
    show_entries(app, selected, depth);
    true
}

fn size_command(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    if show_selection_or_folder(app) {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}

/// Opens Properties for the selection, or for the keyboard-focused folder when nothing is
/// selected; `false` when that folder has no size to show.
pub(crate) fn show_selection_or_folder(app: &mut App) -> bool {
    if let Some((selected, depth)) = filter::targets::selected_with_depth(app)
        && !selected.is_empty()
    {
        return show_filtered_entries(app, selected, depth);
    }
    shell::publish(app);
    let Some(depth) = focused_listing_depth(app) else {
        return false;
    };
    if crate::remote_status::out_of_reach(app, Some(depth), &[]) {
        return false;
    }
    let filled = app.browser.filled_entries(depth);
    if !filled.is_empty() {
        show_entries(app, filled, depth);
        return true;
    }
    let folder = app.browser.location_at(depth);
    let Some(folder) = folder.filter(|folder| !folder.is_recent_location()) else {
        return false;
    };
    show_location(app, folder, Some(depth));
    true
}

fn show_entries(app: &mut App, mut entries: Vec<FileEntry>, depth: usize) {
    if entries.len() == 1 {
        show_entry(app, entries.remove(0), Some(depth));
    } else {
        show_selection(app, entries);
    }
}

/// Arms Properties to open once `directory` finishes loading in this tab.
pub(crate) fn arm_pending_reveal(app: &mut App, directory: Location) {
    let generation = app.browser.navigation_generation();
    app.properties.pending_reveal = Some(PendingReveal {
        directory,
        generation,
    });
}

/// Clears any pending `FileManager1::ShowItemProperties` reveal request for this tab.
pub(crate) fn clear_pending_reveal(app: &mut App) {
    app.properties.pending_reveal = None;
}

/// Opens Properties immediately for an in-place reveal whose item is already focused.
pub(crate) fn show_in_place_reveal(app: &mut App, directory: &Location) {
    if show_focused_reveal(app, directory) {
        // Ensure a redraw runs even when invoked from `App::start` outside an update.
        app.properties.later.then(|_, _| true);
    }
}

fn show_focused_reveal(app: &mut App, directory: &Location) -> bool {
    let Some((depth, _, entry)) = Browser::focused_item(&app.browser) else {
        return false;
    };
    if app.browser.location_at(depth).as_ref() != Some(directory) {
        return false;
    }
    show_entry(app, entry, Some(depth));
    true
}

fn open_locations(browser: &Browser) -> Vec<Location> {
    (0..)
        .map_while(|depth| browser.location_at(depth))
        .collect()
}

fn hear_reveal(event: &BrowserEvent, browser: &Browser, heard: &mut Heard<'_, App>) {
    let generation = browser.navigation_generation();
    match event {
        BrowserEvent::LoadFinished { depth, .. } => {
            if let Some(loaded) = browser.location_at(*depth) {
                heard.then(move |app, _| complete_pending_reveal(app, &loaded, generation));
            }
        }
        BrowserEvent::LoadFailed { depth, .. } => {
            if let Some(failed) = browser.location_at(*depth) {
                heard.then(move |app, _| {
                    clear_pending_reveal_for(app, &failed, generation);
                    false
                });
            }
        }
        BrowserEvent::Reset => {
            let root = browser.location_at(0);
            heard.then(move |app, _| {
                if let Some(pending) = &app.properties.pending_reveal
                    && generation >= pending.generation
                    && root.as_ref() != Some(&pending.directory)
                {
                    app.properties.pending_reveal = None;
                }
                false
            });
        }
        BrowserEvent::ColumnsTruncated { .. } => {
            let open = open_locations(browser);
            heard.then(move |app, _| {
                if let Some(pending) = &app.properties.pending_reveal
                    && generation >= pending.generation
                    && !open.contains(&pending.directory)
                {
                    app.properties.pending_reveal = None;
                }
                false
            });
        }
        BrowserEvent::LocationNavigationRejected { location, error }
            if !matches!(
                error,
                LocationValidationError::NotMounted(_) | LocationValidationError::Mountable(_)
            ) =>
        {
            let rejected = location.clone();
            heard.then(move |app, _| {
                clear_pending_reveal_for(app, &rejected, generation);
                false
            });
        }
        _ => {}
    }
}

fn complete_pending_reveal(app: &mut App, loaded: &Location, generation: u64) -> bool {
    let matches = app
        .properties
        .pending_reveal
        .as_ref()
        .is_some_and(|pending| generation >= pending.generation && &pending.directory == loaded);
    if !matches {
        return false;
    }
    app.properties.pending_reveal = None;
    show_focused_reveal(app, loaded)
}

fn clear_pending_reveal_for(app: &mut App, location: &Location, generation: u64) {
    if let Some(pending) = &app.properties.pending_reveal
        && generation >= pending.generation
        && &pending.directory == location
    {
        app.properties.pending_reveal = None;
    }
}

/// The location whose Properties are open, for a test of who opens them.
#[cfg(test)]
pub(crate) fn shown_location(app: &App) -> Option<&Location> {
    match (&app.properties.dialog, app.properties.open) {
        (Some(Dialog::Single(single)), true) => Some(&single.location),
        _ => None,
    }
}

/// Opens Properties for `location` with no row entry (`show_folder_properties`).
pub(crate) fn show_location(app: &mut App, location: Location, rename_depth: Option<usize>) {
    if location.is_recent_location() {
        return;
    }
    open_single(app, location, None, rename_depth);
}

/// Opens Properties for a single `entry` (`show_entry_properties` / `show_entry_properties_at`).
pub(crate) fn show_entry(app: &mut App, entry: FileEntry, rename_depth: Option<usize>) {
    let location = entry.location.clone();
    open_single(app, location, Some(entry), rename_depth);
}

/// Opens Selection Properties for two or more `entries`, or Single Properties when one is passed.
pub(crate) fn show_selection(app: &mut App, entries: Vec<FileEntry>) {
    if entries.len() < 2 {
        if let Some(entry) = entries.into_iter().next() {
            show_entry(app, entry, None);
        }
        return;
    }
    let state = &mut app.properties;
    state.tasks.abort_all();
    state.notice_open = false;
    state.opened += 1;
    let generation = state.opened;
    let title =
        rust_i18n::t!("%{items} selected", items = count("items", entries.len())).into_owned();
    state.dialog = Some(Dialog::Selection(Selection {
        generation,
        title,
        size: file_size(0),
        spinning: true,
        contains: tr("Calculating…"),
        warning: None,
        items: entries.iter().map(Item::new).collect(),
    }));
    state.open = true;
    state.tasks.measure = Some(measure::spawn_selection(
        state.later.clone(),
        generation,
        entries,
    ));
}

fn open_single(
    app: &mut App,
    location: Location,
    entry: Option<FileEntry>,
    rename_depth: Option<usize>,
) {
    let is_directory = entry.as_ref().is_none_or(FileEntry::is_directory);
    let measuring = is_directory || is_trash_root(&location);
    let on_drive = is_directory && !is_trash(&location);
    let name = entry.as_ref().map_or_else(
        || location.display_name(),
        |entry| entry.display_name.clone(),
    );
    let initial_size = initial_size_text(entry.as_ref(), measuring);
    let modified_unix_seconds = entry
        .as_ref()
        .and_then(|entry| crate::listing::known(&entry.modified_unix_seconds));
    let modified = format_modified_text(modified_unix_seconds);
    let header_icon = single_header_icon(
        &location,
        entry.as_ref(),
        is_directory,
        shell::preferences(app),
    );
    let state = &mut app.properties;
    state.tasks.abort_all();
    state.notice_open = false;
    state.opened += 1;
    let generation = state.opened;
    let (media_section, media_load) = media::start(
        entry.as_ref(),
        is_directory,
        generation,
        state.later.clone(),
    );
    state.dialog = Some(Dialog::Single(Box::new(Single {
        generation,
        location: location.clone(),
        entry,
        rename_depth,
        is_directory,
        subtitle: tr(if is_directory { "Folder" } else { "File" }),
        header_icon,
        size: initial_size,
        spinning: measuring,
        contains: measuring.then(|| measure::directory_counts_label(&DirectorySummary::default())),
        warning: None,
        drive_space: on_drive.then_some(DriveSpace::Pending),
        modified_unix_seconds,
        modified,
        opens_with: "—".to_owned(),
        hidden: tr(if name.starts_with('.') { "Yes" } else { "No" }),
        name,
        copied: false,
        media: media_section,
        permissions: permissions::Editor::default(),
    })));
    state.open = true;
    state.tasks.media = media_load;
    state.tasks.measure =
        measuring.then(|| measure::spawn_folder(state.later.clone(), generation, location.clone()));
    state.tasks.drive =
        on_drive.then(|| drive_space::spawn(state.later.clone(), generation, location.clone()));
    state.tasks.info = Some(spawn_info_query(state.later.clone(), generation, location));
}

fn initial_size_text(entry: Option<&FileEntry>, measuring: bool) -> String {
    if measuring {
        return file_size(0);
    }
    match entry.and_then(|entry| crate::listing::known(&entry.size)) {
        Some(bytes) => file_size(bytes),
        None => "—".to_owned(),
    }
}

fn format_modified_text(seconds: Option<i64>) -> String {
    match seconds {
        Some(seconds) => modified_date_for_seconds(seconds, DateDisplay::Full),
        None => "—".to_owned(),
    }
}

/// Reformats the open Properties dialog's modified timestamp for the active date format.
pub(crate) fn sync_date_format(app: &mut App) -> bool {
    if !app.properties.open {
        return false;
    }
    let Some(Dialog::Single(single)) = app.properties.dialog.as_mut() else {
        return false;
    };
    let next = format_modified_text(single.modified_unix_seconds);
    if single.modified == next {
        return false;
    }
    single.modified = next;
    true
}

fn single_header_icon(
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
    let icon_category = if is_directory {
        None
    } else {
        entry.and_then(crate::entry_icon::entry_category)
    };
    let (color, glyph) = location
        .native_path()
        .map(|path| path_customization(preferences, path))
        .unwrap_or((None, None));
    EntryIcon::new(kind, icon)
        .maybe_icon_category(icon_category)
        .maybe_glyph(glyph.map(SavedGlyph::into_owned_glyph))
        .maybe_color(color)
}

fn refresh_customization(app: &mut App) {
    let Some(Dialog::Single(single)) = app.properties.dialog.as_ref() else {
        return;
    };
    let (color, glyph) = single
        .location
        .native_path()
        .map(|path| path_customization(shell::preferences(app), path))
        .unwrap_or((None, None));
    let glyph = glyph.map(SavedGlyph::into_owned_glyph);
    if let Some(Dialog::Single(single)) = app.properties.dialog.as_mut() {
        single.header_icon.color = color;
        single.header_icon.glyph = glyph;
    }
}

fn spawn_info_query(
    later: Later<App>,
    generation: u64,
    location: Location,
) -> glib::JoinHandle<()> {
    let file = gio_file_for_location(&location);
    let attrs = format!(
        "{CONTENT_TYPE_ATTRIBUTES},standard::is-hidden,standard::size,time::modified,unix::mode,owner::user,owner::group"
    );
    glib::MainContext::default().spawn_local(async move {
        let Ok(info) = file
            .query_info_future(
                &attrs,
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                glib::Priority::DEFAULT,
            )
            .await
        else {
            return;
        };
        later.then(move |app: &mut App, _: &mut Tx| apply_info(app, generation, &info));
    })
}

fn apply_info(app: &mut App, generation: u64, info: &gio::FileInfo) -> bool {
    let Some(Dialog::Single(single)) = app.properties.dialog.as_mut() else {
        return false;
    };
    if single.generation != generation {
        return false;
    }
    if !single.is_directory {
        single.size = file_size(info.size().max(0) as u64);
    }
    if let Some(time) = info.modification_date_time() {
        let seconds = time.to_unix();
        single.modified_unix_seconds = Some(seconds);
        single.modified = format_modified_text(Some(seconds));
    }
    single.hidden = tr(if info_is_hidden(info) { "Yes" } else { "No" });
    apply_content_type(single, info);
    apply_permissions_info(single, info);
    true
}

fn apply_content_type(single: &mut Single, info: &gio::FileInfo) {
    let Some(reported) = content_type_of(info) else {
        return;
    };
    let content_type = refine_reported_content_type(&reported, Path::new(&single.name));
    single.subtitle = gio::content_type_get_description(&content_type).into();
    if let Some(default_app) = gio::AppInfo::default_for_type(&content_type, false) {
        single.opens_with = default_app.display_name().into();
    }
}

fn apply_permissions_info(single: &mut Single, info: &gio::FileInfo) {
    let mode = info.attribute_uint32("unix::mode");
    if mode != 0 {
        single.permissions.set_mode(mode);
    }
    single.permissions.owner = info
        .attribute_string("owner::user")
        .map_or_else(|| "—".to_owned(), Into::into);
    single.permissions.group = info
        .attribute_string("owner::group")
        .map_or_else(|| "—".to_owned(), Into::into);
}
