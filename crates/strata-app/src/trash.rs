// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

use rune::Tx;
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location, MetadataValue},
};
use strata_desktop::keys::{
    Map, Modifiers,
    bindings::{DELETE_PERMANENTLY, LEFT, MOVE_TO_TRASH, RIGHT, TENXER_DELETE_CONFIRM},
};
use strata_fs::{app::BrowserEvent, services::OperationRequestId};

use crate::{
    App,
    commands::{Action, Call, Holds, Keys, On, Outcome, Stage},
    error_dialog::{self, Error},
    filter, shell,
    slots::{At, Heard, Later, Listener, Part, Place, Setup, TabKey},
};

pub(crate) mod delete_error;
mod dialog;
pub(crate) mod empty;
pub(crate) mod restore;
mod sizes;

use dialog::{Confirm, ConfirmSpec, Kind};
pub(crate) use sizes::{Reach, deletion_reach};
use sizes::{permanent_delete_subtitle, size_text};

/// What `delete_kind` lets be held.
const DELETE_MODIFIERS: Modifiers = Modifiers::CONTROL_MASK
    .union(Modifiers::ALT_MASK)
    .union(Modifiers::SUPER_MASK);

const DIALOG_ARROW_MODIFIERS: Modifiers = Modifiers::SHIFT_MASK.union(Modifiers::SUPER_MASK);

enum Queued {
    Trash {
        origin_tab: TabKey,
        entries: Vec<FileEntry>,
    },
    Delete {
        origin_tab: TabKey,
        entries: Vec<FileEntry>,
        remote: bool,
        retrying: bool,
    },
    Cancel {
        origin_tab: TabKey,
        cursor: Option<(usize, Location)>,
        entries: Vec<FileEntry>,
    },
}

impl Queued {
    fn origin_tab(&self) -> TabKey {
        match self {
            Self::Trash { origin_tab, .. }
            | Self::Delete { origin_tab, .. }
            | Self::Cancel { origin_tab, .. } => *origin_tab,
        }
    }
}

pub(crate) struct Trash {
    later: Later<App>,
    /// The confirmation, kept after it closes for its closing motion.
    confirm: Option<Confirm>,
    open: bool,
    queued: Vec<Queued>,
    waiting: VecDeque<(TabKey, Vec<FileEntry>, Kind)>,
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
            waiting: VecDeque::new(),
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
        let has_waiting = !modal_open && !app.trash.waiting.is_empty();
        if queued.is_empty() && !has_waiting {
            if restoring {
                shell::settle(app, tx);
            }
            return emptying || restoring;
        }
        for queued in queued {
            apply_queued(app, queued, tx);
        }
        if !modal_open {
            open_next_waiting(app);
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

fn apply_queued(app: &mut App, queued: Queued, tx: &mut Tx) {
    match queued {
        Queued::Trash {
            origin_tab,
            entries,
        } => {
            prune_waiting(app, origin_tab, &entries);
            move_to_trash(app, origin_tab, entries, tx);
        }
        Queued::Delete {
            origin_tab,
            entries,
            remote,
            retrying,
        } => {
            prune_waiting(app, origin_tab, &entries);
            delete_confirmed(
                app,
                DeleteRequest {
                    origin_tab,
                    entries,
                    remote,
                    retrying,
                },
                tx,
            );
        }
        Queued::Cancel {
            origin_tab,
            cursor,
            entries,
        } => return_cursor(app, origin_tab, cursor, &entries),
    }
}

fn prune_waiting(app: &mut App, origin_tab: TabKey, deleting: &[FileEntry]) {
    for (tab, asked, _) in &mut app.trash.waiting {
        if *tab == origin_tab {
            not_again(asked, deleting);
        }
    }
    app.trash.waiting.retain(|(_, asked, _)| !asked.is_empty());
}

fn open_next_waiting(app: &mut App) {
    let modal_open = app.trash.open
        || app.trash.empty.open
        || app.trash.empty.is_running()
        || app.trash.restore.open;
    if modal_open {
        return;
    }
    while let Some((origin_tab, entries, kind)) = app.trash.waiting.pop_front() {
        if !entries.is_empty() && shell::tabs::tab_browser(app, origin_tab).is_some() {
            show_for_tab(app, origin_tab, entries, kind);
            return;
        }
    }
}

/// Moves any live delete confirmation, queued decision, or waiting prompt across a tab switch
/// so a confirmation belonging to another tab survives switching or closing an unrelated tab.
pub(crate) fn carry_confirm(from: &mut Trash, to: &mut Trash) {
    if from.open {
        from.open = false;
        let sizing = from.sizing.take();
        let to_busy = to.open || to.empty.open || to.empty.is_running() || to.restore.open;
        if to_busy {
            if let Some(task) = sizing {
                task.abort();
            }
            if let Some(confirm) = from.confirm.take() {
                to.waiting
                    .push_front((confirm.origin_tab, confirm.entries, confirm.kind));
            }
        } else {
            to.opened = to.opened.max(from.opened);
            to.confirm = from.confirm.take();
            to.open = true;
            if let Some(earlier) = to.sizing.take() {
                earlier.abort();
            }
            to.sizing = sizing;
        }
    }
    to.queued.append(&mut from.queued);
    to.waiting.append(&mut from.waiting);
}

/// Drops any open, queued, or waiting delete confirmations owned by a closing tab.
pub(crate) fn on_tab_closed(app: &mut App, tab: TabKey) {
    app.trash.waiting.retain(|(owner, _, _)| *owner != tab);
    app.trash.queued.retain(|queued| queued.origin_tab() != tab);
    if app.trash.open
        && app
            .trash
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.origin_tab == tab)
    {
        close(app);
        open_next_waiting(app);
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
    if let Some((results, at)) = filter::targets::command_selection(app) {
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

pub(crate) fn normalized_folder(location: Location) -> Location {
    let Some(uri) = location.uri_value() else {
        return location;
    };
    if uri.ends_with("///") {
        return location;
    }
    let trimmed = uri.trim_end_matches('/');
    if trimmed.len() == uri.len() {
        location
    } else {
        Location::uri(trimmed)
    }
}

pub(crate) fn open_folder_capabilities(
    app: &App,
) -> HashMap<Location, (Option<bool>, Option<bool>)> {
    let mut cached = HashMap::new();
    for &tab in shell::tabs::tabs(app) {
        let Some(browser) = shell::tabs::tab_browser(app, tab) else {
            continue;
        };
        for (depth, folder) in (0..).map_while(|d| browser.location_at(d)).enumerate() {
            let (trash, delete) = cached
                .entry(normalized_folder(folder))
                .or_insert((None, None));
            // A loading tab must not erase another tab's known restriction.
            if let Some(allowed) = browser.can_trash_at(depth) {
                *trash = Some(allowed && trash.unwrap_or(true));
            }
            if let Some(allowed) = browser.can_delete_at(depth) {
                *delete = Some(allowed && delete.unwrap_or(true));
            }
        }
    }
    cached
}

fn all_allowed(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

pub(crate) fn lookup_folder_capabilities(
    cached: &HashMap<Location, (Option<bool>, Option<bool>)>,
    entry: &Location,
) -> Option<(Option<bool>, Option<bool>)> {
    let parent = entry.parent()?;
    if let Some(&caps) = cached.get(&normalized_folder(parent.clone())) {
        return Some(caps);
    }
    // Flattened camera listings report capabilities on the camera root while
    // photo entries retain their nested URIs beneath it.
    std::iter::successors(parent.parent(), Location::parent)
        .filter(|ancestor| ancestor.is_camera_photo_root())
        .find_map(|root| cached.get(&normalized_folder(root)).copied())
}

/// Aggregates `(can_trash, can_delete)` across open tabs and retained basket capabilities.
pub(crate) fn removal_capabilities(
    app: &App,
    entries: &[FileEntry],
) -> (Option<bool>, Option<bool>) {
    if entries.is_empty() {
        return (None, None);
    }
    let cached = open_folder_capabilities(app);
    let retained = crate::basket::cached_capabilities_map(app);
    let mut group = (Some(true), Some(true));
    for entry in entries {
        let (trash, delete) = if is_trash(&entry.location) {
            (Some(false), Some(true))
        } else {
            let fallback = retained.get(&entry.location).copied().unwrap_or_default();
            let live = lookup_folder_capabilities(&cached, &entry.location).unwrap_or_default();
            let mut trash = live.0.or(fallback.0);
            let delete = live.1.or(fallback.1);
            if entry.location.is_administrator() {
                trash = Some(false);
            }
            (trash, delete)
        };
        group.0 = all_allowed(group.0, trash);
        group.1 = all_allowed(group.1, delete);
    }
    group
}

fn removal_kind(app: &App, entries: &[FileEntry], permanent: bool) -> Option<Kind> {
    if entries.is_empty() || entries.iter().any(|entry| !can_remove(&entry.location)) {
        return None;
    }
    let (can_trash, can_delete) = removal_capabilities(app, entries);
    if permanent {
        return (can_delete != Some(false)).then_some(Kind::Permanent);
    }
    if can_trash == Some(false) {
        return (can_delete != Some(false)).then_some(Kind::TrashUnavailable);
    }
    Some(Kind::Trash)
}

fn leave_folder_being_deleted(browser: &strata_fs::app::Browser, entries: &[FileEntry]) {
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
    let Some(kind) = removal_kind(app, &entries, permanent) else {
        return Outcome::Ran;
    };
    match kind {
        Kind::Trash => {
            let origin_tab = shell::tabs::shown_tab(app);
            move_to_trash(app, origin_tab, entries, tx);
        }
        Kind::Permanent | Kind::TrashUnavailable => show(app, entries, kind),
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
fn move_to_trash(app: &mut App, origin_tab: TabKey, entries: Vec<FileEntry>, tx: &mut Tx) {
    let Some(browser) = shell::tabs::tab_browser(app, origin_tab).cloned() else {
        return;
    };
    crate::transfer::dock_foreground_if_backgroundable(app, origin_tab);
    if browser.has_foreground_operation() {
        error_dialog::show(
            app,
            Error::new(
                tr("Another operation is active"),
                tr("Wait for the running operation to finish, then try again."),
            ),
        );
        return;
    }
    leave_folder_being_deleted(&browser, &entries);
    let before = browser.last_started_operation();
    browser.delete(entries.clone(), false);
    if let Some(request_id) = browser
        .last_started_operation()
        .filter(|&id| Some(id) != before)
    {
        if origin_tab == shell::tabs::shown_tab(app) {
            crate::motion::prepare_trash_flight(app, request_id, &entries, tx);
        }
        shell::tabs::with_tab_trash(app, origin_tab, |_, trash| {
            trash.foreground_trashing = Some((request_id, entries));
        });
    }
    if origin_tab == shell::tabs::shown_tab(app) {
        browser.focus_active();
    }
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
    if let Some(result) = confirm_selection(app, &call.on, false) {
        return if result.is_ok() || !matches!(call.on, On::Focus) {
            Outcome::Ran
        } else {
            Outcome::Declined
        };
    }
    match targets(app, &call.on) {
        Some((entries, in_trash)) if shell::preferences(app).tenxer_mode => {
            request_confirmed(app, entries, in_trash);
            Outcome::Ran
        }
        Some((entries, in_trash)) => request(app, entries, in_trash, tx),
        None => Outcome::Declined,
    }
}

/// Shift+Delete, and the Permanently Delete row.
fn deleted(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    if let Some(result) = confirm_selection(app, &call.on, true) {
        return if result.is_ok() || !matches!(call.on, On::Focus) {
            Outcome::Ran
        } else {
            Outcome::Declined
        };
    }
    match targets(app, &call.on) {
        Some((entries, _)) => request(app, entries, true, tx),
        None => Outcome::Declined,
    }
}

pub(crate) enum DeleteRefusal {
    Nothing,
    MixedTrash,
}

fn confirm_selection(app: &mut App, on: &On, permanent: bool) -> Option<Result<(), DeleteRefusal>> {
    let entries = crate::basket::operation_targets(app, on)?;
    if entries.is_empty() {
        return Some(Err(DeleteRefusal::Nothing));
    }
    let all_trash = entries.iter().all(|entry| is_trash(&entry.location));
    let any_trash = entries.iter().any(|entry| is_trash(&entry.location));
    // A mixed Trash + local selection cannot be moved to Trash via GIO.
    if !permanent && any_trash && !all_trash {
        return Some(Err(DeleteRefusal::MixedTrash));
    }
    let _ = request_confirmed(app, entries, permanent || all_trash);
    Some(Ok(()))
}

pub(crate) fn confirm_tenxer_delete(app: &mut App, permanent: bool) -> Result<(), DeleteRefusal> {
    if let Some(result) = confirm_selection(app, &On::Focus, permanent) {
        return result;
    }
    let mut entries = crate::tenxer::command_targets(app);
    if entries.is_empty() && empty_active_column_falls_back(app) {
        entries = app.browser.deletion_entries();
    }
    if entries.is_empty() {
        return Err(DeleteRefusal::Nothing);
    }
    let in_trash = crate::tenxer::focused_listing_depth(app)
        .and_then(|depth| app.browser.location_at(depth))
        .as_ref()
        .is_some_and(is_trash);
    request_confirmed(app, entries, permanent || in_trash);
    Ok(())
}

fn empty_active_column_falls_back(app: &App) -> bool {
    let focused = crate::tenxer::focused_listing_depth(app);
    filter::targets::command_selection(app).is_none()
        && in_columns(app)
        && focused == app.browser.active_depth()
        && focused.is_some_and(|depth| {
            app.browser
                .column_snapshot(depth)
                .is_some_and(|column| column.count == 0)
        })
}

pub(crate) fn request_confirmed_delete(app: &mut App, entries: Vec<FileEntry>, permanent: bool) {
    let _ = request_confirmed(app, entries, permanent);
}

fn request_confirmed(app: &mut App, entries: Vec<FileEntry>, permanent: bool) -> bool {
    let Some(kind) = removal_kind(app, &entries, permanent) else {
        return false;
    };
    show(app, entries, kind);
    true
}

fn show(app: &mut App, entries: Vec<FileEntry>, kind: Kind) {
    let origin_tab = shell::tabs::shown_tab(app);
    show_for_tab(app, origin_tab, entries, kind);
}

fn show_for_tab(app: &mut App, origin_tab: TabKey, entries: Vec<FileEntry>, kind: Kind) {
    let Some(browser) = shell::tabs::tab_browser(app, origin_tab).cloned() else {
        return;
    };
    if app.trash.open
        || app.trash.empty.open
        || app.trash.empty.is_running()
        || app.trash.restore.open
    {
        app.trash.waiting.push_back((origin_tab, entries, kind));
        return;
    }
    prune_waiting(app, origin_tab, &entries);
    let reach = deletion_reach(&entries);
    let later = shell::window_later(app);
    let trash = &mut app.trash;
    trash.opened += 1;
    let mut confirm = Confirm::new(ConfirmSpec {
        origin_tab,
        entries,
        kind,
        reach,
        generation: trash.opened,
    });
    confirm.cursor = browser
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
        &later,
        SizeRequest {
            origin_tab,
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
    origin_tab: TabKey,
    entries: Vec<FileEntry>,
    kind: Kind,
    reach: Reach,
    generation: u64,
}

struct LinkSizeTarget {
    origin_tab: Option<TabKey>,
    generation: u64,
    index: usize,
}

fn active_confirm(
    app: &mut App,
    origin_tab: Option<TabKey>,
    generation: u64,
) -> Option<&mut Confirm> {
    if !app.trash.open {
        return None;
    }
    app.trash.confirm.as_mut().filter(|confirm| {
        confirm.generation == generation && origin_tab.is_none_or(|tab| confirm.origin_tab == tab)
    })
}

#[cfg(test)]
fn publish_link_size(later: &Later<App>, generation: u64, index: usize, size: &MetadataValue<u64>) {
    publish_link_size_for(
        later,
        LinkSizeTarget {
            origin_tab: None,
            generation,
            index,
        },
        size,
    );
}

fn publish_link_size_for(later: &Later<App>, target: LinkSizeTarget, size: &MetadataValue<u64>) {
    if target.index >= dialog::MAX_ROWS {
        return;
    }
    let text = size_text(size);
    later.then(move |app: &mut App, _| {
        let Some(confirm) = active_confirm(app, target.origin_tab, target.generation) else {
            return false;
        };
        let Some(metadata) = confirm.metadata.get_mut(target.index) else {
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
            origin_tab,
            entries,
            kind,
            reach,
            generation,
        } = request;
        if kind == Kind::Trash {
            sizes::size_visible_file_links(&entries, dialog::MAX_ROWS, |index, size| {
                publish_link_size_for(
                    &later,
                    LinkSizeTarget {
                        origin_tab: Some(origin_tab),
                        generation,
                        index,
                    },
                    size,
                );
            })
            .await;
            return;
        }
        let summary = sizes::aggregate_directory_summary(&entries, |index, size| {
            publish_link_size_for(
                &later,
                LinkSizeTarget {
                    origin_tab: Some(origin_tab),
                    generation,
                    index,
                },
                size,
            );
        })
        .await;
        let subtitle = permanent_delete_subtitle(reach, &summary);
        later.then(move |app: &mut App, _| {
            let Some(confirm) = active_confirm(app, Some(origin_tab), generation) else {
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
            origin_tab: confirm.origin_tab,
            entries: confirm.entries.clone(),
        }
    } else {
        Queued::Delete {
            origin_tab: confirm.origin_tab,
            entries: confirm.entries.clone(),
            remote: confirm.reach == Reach::Remote,
            retrying: confirm.kind == Kind::TrashUnavailable,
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
        origin_tab: confirm.origin_tab,
        cursor: confirm.cursor.clone(),
        entries: confirm.entries.clone(),
    };
    app.trash.queued.push(queued);
}

fn not_again(asked: &mut Vec<FileEntry>, deleting: &[FileEntry]) {
    asked.retain(|entry| !deleting.iter().any(|gone| gone.location == entry.location));
}

struct DeleteRequest {
    origin_tab: TabKey,
    entries: Vec<FileEntry>,
    remote: bool,
    retrying: bool,
}

fn delete_confirmed(app: &mut App, request: DeleteRequest, tx: &mut Tx) {
    let DeleteRequest {
        origin_tab,
        entries,
        remote,
        retrying,
    } = request;
    let Some(browser) = shell::tabs::tab_browser(app, origin_tab).cloned() else {
        return;
    };
    crate::transfer::dock_foreground_if_backgroundable(app, origin_tab);
    if browser.has_foreground_operation() {
        let detail = if retrying {
            tr(
                "Finish or minimize that operation before retrying deletion. The failed items have not been deleted.",
            )
        } else {
            tr("Wait for the running operation to finish, then try again.")
        };
        error_dialog::show(app, Error::new(tr("Another operation is active"), detail));
        return;
    }
    leave_folder_being_deleted(&browser, &entries);
    let before = browser.last_started_operation();
    browser.delete_permanently(entries.clone(), remote);
    if origin_tab == shell::tabs::shown_tab(app) {
        if let Some(request_id) = browser
            .last_started_operation()
            .filter(|&id| Some(id) != before)
        {
            crate::motion::prepare_delete_dissolve(app, request_id, &entries, tx);
        }
        browser.focus_active();
    }
}

fn return_cursor(
    app: &mut App,
    origin_tab: TabKey,
    cursor: Option<(usize, Location)>,
    entries: &[FileEntry],
) {
    let Some(browser) = shell::tabs::tab_browser(app, origin_tab) else {
        return;
    };
    let Some((depth, cursor)) = cursor else {
        return;
    };
    let stayed = browser
        .focused_item()
        .is_some_and(|(now, _, entry)| now == depth && entry.location == cursor);
    if !stayed {
        let locations: Vec<Location> = std::iter::once(cursor)
            .chain(entries.iter().map(|entry| entry.location.clone()))
            .collect();
        browser.select_shown_entries_by_location_at(depth, &locations);
    }
}

#[cfg(test)]
mod tests;
