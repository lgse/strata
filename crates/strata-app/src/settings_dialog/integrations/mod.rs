// SPDX-License-Identifier: MIT

mod installed;
mod library;
mod list;
mod probe;
mod requirements;
#[cfg(test)]
mod tests;
mod toolbar;
mod view;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use rune::{Pixels, Tx};
use strata_core::{i18n::tr, model::Location};
use strata_desktop::services::{
    extras::integrations as extras,
    integration_catalog::{self, Category, Entry, Installation, RequirementResult, Status},
    package_manager::PackageManager,
};
use strata_fs::services::file_providers;

pub(in crate::settings_dialog) use installed::{ConfirmButtonSpec, confirm_button};
pub(in crate::settings_dialog) use view::{IconLabelButton, build, icon_label_button, note_text};

use crate::{
    App,
    settings_dialog::{
        install_command::{self, COPY_FEEDBACK_SECS},
        step_aside,
    },
    slots::Later,
};

pub(super) type Checker = Arc<dyn Fn(&Entry) -> Vec<RequirementResult> + Send + Sync>;
pub(super) type CatalogLoader = Arc<dyn Fn() -> Vec<Entry> + Send + Sync>;
pub(super) type ManagerDetector = Arc<dyn Fn() -> Option<PackageManager> + Send + Sync>;
pub(super) type ReloadHook = Rc<dyn Fn(&mut App)>;
pub(super) type OpenFolderHook = Rc<dyn Fn(&mut App, PathBuf)>;
pub(super) type CommandKey = (String, usize);

pub(super) struct Source {
    pub(super) catalog: CatalogLoader,
    pub(super) root: Option<PathBuf>,
    pub(super) check: Checker,
    pub(super) detect_manager: ManagerDetector,
    pub(super) reload: Option<ReloadHook>,
    pub(super) open_folder: Option<OpenFolderHook>,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            catalog: Arc::new(integration_catalog::catalog),
            root: file_providers::config_root(),
            check: Arc::new(integration_catalog::check_requirements),
            detect_manager: Arc::new(PackageManager::detect),
            reload: None,
            open_folder: None,
        }
    }
}

pub(super) struct CatalogRow {
    pub(super) entry: Entry,
    pub(super) status: Status,
    pub(super) enabled: bool,
    pub(super) logo: Option<Pixels>,
    /// Set for one installed from the community list, which the bundled catalog lacks.
    pub(super) extra: Option<ExtraRow>,
}

pub(super) struct ExtraRow {
    /// Which version of the files is installed.
    pub(super) fingerprint: String,
    pub(super) has_previous: bool,
}

pub(super) struct ManualRow {
    pub(super) installation: Installation,
    pub(super) logo: Option<Pixels>,
}

pub(super) const REFRESH_KEY: &str = "integrations-refresh";

pub(super) fn enabled_key(id: &str) -> String {
    format!("integration-{id}-enabled")
}

pub(super) fn install_key(id: &str) -> String {
    format!("integration-{id}-install")
}

pub(in crate::settings_dialog) fn update_key(id: &str) -> String {
    format!("integration-{id}-update")
}

pub(super) fn remove_key(id: &str) -> String {
    format!("integration-{id}-remove")
}

pub(super) fn restore_key(id: &str) -> String {
    format!("integration-{id}-restore")
}

pub(super) fn cancel_key(id: &str) -> String {
    format!("integration-{id}-cancel")
}

pub(super) fn confirm_key(id: &str) -> String {
    format!("integration-{id}-confirm")
}

fn focus_ring(tx: &Tx) -> bool {
    tx.focus_visible() || tx.by_keys()
}

#[derive(Clone)]
pub(super) enum ConfirmAction {
    Replace(UpdateFrom),
    Restore,
    Remove,
}

#[derive(Clone)]
pub(super) enum UpdateFrom {
    Bundled(Box<Entry>),
    /// The community list, whose files are downloaded first.
    Extras {
        id: String,
    },
}

impl UpdateFrom {
    fn id(&self) -> &str {
        match self {
            Self::Bundled(entry) => &entry.id,
            Self::Extras { id } => id,
        }
    }
}

#[derive(Clone)]
pub(super) struct PendingConfirm {
    pub(super) action: ConfirmAction,
    pub(super) question: &'static str,
    pub(super) accept_label: &'static str,
    pub(super) accessible: String,
}

#[derive(Clone)]
pub(super) enum MutationOutcomeFocus {
    RowEnabled { id: String, on_error: String },
    AfterRemove { id: String, index: Option<usize> },
}

impl MutationOutcomeFocus {
    pub(super) fn id(&self) -> &str {
        match self {
            Self::RowEnabled { id, .. } | Self::AfterRemove { id, .. } => id,
        }
    }

    pub(super) fn error_key(&self) -> String {
        match self {
            Self::RowEnabled { on_error, .. } => on_error.clone(),
            Self::AfterRemove { id, .. } => remove_key(id),
        }
    }
}

#[derive(Clone)]
pub(super) struct MutationFocus {
    pub(super) target: MutationOutcomeFocus,
    pub(super) ring: bool,
}

#[derive(Clone)]
pub(super) struct PendingFocus {
    pub(super) token: u64,
    pub(super) target: MutationOutcomeFocus,
    pub(super) ring: bool,
    pub(super) await_scan: Option<u64>,
}

pub(super) struct UpdateRequest {
    pub(super) from: UpdateFrom,
    pub(super) name: String,
    pub(super) modified: bool,
}

pub(super) struct RestoreRequest {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) modified: bool,
}

pub(super) struct RemoveRequest {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) question: Option<&'static str>,
}

pub(in crate::settings_dialog) struct IntegrationsState {
    pub(super) later: Later<App>,
    pub(super) source: Source,
    pub(super) scan_generation: u64,
    pub(super) active_scan: Arc<AtomicU64>,
    pub(super) session_generation: u64,
    next_mutation: u64,
    needs_scan: bool,
    pub(super) loaded: bool,
    pub(super) rows: Vec<CatalogRow>,
    pub(super) manual: Vec<ManualRow>,
    pub(super) manager: Option<PackageManager>,
    pub(super) library: library::LibraryState,
    /// The rows that are open.
    pub(super) expanded: HashSet<String>,
    pub(super) requirements: HashMap<String, Vec<RequirementResult>>,
    pub(super) busy: HashMap<String, u64>,
    pub(super) confirmations: HashMap<String, PendingConfirm>,
    pub(super) row_messages: HashMap<String, String>,
    pub(super) copied_command: Option<(CommandKey, f64)>,
    pub(super) terminal_status: HashMap<CommandKey, Result<String, String>>,
    pub(super) pending_focus: Option<PendingFocus>,
}

impl IntegrationsState {
    pub(in crate::settings_dialog) fn new(later: Later<App>) -> Self {
        Self {
            later,
            source: Source::default(),
            scan_generation: 0,
            active_scan: Arc::new(AtomicU64::new(0)),
            session_generation: 0,
            next_mutation: 0,
            needs_scan: false,
            loaded: false,
            rows: Vec::new(),
            manual: Vec::new(),
            manager: None,
            library: library::LibraryState::default(),
            expanded: HashSet::new(),
            requirements: HashMap::new(),
            busy: HashMap::new(),
            confirmations: HashMap::new(),
            row_messages: HashMap::new(),
            copied_command: None,
            terminal_status: HashMap::new(),
            pending_focus: None,
        }
    }

    pub(in crate::settings_dialog) fn mark_needs_scan(&mut self) {
        self.needs_scan = true;
    }

    pub(in crate::settings_dialog) fn clear_pending_focus(&mut self) {
        self.pending_focus = None;
    }

    /// Discards in-flight probe/scan completions and clears transient row state when Settings closes.
    pub(in crate::settings_dialog) fn closed(&mut self) {
        self.scan_generation = self.scan_generation.saturating_add(1);
        self.active_scan
            .store(self.scan_generation, Ordering::Release);
        self.session_generation = self.session_generation.saturating_add(1);
        self.needs_scan = false;
        self.library = library::LibraryState::default();
        self.expanded.clear();
        self.busy.clear();
        self.confirmations.clear();
        self.row_messages.clear();
        self.copied_command = None;
        self.terminal_status.clear();
        self.pending_focus = None;
    }

    pub(in crate::settings_dialog) fn has_focused_field(&self) -> bool {
        self.library.query.focused
    }

    /// Whether an integration with this id is installed or bundled.
    pub(in crate::settings_dialog) fn has(&self, id: &str) -> bool {
        self.rows.iter().any(|row| row.entry.id == id)
            || self.manual.iter().any(|row| row.installation.id == id)
    }

    pub(super) fn next_scan_generation(&mut self) -> u64 {
        self.scan_generation = self.scan_generation.saturating_add(1);
        self.active_scan
            .store(self.scan_generation, Ordering::Release);
        self.scan_generation
    }

    pub(super) fn next_mutation_token(&mut self) -> u64 {
        self.next_mutation = self.next_mutation.saturating_add(1);
        self.next_mutation
    }
}

pub(in crate::settings_dialog) fn ensure_scanned(app: &mut App) {
    if !app.settings_dialog.integrations.needs_scan {
        return;
    }
    app.settings_dialog.integrations.needs_scan = false;
    probe::start_scan(app);
}

pub(in crate::settings_dialog) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let state = &mut app.settings_dialog.integrations;
    let Some((_, until)) = state.copied_command.as_ref() else {
        return false;
    };
    if clock >= *until {
        state.copied_command = None;
        return true;
    }
    tx.wake_after(Duration::from_secs_f64(*until - clock));
    false
}

pub(super) fn refresh(app: &mut App) {
    let _ = reload_providers(app);
    let state = &mut app.settings_dialog.integrations;
    state.session_generation = state.session_generation.saturating_add(1);
    state.requirements.clear();
    state.terminal_status.clear();
    state.row_messages.clear();
    state.confirmations.clear();
    state.copied_command = None;
    state.pending_focus = None;
    probe::start_scan(app);
}

pub(super) fn open_folder(app: &mut App) {
    let Some(root) = app.settings_dialog.integrations.source.root.clone() else {
        return;
    };
    if let Some(hook) = app.settings_dialog.integrations.source.open_folder.clone() {
        hook(app, root);
        return;
    }
    super::close_settings(app);
    app.open(Location::local(root));
}

pub(super) fn select_category(app: &mut App, category: Option<Category>) {
    let state = &mut app.settings_dialog.integrations;
    state.library.category = category;
    state.pending_focus = None;
}

/// Opens the row of `id`, or closes it.
pub(super) fn toggle_row(app: &mut App, id: &str) {
    let expanded = &mut app.settings_dialog.integrations.expanded;
    if !expanded.remove(id) {
        expanded.insert(id.to_owned());
    }
}

pub(super) fn copy_command(app: &mut App, key: CommandKey, command: &str, tx: &mut Tx) {
    app.settings_dialog.integrations.copied_command = Some((key, tx.clock() + COPY_FEEDBACK_SECS));
    app.clipboard.write_text(command);
    tx.wake_after(Duration::from_secs_f64(COPY_FEEDBACK_SECS));
}

pub(super) fn run_command(app: &mut App, key: CommandKey, command: &str) {
    let state = &app.settings_dialog.integrations;
    let session = state.session_generation;
    let weak = state.later.downgrade();
    let finished = tr("The command opened in your terminal. Select Refresh when it finishes.");
    let preferred = crate::terminal::preference_snapshot(app);
    install_command::run_in_terminal(weak, command, preferred, move |app, outcome| {
        if !app.settings_dialog.is_open() {
            return false;
        }
        let state = &mut app.settings_dialog.integrations;
        if state.session_generation != session {
            return false;
        }
        state
            .terminal_status
            .insert(key, outcome.map(|()| finished));
        true
    });
}

pub(super) fn install_entry(app: &mut App, entry: Entry, tx: &mut Tx) {
    let on_error = install_key(&entry.id);
    install_or_update(app, entry, on_error, tx);
}

fn update_entry(app: &mut App, from: UpdateFrom, tx: &mut Tx) {
    match from {
        UpdateFrom::Bundled(entry) => {
            let on_error = update_key(&entry.id);
            install_or_update(app, *entry, on_error, tx);
        }
        UpdateFrom::Extras { id } => super::extras::update_integration(app, &id, tx),
    }
}

fn install_or_update(app: &mut App, entry: Entry, on_error: String, tx: &mut Tx) {
    let id = entry.id.clone();
    change(app, (id, on_error), tx, move |root| {
        integration_catalog::install(&entry, root).map(|_| ())
    });
}

/// Runs `work` on the provider folder off the UI thread, then loads the providers again.
/// `on_error` is the control that gets the keyboard back if it fails.
pub(in crate::settings_dialog) fn change(
    app: &mut App,
    (id, on_error): (String, String),
    tx: &mut Tx,
    work: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
) {
    let Some(root) = app.settings_dialog.integrations.source.root.clone() else {
        app.settings_dialog
            .integrations
            .row_messages
            .insert(id, tr("No configuration folder is available."));
        return;
    };
    let focus = MutationFocus {
        target: MutationOutcomeFocus::RowEnabled {
            id: id.clone(),
            on_error,
        },
        ring: step_aside(app, tx),
    };
    probe::run_mutation(app, id, Some(focus), move || work(&root));
}

pub(super) fn set_enabled(app: &mut App, id: String, enabled: bool, tx: &mut Tx) {
    let Some(root) = app.settings_dialog.integrations.source.root.clone() else {
        return;
    };
    let target = id.clone();
    let focus = MutationFocus {
        target: MutationOutcomeFocus::RowEnabled {
            on_error: enabled_key(&id),
            id: id.clone(),
        },
        ring: step_aside(app, tx),
    };
    probe::run_mutation(app, id, Some(focus), move || {
        integration_catalog::set_enabled(&root, &target, enabled)
    });
}

pub(super) fn request_update(app: &mut App, req: UpdateRequest, tx: &mut Tx) {
    if !req.modified {
        update_entry(app, req.from, tx);
        return;
    }
    let id = req.from.id().to_owned();
    let question = match req.from {
        UpdateFrom::Bundled(_) => {
            "The installed copy has local changes. Updating replaces them with the bundled files."
        }
        UpdateFrom::Extras { .. } => {
            "The installed copy has local changes. Updating replaces them."
        }
    };
    let state = &mut app.settings_dialog.integrations;
    state.pending_focus = None;
    state.confirmations.insert(
        id.clone(),
        PendingConfirm {
            action: ConfirmAction::Replace(req.from),
            question,
            accept_label: "Replace",
            accessible: rust_i18n::t!("Confirm replacing %{name}", name = req.name).into_owned(),
        },
    );
    tx.focus_when_shown(cancel_key(&id), focus_ring(tx));
}

/// Going back writes the kept files over the installed ones, so edits are asked about first.
pub(super) fn request_restore(app: &mut App, req: RestoreRequest, tx: &mut Tx) {
    if !req.modified {
        restore_entry(app, &req.id, tx);
        return;
    }
    let state = &mut app.settings_dialog.integrations;
    state.pending_focus = None;
    state.confirmations.insert(
        req.id.clone(),
        PendingConfirm {
            action: ConfirmAction::Restore,
            question: "The installed copy has local changes. Going back to the previous version replaces them.",
            accept_label: "Replace",
            accessible: rust_i18n::t!("Confirm replacing %{name}", name = req.name).into_owned(),
        },
    );
    tx.focus_when_shown(cancel_key(&req.id), focus_ring(tx));
}

pub(super) fn request_remove(app: &mut App, req: RemoveRequest, tx: &mut Tx) {
    let Some(question) = req.question else {
        remove_entry(app, req.id, tx);
        return;
    };
    let id = req.id;
    let state = &mut app.settings_dialog.integrations;
    state.pending_focus = None;
    state.confirmations.insert(
        id.clone(),
        PendingConfirm {
            action: ConfirmAction::Remove,
            question,
            accept_label: "Remove",
            accessible: rust_i18n::t!("Confirm removing %{name}", name = req.name).into_owned(),
        },
    );
    tx.focus_when_shown(cancel_key(&id), focus_ring(tx));
}

pub(super) fn cancel_confirm(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(confirm) = app.settings_dialog.integrations.confirmations.remove(id) else {
        return;
    };
    let return_key = match confirm.action {
        ConfirmAction::Replace(_) => update_key(id),
        ConfirmAction::Restore => restore_key(id),
        ConfirmAction::Remove => remove_key(id),
    };
    tx.focus_when_shown(return_key, focus_ring(tx));
}

pub(super) fn accept_confirm(app: &mut App, id: String, tx: &mut Tx) {
    let Some(confirm) = app.settings_dialog.integrations.confirmations.remove(&id) else {
        return;
    };
    match confirm.action {
        ConfirmAction::Replace(from) => update_entry(app, from, tx),
        ConfirmAction::Restore => restore_entry(app, &id, tx),
        ConfirmAction::Remove => remove_entry(app, id, tx),
    }
}

fn remove_entry(app: &mut App, id: String, tx: &mut Tx) {
    let Some(root) = app.settings_dialog.integrations.source.root.clone() else {
        return;
    };
    let index = library::position(app, &id);
    let target = id.clone();
    let focus = MutationFocus {
        target: MutationOutcomeFocus::AfterRemove {
            id: id.clone(),
            index,
        },
        ring: step_aside(app, tx),
    };
    probe::run_mutation(app, id, Some(focus), move || extras::remove(&root, &target));
}

/// Goes back to the version the last update replaced.
fn restore_entry(app: &mut App, id: &str, tx: &mut Tx) {
    let target = id.to_owned();
    change(app, (id.to_owned(), restore_key(id)), tx, move |root| {
        extras::restore_previous(root, &target)
    });
}

pub(super) fn reload_providers(app: &mut App) -> bool {
    if let Some(hook) = app.settings_dialog.integrations.source.reload.clone() {
        hook(app);
        false
    } else {
        crate::file_providers::reload(app)
    }
}
