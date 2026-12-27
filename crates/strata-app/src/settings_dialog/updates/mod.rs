// SPDX-License-Identifier: MIT

//! Live update checks, channel/auto-update wiring, and in-place install flow.

mod coordinator;
pub(in crate::settings_dialog) mod dialog;
mod install;
mod messages;
mod release_notes;
mod release_picker;
pub(in crate::settings_dialog) mod restart;
#[cfg(test)]
mod tests;
mod view;

use std::{
    sync::mpsc::{Receiver, TryRecvError},
    time::Duration,
};

use rune::Tx;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::{RELEASE_TAG, build_kind, installed_version, updater_enabled},
    services::{
        BuildKind, Channel, InstallCancel, InstallRequest, InstallSource, ManagedInstall,
        ReleaseMetadata, ReleaseNotes, UpdateCheck, UpdateInstall, UpdateMethod, check_for_updates,
    },
    settings::Preferences,
};
use strata_fs::services::UNEXPECTED_SYSTEM_ERROR;

pub(crate) use coordinator::{
    AvailableUpdate, available_update, register_window, schedule_startup_check, shutdown,
};
pub(in crate::settings_dialog) use coordinator::{for_each_window, qa_mode_active};
pub(in crate::settings_dialog) use release_picker::close_open_popover as close_release_picker;
pub(crate) use restart::schedule_rollback_cleanup;
pub(in crate::settings_dialog) use view::build;

use crate::{
    App,
    settings_dialog::{close_settings, extras, step_aside},
    shell,
};
use install::{
    InstallLock, InstallProgressState, aur_update_action_label, launch_managed_update,
    restart_after_install, spawn_install,
};
use messages::{effective_update_channel, offer_still_eligible, show_release_channel};

const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[cfg(test)]
type CheckHook = std::rc::Rc<
    dyn Fn(Channel, strata_desktop::services::Version, UpdateMethod, bool) -> Receiver<UpdateCheck>,
>;
#[cfg(test)]
type InstallHook = std::rc::Rc<dyn Fn(InstallRequest, InstallCancel) -> Receiver<UpdateInstall>>;
#[cfg(test)]
type RestartHook = std::rc::Rc<dyn Fn()>;
#[cfg(test)]
type OpenUriHook = std::rc::Rc<dyn Fn(&str)>;
#[cfg(test)]
type ManagedLaunchHook = std::rc::Rc<dyn Fn(UpdateMethod) -> Result<String, String>>;
#[cfg(test)]
type ManagedLaunchAsyncHook =
    std::rc::Rc<dyn Fn(UpdateMethod, Box<dyn FnOnce(Result<String, String>)>)>;
#[cfg(test)]
type ReleaseNotesHook = std::rc::Rc<dyn Fn(&'static str) -> Receiver<ReleaseNotes>>;

pub(super) enum CurrentNotesFailure {
    WithDetail(String),
    Disconnected,
}

pub(super) enum CurrentNotesState {
    Idle,
    Loading {
        receiver: Receiver<ReleaseNotes>,
        generation: u64,
    },
    Loaded(Box<ReleaseMetadata>),
    Unavailable {
        url: String,
    },
    Failed {
        failure: CurrentNotesFailure,
        url: Option<String>,
    },
}

enum UpdatePhase {
    Idle,
    ResolvingMethod {
        generation: u64,
        force: bool,
    },
    Checking {
        receiver: Receiver<UpdateCheck>,
        channel: Channel,
        method: UpdateMethod,
        generation: u64,
    },
    UpToDate,
    Available {
        release: Box<ReleaseMetadata>,
        install: InstallRequest,
        method: UpdateMethod,
        returns_to_stable: bool,
        managed_status: Option<String>,
        managed_launching: bool,
        install_busy: bool,
    },
    Installing {
        receiver: Receiver<UpdateInstall>,
        cancel: InstallCancel,
        returns_to_stable: bool,
        progress: InstallProgressState,
        cancelling: bool,
        finalizing: bool,
        _lock: InstallLock,
    },
    Installed {
        returns_to_stable: bool,
    },
    InstallCancelled,
    InstallFailed {
        message: Option<String>,
    },
    CheckFailed {
        message: String,
    },
}

pub(super) struct UpdatesState {
    phase: UpdatePhase,
    generation: u64,
    method: Option<UpdateMethod>,
    detecting_method: bool,
    synced_revision: u64,
    observed_prefs: (bool, Channel),
    current_notes: CurrentNotesState,
    current_notes_expanded: bool,
    current_notes_generation: u64,
    release_picker: release_picker::ReleasePickerState,
    dialog: dialog::UpdateDialogState,
    #[cfg(test)]
    pub(super) check_hook: Option<CheckHook>,
    #[cfg(test)]
    pub(super) install_hook: Option<InstallHook>,
    #[cfg(test)]
    pub(super) restart_hook: Option<RestartHook>,
    #[cfg(test)]
    pub(super) open_uri_hook: Option<OpenUriHook>,
    #[cfg(test)]
    pub(super) managed_launch_hook: Option<ManagedLaunchHook>,
    #[cfg(test)]
    pub(super) managed_launch_async_hook: Option<ManagedLaunchAsyncHook>,
    #[cfg(test)]
    pub(super) managed_override: Option<Option<ManagedInstall>>,
    #[cfg(test)]
    pub(super) release_notes_hook: Option<ReleaseNotesHook>,
}

impl UpdatesState {
    pub(super) fn new(prefs: &Preferences) -> Self {
        let observed = (prefs.check_for_updates, prefs.release_channel());
        coordinator::seed_observed_preferences(observed);
        Self {
            phase: UpdatePhase::Idle,
            generation: 0,
            method: coordinator::cached_method(),
            detecting_method: false,
            synced_revision: 0,
            observed_prefs: observed,
            current_notes: CurrentNotesState::Idle,
            current_notes_expanded: false,
            current_notes_generation: 0,
            release_picker: release_picker::ReleasePickerState::new(),
            dialog: dialog::UpdateDialogState::default(),
            #[cfg(test)]
            check_hook: None,
            #[cfg(test)]
            install_hook: None,
            #[cfg(test)]
            restart_hook: None,
            #[cfg(test)]
            open_uri_hook: None,
            #[cfg(test)]
            managed_launch_hook: None,
            #[cfg(test)]
            managed_launch_async_hook: None,
            #[cfg(test)]
            managed_override: None,
            #[cfg(test)]
            release_notes_hook: None,
        }
    }

    pub(super) fn effective_method(&self) -> UpdateMethod {
        self.method.unwrap_or(UpdateMethod::InPlace)
    }

    #[cfg(test)]
    pub(in crate::settings_dialog) fn set_test_install(
        &mut self,
        method: UpdateMethod,
        managed: Option<ManagedInstall>,
    ) {
        self.method = Some(method);
        self.managed_override = Some(managed);
    }

    pub(super) fn managed(&self) -> Option<&ManagedInstall> {
        #[cfg(test)]
        if let Some(override_val) = &self.managed_override {
            return override_val.as_ref();
        }
        InstallSource::detect().managed()
    }

    pub(super) fn is_installing(&self) -> bool {
        matches!(self.phase, UpdatePhase::Installing { .. })
    }

    pub(in crate::settings_dialog) fn dialog_open(&self) -> bool {
        self.dialog.is_open()
    }

    pub(in crate::settings_dialog) fn release_picker_open(&self) -> bool {
        self.release_picker.is_open()
    }

    pub(in crate::settings_dialog) fn close_release_picker(&mut self) {
        self.release_picker.close();
    }

    pub(in crate::settings_dialog) fn release_picker_bar(&self) {
        self.release_picker.release_bar();
    }

    pub(super) fn has_release_channel(&self) -> bool {
        updater_enabled() && show_release_channel(self.method, self.managed())
    }

    pub(super) fn has_release_picker(&self) -> bool {
        updater_enabled() && self.managed().is_none() && self.method == Some(UpdateMethod::InPlace)
    }

    pub(super) fn has_release_notes(&self) -> bool {
        true
    }

    fn is_install_underway(&self) -> bool {
        matches!(
            self.phase,
            UpdatePhase::Installing { .. } | UpdatePhase::Installed { .. }
        )
    }

    fn is_polling(&self) -> bool {
        matches!(
            self.phase,
            UpdatePhase::Checking { .. } | UpdatePhase::Installing { .. }
        ) || matches!(self.current_notes, CurrentNotesState::Loading { .. })
            || self.release_picker.is_polling()
    }

    pub(super) fn closed(&mut self) {
        if let UpdatePhase::ResolvingMethod { generation, .. }
        | UpdatePhase::Checking { generation, .. } = self.phase
        {
            coordinator::cancel_row_check(generation);
            self.generation = self.generation.saturating_add(1);
            self.phase = UpdatePhase::Idle;
        }
        self.current_notes_expanded = false;
        if matches!(
            self.current_notes,
            CurrentNotesState::Loading { .. }
                | CurrentNotesState::Unavailable { .. }
                | CurrentNotesState::Failed { .. }
        ) {
            self.current_notes_generation = self.current_notes_generation.saturating_add(1);
            self.current_notes = CurrentNotesState::Idle;
        }
        self.release_picker.closed();
    }
}

impl Drop for UpdatesState {
    fn drop(&mut self) {
        self.closed();
    }
}

pub(super) fn ensure_method_detected(app: &mut App) {
    let state = &mut app.settings_dialog.updates;
    if state.method.is_some() || state.detecting_method {
        return;
    }
    if let Some(cached) = coordinator::cached_method() {
        state.method = Some(cached);
        if matches!(state.phase, UpdatePhase::ResolvingMethod { .. }) {
            let later = app.settings_dialog.later.clone();
            later.then(move |app, tx| on_method_detected(app, cached, tx));
            crate::host::queues::wake_pending();
        }
        return;
    }
    state.detecting_method = true;
    let weak = app.settings_dialog.later.downgrade();
    coordinator::resolve_update_method_async(move |method| {
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(move |app, tx| on_method_detected(app, method, tx));
        crate::host::queues::wake_pending();
    });
}

fn on_method_detected(app: &mut App, method: UpdateMethod, tx: &mut Tx) -> bool {
    let state = &mut app.settings_dialog.updates;
    state.detecting_method = false;
    let resolved = *state.method.get_or_insert(method);
    let UpdatePhase::ResolvingMethod { generation, force } = state.phase else {
        return true;
    };
    if coordinator::is_superseded(generation) {
        state.phase = UpdatePhase::Idle;
        return true;
    }
    let (check_for_updates_on, selected) = shell::live_update_preferences(app);
    app.settings_dialog.updates.observed_prefs = (check_for_updates_on, selected);
    spawn_row_check(
        app,
        RowCheckSpec {
            selected,
            method: resolved,
            force,
            generation,
        },
        tx,
    );
    true
}

pub(super) fn on_updates_page_shown(app: &mut App) {
    sync_observed_preferences(app);
    sync_from_coordinator(app);
    ensure_method_detected(app);
    coordinator::maybe_run_due_check(app);
}

pub(super) fn sync_observed_preferences(app: &mut App) -> bool {
    let current = shell::live_update_preferences(app);
    let previous = app.settings_dialog.updates.observed_prefs;
    app.settings_dialog.updates.observed_prefs = current;
    let withdrawn = dialog::sync_channel_eligibility(app);
    let transition = coordinator::observe_preferences(current);
    if previous.1 != current.1 {
        release_picker::on_channel_changed(app, current.1, None);
    }
    if matches!(transition, coordinator::ObservedTransition::AutoDisabled) {
        reset_if_not_installing(&mut app.settings_dialog.updates);
        return true;
    }
    if previous.1 != current.1 {
        reset_if_channel_mismatched(&mut app.settings_dialog.updates, current.1);
    }
    withdrawn
        || !matches!(transition, coordinator::ObservedTransition::Unchanged)
        || current != previous
}

fn reset_if_not_installing(state: &mut UpdatesState) {
    if !state.is_install_underway() {
        state.generation = state.generation.saturating_add(1);
        state.phase = UpdatePhase::Idle;
        state.synced_revision = coordinator::revision();
    }
}

fn reset_if_channel_mismatched(state: &mut UpdatesState, channel: Channel) {
    if state.is_install_underway() {
        return;
    }
    let keep = match &state.phase {
        UpdatePhase::Idle => true,
        UpdatePhase::ResolvingMethod { generation, .. } => !coordinator::is_superseded(*generation),
        UpdatePhase::Checking {
            channel: active,
            method,
            ..
        } => *active == effective_update_channel(channel, *method),
        _ => false,
    };
    if !keep {
        state.generation = state.generation.saturating_add(1);
        state.phase = UpdatePhase::Idle;
    }
}

pub(super) fn sync_from_coordinator(app: &mut App) -> bool {
    let withdrawn = dialog::sync_channel_eligibility(app);
    let rev = coordinator::revision();
    let selected = shell::live_update_preferences(app).1;
    let state = &mut app.settings_dialog.updates;
    if state.synced_revision == rev {
        return withdrawn;
    }
    let checking_active = match &state.phase {
        UpdatePhase::Checking { .. } => true,
        UpdatePhase::ResolvingMethod { generation, .. } => !coordinator::is_superseded(*generation),
        _ => false,
    };
    if state.is_install_underway() || checking_active {
        return withdrawn;
    }
    state.synced_revision = rev;
    apply_coordinator_snapshot(state, selected, coordinator::current()) || withdrawn
}

fn apply_coordinator_snapshot(
    state: &mut UpdatesState,
    selected: Channel,
    check: Option<coordinator::CompletedCheck>,
) -> bool {
    let Some(check) = check else {
        let had_phase = !matches!(state.phase, UpdatePhase::Idle);
        state.phase = UpdatePhase::Idle;
        return had_phase;
    };
    let method = *state.method.get_or_insert(check.method);
    let matches_view =
        check.method == method && check.channel == effective_update_channel(selected, check.method);
    if !matches_view {
        return false;
    }
    state.phase = phase_from_check(check.channel, check.method, check.result);
    true
}

pub(super) fn poll_background(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = sync_observed_preferences(app);
    changed |= sync_from_coordinator(app);
    changed |= dialog::poll(app, tx);
    if app.settings_dialog.updates.is_installing() {
        changed |= poll(app, tx);
    }
    changed
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = sync_observed_preferences(app);
    changed |= sync_from_coordinator(app);
    changed |= match &app.settings_dialog.updates.phase {
        UpdatePhase::ResolvingMethod { generation, .. } => {
            if coordinator::is_superseded(*generation) {
                app.settings_dialog.updates.phase = UpdatePhase::Idle;
                true
            } else {
                false
            }
        }
        UpdatePhase::Checking { .. } => poll_check(&mut app.settings_dialog.updates),
        UpdatePhase::Installing { .. } => poll_install(app, tx),
        _ => false,
    };
    changed |= poll_current_notes(&mut app.settings_dialog.updates);
    changed |= release_picker::poll(app, tx);
    changed |= dialog::poll(app, tx);
    changed |= sync_from_coordinator(app);
    if app.settings_dialog.updates.is_polling() || app.settings_dialog.updates.dialog.is_polling() {
        tx.wake_after(POLL_INTERVAL);
    }
    changed
}

fn phase_from_check(channel: Channel, method: UpdateMethod, result: UpdateCheck) -> UpdatePhase {
    match result {
        UpdateCheck::UpToDate => UpdatePhase::UpToDate,
        UpdateCheck::Available {
            mut release,
            install,
        } => {
            release_notes::resolve_note_blocks(&mut release);
            let returns_to_stable = channel == Channel::Stable
                && build_kind() != BuildKind::Stable
                && release.kind == BuildKind::Stable;
            UpdatePhase::Available {
                release: Box::new(release),
                install,
                method,
                returns_to_stable,
                managed_status: None,
                managed_launching: false,
                install_busy: false,
            }
        }
        UpdateCheck::Failed(message) => UpdatePhase::CheckFailed { message },
    }
}

pub(super) fn on_toggle_current_notes(app: &mut App, tx: &mut Tx) {
    let state = &mut app.settings_dialog.updates;
    state.current_notes_expanded = !state.current_notes_expanded;
    if state.current_notes_expanded
        && matches!(
            state.current_notes,
            CurrentNotesState::Idle | CurrentNotesState::Failed { .. }
        )
    {
        start_current_notes_fetch(state, tx);
    }
}

fn start_current_notes_fetch(state: &mut UpdatesState, tx: &mut Tx) {
    state.current_notes_generation = state.current_notes_generation.saturating_add(1);
    let generation = state.current_notes_generation;
    let receiver = spawn_release_notes(state, RELEASE_TAG);
    state.current_notes = CurrentNotesState::Loading {
        receiver,
        generation,
    };
    tx.wake_after(POLL_INTERVAL);
}

fn spawn_release_notes(state: &UpdatesState, tag: &'static str) -> Receiver<ReleaseNotes> {
    #[cfg(test)]
    if let Some(hook) = &state.release_notes_hook {
        return hook(tag);
    }
    #[cfg(test)]
    {
        let _ = state;
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(ReleaseNotes::Unavailable {
            url: format!("https://github.com/lgse/strata/releases/tag/{tag}"),
        });
        rx
    }
    #[cfg(not(test))]
    {
        let _ = state;
        strata_desktop::services::fetch_release_notes(tag)
    }
}

fn poll_current_notes(state: &mut UpdatesState) -> bool {
    let CurrentNotesState::Loading {
        receiver,
        generation,
    } = &state.current_notes
    else {
        return false;
    };
    let generation = *generation;
    if generation != state.current_notes_generation {
        state.current_notes = CurrentNotesState::Idle;
        return true;
    }
    match receiver.try_recv() {
        Ok(ReleaseNotes::Found(mut release)) => {
            release_notes::resolve_note_blocks(&mut release);
            state.current_notes = CurrentNotesState::Loaded(Box::new(release));
            true
        }
        Ok(ReleaseNotes::Unavailable { url }) => {
            state.current_notes = CurrentNotesState::Unavailable { url };
            true
        }
        Ok(ReleaseNotes::Failed { message, url }) => {
            state.current_notes = CurrentNotesState::Failed {
                failure: CurrentNotesFailure::WithDetail(message),
                url: Some(url),
            };
            true
        }
        Err(TryRecvError::Empty) => false,
        Err(TryRecvError::Disconnected) => {
            state.current_notes = CurrentNotesState::Failed {
                failure: CurrentNotesFailure::Disconnected,
                url: None,
            };
            true
        }
    }
}

fn poll_check(state: &mut UpdatesState) -> bool {
    let UpdatePhase::Checking {
        receiver,
        channel,
        method,
        generation,
    } = &state.phase
    else {
        return false;
    };
    let (channel, method, generation) = (*channel, *method, *generation);
    if coordinator::is_superseded(generation) {
        state.phase = UpdatePhase::Idle;
        return true;
    }
    match receiver.try_recv() {
        Ok(result) => {
            coordinator::complete_row_check(channel, method, result.clone(), generation);
            state.synced_revision = coordinator::revision();
            state.phase = phase_from_check(channel, method, result);
            true
        }
        Err(TryRecvError::Empty) => false,
        Err(TryRecvError::Disconnected) => {
            coordinator::abandon_row_check(channel, method, generation);
            state.synced_revision = coordinator::revision();
            state.phase = UpdatePhase::CheckFailed {
                message: tr(UNEXPECTED_SYSTEM_ERROR),
            };
            true
        }
    }
}

fn poll_install(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    let mut installed = false;
    loop {
        let state = &mut app.settings_dialog.updates;
        let next = {
            let UpdatePhase::Installing { receiver, .. } = &state.phase else {
                break;
            };
            receiver.try_recv()
        };
        match next {
            Ok(event) => {
                changed = true;
                installed = matches!(event, UpdateInstall::Installed);
                if apply_install_event(state, event) {
                    break;
                }
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                state.phase = UpdatePhase::InstallFailed { message: None };
                changed = true;
                break;
            }
        }
    }
    if installed {
        restart_after_install(app, tx);
    }
    changed
}

/// Returns `true` if `event` transitioned `state` into a terminal phase.
fn apply_install_event(state: &mut UpdatesState, event: UpdateInstall) -> bool {
    let UpdatePhase::Installing {
        returns_to_stable,
        progress,
        finalizing,
        ..
    } = &mut state.phase
    else {
        return true;
    };
    let returns_to_stable = *returns_to_stable;
    match event {
        UpdateInstall::Downloading { downloaded, total } => {
            progress.apply_downloading(downloaded, total);
            false
        }
        UpdateInstall::Verifying => {
            progress.status = tr("Verifying update…");
            false
        }
        UpdateInstall::Installing => {
            progress.fraction = Some(1.0);
            progress.status = tr("Installing update…");
            false
        }
        UpdateInstall::Finalizing => {
            progress.fraction = Some(1.0);
            progress.status = tr(install::FINALIZING_STATUS);
            *finalizing = true;
            false
        }
        UpdateInstall::Installed => {
            state.phase = UpdatePhase::Installed { returns_to_stable };
            true
        }
        UpdateInstall::Cancelled => {
            state.phase = UpdatePhase::InstallCancelled;
            true
        }
        UpdateInstall::Failed(message) => {
            state.phase = UpdatePhase::InstallFailed {
                message: Some(message),
            };
            true
        }
    }
}

struct RowCheckSpec {
    selected: Channel,
    method: UpdateMethod,
    force: bool,
    generation: u64,
}

pub(super) fn start_check(app: &mut App, force: bool, tx: &mut Tx) {
    if force {
        step_aside(app, tx);
    }
    let (check_for_updates_on, selected) = shell::live_update_preferences(app);
    coordinator::record_observed_preferences((check_for_updates_on, selected));
    let generation = coordinator::begin_row_check(selected);
    extras::updates::check(app);
    let method = app
        .settings_dialog
        .updates
        .method
        .or_else(coordinator::cached_method);
    let state = &mut app.settings_dialog.updates;
    state.observed_prefs = (check_for_updates_on, selected);
    state.generation = generation;
    if let Some(method) = method {
        state.method = Some(method);
        state.detecting_method = false;
        spawn_row_check(
            app,
            RowCheckSpec {
                selected,
                method,
                force,
                generation,
            },
            tx,
        );
        return;
    }
    state.phase = UpdatePhase::ResolvingMethod { generation, force };
    ensure_method_detected(app);
}

fn spawn_row_check(app: &mut App, spec: RowCheckSpec, tx: &mut Tx) {
    let channel = effective_update_channel(spec.selected, spec.method);
    let receiver = spawn_check(
        &app.settings_dialog.updates,
        channel,
        spec.method,
        spec.force,
    );
    let state = &mut app.settings_dialog.updates;
    state.phase = UpdatePhase::Checking {
        receiver,
        channel,
        method: spec.method,
        generation: spec.generation,
    };
    tx.wake_after(POLL_INTERVAL);
}

fn spawn_check(
    state: &UpdatesState,
    channel: Channel,
    method: UpdateMethod,
    force: bool,
) -> Receiver<UpdateCheck> {
    let version = installed_version();
    #[cfg(test)]
    if let Some(hook) = &state.check_hook {
        return hook(channel, version, method, force);
    }
    #[cfg(test)]
    if let Some(hook) = coordinator::test_check_hook() {
        return hook(channel, version, method, force);
    }
    let _ = state;
    check_for_updates(channel, version, method, force)
}

pub(super) fn on_action_press(app: &mut App, tx: &mut Tx) {
    match &mut app.settings_dialog.updates.phase {
        UpdatePhase::ResolvingMethod { .. } | UpdatePhase::Checking { .. } => {}
        UpdatePhase::Installed { .. } => restart_after_install(app, tx),
        UpdatePhase::Installing {
            cancel,
            cancelling,
            finalizing,
            ..
        } => {
            if *cancelling || *finalizing {
                return;
            }
            if cancel.cancel() {
                *cancelling = true;
            } else {
                *finalizing = true;
            }
            step_aside(app, tx);
        }
        UpdatePhase::Available { .. } => handle_available_action(app, tx),
        UpdatePhase::Idle
        | UpdatePhase::UpToDate
        | UpdatePhase::InstallCancelled
        | UpdatePhase::InstallFailed { .. }
        | UpdatePhase::CheckFailed { .. } => start_check(app, true, tx),
    }
}

fn handle_available_action(app: &mut App, tx: &mut Tx) {
    let (method, release_kind, returns_to_stable, request) = {
        let UpdatePhase::Available {
            release,
            install,
            method,
            returns_to_stable,
            managed_launching,
            ..
        } = &app.settings_dialog.updates.phase
        else {
            return;
        };
        if *managed_launching {
            return;
        }
        (*method, release.kind, *returns_to_stable, install.clone())
    };

    match method {
        UpdateMethod::Pacman | UpdateMethod::Notify => start_check(app, true, tx),
        UpdateMethod::Aur => {
            if aur_update_action_label(app.settings_dialog.updates.managed()) == "Close" {
                close_settings(app);
            } else {
                launch_managed_update(app, UpdateMethod::Aur);
            }
        }
        UpdateMethod::Omarchy => launch_managed_update(app, UpdateMethod::Omarchy),
        UpdateMethod::InPlace => {
            let channel = shell::live_update_preferences(app).1;
            if !offer_still_eligible(channel, release_kind) {
                start_check(app, true, tx);
                return;
            }
            start_install(app, request, returns_to_stable, tx);
        }
    }
}

fn start_install(app: &mut App, request: InstallRequest, returns_to_stable: bool, tx: &mut Tx) {
    let Some(lock) = InstallLock::try_acquire() else {
        if let UpdatePhase::Available { install_busy, .. } = &mut app.settings_dialog.updates.phase
        {
            *install_busy = true;
        }
        return;
    };
    let cancel = InstallCancel::new();
    let receiver = spawn_install(&app.settings_dialog.updates, request, cancel.clone());
    let state = &mut app.settings_dialog.updates;
    state.generation = state.generation.saturating_add(1);
    state.phase = UpdatePhase::Installing {
        receiver,
        cancel,
        returns_to_stable,
        progress: InstallProgressState::starting(returns_to_stable),
        cancelling: false,
        finalizing: false,
        _lock: lock,
    };
    tx.wake_after(POLL_INTERVAL);
}

pub(super) fn on_auto_updates_toggled(app: &mut App, enabled: bool, tx: &mut Tx) {
    let channel = shell::live_update_preferences(app).1;
    app.settings_dialog.updates.observed_prefs = (enabled, channel);
    coordinator::record_observed_preferences((enabled, channel));
    if !enabled {
        coordinator::clear_for_auto_disabled();
        reset_if_not_installing(&mut app.settings_dialog.updates);
        return;
    }
    coordinator::ensure_daily_timer();
    if app.settings_dialog.updates.is_install_underway() {
        return;
    }
    start_check(app, false, tx);
}

pub(super) fn on_channel_changed(app: &mut App, tx: &mut Tx) {
    let current = shell::live_update_preferences(app);
    app.settings_dialog.updates.observed_prefs = current;
    coordinator::record_observed_preferences(current);
    coordinator::clear_for_channel(current.1);
    dialog::sync_channel_eligibility(app);
    release_picker::on_channel_changed(app, current.1, Some(tx));
    if app.settings_dialog.updates.is_install_underway() {
        return;
    }
    start_check(app, false, tx);
}

pub(super) fn open_uri(app: &App, uri: &str) -> Result<(), String> {
    #[cfg(test)]
    if let Some(hook) = &app.settings_dialog.updates.open_uri_hook {
        hook(uri);
        return Ok(());
    }
    let _ = app;
    gio::AppInfo::launch_default_for_uri(uri, gio::AppLaunchContext::NONE)
        .map_err(|error| error.to_string())
}
