// SPDX-License-Identifier: MIT

use std::{cell::Cell, collections::HashMap, rc::Rc};

use rune::Tx;
use strata_core::model::{FileEntry, Location, MetadataValue};
use strata_desktop::keys::{
    Map, Modifiers,
    bindings::{DELETE_PERMANENTLY, LEFT, MOVE_TO_TRASH, RIGHT, TENXER_DELETE_CONFIRM},
};
use strata_fs::{app::BrowserEvent, services::OperationRequestId};

use crate::{
    App,
    commands::{Action, Call, Holds, Keys, On, Outcome, Stage},
    filter, shell,
    slots::{At, Heard, Later, Listener, Part, Place, Setup, TabKey},
};

pub(crate) mod delete_error;
mod dialog;
pub(crate) mod empty;
pub(crate) mod restore;
mod sizes;

use dialog::{Confirm, Kind};
pub(crate) use sizes::{Reach, deletion_reach};
use sizes::{permanent_delete_subtitle, size_text};

/// What `delete_kind` lets be held.
const DELETE_MODIFIERS: Modifiers = Modifiers::CONTROL_MASK
    .union(Modifiers::ALT_MASK)
    .union(Modifiers::SUPER_MASK);

const DIALOG_ARROW_MODIFIERS: Modifiers = Modifiers::SHIFT_MASK.union(Modifiers::SUPER_MASK);

enum Queued {
    Trash {
        entries: Vec<FileEntry>,
    },
    Delete {
        entries: Vec<FileEntry>,
        remote: bool,
    },
    Cancel {
        cursor: Option<(usize, Location)>,
        entries: Vec<FileEntry>,
    },
}

pub(crate) struct Trash {
    later: Later<App>,
    /// The confirmation, kept after it closes for its closing motion.
    confirm: Option<Confirm>,
    open: bool,
    queued: Vec<Queued>,
    waiting: Option<(Vec<FileEntry>, Kind)>,
    sizing: Option<glib::JoinHandle<()>>,
    /// Counts the confirmations, so a size task's answer finds its own.
    opened: u64,
    /// Entries for a Move to Trash currently running in the foreground.
    foreground_trashing: Option<(OperationRequestId, Vec<FileEntry>)>,
    /// Entries for docked background Move to Trash operations, keyed by request id.
    docked_trashing: HashMap<OperationRequestId, Vec<FileEntry>>,
    /// Empty Trash's dialog and active progress ([`empty`]).
    empty: empty::Empty,
    /// Manual Restore from Trash's dialog ([`restore`]).
    restore: restore::Restore,
}

impl Trash {
    pub(crate) fn is_emptying(&self) -> bool {
        self.empty.is_running()
    }

    pub(crate) fn emptying_count(&self) -> &Rc<Cell<usize>> {
        self.empty.running_count()
    }
}

impl Part for Trash {
    const PLACE: Place<App> = Place::Dialogs(dialog::build);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            confirm: None,
            open: false,
            queued: Vec::new(),
            waiting: None,
            sizing: None,
            opened: 0,
            foreground_trashing: None,
            docked_trashing: HashMap::new(),
            empty: empty::Empty::new(),
            restore: restore::Restore::default(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| match event {
            BrowserEvent::OperationCompletedWithErrors {
                message,
                retryable_locations,
                has_non_retryable_failures,
                blocker,
                report,
            } => {
                let request_id = browser.last_started_operation();
                let failed = delete_error::Failed {
                    message: crate::transfer::outcome_detail(message.clone(), report),
                    retryable: retryable_locations.clone(),
                    others_failed: *has_non_retryable_failures,
                    blocker: blocker.clone(),
                };
                heard.then(move |app: &mut App, _: &mut Tx| {
                    delete_error::completed_with_errors(app, request_id, failed)
                });
            }
            BrowserEvent::DeletionFinished { succeeded: true }
            | BrowserEvent::OperationCancelled { .. } => {
                if let Some(request_id) = browser.last_started_operation() {
                    forget_foreground_trashing(request_id, heard);
                }
            }
            BrowserEvent::OperationFailed { .. } if !browser.has_foreground_operation() => {
                if let Some(request_id) = browser.last_started_operation() {
                    forget_foreground_trashing(request_id, heard);
                }
            }
            _ => {}
        }))
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        let emptying = empty::poll(app, clock, tx);
        let restoring = restore::poll(app, tx);
        let queued = std::mem::take(&mut app.trash.queued);
        let modal_open = app.trash.open
            || app.trash.empty.open
            || app.trash.empty.is_running()
            || app.trash.restore.open;
        let mut waiting = app.trash.waiting.take_if(|_| !modal_open);
        if queued.is_empty() && waiting.is_none() {
            if restoring {
                shell::settle(app, tx);
            }
            return emptying || restoring;
        }
        for queued in queued {
            apply_queued(app, queued, &mut waiting, tx);
        }
        if let Some((entries, kind)) = waiting.filter(|(entries, _)| !entries.is_empty()) {
            show(app, entries, kind);
        }
        shell::settle(app, tx);
        true
    }

    fn keyboard(app: &App) -> Option<Holds> {
        (app.trash.open || empty::holds(app) || restore::holds(app))
            .then_some(Holds::Modal { field: false })
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("trash", trashed)
            .command(MOVE_TO_TRASH)
            .keys(&[Keys::at(
                Stage::Dismissal,
                &[MOVE_TO_TRASH
                    .in_map(Map::Default)
                    .ignoring(DELETE_MODIFIERS)],
            )
            .when(|_, at| !at.text() && !at.within("preview"))]),
        Action::new("delete", deleted)
            .command(DELETE_PERMANENTLY)
            .keys(&[Keys::at(
                Stage::Dismissal,
                &[DELETE_PERMANENTLY
                    .in_map(Map::Default)
                    .ignoring(DELETE_MODIFIERS)],
            )
            .when(|_, at| !at.text() && !at.within("preview"))]),
        // No key empties the Trash: the sidebar's Trash menu asks for it.
        Action::new("empty-trash", empty::run),
        // No default key restores from Trash: Trash menus and 10xer's R verb ask for it.
        Action::new("restore", restore::run),
        Action::new("trash-tenxer-confirm", tenxer_confirm)
            .command(TENXER_DELETE_CONFIRM)
            .keys(&[Keys::at(
                Stage::Entry,
                &[TENXER_DELETE_CONFIRM.ignoring(Modifiers::empty())],
            )
            .when(|app, _| shell::preferences(app).tenxer_mode && confirms_trash_dialog(app))]),
        Action::new("trash-dialog-focus-cancel", |app, _, tx| {
            focus_button(app, "secondary", tx)
        })
        .command(LEFT)
        .keys(&[Keys::at(
            Stage::Entry,
            &[LEFT.ignoring(DIALOG_ARROW_MODIFIERS).alternates()],
        )
        .when(|app, _| confirm_dialog_key(app).is_some())]),
        Action::new("trash-dialog-focus-confirm", |app, _, tx| {
            focus_button(app, "primary", tx)
        })
        .command(RIGHT)
        .keys(&[Keys::at(
            Stage::Entry,
            &[RIGHT.ignoring(DIALOG_ARROW_MODIFIERS).alternates()],
        )
        .when(|app, _| confirm_dialog_key(app).is_some())]),
    ];
}

fn apply_queued(
    app: &mut App,
    queued: Queued,
    waiting: &mut Option<(Vec<FileEntry>, Kind)>,
    tx: &mut Tx,
) {
    match queued {
        Queued::Trash { entries } => {
            if let Some((asked, _)) = waiting {
                not_again(asked, &entries);
            }
            move_to_trash(app, entries, tx);
        }
        Queued::Delete { entries, remote } => {
            if let Some((asked, _)) = waiting {
                not_again(asked, &entries);
            }
            delete_confirmed(app, entries, remote, tx);
        }
        Queued::Cancel { cursor, entries } => return_cursor(app, cursor, &entries),
    }
}

fn confirms_trash_dialog(app: &App) -> bool {
    app.trash.open
        && app
            .trash
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.kind == Kind::Trash)
}

fn tenxer_confirm(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    confirmed(app);
    Outcome::Ran
}

fn confirm_dialog_key(app: &App) -> Option<String> {
    if app.trash.open
        && let Some(confirm) = app.trash.confirm.as_ref()
    {
        return Some(format!("delete-confirm-{}", confirm.generation));
    }
    empty::confirm_key(app).or_else(|| restore::confirm_key(app))
}

fn focus_button(app: &mut App, suffix: &str, tx: &mut Tx) -> Outcome {
    let Some(prefix) = confirm_dialog_key(app) else {
        return Outcome::Declined;
    };
    tx.focus(format!("{prefix}-{suffix}"), true);
    Outcome::Ran
}

fn is_trash(location: &Location) -> bool {
    location
        .uri_value()
        .is_some_and(|uri| uri.starts_with("trash:"))
}

fn can_remove(location: &Location) -> bool {
    let trash_item = || {
        location
            .parent()
            .is_some_and(|parent| parent.uri_value() == Some("trash:///"))
    };
    !is_trash(location) || trash_item()
}

fn in_columns(app: &App) -> bool {
    shell::shown_view(app).is_some_and(|view| (view.shows)("columns"))
}

fn focused_entries(app: &App) -> (Vec<FileEntry>, bool) {
    let browser = &app.browser;
    let depth = browser.active_depth();
    let folder_is_trash = |depth: Option<usize>| {
        let folder = depth.and_then(|depth| browser.location_at(depth));
        folder.as_ref().is_some_and(is_trash)
    };
    if let Some((results, at)) = filter::targets::selected_with_depth(app) {
        return (results, folder_is_trash(Some(at)));
    }
    let column = depth
        .filter(|_| in_columns(app))
        .map(|depth| browser.command_entries(depth))
        .filter(|entries| !entries.is_empty());
    let entries = column.unwrap_or_else(|| browser.deletion_entries());
    (entries, folder_is_trash(depth))
}

fn row_entries(app: &App, (depth, id): At) -> (Vec<FileEntry>, bool) {
    let browser = &app.browser;
    let in_trash = browser.location_at(depth).as_ref().is_some_and(is_trash);
    if let Some(entries) = filter::targets::of_row(app, depth, id) {
        return (entries, in_trash);
    }
    let entry = shell::shown_view(app)
        .and_then(|view| (view.rows.position)(app, (depth, id)))
        .and_then(|position| browser.entry_at(depth, position));
    let Some(entry) = entry else {
        return (Vec::new(), in_trash);
    };
    let selected = browser.selected_entries();
    if selected
        .iter()
        .any(|other| other.location == entry.location)
    {
        (selected, in_trash)
    } else {
        (vec![entry], in_trash)
    }
}

fn parent_depth(browser: &strata_fs::app::Browser, entry: &FileEntry) -> Option<usize> {
    let parent = entry.location.parent()?;
    (0..)
        .map_while(|depth| browser.location_at(depth).map(|location| (depth, location)))
        .find(|(_, location)| *location == parent)
        .map(|(depth, _)| depth)
}

fn trash_unsupported(app: &App, entries: &[FileEntry]) -> bool {
    let browser = &app.browser;
    let unsupported = |entry: &FileEntry| {
        if entry.location.is_administrator() {
            return true;
        }
        parent_depth(browser, entry).is_some_and(|depth| {
            browser.can_trash_at(depth) == Some(false) && browser.can_delete_at(depth) == Some(true)
        })
    };
    !entries.is_empty() && entries.iter().all(unsupported)
}

fn delete_unsupported(app: &App, entries: &[FileEntry]) -> bool {
    let browser = &app.browser;
    entries.iter().any(|entry| {
        !is_trash(&entry.location)
            && parent_depth(browser, entry)
                .is_some_and(|depth| browser.can_delete_at(depth) == Some(false))
    })
}

fn leave_folder_being_deleted(app: &App, entries: &[FileEntry]) {
    let browser = &app.browser;
    let open = browser
        .active_depth()
        .and_then(|depth| browser.location_at(depth));
    let leaving = open.is_some_and(|open| entries.iter().any(|entry| entry.location == open));
    if leaving && browser.can_start_operation() {
        browser.focus_parent();
    }
}

pub(crate) fn trash_dropped(app: &mut App, entries: Vec<FileEntry>, tx: &mut Tx) {
    let _ = request(app, entries, false, tx);
}

pub(crate) fn request_restore(app: &mut App, entries: Vec<FileEntry>) {
    restore::request(app, entries);
}

/// `request_delete`.
fn request(app: &mut App, entries: Vec<FileEntry>, permanent: bool, tx: &mut Tx) -> Outcome {
    if entries.iter().any(|entry| !can_remove(&entry.location)) {
        return Outcome::Ran;
    }
    if permanent {
        if delete_unsupported(app, &entries) {
            return Outcome::Ran;
        }
        show(app, entries, Kind::Permanent);
    } else if trash_unsupported(app, &entries) {
        show(app, entries, Kind::TrashUnavailable);
    } else {
        move_to_trash(app, entries, tx);
    }
    Outcome::Ran
}

pub(crate) fn dock_trashing(app: &mut App, tab: TabKey, request_id: OperationRequestId) {
    shell::tabs::with_tab_trash(app, tab, |_, trash| {
        if let Some((_, entries)) = trash
            .foreground_trashing
            .take_if(|(id, _)| *id == request_id)
        {
            trash.docked_trashing.insert(request_id, entries);
        }
    });
}

fn forget_foreground_trashing(request_id: OperationRequestId, heard: &mut Heard<'_, App>) {
    heard.then(move |app: &mut App, _: &mut Tx| {
        app.trash
            .foreground_trashing
            .take_if(|(id, _)| *id == request_id);
        false
    });
}

pub(crate) fn forget_docked_trashing(app: &mut App, tab: TabKey, request_id: OperationRequestId) {
    shell::tabs::with_tab_trash(app, tab, |_, trash| {
        trash.docked_trashing.remove(&request_id);
    });
}

/// `move_to_trash`.
fn move_to_trash(app: &mut App, entries: Vec<FileEntry>, tx: &mut Tx) {
    leave_folder_being_deleted(app, &entries);
    let before = app.browser.last_started_operation();
    app.browser.delete(entries.clone(), false);
    if let Some(request_id) = app
        .browser
        .last_started_operation()
        .filter(|&id| Some(id) != before)
    {
        crate::motion::prepare_trash_flight(app, request_id, &entries, tx);
        app.trash.foreground_trashing = Some((request_id, entries));
    }
    app.browser.focus_active();
}

/// The menu's or the key's items, and whether their folder is the Trash.
fn targets(app: &App, on: &On) -> Option<(Vec<FileEntry>, bool)> {
    let (entries, in_trash) = match *on {
        On::Focus => focused_entries(app),
        On::Row(at) => row_entries(app, at),
        // A folder's menu has no delete rows, and a place's none here.
        On::Column(_) | On::Place(_) => return None,
    };
    (!entries.is_empty()).then_some((entries, in_trash))
}

/// Delete, and the Move to Trash row: for good in the Trash.
fn trashed(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    match targets(app, &call.on) {
        Some((entries, in_trash)) => request(app, entries, in_trash, tx),
        None => Outcome::Declined,
    }
}

/// Shift+Delete, and the Permanently Delete row.
fn deleted(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    match targets(app, &call.on) {
        Some((entries, _)) => request(app, entries, true, tx),
        None => Outcome::Declined,
    }
}

pub(crate) fn confirm_tenxer_delete(app: &mut App, permanent: bool) -> bool {
    let mut entries = crate::tenxer::command_targets(app);
    if entries.is_empty() && empty_active_column_falls_back(app) {
        entries = app.browser.deletion_entries();
    }
    if entries.is_empty() {
        return false;
    }
    let in_trash = crate::tenxer::focused_listing_depth(app)
        .and_then(|depth| app.browser.location_at(depth))
        .as_ref()
        .is_some_and(is_trash);
    request_confirmed(app, entries, permanent || in_trash);
    true
}

fn empty_active_column_falls_back(app: &App) -> bool {
    let focused = crate::tenxer::focused_listing_depth(app);
    filter::targets::selected(app).is_none()
        && in_columns(app)
        && focused == app.browser.active_depth()
        && focused.is_some_and(|depth| {
            app.browser
                .column_snapshot(depth)
                .is_some_and(|column| column.count == 0)
        })
}

pub(crate) fn request_confirmed_delete(app: &mut App, entries: Vec<FileEntry>, permanent: bool) {
    request_confirmed(app, entries, permanent);
}

fn request_confirmed(app: &mut App, entries: Vec<FileEntry>, permanent: bool) {
    if entries.iter().any(|entry| !can_remove(&entry.location)) {
        return;
    }
    let kind = if permanent {
        if delete_unsupported(app, &entries) {
            return;
        }
        Kind::Permanent
    } else if trash_unsupported(app, &entries) {
        Kind::TrashUnavailable
    } else {
        Kind::Trash
    };
    show(app, entries, kind);
}

fn show(app: &mut App, entries: Vec<FileEntry>, kind: Kind) {
    if app.trash.open
        || app.trash.empty.open
        || app.trash.empty.is_running()
        || app.trash.restore.open
    {
        app.trash.waiting = Some((entries, kind));
        return;
    }
    if let Some((asked, _)) = &mut app.trash.waiting {
        not_again(asked, &entries);
        if asked.is_empty() {
            app.trash.waiting = None;
        }
    }
    let reach = deletion_reach(&entries);
    let trash = &mut app.trash;
    trash.opened += 1;
    let mut confirm = Confirm::new(entries, kind, reach, trash.opened);
    confirm.cursor = app
        .browser
        .focused_item()
        .map(|(depth, _, entry)| (depth, entry.location));
    let needs_size = confirm.needs_size_task();
    let entries = confirm.entries.clone();
    let generation = confirm.generation;
    trash.confirm = Some(confirm);
    trash.open = true;
    if !needs_size {
        if let Some(earlier) = trash.sizing.take() {
            earlier.abort();
        }
        return;
    }
    let task = size_in_background(
        &trash.later,
        SizeRequest {
            entries,
            kind,
            reach,
            generation,
        },
    );
    if let Some(earlier) = trash.sizing.replace(task) {
        earlier.abort();
    }
}

struct SizeRequest {
    entries: Vec<FileEntry>,
    kind: Kind,
    reach: Reach,
    generation: u64,
}

fn active_confirm(app: &mut App, generation: u64) -> Option<&mut Confirm> {
    if !app.trash.open {
        return None;
    }
    app.trash
        .confirm
        .as_mut()
        .filter(|confirm| confirm.generation == generation)
}

fn publish_link_size(later: &Later<App>, generation: u64, index: usize, size: &MetadataValue<u64>) {
    if index >= dialog::MAX_ROWS {
        return;
    }
    let text = size_text(size);
    later.then(move |app: &mut App, _| {
        let Some(confirm) = active_confirm(app, generation) else {
            return false;
        };
        let Some(metadata) = confirm.metadata.get_mut(index) else {
            return false;
        };
        if *metadata == text {
            return false;
        }
        *metadata = text;
        true
    });
}

fn size_in_background(later: &Later<App>, request: SizeRequest) -> glib::JoinHandle<()> {
    let later = later.clone();
    glib::MainContext::default().spawn_local(async move {
        let SizeRequest {
            entries,
            kind,
            reach,
            generation,
        } = request;
        if kind == Kind::Trash {
            sizes::size_visible_file_links(&entries, dialog::MAX_ROWS, |index, size| {
                publish_link_size(&later, generation, index, size);
            })
            .await;
            return;
        }
        let summary = sizes::aggregate_directory_summary(&entries, |index, size| {
            publish_link_size(&later, generation, index, size);
        })
        .await;
        let subtitle = permanent_delete_subtitle(reach, &summary);
        later.then(move |app: &mut App, _| {
            let Some(confirm) = active_confirm(app, generation) else {
                return false;
            };
            confirm.subtitle = subtitle;
            confirm.sizing = false;
            true
        });
    })
}

fn close(app: &mut App) -> Option<&Confirm> {
    let trash = &mut app.trash;
    if !trash.open {
        return None;
    }
    trash.open = false;
    if let Some(task) = trash.sizing.take() {
        task.abort();
    }
    trash.confirm.as_ref()
}

/// The confirm button: moves items to Trash for `Kind::Trash`, or deletes them permanently.
fn confirmed(app: &mut App) {
    let Some(confirm) = close(app) else {
        return;
    };
    let queued = if confirm.kind == Kind::Trash {
        Queued::Trash {
            entries: confirm.entries.clone(),
        }
    } else {
        Queued::Delete {
            entries: confirm.entries.clone(),
            remote: confirm.reach == Reach::Remote,
        }
    };
    app.trash.queued.push(queued);
}

/// Cancel, Escape, the close button and a click outside.
fn cancelled(app: &mut App) {
    let Some(confirm) = close(app) else {
        return;
    };
    let queued = Queued::Cancel {
        cursor: confirm.cursor.clone(),
        entries: confirm.entries.clone(),
    };
    app.trash.queued.push(queued);
}

fn not_again(asked: &mut Vec<FileEntry>, deleting: &[FileEntry]) {
    asked.retain(|entry| !deleting.iter().any(|gone| gone.location == entry.location));
}

fn delete_confirmed(app: &mut App, entries: Vec<FileEntry>, remote: bool, tx: &mut Tx) {
    leave_folder_being_deleted(app, &entries);
    let before = app.browser.last_started_operation();
    app.browser.delete_permanently(entries.clone(), remote);
    if let Some(request_id) = app
        .browser
        .last_started_operation()
        .filter(|&id| Some(id) != before)
    {
        crate::motion::prepare_delete_dissolve(app, request_id, &entries, tx);
    }
    app.browser.focus_active();
}

fn return_cursor(app: &mut App, cursor: Option<(usize, Location)>, entries: &[FileEntry]) {
    let Some((depth, cursor)) = cursor else {
        return;
    };
    let stayed = app
        .browser
        .focused_item()
        .is_some_and(|(now, _, entry)| now == depth && entry.location == cursor);
    if !stayed {
        let locations: Vec<Location> = std::iter::once(cursor)
            .chain(entries.iter().map(|entry| entry.location.clone()))
            .collect();
        app.browser
            .select_shown_entries_by_location_at(depth, &locations);
    }
}

#[cfg(test)]
mod tests;
