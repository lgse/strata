// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rune::{El, Tx};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::{
    i18n::{count, tr},
    model::FileEntry,
};
use strata_fs::{
    adapters::trash_restore::restore_destinations_for_locations,
    services::{RestoreTrashItem, error_detail},
};
use strata_kit::icons::IconName;

use super::sizes::{entry_kind_summary, item_count_label};
use crate::{
    App,
    clipboard::paths,
    commands::{Call, Outcome},
    error_dialog::{self, Error},
    shell,
    slots::{Frame, Later},
};

const MAX_LISTED_ERRORS: usize = 8;

#[cfg(test)]
thread_local! {
    static TEST_LOOKUP_DELAY: std::cell::Cell<Option<Duration>> =
        const { std::cell::Cell::new(None) };
}

/// Overrides the lookup lead delay for tests that cancel while finding destinations.
#[cfg(test)]
pub(super) fn set_test_lookup_delay(delay: Option<Duration>) {
    TEST_LOOKUP_DELAY.with(|slot| slot.set(delay));
}

fn lookup_delay() -> Duration {
    #[cfg(test)]
    if let Some(delay) = TEST_LOOKUP_DELAY.with(std::cell::Cell::get) {
        return delay;
    }
    Duration::from_millis(16)
}

/// What the restore dialog shows.
enum Phase {
    Finding,
    Confirm {
        resolved: Vec<(FileEntry, PathBuf)>,
        skipped: Vec<String>,
    },
}

struct Dialog {
    phase: Phase,
    generation: u64,
}

/// The part's share of manual Restore from Trash.
#[derive(Default)]
pub(super) struct Restore {
    /// The dialog, kept after it closes for its closing motion.
    dialog: Option<Dialog>,
    pub(super) open: bool,
    /// The destination lookup, which stops when the dialog closes.
    finding: Option<glib::JoinHandle<()>>,
    generations: u64,
    /// Confirmed restore items, queued for the part's next `poll`.
    confirmed: Option<(u64, Vec<RestoreTrashItem>)>,
}

impl Restore {
    pub(super) fn is_confirmed(&self) -> bool {
        self.confirmed.is_some()
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(task) = self.finding.take() {
            task.abort();
        }
    }
}

pub(super) fn run(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let Some((entries, _)) = super::targets(app, &call.on) else {
        return Outcome::Declined;
    };
    if let [entry] = entries.as_slice() {
        let depth = match call.on {
            crate::commands::On::Row((depth, _)) => Some(depth),
            crate::commands::On::Focus => app.browser.active_depth(),
            crate::commands::On::Column(_) | crate::commands::On::Place(_) => None,
        };
        if let Some(depth) = depth
            && let Some(kind) = crate::leftovers::leftover_kind(app, depth, entry)
        {
            crate::leftovers::restore_leftover(app, depth, entry.clone(), kind, tx);
            return Outcome::Ran;
        }
    }
    if !entries
        .iter()
        .all(|entry| paths::is_trash_item(&entry.location))
    {
        return Outcome::Declined;
    }
    request(app, entries);
    Outcome::Ran
}

pub(super) fn request(app: &mut App, entries: Vec<FileEntry>) {
    if entries.is_empty()
        || app.trash.open
        || app.trash.empty.open
        || app.trash.empty.is_running()
        || app.trash.restore.open
        || app.trash.restore.confirmed.is_some()
        || !entries
            .iter()
            .all(|entry| paths::is_trash_item(&entry.location))
    {
        return;
    }
    let restore = &mut app.trash.restore;
    restore.generations += 1;
    let generation = restore.generations;
    restore.dialog = Some(Dialog {
        phase: Phase::Finding,
        generation,
    });
    restore.open = true;
    let task = find_destinations(&app.trash.later, entries, generation);
    if let Some(earlier) = app.trash.restore.finding.replace(task) {
        earlier.abort();
    }
}

struct Found {
    resolved: Vec<(FileEntry, PathBuf)>,
    skipped: Vec<String>,
}

impl Found {
    fn apply(self, app: &mut App, generation: u64) -> bool {
        let restore = &mut app.trash.restore;
        let finding = restore.open
            && restore.dialog.as_ref().is_some_and(|dialog| {
                dialog.generation == generation && matches!(dialog.phase, Phase::Finding)
            });
        if !finding {
            return false;
        }
        restore.finding = None;
        if self.resolved.is_empty() {
            restore.open = false;
            error_dialog::show(
                app,
                Error::new(tr("Unable to restore"), error_summary(&self.skipped)),
            );
            return true;
        }
        restore.generations += 1;
        restore.dialog = Some(Dialog {
            phase: Phase::Confirm {
                resolved: self.resolved,
                skipped: self.skipped,
            },
            generation: restore.generations,
        });
        true
    }
}

fn find_destinations(
    later: &Later<App>,
    entries: Vec<FileEntry>,
    generation: u64,
) -> glib::JoinHandle<()> {
    let later = later.clone();
    let delay = lookup_delay();
    glib::MainContext::default().spawn_local(async move {
        // Let the loading dialog render before a fast local lookup completes.
        glib::timeout_future(delay).await;
        let found = resolve_destinations(entries).await;
        later.then(move |app: &mut App, _| found.apply(app, generation));
    })
}

async fn resolve_destinations(entries: Vec<FileEntry>) -> Found {
    let lookups = entries
        .iter()
        .map(|entry| (entry.location.clone(), entry.thumbnail_path.clone()))
        .collect();
    let mut resolved = Vec::new();
    let mut skipped = Vec::new();
    for (entry, destination) in entries
        .into_iter()
        .zip(restore_destinations_for_locations(lookups).await)
    {
        match destination {
            Ok(destination) => resolved.push((entry, destination)),
            Err(error) => skipped.push(
                rust_i18n::t!(
                    "%{name}: %{error}",
                    name = entry.display_name.as_str(),
                    error = error_detail(error.user_message())
                )
                .into_owned(),
            ),
        }
    }
    Found { resolved, skipped }
}

fn confirmation_title(count: usize) -> String {
    rust_i18n::t!("Restore %{value1}?", value1 = item_count_label(count)).into_owned()
}

fn confirmation_confirm_label(count: usize) -> String {
    if count == 1 {
        tr("Restore")
    } else {
        rust_i18n::t!("Restore %{value1}", value1 = item_count_label(count)).into_owned()
    }
}

fn error_summary(errors: &[String]) -> String {
    let mut summary = if errors.len() == 1 {
        errors[0].clone()
    } else {
        rust_i18n::t!(
            "%{items} could not be restored.",
            items = item_count_label(errors.len())
        )
        .into_owned()
    };
    if errors.len() > 1 {
        for error in errors.iter().take(MAX_LISTED_ERRORS) {
            summary.push_str("\n\n• ");
            summary.push_str(error);
        }
        if errors.len() > MAX_LISTED_ERRORS {
            summary.push_str("\n\n");
            summary.push_str(&count("more_items", errors.len() - MAX_LISTED_ERRORS));
        }
    }
    summary
}

fn explanation_lead(count: usize) -> String {
    tr(if count == 1 {
        "This item will be moved back to the original location shown above."
    } else {
        "These items will be moved back to the original locations shown above."
    })
}

fn skipped_summary(app: &App, skipped: &[String]) -> El {
    let kit = &app.look.kit;
    let text = error_summary(skipped);
    rune::text(text.clone())
        .label(text)
        .font(kit.ty.ui)
        .color(kit.c.text_base)
        .wrap_anywhere()
        .w_full()
}

fn cancelled(app: &mut App) {
    let restore = &mut app.trash.restore;
    restore.open = false;
    if let Some(task) = restore.finding.take() {
        task.abort();
    }
}

pub(super) fn confirmed(app: &mut App) {
    let restore = &mut app.trash.restore;
    let Some(dialog) = restore.dialog.as_ref().filter(|_| restore.open) else {
        return;
    };
    let Phase::Confirm { resolved, .. } = &dialog.phase else {
        return;
    };
    let items = resolved
        .iter()
        .map(|(entry, destination)| RestoreTrashItem {
            entry: entry.clone(),
            destination: destination.clone(),
        })
        .collect();
    restore.confirmed = Some((dialog.generation, items));
    restore.open = false;
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some((generation, items)) = app.trash.restore.confirmed.take() else {
        return false;
    };
    let latest = app
        .trash
        .restore
        .dialog
        .as_ref()
        .map(|dialog| dialog.generation);
    if latest != Some(generation) || items.is_empty() {
        return false;
    }
    let entries: Vec<FileEntry> = items.iter().map(|item| item.entry.clone()).collect();
    let before = app.browser.last_started_operation();
    app.browser.restore(items);
    if let Some(request_id) = app
        .browser
        .last_started_operation()
        .filter(|&id| Some(id) != before)
    {
        crate::motion::prepare_restore_flight(app, request_id, &entries, tx);
    }
    app.browser.focus_active();
    true
}

fn restore_row(app: &App, entry: &FileEntry, destination: &Path) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let destination_text = destination.to_string_lossy().into_owned();
    let name = rune::text(entry.display_name.clone())
        .font(kit.ty.ui)
        .color(kit.c.text_base)
        .truncate_middle()
        .w_full();
    let path = rune::text(destination_text.clone())
        .font(kit.ty.small)
        .color(kit.c.text_muted)
        .wrap_anywhere()
        .w_full()
        .description(destination_text);
    rune::col()
        .w_full()
        .gap(look.space.xxs)
        .child(name)
        .child(path)
}

fn restore_list(app: &App, resolved: &[(FileEntry, PathBuf)]) -> El {
    let mut list = rune::col().w_full().gap(app.look.space.sm);
    for (entry, destination) in resolved {
        list = list.child(restore_row(app, entry, destination));
    }
    list
}

fn dialog_key(generation: u64) -> String {
    format!("restore-confirm-{generation}")
}

/// The dialog, while it is open or closing.
pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) {
    let restore = &app.trash.restore;
    let Some(dialog) = restore.dialog.as_ref() else {
        return;
    };
    let key = dialog_key(dialog.generation);
    let built = match &dialog.phase {
        Phase::Finding => {
            let title = tr("Finding restore destinations…");
            StrataDialog::new(key, title.clone(), cancelled)
                .icon(IconName::Trash)
                .loading(Some(title))
                .message(tr(
                    "Checking the original locations before confirmation. You can cancel this lookup.",
                ))
                .secondary(tr("Cancel"), cancelled)
                .initial_focus(Focus::Secondary)
        }
        Phase::Confirm { resolved, skipped } => {
            let entries: Vec<FileEntry> = resolved.iter().map(|(entry, _)| entry.clone()).collect();
            let count = resolved.len();
            let mut dialog = StrataDialog::new(key.clone(), confirmation_title(count), cancelled)
                .subtitle(entry_kind_summary(&entries))
                .icon(IconName::Undo)
                .tone(Tone::Accent)
                .child(restore_list(app, resolved).key(format!("{key}-items")))
                .message(explanation_lead(count));
            if !skipped.is_empty() {
                dialog = dialog.child(skipped_summary(app, skipped));
            }
            dialog
                .secondary(tr("Cancel"), cancelled)
                .primary(confirmation_confirm_label(count), confirmed)
                .initial_focus(Focus::Primary)
                .initial_focus_ring(true)
        }
    };
    let mut built = built
        .open(restore.open)
        // Return presses the focused button only: nothing is the default.
        .default_button(false)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    if let Some(view) = shell::view_focus(app) {
        built = built.return_focus(view);
    }
    built.build(&app.look, frame.layer);
}

/// The dialog is open: the window's commands wait.
pub(super) fn holds(app: &App) -> bool {
    app.trash.restore.open
}

/// The key prefix of an open restore confirmation dialog, for Left/Right button focus.
pub(super) fn confirm_key(app: &App) -> Option<String> {
    let restore = &app.trash.restore;
    let dialog = restore.dialog.as_ref().filter(|_| restore.open)?;
    matches!(dialog.phase, Phase::Confirm { .. }).then(|| dialog_key(dialog.generation))
}

#[cfg(test)]
pub(super) fn shown(app: &App) -> Option<(bool, &'static str)> {
    let dialog = app.trash.restore.dialog.as_ref()?;
    let phase = match dialog.phase {
        Phase::Finding => "finding",
        Phase::Confirm { .. } => "confirm",
    };
    Some((app.trash.restore.open, phase))
}

#[cfg(test)]
mod tests;
