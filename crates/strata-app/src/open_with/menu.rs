// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::Tx;
use strata_components::{context_menu::MenuTarget, contract::EntryId};
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_fs::adapters::gio_file_for_location;

use super::{
    ChooserSpec, OpenWithContext,
    apps::{Applications, Choices, choices_for_type, requires_uri_handlers, resolve, uses_portal},
    launch::{self, ADMINISTRATOR_OPEN_REFUSAL, LaunchBatch},
    recent,
};
use crate::{
    App, clipboard,
    commands::{self, Call, On, Outcome},
    error_dialog::{self, Error},
    menus, shell,
};

#[derive(Clone)]
pub(super) struct MenuSelection {
    pub(super) depth: usize,
    pub(super) id: EntryId,
    pub(super) locations: Vec<Location>,
    pub(super) files: Vec<gio::File>,
    pub(super) content_types: Vec<String>,
    pub(super) choices: Choices,
    pub(super) default: Option<gio::AppInfo>,
}

impl MenuSelection {
    fn matches(&self, depth: usize, id: EntryId, entries: &[FileEntry]) -> bool {
        self.depth == depth && self.id == id && entries_match_locations(entries, &self.locations)
    }
}

fn entries_match_locations(entries: &[FileEntry], locations: &[Location]) -> bool {
    entries.len() == locations.len()
        && entries
            .iter()
            .zip(locations)
            .all(|(entry, loc)| clipboard::paths::locations_equal(&entry.location, loc))
}

#[derive(Clone)]
pub(super) struct FolderSelection {
    pub(super) depth: usize,
    pub(super) location: Location,
    pub(super) history: recent::State,
}

fn supports_folder_open_with(location: &Location) -> bool {
    ![
        clipboard::paths::is_trash(location),
        location.is_recent_location(),
        location.is_administrator(),
    ]
    .into_iter()
    .any(|excluded| excluded)
}

/// The lookup running for the open menu, or for the menu Open With was just chosen from.
pub(super) struct MenuLookup {
    generation: u64,
    depth: usize,
    entry: Option<EntryId>,
    /// Open With was chosen before the lookup finished, so it runs then.
    chosen: bool,
}

/// What a finished lookup is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finished {
    /// The menu, still open.
    Menu,
    /// Open With, already chosen from it.
    Chosen,
}

/// Starts the asynchronous Open With lookup for a newly opened context menu. The menu shows
/// its rows as they are: only a finding that changes one, such as a broken link, updates it.
pub(crate) fn prepare_menu(app: &mut App, depth: usize, entry: Option<EntryId>) {
    if !commands::has(app, "open-with") || crate::remote_status::out_of_reach(app, Some(depth), &[])
    {
        return;
    }
    app.open_with.menu_lookup = None;
    app.open_with.menu_selection = None;
    app.open_with.folder_selection = None;
    let generation = app.open_with.bump_menu_generation();
    let started = match entry {
        Some(id) => prepare_entry_menu(app, depth, id, generation),
        None => prepare_folder_menu(app, depth, generation),
    };
    app.open_with.menu_lookup = started.then_some(MenuLookup {
        generation,
        depth,
        entry,
        chosen: false,
    });
}

fn prepare_entry_menu(app: &App, depth: usize, id: EntryId, expected: u64) -> bool {
    let Some((_, entries)) = menus::context_entries(app, depth, id) else {
        return false;
    };
    if entries.is_empty()
        || entries
            .iter()
            .any(|entry| entry.location.is_administrator())
    {
        return false;
    }
    let locations: Vec<Location> = entries.iter().map(|entry| entry.location.clone()).collect();
    let files: Vec<gio::File> = locations.iter().map(gio_file_for_location).collect();
    let generation = app.open_with.menu_generation.clone();
    let later = app.open_with.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let Some(resolved) = resolve(&files, || generation.get() == expected).await else {
            return;
        };
        later.then(move |app, tx| {
            let Some(finished) = finish_lookup(app, expected) else {
                return false;
            };
            let lookup = EntryLookup {
                finished,
                depth,
                id,
                locations,
                files,
            };
            apply_entry_lookup(app, lookup, resolved, tx);
            shell::settle(app, tx);
            true
        });
    });
    true
}

struct EntryLookup {
    finished: Finished,
    depth: usize,
    id: EntryId,
    locations: Vec<Location>,
    files: Vec<gio::File>,
}

fn apply_entry_lookup(
    app: &mut App,
    lookup: EntryLookup,
    resolved: Result<Applications, &'static str>,
    tx: &mut Tx,
) {
    let (depth, id) = (lookup.depth, lookup.id);
    let (refusal, shared_default) = match resolved {
        Ok(applications) => {
            let found = (
                applications.unavailable_reason(),
                applications.default.is_some() || uses_portal(),
            );
            app.open_with.menu_selection = Some(MenuSelection {
                depth,
                id,
                locations: lookup.locations,
                files: lookup.files,
                content_types: applications.content_types,
                choices: applications.choices,
                default: applications.default,
            });
            found
        }
        Err(reason) => (Some(reason), false),
    };
    match (lookup.finished, refusal) {
        (Finished::Menu, _) => update_menu_rows(app, refusal.map(tr), shared_default),
        (Finished::Chosen, None) => open_row_menu(app, depth, id, tx),
        (Finished::Chosen, Some(reason)) => {
            error_dialog::show(app, Error::new(tr("Unable to open item"), tr(reason)));
        }
    }
}

fn prepare_folder_menu(app: &App, depth: usize, expected: u64) -> bool {
    let Some(location) = app
        .browser
        .location_at(depth)
        .filter(supports_folder_open_with)
    else {
        return false;
    };
    let generation = app.open_with.menu_generation.clone();
    let later = app.open_with.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let history = recent::read().await;
        if generation.get() != expected {
            return;
        }
        later.then(move |app, tx| {
            let Some(finished) = finish_lookup(app, expected) else {
                return false;
            };
            app.open_with.folder_selection = Some(FolderSelection {
                depth,
                location,
                history,
            });
            if finished == Finished::Menu {
                return false;
            }
            open_folder_menu(app, depth);
            shell::settle(app, tx);
            true
        });
    });
    true
}

/// Ends the lookup `expected` started. `None` when its menu was dismissed or replaced, or when a
/// dialog has come up since Open With was chosen.
fn finish_lookup(app: &mut App, expected: u64) -> Option<Finished> {
    let lookup = app
        .open_with
        .menu_lookup
        .take_if(|lookup| lookup.generation == expected)?;
    if lookup.chosen {
        return (!shell::modal_open(app)).then_some(Finished::Chosen);
    }
    let target = lookup
        .entry
        .map_or(MenuTarget::Background, MenuTarget::Entry);
    let showing = app.menu.depth() == lookup.depth && app.menu.state.target() == Some(&target);
    showing.then_some(Finished::Menu)
}

/// Has Open With run when the lookup still going for this menu finishes. Returns whether one is.
fn choose_when_found(app: &mut App, depth: usize, entry: Option<EntryId>) -> bool {
    let lookup = app
        .open_with
        .menu_lookup
        .as_mut()
        .filter(|lookup| lookup.depth == depth && lookup.entry == entry);
    let Some(lookup) = lookup else {
        return false;
    };
    lookup.chosen = true;
    true
}

/// Disables Open With when it cannot run, saying why, and enables a selection's Open when its
/// entries share a default application.
fn update_menu_rows(app: &mut App, refusal: Option<String>, shared_default: bool) {
    let Some(mut model) = app.menu.state.model().cloned() else {
        return;
    };
    for item in model
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.items)
    {
        match &*item.action {
            "open-with" => {
                item.enabled = refusal.is_none();
                item.description.clone_from(&refusal);
            }
            "open" => item.enabled |= shared_default,
            _ => {}
        }
    }
    app.menu.state.update_model(model);
}

pub(crate) fn open_selection_default(app: &mut App, depth: usize, id: EntryId) -> bool {
    let Some((_, entries)) = menus::context_entries(app, depth, id) else {
        return false;
    };
    if entries.len() <= 1 {
        return false;
    }
    let Some(selection) = app
        .open_with
        .menu_selection
        .take()
        .filter(|selection| selection.matches(depth, id, &entries))
    else {
        return true;
    };
    launch_selected_default(app, selection);
    true
}

fn launch_selected_default(app: &mut App, selection: MenuSelection) {
    if uses_portal() {
        launch::launch_with_portal(selection.files, false, app.open_with.later.clone());
        return;
    }
    let Some(default) = selection.default else {
        return;
    };
    let context = launch::launch_context();
    if let Err(error) = launch::launch(
        &default,
        LaunchBatch {
            files: &selection.files,
            content_types: &selection.content_types,
        },
        Some(&context),
    ) {
        error_dialog::show(
            app,
            Error::new(tr("Unable to open file"), error.message().to_owned()),
        );
    }
}

pub(super) fn command(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    match call.on {
        On::Row((depth, id)) => {
            open_row_menu(app, depth, id, tx);
            Outcome::Ran
        }
        On::Column(depth) => {
            open_folder_menu(app, depth);
            Outcome::Ran
        }
        On::Focus => {
            open_targets(app, tx, Some(flash_refusal()));
            Outcome::Ran
        }
        On::Place(_) => Outcome::Declined,
    }
}

fn open_row_menu(app: &mut App, depth: usize, id: EntryId, tx: &mut Tx) {
    if crate::remote_status::refuse(app, Some(depth), &[]) {
        return;
    }
    let Some((_, entries)) = menus::context_entries(app, depth, id) else {
        return;
    };
    if crate::remote_status::refuse(app, None, &entries) {
        return;
    }
    if entries
        .iter()
        .any(|entry| entry.location.is_administrator())
    {
        error_dialog::show(
            app,
            Error::new(tr("Unable to open item"), tr(ADMINISTRATOR_OPEN_REFUSAL)),
        );
        return;
    }
    if let Some(selection) = app
        .open_with
        .menu_selection
        .take()
        .filter(|selection| selection.matches(depth, id, &entries))
    {
        super::show_chooser(
            app,
            ChooserSpec {
                files: selection.files,
                content_types: selection.content_types,
                choices: selection.choices,
                context: OpenWithContext::Explicit,
            },
        );
        return;
    }
    if !choose_when_found(app, depth, Some(id)) {
        resolve_and_open(app, entries, None, tx, None);
    }
}

fn open_folder_menu(app: &mut App, depth: usize) {
    if crate::remote_status::refuse(app, Some(depth), &[]) {
        return;
    }
    let Some(location) = app
        .browser
        .location_at(depth)
        .filter(supports_folder_open_with)
    else {
        return;
    };
    let Some(selection) = app.open_with.folder_selection.take().filter(|sel| {
        sel.depth == depth && clipboard::paths::locations_equal(&sel.location, &location)
    }) else {
        choose_when_found(app, depth, None);
        return;
    };
    let file = gio_file_for_location(&location);
    let requires_uris = requires_uri_handlers(std::slice::from_ref(&file));
    let choices = choices_for_type(&selection.history, "inode/directory", requires_uris);
    super::show_chooser(
        app,
        ChooserSpec {
            files: vec![file],
            content_types: vec!["inode/directory".to_owned()],
            choices,
            context: OpenWithContext::Explicit,
        },
    );
}

pub(crate) type RefusalReport = Rc<dyn Fn(&mut App, &str, &mut Tx)>;

fn flash_refusal() -> RefusalReport {
    Rc::new(|app: &mut App, reason: &str, tx: &mut Tx| {
        crate::tenxer::show_flash(app, tr(reason), tx);
    })
}

pub(crate) fn open_targets(app: &mut App, tx: &mut Tx, report: Option<RefusalReport>) -> bool {
    open_targets_with_focus(app, None, tx, report)
}

/// Like [`open_targets`], guarding against focus leaving the listing view after an in-transaction handoff.
pub(crate) fn open_targets_in_view(
    app: &mut App,
    tx: &mut Tx,
    report: Option<RefusalReport>,
) -> bool {
    let view = shell::view_focus(app);
    open_targets_with_focus(app, view, tx, report)
}

fn open_targets_with_focus(
    app: &mut App,
    expected_focus: Option<&str>,
    tx: &mut Tx,
    report: Option<RefusalReport>,
) -> bool {
    let entries = focus_entries(app);
    if entries.is_empty() {
        if let Some(report) = report {
            report(app, "Nothing to open", tx);
        }
        return false;
    }
    if crate::remote_status::refuse(app, app.browser.active_depth(), &entries) {
        return false;
    }
    resolve_and_open(app, entries, expected_focus, tx, report);
    true
}

fn resolve_and_open(
    app: &mut App,
    entries: Vec<FileEntry>,
    expected_focus: Option<&str>,
    tx: &mut Tx,
    report: Option<RefusalReport>,
) {
    let locations: Vec<Location> = entries.iter().map(|entry| entry.location.clone()).collect();
    if locations.iter().any(Location::is_administrator) {
        if let Some(report) = report {
            report(app, ADMINISTRATOR_OPEN_REFUSAL, tx);
        }
        return;
    }
    let files: Vec<gio::File> = locations.iter().map(gio_file_for_location).collect();
    let folder = app.browser.active_location();
    let focus = expected_focus
        .map(str::to_owned)
        .or_else(|| tx.focused().map(str::to_owned));
    let expected = app.open_with.bump_target_generation();
    let generation: Rc<Cell<u64>> = app.open_with.target_generation.clone();
    let later = app.open_with.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let Some(resolved) = resolve(&files, || generation.get() == expected).await else {
            return;
        };
        later.then(move |app, tx| {
            finish_target_lookup(
                app,
                tx,
                TargetGuard {
                    expected,
                    folder,
                    focus,
                    locations,
                    files,
                    report,
                },
                resolved,
            )
        });
    });
}

struct TargetGuard {
    expected: u64,
    folder: Option<Location>,
    focus: Option<String>,
    locations: Vec<Location>,
    files: Vec<gio::File>,
    report: Option<RefusalReport>,
}

fn target_guard_holds(app: &mut App, tx: &Tx, guard: &TargetGuard) -> bool {
    let intact = [
        app.open_with.target_generation.get() == guard.expected,
        shell::window_on_screen(app),
        !shell::modal_open(app),
        tx.focused() == guard.focus.as_deref(),
        app.browser.active_location() == guard.folder,
    ]
    .into_iter()
    .all(|holds| holds);
    intact && entries_match_locations(&focus_entries(app), &guard.locations)
}

fn report_refusal(
    app: &mut App,
    report: Option<&RefusalReport>,
    reason: &str,
    tx: &mut Tx,
) -> bool {
    let Some(report) = report else {
        return false;
    };
    report(app, reason, tx);
    true
}

fn finish_target_lookup(
    app: &mut App,
    tx: &mut Tx,
    guard: TargetGuard,
    resolved: Result<Applications, &'static str>,
) -> bool {
    if !target_guard_holds(app, tx, &guard) {
        return false;
    }
    let applications = match resolved {
        Ok(applications) => applications,
        Err(reason) => return report_refusal(app, guard.report.as_ref(), reason, tx),
    };
    if let Some(reason) = applications.unavailable_reason() {
        return report_refusal(app, guard.report.as_ref(), reason, tx);
    }
    super::show_chooser(
        app,
        ChooserSpec {
            files: guard.files,
            content_types: applications.content_types,
            choices: applications.choices,
            context: OpenWithContext::Explicit,
        },
    );
    shell::settle(app, tx);
    true
}

pub(crate) fn cancel_target_lookup(app: &mut App) {
    app.open_with.bump_target_generation();
}

fn focus_entries(app: &mut App) -> Vec<FileEntry> {
    crate::tenxer::command_targets(app)
}
